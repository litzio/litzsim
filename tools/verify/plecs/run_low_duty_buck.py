"""Compare the #352 low-duty synchronous buck with PLECS 5.0 over localhost RPC.

The circuit is `triangle-ramp-low` of tools/verify/not-gate/compare_inverted.py:
the registered synchronous buck, a 0-1 triangle carrier and a 0.1 -> 0.9 ramp
command, 0.1 us trapezoidal steps to 200 us. Both low-side drives (NOT and a
comparator on swapped inputs) run with the audit. PLECS receives the same gate
waveform from the analytic crossing schedule in
litzsim_352_low_duty_sync_buck.plecs. The acceptance limits are fixed in
docs/reviews/low-duty-sync-buck.md before this comparison.

    python tools/verify/plecs/run_low_duty_buck.py --cli target/release/litzsim.exe --work target/low-duty --report target/low-duty.json
"""
import argparse
import importlib.util
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from time import perf_counter
from uuid import uuid4

import numpy as np

from run_comparison import HERE, REPO, rpc

sys.path.insert(0, str(REPO / "tools/verify/release-criterion"))
import verification  # noqa: E402
from summarize import read_wave  # noqa: E402

spec = importlib.util.spec_from_file_location(
    "compare_inverted", REPO / "tools/verify/not-gate/compare_inverted.py")
compare_inverted = importlib.util.module_from_spec(spec)
spec.loader.exec_module(compare_inverted)

MODEL = "litzsim_352_low_duty_sync_buck"
PERIOD = 1e-5
STOP = 2e-4
SLOPE = 0.8 / STOP
GRID = 10e-9
WINDOWS = [(0.0, STOP), (STOP / 2, STOP)]
KEYS = ("vout", "il")
LIMITS = {"level": 0.01, "ripple": 0.05}
# Near-zero denominators: 1% of the reference absolute peak of the run.
FLOOR_FRACTION = 0.01
PLECS_SETTINGS = {
    "product": {"Solver": "auto", "MaxStep": 1e-3, "RelTol": 1e-3},
    "precise20": {"Solver": "auto", "MaxStep": 20e-9, "RelTol": 1e-7},
    "precise10": {"Solver": "auto", "MaxStep": 10e-9, "RelTol": 1e-8},
}
EDGE_LIMIT = 1e-12


def schedule():
    """High-side edges: off on the rising carrier half, on on the falling half."""
    edges = []
    for k in range(round(STOP / PERIOD) + 1):
        off = (0.1 + 2 * k) / (2 / PERIOD - SLOPE)
        on = (1.9 + 2 * k) / (2 / PERIOD + SLOPE)
        edges += [(t, level) for t, level in ((off, 0), (on, 1)) if t < STOP]
    return edges


def edges(time, gate):
    index = np.flatnonzero(gate[1:] != gate[:-1]) + 1
    return [(float(time[i]), int(gate[i])) for i in index]


def edge_error(observed, expected):
    if [level for _, level in observed] != [level for _, level in expected]:
        return None
    return max(abs(a[0] - b[0]) for a, b in zip(observed, expected))


def run_litzsim(cli, variant, work):
    document = compare_inverted.circuit(0, compare_inverted.ramp(0.1, 0.9), variant)
    started = perf_counter()
    result = verification.collect(cli, f"low-duty-{variant}", document, work / variant)
    elapsed = perf_counter() - started
    wave = read_wave(work / variant / "output.wave")
    rows = {"time": wave["time"], "vout": wave["VC_V"], "il": wave["L1_A"],
            "gate_h": wave["CMP_H_out"], "gate_l": wave["LOW_out"]}
    return rows, result, elapsed


def run_plecs(work):
    model = (HERE / f"{MODEL}.plecs").read_text(encoding="ascii")
    results = {}
    with TemporaryDirectory(dir=work) as tmp:
        name = f"{MODEL}_{uuid4().hex}"
        own = Path(tmp) / f"{name}.plecs"
        own.write_text(model.replace(f'Name "{MODEL}"', f'Name "{name}"', 1), encoding="ascii")
        if "plecs.simulate" not in rpc("system.listMethods"):
            raise RuntimeError("PLECS RPC is unavailable")
        rpc("plecs.load", str(own))
        try:
            for label, opts in PLECS_SETTINGS.items():
                started = perf_counter()
                result = rpc("plecs.simulate", name, {"SolverOpts": {"TimeSpan": STOP, **opts}})
                elapsed = perf_counter() - started
                time = np.asarray(result["Time"])
                values = np.asarray(result["Values"])
                if not np.all(np.isfinite(values)) or time[-1] != STOP:
                    raise RuntimeError(f"PLECS {label} did not complete")
                rows = {"time": time, **dict(zip(("vout", "il", "gate_h", "gate_l"), values))}
                results[label] = (rows, elapsed)
        finally:
            rpc("plecs.close", name)
    return results


def sample(rows, times, side):
    """Values at `times`, linear between rows. Rows within 1 fs of a time are
    at that time; `side` selects the first (left) or last (right) of them."""
    time = rows["time"]
    first = np.searchsorted(time, times - 1e-15, side="left")
    last = np.searchsorted(time, times + 1e-15, side="right") - 1
    at_row = last >= first
    index = np.searchsorted(time, times, side="right")
    left = np.clip(index - 1, 0, time.size - 1)
    right = np.clip(index, 0, time.size - 1)
    span = time[right] - time[left]
    weight = np.where(span > 0, (times - time[left]) / np.where(span > 0, span, 1), 0.0)
    chosen = np.clip(first if side == "left" else last, 0, time.size - 1)
    out = {}
    for key in KEYS:
        value = rows[key]
        interpolated = value[left] + weight * (value[right] - value[left])
        out[key] = np.where(at_row, value[chosen], interpolated)
    return out


def window(rows, start, end):
    """10 ns grid (right value at the start, left value at the end) and the
    same grid joined with the rows strictly inside, both sides of events."""
    count = round((end - start) / GRID)
    grid = start + GRID * np.arange(count + 1)
    grid[-1] = end
    values = sample(rows, grid, "right")
    left_end = sample(rows, grid[-1:], "left")
    for key in values:
        values[key][-1] = left_end[key][0]
    time = rows["time"]
    inside = (time > start + 1e-15) & (time < end - 1e-15)
    joined = {key: np.concatenate([values[key], rows[key][inside]]) for key in KEYS}
    joined["time"] = np.concatenate([grid, time[inside]])
    order = np.argsort(joined["time"], kind="stable")
    return grid, values, {key: value[order] for key, value in joined.items()}


def metrics(rows):
    result = {}
    for index, (start, end) in enumerate(WINDOWS):
        grid, values, events = window(rows, start, end)
        span = end - start
        for key in KEYS:
            x = values[key]
            result[f"w{index}_{key}_mean"] = np.trapezoid(x, grid) / span
            result[f"w{index}_{key}_rms"] = np.sqrt(np.trapezoid(x * x, grid) / span)
            result[f"w{index}_{key}_peak"] = np.max(np.abs(events[key]))
            ripples = []
            for k in range(round(span / PERIOD)):
                a, b = start + k * PERIOD, start + (k + 1) * PERIOD
                inside = (events["time"] >= a - 1e-15) & (events["time"] <= b + 1e-15)
                ripples.append(np.ptp(events[key][inside]))
            result[f"w{index}_{key}_ripple"] = float(np.mean(ripples))
    final = sample(rows, np.array([STOP]), "left")
    for key in KEYS:
        result[f"final_{key}"] = final[key][0]
    return {key: float(value) for key, value in result.items()}


def compare(reference, candidate, floors, scale=1.0):
    rows = []
    passed = True
    for key, ref in reference.items():
        value = candidate[key]
        quantity = next(k for k in KEYS if f"_{k}" in key)
        error = abs(value - ref) / max(abs(ref), floors[quantity])
        limit = (LIMITS["ripple"] if key.endswith("ripple") else LIMITS["level"]) * scale
        ok = error <= limit
        passed &= ok
        rows.append({"metric": key, "reference": ref, "value": value, "error": error,
                     "limit": limit, "pass": bool(ok)})
    return bool(passed), rows


def rising_zero(rows, start=35e-6, end=35.1e-6):
    """Time where the inductor current rises through zero with the low side on."""
    time, current, low = rows["time"], rows["il"], rows["gate_l"]
    for i in range(time.size - 1):
        if start <= time[i] < end and low[i] == 1 and current[i] <= 0 < current[i + 1]:
            if current[i] == 0:
                return float(time[i])
            t0, t1 = time[i], time[i + 1]
            return float(t0 - current[i] * (t1 - t0) / (current[i + 1] - current[i]))
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    expected = schedule()
    report = {"scheduleEdges": len(expected)}
    passed = True

    plecs = run_plecs(args.work)
    reference = metrics(plecs["precise10"][0])
    floors = {key: FLOOR_FRACTION * float(np.max(np.abs(plecs["precise10"][0][key])))
              for key in KEYS}
    report["floors"] = floors
    report["plecsSeconds"] = {k: v[1] for k, v in plecs.items()}
    ok, rows = compare(reference, metrics(plecs["precise20"][0]), floors, scale=0.2)
    report["precise20VsPrecise10"] = {"pass": ok, "rows": rows}
    if not ok:
        print("PLECS precise settings disagree; reference not admitted", flush=True)
        passed = False
    _, rows = compare(reference, metrics(plecs["product"][0]), floors)
    report["productVsPrecise10"] = {"rows": rows}
    precise = plecs["precise10"][0]
    report["plecsEdgeErrorFromSchedule_s"] = edge_error(
        edges(precise["time"], precise["gate_h"]), expected)
    report["plecsRisingZero_s"] = rising_zero(precise)

    hashes = {}
    for variant in ("not", "swapped"):
        rows_l, result, seconds = run_litzsim(args.cli, variant, args.work)
        ok_l, table = compare(reference, metrics(rows_l), floors)
        high = edges(rows_l["time"], rows_l["gate_h"])
        low = edges(rows_l["time"], rows_l["gate_l"])
        complementary = bool(np.all(rows_l["gate_h"] + rows_l["gate_l"] == 1))
        error = edge_error(high, expected)
        entry = {
            "rows": result["rows"], "cliSeconds": seconds, "l1": result["l1"],
            "highEdges": len(high), "firstLowEdges_us": [t * 1e6 for t, _ in low[:4]],
            "complementary": complementary, "maxEdgeErrorFromSchedule_s": error,
            "risingZero_s": rising_zero(rows_l), "l3": table,
        }
        ok_l &= result["l1"]["passed"] and complementary
        ok_l &= error is not None and error <= EDGE_LIMIT
        entry["pass"] = bool(ok_l)
        passed &= ok_l
        hashes[variant] = result["waveSha256"]
        report[variant] = entry
        print(variant, "pass" if ok_l else "FAIL", flush=True)
    report["sameWave"] = hashes["not"] == hashes["swapped"]
    passed &= report["sameWave"]
    report["pass"] = bool(passed)
    args.report.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print("overall", "pass" if passed else "FAIL")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
