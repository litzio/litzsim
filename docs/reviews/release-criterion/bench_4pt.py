"""Measure paired Release CLI process CPU on the four representative cases."""
import argparse
from contextlib import nullcontext
import json
from pathlib import Path
import statistics
import subprocess
from tempfile import TemporaryDirectory
import time

from main_baseline import use_baseline
from verification import (METHODS, cli_command, cli_env, cli_path, cli_reply, digest,
                          file_digest, inputs, json_bytes, main_inputs, require_inputs,
                          require_stop, run_cli, variants, write_report)
from windows_bench import WindowsBench


PAIRS = 5
MAX_RETRIES = 5
MIN_BATCH_CPU_S = 0.5
MAX_BATCH_RUNS = 128
SYSTEM_LOAD_LIMIT = 5.0
PINNED_LOAD_LIMIT = 0.20
SLOWDOWN_LIMIT = 5.0


def time_cli(platform, cli, source, wave):
    if not getattr(platform, "job", None):
        raise RuntimeError("benchmark child launch requires an active Windows job")
    # The CLI refuses to overwrite a previous run's waveform.
    wave.unlink(missing_ok=True)
    requested_stop = json.loads(source.read_bytes())["simulation"]["stopTime_s"]
    start = time.perf_counter()
    with subprocess.Popen(cli_command(cli, source, wave, False), env=cli_env(),
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding="utf-8") as process:
        try:
            stdout, stderr = process.communicate(timeout=600)
        except BaseException:
            process.kill()
            process.communicate()
            raise
        wall = time.perf_counter() - start
        cpu = platform.cpu_seconds(process)
        reply = cli_reply(stdout, stderr, process.returncode)
    if reply.get("auditStatus") != "skipped":
        raise ValueError("timed run must skip audit")
    require_stop(requested_stop, reply.get("stopTime_s"), "timed CLI response")
    return cpu, wall


def load_delta(before, after, elapsed, child_cpu, cpu):
    busy = [end - start for start, end in zip(before, after)]
    return {
        "systemCpus": max(0.0, (sum(busy) - child_cpu) / elapsed),
        "pinnedCpus": max(0.0, (busy[cpu] - child_cpu) / elapsed),
        "windowWall_s": elapsed,
    }


def measure_pair(platform, cpu, order, clis, source, wave):
    seconds = {side: 0.0 for side in order}
    walls = seconds.copy()
    start = time.perf_counter()
    before = platform.busy_times()
    for runs in range(1, MAX_BATCH_RUNS + 1):
        for side in order:
            measured, wall = time_cli(platform, clis[side], source, wave)
            seconds[side] += measured
            walls[side] += wall
        if min(seconds.values()) >= MIN_BATCH_CPU_S:
            break
    after = platform.busy_times()
    load = load_delta(before, after, time.perf_counter() - start, sum(seconds.values()), cpu)
    reasons = []
    if min(seconds.values()) < MIN_BATCH_CPU_S:
        reasons.append("batch CPU below minimum")
    if load["systemCpus"] > SYSTEM_LOAD_LIMIT:
        reasons.append("system load above limit")
    if load["pinnedCpus"] > PINNED_LOAD_LIMIT:
        reasons.append("pinned CPU load above limit")
    return {"order": order, "runsPerSide": runs, "load": load, "rejected": reasons,
            "cpu_s": {side: value / runs for side, value in seconds.items()},
            "wall_s": {side: value / runs for side, value in walls.items()}}


def classify(main, head):
    spread = {side: {"min": min(values), "median": statistics.median(values), "max": max(values)}
              for side, values in (("baseline", main), ("head", head))}
    left, right = spread["baseline"], spread["head"]
    delta = 100 * (right["median"] / left["median"] - 1)
    if right["median"] <= left["median"] * (1 + SLOWDOWN_LIMIT / 100):
        verdict = "+5% 이내"
    elif right["min"] <= left["max"] and left["min"] <= right["max"]:
        verdict = "범위 겹침"
    else:
        verdict = "초과"
    return verdict, spread, delta


def bench_case(platform, cpu, clis, case, document, work):
    source = work / "input.litzsim"
    source.write_bytes(json_bytes(document))
    wave = work / "output.wave"
    for cli in clis.values():
        time_cli(platform, cli, source, wave)
    attempts, accepted = [], []
    for _ in range(PAIRS + MAX_RETRIES):
        order = list(clis) if len(accepted) % 2 == 0 else list(reversed(clis))
        sample = measure_pair(platform, cpu, order, clis, source, wave)
        attempts.append(sample)
        print(f"{case}: pair {len(attempts)} {sample['load']} "
              f"{sample['rejected'] or 'accepted'}", flush=True)
        if sample["rejected"]:
            if len(attempts) - len(accepted) > MAX_RETRIES:
                break
            time.sleep(1)
        else:
            accepted.append(sample)
            if len(accepted) == PAIRS:
                break
    result = {"attempts": attempts, "acceptedPairs": len(accepted), "verdict": "inconclusive"}
    if len(accepted) != PAIRS:
        return result
    verdict, spread, delta = classify(*([sample["cpu_s"][side] for sample in accepted] for side in clis))
    result.update(verdict=verdict, cpu_s=spread, medianDeltaPercent=delta)
    return result


def add_work_counters(clis, doc, work, row):
    source = work / "audit.litzsim"
    source.write_bytes(json_bytes(doc))
    counters = {}
    for side, cli in clis.items():
        wave = work / f"audit-{side}.wave"
        wave.unlink(missing_ok=True)
        reply = run_cli(cli, source, wave)
        require_stop(doc["simulation"]["stopTime_s"], reply.get("stopTime_s"), "audit CLI response")
        counters[side] = reply["audit"]["workCounters"]
    row["workCounters"] = counters
    if counters["baseline"] == counters["head"] and abs(row.get("medianDeltaPercent", 0)) > SLOWDOWN_LIMIT:
        row["warning"] = "Identical work counters and >5% CPU change; check timing noise."


def processor_name():
    import winreg

    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") as key:
        return winreg.QueryValueEx(key, "ProcessorNameString")[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    baseline = parser.add_mutually_exclusive_group(required=True)
    baseline.add_argument("--baseline", type=Path, help="cache directory returned by main_baseline")
    baseline.add_argument("--baseline-cli", type=cli_path)
    parser.add_argument("--main", help="input inventory commit for --baseline-cli; defaults to origin/main")
    parser.add_argument("--head", type=cli_path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--cpu", type=int, help="logical CPU; defaults to the highest allowed CPU")
    parser.add_argument("--lock-wait", type=int, default=120, help="machine lock timeout in seconds")
    parser.add_argument("--cases", choices=("representative", "all"), default="representative")
    parser.add_argument("--method", choices=METHODS, help="time one method; defaults to both")
    args = parser.parse_args()
    if args.baseline is not None and args.main is not None:
        parser.error("--main is only used with --baseline-cli; a cache supplies its own main SHA")
    if not 0 <= args.lock_wait <= 3600:
        parser.error("--lock-wait must be in 0..3600 seconds")
    platform = WindowsBench()
    docs = inputs(args.cases)
    cases = variants(docs, docs, (args.method,) if args.method else METHODS)
    report = {"processor": processor_name(), "suite": args.cases, "settings": {
        "pairs": PAIRS, "maxRetries": MAX_RETRIES, "minBatchCpu_s": MIN_BATCH_CPU_S,
        "maxBatchRuns": MAX_BATCH_RUNS, "systemLoadLimitCpus": SYSTEM_LOAD_LIMIT,
        "pinnedLoadLimitCpus": PINNED_LOAD_LIMIT, "slowdownLimitPercent": SLOWDOWN_LIMIT,
    }, "cases": {}}
    with TemporaryDirectory(prefix="litzsim-bench-") as directory:
        work = Path(directory)
        reference = (use_baseline(args.baseline, work) if args.baseline is not None else
                     nullcontext((args.baseline_cli, None)))
        with reference as (cli, cache), platform.lock(args.lock_wait), platform.keep_awake():
            revision = cache["identity"]["mainSha"] if cache is not None else args.main or "origin/main"
            sha, expected = main_inputs(revision, args.cases)
            require_inputs(expected, docs, set(expected) | docs.keys())
            report["mainSha"] = sha
            platform.protect_children()
            clis = {"baseline": cli, "head": args.head}
            report["cliSha256"] = {side: file_digest(binary) for side, binary in clis.items()}
            if cache is not None:
                report["baselineIdentity"] = cache["identity"]
            with platform.pinned(args.cpu) as cpu:
                report["logicalCpu"] = cpu
                for case, doc in cases.items():
                    report["cases"][case] = bench_case(platform, cpu, clis, case, doc, work)
                for case, doc in cases.items():
                    row = report["cases"][case]
                    row["inputSha256"] = digest(doc)
                    if row["verdict"] != "inconclusive":
                        add_work_counters(clis, doc, work, row)
                    print(f"{case}: {row['verdict']} {row.get('warning', '')}", flush=True)
    write_report(args.report, report)
    verdicts = {row["verdict"] for row in report["cases"].values()}
    return 2 if "inconclusive" in verdicts else int("초과" in verdicts)


if __name__ == "__main__":
    raise SystemExit(main())
