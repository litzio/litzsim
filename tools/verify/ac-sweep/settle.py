"""Compare settling policies for #769 with the worktree release CLI."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
from time import perf_counter

from sweep import CASES, CLI, ROOT, polar, read_wave, window_components

# Reference warmup and minimum settling in ms. Check both at 1.5x.
REFERENCE = {"loop": 40, "plant": 10, "clllc": 6}
LIMITS = [(0.4, 4), (0.2, 2), (0.05, 0.5)]
WORK = ROOT / "tmp/ac-settle"


def prepare(kind):
    name, net = CASES[kind][:2]
    if kind == "loop":
        name = "buck-ac-sweep"
    doc = json.loads((ROOT / "examples" / f"{name}.litzsim").read_text(encoding="utf8"))
    if kind != "loop":
        doc.pop("routes", None)
        for part in doc["parts"].values():
            part.pop("record", None)
        doc["parts"]["INJ"] = {"type": "acInjection", "parameters": {}}
        doc["layout"]["INJ"] = {"x": 0, "y": 60}
        driver, sink = doc["nets"][net]
        doc["nets"][net] = [driver, "INJ.in"]
        doc["nets"]["injected"] = ["INJ.out", sink]
    WORK.mkdir(parents=True, exist_ok=True)
    (WORK / f"{kind}.litzsim").write_text(json.dumps(doc), encoding="utf8")
    return doc["simulation"]["stopTime_s"]


def sweep(kind, *args, copy="", cli=CLI):
    mode = ["--output", "VC_V"] if kind == "plant" else ["--loop"]
    cmd = [cli, "ac-sweep", WORK / f"{kind}{copy}.litzsim", "--inject", "INJ", *mode, *map(str, args)]
    proc = subprocess.run(cmd, capture_output=True)
    if proc.returncode:
        raise RuntimeError((proc.stdout + proc.stderr).decode("utf8"))
    result = json.loads(proc.stdout)
    if not result["ok"] or not result["rows"]:
        raise ValueError(result)
    return result


def diff(a, b):
    return abs(a[0]-b[0]), abs((a[1]-b[1]+180) % 360-180)


def values(row):
    return row["gain_dB"], row["phase_deg"]


def compare(rows, ref):
    errors = [diff(values(a), values(b)) for a, b in zip(rows, ref, strict=True)
              if a["frequency_Hz"] == b["frequency_Hz"]]
    if len(errors) != len(ref):
        raise ValueError("different frequency grids")
    return tuple(map(max, zip(*errors)))


def reference(kind):
    def run(ms):
        result = sweep(kind, "--warmup-s", ms / 1000, "--min-settle-s", ms / 1000)
        print(kind, ms, result["peak"], flush=True)
        return result["rows"]

    ref = run(REFERENCE[kind])
    check = run(1.5 * REFERENCE[kind])
    db, deg = compare(ref, check)
    print(kind, "reference drift", db, deg, flush=True)
    if db > .05 or deg > .5:
        raise ValueError("unstable reference")
    return ref


def exceeds(delta, limit):
    return delta[0] > limit[0] or delta[1] > limit[1]


def probe(kind, warm, hz):
    # At least four windows, at most 80 cycles or 40 ms on these grids.
    width = 1 if hz == 100 else 4
    count = min(80, round(.04 * hz)) // width
    run = sweep(kind, "--from-hz", hz, "--to-hz", hz, "--settle-cycles", 0,
                "--cycles", count * width, "--min-settle-s", 0)
    path = Path(run["rows"][0]["runDirectory"]) / "result.litzwave"
    wave = read_wave(path)
    channels = ["INJ_out", "VC_V" if kind == "plant" else "INJ_in"]
    windows = []
    for i in range(count):
        u, v = window_components(*wave, channels, hz, warm + i*width/hz, warm + (i+1)*width/hz)
        windows.append(polar(v/u if kind == "plant" else -v/u))
    # Start of the stable suffix. Require at least two consecutive agreements.
    first = 0
    for i in range(1, count):
        if exceeds(diff(windows[i-1], windows[i]), (.1, 1)):
            first = i
    if first + 2 >= count:
        return None, run["peak"]
    return first * width / hz, run["peak"]


def retry(kind, base, limit):
    def point(item):
        i, row = item
        hz = row["frequency_Hz"]
        wait = 0
        for n, cycles in enumerate((9, 27, 81)):
            if not exceeds(values(row["halfWindowDifference"]), limit):
                return row, wait, n
            wait = cycles / hz
            # Each simultaneous CLI invocation requires its own circuit lock.
            copy = f"-{i}"
            (WORK / f"{kind}{copy}.litzsim").write_bytes((WORK / f"{kind}.litzsim").read_bytes())
            row = sweep(kind, "--from-hz", hz, "--to-hz", hz, "--peak", base["peak"],
                        "--min-settle-s", wait, copy=copy)["rows"][0]
        return row, wait, 3

    with ThreadPoolExecutor(max_workers=max(1, os.process_cpu_count()-1)) as pool:
        rows, waits, counts = zip(*pool.map(point, enumerate(base["rows"])))
    return rows, waits, sum(counts)


def crossing(rows):
    phase = rows[0]["phase_deg"]
    for a, b in zip(rows, rows[1:]):
        step = (b["phase_deg"] - a["phase_deg"] + 180) % 360 - 180
        if a["gain_dB"] >= 0 > b["gain_dB"]:
            weight = a["gain_dB"] / (a["gain_dB"] - b["gain_dB"])
            hz = a["frequency_Hz"] * (b["frequency_Hz"] / a["frequency_Hz"]) ** weight
            return hz, 180 + phase + weight * step
        phase += step
    raise ValueError("missing crossing")


def assess(kind, rows, ref):
    delta = compare(rows, ref)
    warnings = Counter(w for row in rows for w in row["warnings"])
    passed = not exceeds(delta, (.2, 2)) and not warnings["weakResponse"]
    result = dict(delta=delta, warnings=warnings)
    if kind == "loop":
        hz, margin = crossing(rows)
        f, m = crossing(ref)
        result.update(crossing_Hz=hz, margin_deg=margin)
        passed &= abs(hz/f-1) <= .005 and abs(margin-m) <= .5
    return dict(result, passed=passed)


def measure(kind):
    warm = prepare(kind)
    ref = reference(kind)
    if kind == "loop":
        print("reference crossing", crossing(ref))
    high = ref[-1]["frequency_Hz"]
    print(kind, "100 Hz probe (s)", probe(kind, warm, 100)[0], flush=True)
    # Rotate the order. Time each policy from scratch, selecting the peak once.
    order = ["default", "probe", "retry"]
    times = {method: [] for method in order}
    results = {}
    for _ in range(3):
        for method in order:
            t0 = perf_counter()
            if method == "probe":
                wait, peak = probe(kind, warm, high)
                if wait is None:
                    raise ValueError("high frequency probe did not settle")
                rows = sweep(kind, "--min-settle-s", wait, "--peak", peak)["rows"]
                waits, extra = [wait], 1
            else:
                base = sweep(kind, "--min-settle-s", 0)
                peak = base["peak"]
                if method == "retry":
                    rows, waits, extra = retry(kind, base, LIMITS[1])
                else:
                    rows, waits, extra = base["rows"], [], 0
            elapsed = perf_counter() - t0
            times[method].append(elapsed)
            result = dict(assess(kind, rows, ref), peak=peak, extra=extra,
                          ms=[w*1000 for w in waits if w])
            if result != results.setdefault(method, result):
                raise ValueError("inconsistent repetitions")
            print(kind, method, elapsed, result, flush=True)
        order = order[1:] + order[:1]

    for method in times:
        best = min(times[method])
        results[method].update(seconds=best, increase=best/min(times["default"])-1)
    # Same default rows for the other two thresholds, outside the timed runs.
    for limit in (LIMITS[0], LIMITS[2]):
        rows, _, extra = retry(kind, base, limit)
        print(kind, limit, extra, assess(kind, rows, ref), flush=True)
    return results


def integrated(kind, before):
    prepare(kind)
    ref = reference(kind)
    times = {"before": [], "after": []}
    for _ in range(3):
        for name, cli in (("before", before), ("after", CLI)):
            start = perf_counter()
            result = sweep(kind, cli=cli)
            seconds = perf_counter() - start
            times[name].append(seconds)
            rows = result["rows"]
            check = assess(kind, rows, ref)
            retries = [r.get("retryCount", 0) for r in rows]
            print(kind, name, seconds, check, "retries", retries, flush=True)
            if name == "after" and not check["passed"]:
                raise ValueError("integrated sweep outside acceptance limits")
    print(kind, "best seconds", {k: min(v) for k, v in times.items()}, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, help="compare this earlier CLI with the local build")
    args = parser.parse_args()
    if args.before:
        for kind in REFERENCE:
            integrated(kind, args.before.resolve())
        raise SystemExit

    summaries = {kind: measure(kind) for kind in REFERENCE}
    print(json.dumps(summaries, indent=2))
    for policy in ("default", "probe", "retry"):
        print(policy, "total (s)", sum(s[policy]["seconds"] for s in summaries.values()),
              "passed", all(s[policy]["passed"] for s in summaries.values()))
