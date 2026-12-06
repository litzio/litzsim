"""Run #334 comparisons against the unmodified main CLI, without starting PLECS."""
import argparse
import json
from pathlib import Path
import statistics
import subprocess
import sys

import numpy as np

import bench_4pt
from fixtures import CORE, ROOT, cases, read
from verification import check_l1, cli_command, cli_env, require_stop, write_report
from windows_bench import WindowsBench
from summarize import electrical_metrics, read_wave, right_grid
from compare_cllc import score
from run_cllc import COSS, STATES, cli_events, metrics


def inputs():
    documents = cases()
    esr = read(ROOT / "docs/reviews/plecs/cllc-esr.litzsim")
    registered = read(ROOT / "examples/reference/cllc.litzsim")
    crest = read(CORE / "commutation_circuits/bridge-crest.litzsim")
    documents.update(esr=(esr, 20e-9, 20e-6), registered=(registered, 10e-9, 20e-6),
                     crest20=(read(CORE / "commutation_circuits/bridge-crest.litzsim"), 20e-6, 280e-6),
                     crest=(crest, 980e-6, 980e-6))
    for name, (document, step, stop) in documents.items():
        document["simulation"].update(timeStep_s=step, stopTime_s=stop,
                                      integrationMethod="trapezoidal")
        yield name, document


def observations(wave, start, end):
    times = wave["time"]
    left = np.searchsorted(times, start, "left")
    right = np.searchsorted(times, end, "right")
    t = np.r_[start, times[left:right], end]
    for name, values in wave.items():
        if name == "time":
            continue
        edges = np.interp([start, end], times, values)
        y = np.r_[values[left] if left < len(times) and times[left] == start else edges[0],
                  values[left:right],
                  values[right - 1] if right and times[right - 1] == end else edges[1]]
        a, b = y[:-1], y[1:]
        mean = np.trapezoid(y, t) / (end - start)
        rms = np.sqrt(np.sum(np.diff(t) * (a*a + a*b + b*b) / 3) / (end - start))
        peak = np.max(np.abs(y))
        yield name, np.array([mean, rms, peak, np.ptp(y)])


def oracle_errors(name, actual, reference, stop):
    windows = [(0., stop), (stop / 2, stop)]
    if name == "pi":
        windows = [(0., stop), (.005, .010), (.025, .030)]
    fractions = {}
    for start, end in windows:
        for (channel, values), (expected_channel, baseline) in zip(
                observations(actual, start, end), observations(reference, start, end), strict=True):
            if channel != expected_channel:
                raise ValueError("Wave channels differ")
            rating = abs(reference[channel]).max()
            limits = np.array([.01, .01, .01, .05]) * np.where(
                abs(baseline) < .01 * rating, rating, abs(baseline))
            delta = abs(values - baseline)
            quotient = np.divide(delta, limits, out=np.where(delta == 0, 0., np.inf), where=limits != 0)
            for metric, fraction in zip(("mean", "rms", "peak", "ripple"), quotient, strict=True):
                fractions[f"{start:g}-{end:g}/{channel}/{metric}"] = float(fraction)
    worst = max(fractions, key=fractions.get)
    return dict(passed=sum(f <= 1 for f in fractions.values()), total=len(fractions),
                worst=worst, maxFraction=fractions[worst])


def published_pfc(wave):
    reference = np.array([[399.687, 11.870, .993488, .6585, .6600],
                          [399.328, 23.878, .993995, 1.1859, 1.1878]])
    grid = np.arange(140001) * 1e-6
    signals = right_grid(wave, grid)
    actual = electrical_metrics("pfc", grid, np.array([signals[key] for key in
                                ("Cdc_V", "L1_A", "L2_A", "Iref_out")]))
    limits = abs(reference) * np.array([.01, .05, 0., .01, .01])
    limits[:, 2] = .001
    ratios = abs(actual - reference) / limits
    return dict(actual=actual.tolist(), ratios=ratios.tolist(),
                passed=int((ratios <= 1).sum()), total=int(ratios.size))


def recorded_pfc_gates(actual, reference):
    # The PFC files record gates on the 1 µs output grid. This comparison
    # cannot establish ordering between control operations inside a grid step.
    grid = np.arange(140001) * 1e-6
    left, right = (right_grid(wave, grid) for wave in (actual, reference))
    return {signal: int(np.count_nonzero(left[signal] != right[signal]))
            for signal in left if signal.startswith("Cmp") and signal.endswith("_out")}


def published_esr(wave):
    actual = metrics(wave, terminal_voltages=True, coss_esr=1.)
    actual.update(cli_events(wave))
    reference = dict(primaryPeak_A=18.678756, primaryRms_A=13.423572, secondaryRms_A=9.851413,
                     magnetizingPeak_A=8.951029, chargePower_W=3640.624831,
                     zvs=[], receiverRailTransitions=[])
    for i, (contact, reversal) in enumerate(zip(
        (46.142729, 46.159682, 46.156939, 46.157260),
        (194.975874, 194.744478, 194.811062, 194.819438), strict=True,
    )):
        start = i * 5e-6
        direction = (-1) ** i
        for part in (("Al", "Bh") if i % 2 == 0 else ("Ah", "Bl")):
            reference["zvs"].append(dict(gate_s=start + 200e-9, device=part, contact_s=start + contact * 1e-9))
        reference["receiverRailTransitions"].append(
            dict(time_s=start + reversal * 1e-9, leftRail=direction, rightRail=-direction))
    return {"actual": actual, "score": score(actual, reference)}


def run(cli, subcommand, source, wave):
    wave.unlink(missing_ok=True)
    result = subprocess.run([str(cli), subcommand, str(source), str(wave), "--audit"],
                            env=cli_env(), check=False, capture_output=True, encoding="utf-8")
    reply = json.loads(result.stdout)
    if reply["ok"] != (result.returncode == 0):
        raise ValueError("CLI status disagrees with JSON")
    return reply


def evaluate(cli, comparison, source, work, case, doc):
    result = {}
    waves = {}
    for side, exe, subcommand in (("main", cli, "run"), ("f64", comparison, "run-f64")):
        path = work / f"{case}-{side}.wave"
        reply = run(exe, subcommand, source, path)
        if not reply["ok"]:
            result[side] = reply["error"]
            continue
        stop = doc["simulation"]["stopTime_s"]
        require_stop(stop, path, side)
        waves[side] = read_wave(path)
        commutation = reply["audit"]["commutation"]
        result[side] = dict(rows=reply["rows"], l1=check_l1(case, reply["audit"]),
                            events=commutation["naturalEvents"],
                            conductingMinimum=commutation["conductingCurrent"]["minimum"],
                            blockingMinimum=commutation["blockingVoltage"]["minimum"])
    if "f64" in waves:
        wave = waves["f64"]
        if case == "pfc":
            result["plecsPublished"] = published_pfc(wave)
            if "main" in waves:
                result["recordedGateMismatches"] = recorded_pfc_gates(wave, waves["main"])
        elif case == "esr":
            result["plecsPublished"] = published_esr(wave)
        elif case.startswith("crest"):
            result["f64"]["peak_A"] = abs(wave["L1_A"]).max()
            if "main" in waves:
                result["main"]["peak_A"] = abs(waves["main"]["L1_A"]).max()
        elif case != "registered" and "main" in waves:
            result["l3Oracle"] = oracle_errors(case, wave, waves["main"], stop)
    return result


def time_cases(args, documents):
    def command(cli, source, wave, audit):
        cmd = cli_command(cli, source, wave, audit)
        if cli == args.comparison:
            cmd[1] = "run-f64"
        return cmd

    bench_4pt.cli_command = command
    platform = WindowsBench()
    binaries = {"baseline": args.baseline, "head": args.comparison}
    report = {}
    with platform.lock(120), platform.keep_awake():
        platform.protect_children()
        with platform.pinned(9) as cpu:
            for name, document in documents:
                result = bench_4pt.bench_case(platform, cpu, binaries, name, document, args.work)
                accepted = [sample for sample in result["attempts"] if not sample["rejected"]]
                if accepted:
                    result["wallMedian_s"] = {
                        side: statistics.median(s["wall_s"][side] for s in accepted)
                        for side in binaries
                    }
                report[name] = result
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=lambda x: Path(x).resolve(), required=True)
    parser.add_argument("--comparison", type=lambda x: Path(x).resolve(), required=True)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--time", action="store_true")
    parser.add_argument("cases", nargs="*")
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    documents = [(name, doc) for name, doc in inputs() if not args.cases or name in args.cases]
    if args.time:
        write_report(args.work / "timing.json", time_cases(args, documents))
        return
    with WindowsBench().lock(120):
        pass
    results = {}
    for name, doc in documents:
        if name == "esr":
            # Match the validation ladder's channels. Timing uses the original
            # tracked input's channels, as in the cost-floor measurement.
            for signal in STATES:
                part, _, unit = signal.rpartition("_")
                doc["parts"][part]["record"] = {"current" if unit == "A" else "voltage": True}
            for signal in COSS:
                doc["parts"][signal.removesuffix("_V")]["record"]["current"] = True
        source = args.work / f"{name}.litzsim"
        write_report(source, doc)
        results[name] = evaluate(args.baseline, args.comparison, source, args.work, name, doc)
        write_report(args.work / "accuracy.json", results)
        print(name, json.dumps(results[name], ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
