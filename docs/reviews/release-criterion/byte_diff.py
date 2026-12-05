"""Compare two LitzSim CLIs on the two-method regression suite."""
import argparse
from contextlib import nullcontext
from itertools import zip_longest
from pathlib import Path
from tempfile import TemporaryDirectory

from event_clusters import compare_clusters, trace_clusters
from main_baseline import use_baseline
from verification import (METHODS, cli_path, collect, digest, file_digest, input_hashes, inputs,
                          main_inputs, require_inputs, variants, write_report)


def first_wave_difference(baseline, head):
    import numpy as np
    from summarize import read_wave

    left, right = read_wave(baseline), read_wave(head)
    if list(left) != list(right):
        return {"kind": "channels", "baseline": list(left), "head": list(right)}
    lengths = len(left["time"]), len(right["time"])
    common_rows = min(lengths)
    first = None
    for channel in left:
        different = np.flatnonzero(left[channel][:common_rows].view("<u8") !=
                                   right[channel][:common_rows].view("<u8"))
        if different.size and (first is None or different[0] < first[0]):
            first = (int(different[0]), channel)
    if first is not None:
        row, channel = first
        return {
            "kind": "sample", "row": row + 1, "channel": channel,
            "baselineTime_s": float(left["time"][row]), "headTime_s": float(right["time"][row]),
            "baseline": float(left[channel][row]), "head": float(right[channel][row]),
            "baselineBits": f"{left[channel].view('<u8')[row]:016x}",
            "headBits": f"{right[channel].view('<u8')[row]:016x}",
        }
    if lengths[0] != lengths[1]:
        return {"kind": "length", "row": common_rows + 1, "channel": "time",
                "baselineTime_s": float(left["time"][common_rows]) if lengths[0] > common_rows else None,
                "headTime_s": float(right["time"][common_rows]) if lengths[1] > common_rows else None}
    return {"kind": "wave-header"}


def first_trace_difference(baseline, head):
    with baseline.open(encoding="utf-8", newline="") as left, head.open(encoding="utf-8", newline="") as right:
        for row, (a, b) in enumerate(zip_longest(left, right), 1):
            if a != b:
                return {"row": row, "baseline": a, "head": b}
    raise ValueError("trace hashes differ but no differing trace line was found")


def compare(args, baseline_cli, cache, work):
    documents = inputs("regression")
    reference = cache["identity"]["mainSha"] if cache is not None else args.main or "origin/main"
    sha, expected = main_inputs(reference, "regression")
    names = args.cases or list(dict.fromkeys((*expected, *documents)))
    require_inputs(expected, documents, names, args.head_input)
    if len(set(names)) != len(names):
        raise ValueError("choose unique regression cases")
    if cache is not None and args.trace and not cache["identity"]["tracePatchSha256"]:
        raise ValueError("trace comparison requires a baseline generated with main_baseline --trace")
    baseline_inputs = variants({**documents, **expected}, names, METHODS, args.baseline_input)
    head_inputs = variants(documents, names, METHODS, args.head_input)
    main_hashes, head_hashes = input_hashes(baseline_inputs), input_hashes(head_inputs)
    results = {}
    for name, document in head_inputs.items():
        main_work, head_work = work / "baseline", work / "head"
        cached = (cache is not None and cache["inputHashes"].get(name) == main_hashes[name]
                  and bool(cache["identity"]["tracePatchSha256"]) == args.trace)
        baseline = (cache["results"][name] if cached else
                    collect(baseline_cli, name, baseline_inputs[name], main_work, args.trace))
        head = collect(args.head, name, document, head_work, args.trace)
        wave_match = baseline["waveSha256"] == head["waveSha256"]
        trace_match = baseline["traceSha256"] == head["traceSha256"]
        audit_match = digest(baseline["audit"]) == digest(head["audit"])
        work_diff = {
            key: {"baseline": baseline["workCounters"].get(key), "head": head["workCounters"].get(key)}
            for key in sorted(baseline["workCounters"].keys() | head["workCounters"].keys())
            if baseline["workCounters"].get(key) != head["workCounters"].get(key)
        }
        result = results[name] = {
            "baseline": baseline, "head": head, "baselineCached": cached,
            "waveMatch": wave_match, "traceMatch": trace_match if args.trace else None,
            "auditMatch": audit_match, "workCounterDifferences": work_diff,
            "match": wave_match and trace_match and audit_match and not work_diff,
        }
        if not wave_match or not trace_match:
            if cached and collect(baseline_cli, name, baseline_inputs[name], main_work, args.trace) != baseline:
                raise ValueError(f"{name}: rerun differs from cached baseline")
            if not wave_match:
                result["firstWaveDifference"] = first_wave_difference(
                    main_work / "output.wave", head_work / "output.wave")
            if not trace_match:
                result["firstTraceDifference"] = first_trace_difference(
                    main_work / "switch-gate.trace", head_work / "switch-gate.trace")
                main_events = trace_clusters(main_work / "switch-gate.trace")
                head_events = trace_clusters(head_work / "switch-gate.trace")
                matched, difference = compare_clusters(head_events, main_events)
                result["eventClusters"] = {
                    "baselineCount": len(main_events), "headCount": len(head_events),
                    "sequenceMatches": matched, "maximumTimeDifference_s": difference,
                }
        print(f"{name}: {'match' if result['match'] else 'different'}", flush=True)
        if "firstWaveDifference" in result:
            print(f"  first waveform difference: {result['firstWaveDifference']}", flush=True)
        if "firstTraceDifference" in result:
            print(f"  first trace difference: {result['firstTraceDifference']}", flush=True)
    report = {
        "traceEnabled": args.trace,
        "mainSha": sha,
        "cliSha256": {"baseline": file_digest(baseline_cli), "head": file_digest(args.head)},
        "cases": results,
        "matches": sum(pair["match"] for pair in results.values()),
        "waveMatches": sum(pair["waveMatch"] for pair in results.values()),
        "l1FailedRuns": sum(not pair[side]["l1"]["passed"] for pair in results.values()
                            for side in ("baseline", "head")),
    }
    if cache is not None:
        report["baselineIdentity"] = cache["identity"]
    for side, hashes in (("baseline", main_hashes), ("head", head_hashes)):
        summary = {name: pair[side] for name, pair in results.items()}
        report[side] = {
            "inputHashes": hashes, "inputsSha256": digest(hashes), "resultsSha256": digest(summary),
            "waveformsSha256": digest({name: item["waveSha256"] for name, item in summary.items()}),
            "maxEta": max(item["l1"]["maxEta"] for item in summary.values()),
            "l1Totals": {key: sum(item["l1"][key] for item in summary.values())
                         for key in next(iter(summary.values()))["l1"]
                         if key not in {"maxEta", "passed"}},
        }
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    baseline = parser.add_mutually_exclusive_group(required=True)
    baseline.add_argument("--baseline", type=Path, help="cache directory returned by main_baseline")
    baseline.add_argument("--baseline-cli", type=cli_path)
    parser.add_argument("--main", help="input inventory commit for --baseline-cli; defaults to origin/main")
    parser.add_argument("--head", type=cli_path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--cases", nargs="+", help="subset of named cases; defaults to the regression suite")
    parser.add_argument("--baseline-input", action="append", default=[], metavar="CASE=PATH")
    parser.add_argument("--head-input", action="append", default=[], metavar="CASE=PATH")
    trace = parser.add_mutually_exclusive_group()
    trace.add_argument("--trace", dest="trace", action="store_true", default=True,
                       help="require switch and gate traces from instrumented CLIs (default)")
    trace.add_argument("--wave-only", dest="trace", action="store_false",
                       help="diagnostic only: compare waveforms and audit without trace evidence")
    args = parser.parse_args()
    if args.baseline is not None and args.main is not None:
        parser.error("--main is only used with --baseline-cli; a cache supplies its own main SHA")
    if not args.trace and not args.cases:
        parser.error("--wave-only requires explicit --cases; full verification requires traces")
    with TemporaryDirectory(prefix="litzsim-diff-") as directory:
        work = Path(directory)
        reference = (use_baseline(args.baseline, work) if args.baseline is not None else
                     nullcontext((args.baseline_cli, None)))
        with reference as (cli, cache):
            report = compare(args, cli, cache, work)
    write_report(args.report, report)
    size = len(report["cases"])
    print(f"{report['matches']}/{size} match, {report['waveMatches']}/{size} waveforms match, "
          f"L1 failed runs: {report['l1FailedRuns']}, maximum eta "
          f"{report['baseline']['maxEta']:.6g} / {report['head']['maxEta']:.6g}")
    print(f"switch/gate trace: {'required and compared' if args.trace else 'not checked (diagnostic only)'}")
    return int(report["matches"] != size or report["l1FailedRuns"] != 0)


if __name__ == "__main__":
    raise SystemExit(main())
