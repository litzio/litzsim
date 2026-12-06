"""Compare the #337 digital PWM synchronous buck with PLECS 5.0 over localhost RPC.

Runs the duty sequence (5/12, then 0.45 from the 2.5 ms SOC) and the closed
discrete PI loop. PLECS uses the independent timer in
litzsim_337_digital_pwm_buck.plecs. The acceptance limits are fixed in
docs/spikes/2026-12-06-digital-pwm.md before this comparison.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter
from uuid import uuid4

import numpy as np

from run_comparison import HERE, REPO, rpc
from summarize import read_wave

MODEL = "litzsim_337_digital_pwm_buck"
EXAMPLE = REPO / "examples/digital-pwm-buck.litzsim"
FSW = 250e3
PERIOD = 1 / FSW
GRID = 10e-9
WINDOWS = [(7.46e-3, 7.50e-3), (9.96e-3, 10.0e-3)]
LOAD_STEP = 7.5e-3
STOP = 10e-3
# Denominator floors: 1% of 5 V, 2 A and 10 W.
FLOORS = {"vout": 0.05, "il": 0.02, "power": 0.1}
LIMITS = {"level": 0.01, "ripple": 0.05, "settling": 0.05, "overshoot_V": 0.05}
PLECS_SETTINGS = {
    "product": {"Solver": "auto", "MaxStep": 1e-3, "RelTol": 1e-4},
    "precise20": {"Solver": "auto", "MaxStep": 20e-9, "RelTol": 1e-7},
    "precise10": {"Solver": "auto", "MaxStep": 10e-9, "RelTol": 1e-8},
}
LITZSIM_STEPS = {"trap20": 20e-9, "trap10": 10e-9}
EDGE_LIMIT = 1e-12


def litzsim_input(case, step, path):
    circuit = json.loads(EXAMPLE.read_text(encoding="utf-8"))
    simulation = circuit["simulation"]
    simulation.pop("outputStep_s", None)
    simulation["timeStep_s"] = step
    simulation["integrationMethod"] = "trapezoidal"
    if case == "sequence":
        for part in ("VS", "REF", "ERR", "PI_V"):
            del circuit["parts"][part]
            del circuit["layout"][part]
        for net in ("voltage_sense", "reference", "feedback", "error", "duty"):
            del circuit["nets"][net]
        for net in circuit["nets"].values():
            net[:] = [pin for pin in net if pin.split(".")[0] != "VS"]
        circuit["parts"]["CMD"] = {"type": "step", "parameters": {
            "stepTime_s": 2.499e-3, "before": 5 / 12, "after": 0.45}}
        circuit["layout"]["CMD"] = {"x": 20, "y": 14}
        circuit["nets"]["command"] = ["CMD.out", "ZOH_V.in"]
        circuit["nets"]["duty"] = ["ZOH_V.out", "DPWM1.duty"]
    path.write_text(json.dumps(circuit, indent=2) + "\n", encoding="utf-8")
    return path


def run_litzsim(cli, case, label, step, work):
    source = litzsim_input(case, step, work / f"{case}-{label}.litzsim")
    out = work / f"{case}-{label}.wave"
    out.unlink(missing_ok=True)
    started = perf_counter()
    proc = subprocess.run([str(cli), "run", str(source), str(out), "--no-audit"],
                          capture_output=True, text=True, check=False)
    elapsed = perf_counter() - started
    if proc.returncode:
        raise RuntimeError(f"{case}-{label}: {proc.stdout or proc.stderr}")
    wave = read_wave(out)
    if wave["time"][-1] != STOP:
        raise RuntimeError(f"{case}-{label}: stopped at {wave['time'][-1]}")
    rows = {"time": wave["time"], "vout": wave["VC_V"], "il": wave["L1_A"],
            "iload": wave["RLOAD_A"], "gate_a": wave["DPWM1_gateA"],
            "gate_b": wave["DPWM1_gateB"], "q2": wave["Q2_A"], "duty": wave["DPWM1_duty"]}
    return rows, elapsed


def run_plecs(work, case):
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
            rpc("plecs.set", f"{name}/DPWM", "Parameters", "1" if case == "closed" else "0")
            for label, opts in PLECS_SETTINGS.items():
                started = perf_counter()
                result = rpc("plecs.simulate", name, {"SolverOpts": {"TimeSpan": STOP, **opts}})
                elapsed = perf_counter() - started
                time = np.asarray(result["Time"])
                values = np.asarray(result["Values"])
                if not np.all(np.isfinite(values)) or time[-1] != STOP:
                    raise RuntimeError(f"PLECS {case}-{label} did not complete")
                keys = ["vout", "il", "iload", "gate_a", "gate_b", "duty", "shadow"]
                rows = {"time": time, **dict(zip(keys, values))}
                rows["q2"] = np.full(time.size, np.nan)
                results[label] = (rows, elapsed)
        finally:
            rpc("plecs.close", name)
    return results


def sample(rows, times, side):
    """Values at `times`, linear between rows. Rows within 1 fs of a time are
    at that time (PLECS writes an event's left row up to ~0.3 fs early);
    `side` then selects the first (left) or last (right) of them."""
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
    for key in ("vout", "il", "iload"):
        value = rows[key]
        interpolated = value[left] + weight * (value[right] - value[left])
        out[key] = np.where(at_row, value[chosen], interpolated)
    return out


def window_samples(rows, start, end):
    """10 ns grid with the right value at the start and the left value at the end."""
    count = round((end - start) / GRID)
    grid = start + GRID * np.arange(count + 1)
    grid[-1] = end
    values = sample(rows, grid, "right")
    left_end = sample(rows, grid[-1:], "left")
    for key in values:
        values[key][-1] = left_end[key][0]
    return grid, values


def window_rows(rows, start, end):
    """Rows inside the window, with both sides of interior events, plus the grid.
    Rows within 1 fs of an end belong to the end, which keeps its one-sided value."""
    time = rows["time"]
    inside = (time > start + 1e-15) & (time < end - 1e-15)
    grid, values = window_samples(rows, start, end)
    joined = {key: np.concatenate([values[key], rows[key][inside]]) for key in values}
    joined["time"] = np.concatenate([grid, time[inside]])
    order = np.argsort(joined["time"], kind="stable")
    return {key: value[order] for key, value in joined.items()}


def metrics(rows):
    result = {}
    for index, (start, end) in enumerate(WINDOWS):
        grid, values = window_samples(rows, start, end)
        span = end - start
        events = window_rows(rows, start, end)
        for key in ("vout", "il"):
            x = values[key]
            result[f"w{index}_{key}_mean"] = np.trapezoid(x, grid) / span
            result[f"w{index}_{key}_rms"] = np.sqrt(np.trapezoid(x * x, grid) / span)
            result[f"w{index}_{key}_peak"] = np.max(events[key])
            ripples = []
            for k in range(round(span / PERIOD)):
                a, b = start + k * PERIOD, start + (k + 1) * PERIOD
                inside = (events["time"] >= a - 1e-15) & (events["time"] <= b + 1e-15)
                ripples.append(np.ptp(events[key][inside]))
            result[f"w{index}_{key}_ripple"] = float(np.mean(ripples))
        power = values["vout"] * values["iload"]
        result[f"w{index}_power_mean"] = np.trapezoid(power, grid) / span
    # Period averages after the load removal.
    periods = round((STOP - LOAD_STEP) / PERIOD)
    averages = []
    for k in range(periods):
        a, b = LOAD_STEP + k * PERIOD, LOAD_STEP + (k + 1) * PERIOD
        grid, values = window_samples(rows, a, b)
        averages.append(np.trapezoid(values["vout"], grid) / PERIOD)
    averages = np.array(averages)
    final = result["w1_vout_mean"]
    outside = np.flatnonzero(np.abs(averages - final) > 0.02 * abs(final))
    if outside.size and outside[-1] == periods - 1:
        result["settling_s"] = float("inf")
    else:
        result["settling_s"] = (outside[-1] + 1) * PERIOD if outside.size else 0.0
    result["overshoot_V"] = float(np.max(averages) - final)
    return {key: float(value) for key, value in result.items()}


def compare(reference, candidate, scale=1.0):
    rows = []
    passed = True
    for key, ref in reference.items():
        value = candidate[key]
        if key == "settling_s":
            if not (np.isfinite(ref) and np.isfinite(value)):
                error, limit = float("inf"), LIMITS["settling"] * scale
            else:
                error = abs(value - ref) / max(abs(ref), PERIOD)
                limit = LIMITS["settling"] * scale
        elif key == "overshoot_V":
            error, limit = abs(value - ref), LIMITS["overshoot_V"] * scale
        else:
            quantity = "power" if "power" in key else key.split("_")[1]
            error = abs(value - ref) / max(abs(ref), FLOORS[quantity])
            limit = (LIMITS["ripple"] if key.endswith("ripple") else LIMITS["level"]) * scale
        ok = error <= limit
        passed &= ok
        rows.append({"metric": key, "reference": ref, "value": value, "error": error,
                     "limit": limit, "pass": bool(ok)})
    return passed, rows


def gate_edges(rows):
    """Times where a gate output changes, as (time, gate, new level)."""
    time = rows["time"]
    edges = []
    for gate in ("gate_a", "gate_b"):
        level = rows[gate]
        for i in np.flatnonzero(level[1:] != level[:-1]):
            edges.append((float(time[i + 1]), gate, int(level[i + 1])))
    return sorted(edges)


def expected_sequence_edges():
    """Hand schedule of the duty sequence: 5/12 until the PRD load at 2.502 ms,
    then 0.45. A falls at (n + D/2)T, rises at (n + 1 - D/2)T; each turn-on
    follows its request by 20 ns. The first turn-on is at 20 ns."""
    dead = 20e-9
    edges = [(dead, "gate_a", 1)]
    for n in range(round(STOP * FSW)):
        rising_duty = 5 / 12 if n <= 625 else 0.45
        falling_duty = 5 / 12 if n < 625 else 0.45
        fall = (n + rising_duty / 2) / FSW
        rise = (n + 1 - falling_duty / 2) / FSW
        for at, off, on in ((fall, "gate_a", "gate_b"), (rise, "gate_b", "gate_a")):
            if at < STOP:
                edges.append((at, off, 0))
            if at + dead < STOP or abs(at + dead - STOP) < 1e-18:
                edges.append((at + dead, on, 1))
    return sorted(edges)


def edge_errors(observed, expected):
    if [(g, v) for _, g, v in observed] != [(g, v) for _, g, v in expected]:
        return None
    return max(abs(a[0] - b[0]) for a, b in zip(observed, expected))


def dead_time_checks(rows):
    """No overlap, and during dead time the low-side body diode carries the
    inductor current when it is positive (negative Q2 drain current)."""
    overlap = int(np.sum((rows["gate_a"] == 1) & (rows["gate_b"] == 1)))
    dead = (rows["gate_a"] == 0) & (rows["gate_b"] == 0) & (rows["time"] > 0)
    positive = dead & (rows["il"] > 0)
    diode = bool(np.all(rows["q2"][positive] < 0)) if np.any(positive) else None
    negative = dead & (rows["il"] < 0)
    off = bool(np.all(rows["q2"][negative] == 0)) if np.any(negative) else None
    return {"overlapRows": overlap, "deadRowsPositiveIL": int(np.sum(positive)),
            "lowBodyDiodeConducts": diode, "deadRowsNegativeIL": int(np.sum(negative)),
            "lowSwitchOpenWhenILNegative": off}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    report = {"cases": {}}
    passed = True
    for case in ("sequence", "closed"):
        plecs = run_plecs(args.work, case)
        reference = metrics(plecs["precise10"][0])
        case_report = {"plecsSeconds": {k: v[1] for k, v in plecs.items()}}
        ok, rows = compare(reference, metrics(plecs["precise20"][0]), scale=0.2)
        case_report["precise20VsPrecise10"] = {"pass": ok, "rows": rows}
        if not ok:
            print(f"{case}: PLECS precise settings disagree; reference not admitted", flush=True)
            passed = False
        _, rows = compare(reference, metrics(plecs["product"][0]))
        case_report["productVsPrecise10"] = {"rows": rows}
        plecs_edges = gate_edges(plecs["precise10"][0])
        for label, step in LITZSIM_STEPS.items():
            rows_l, seconds = run_litzsim(args.cli, case, label, step, args.work)
            ok_l, table = compare(reference, metrics(rows_l))
            edges = gate_edges(rows_l)
            entry = {"pass": ok_l, "cliSeconds": seconds, "rows": table,
                     "edgeCount": len(edges), "deadTime": dead_time_checks(rows_l),
                     "maxEdgeDifferenceFromPlecs_s": edge_errors(edges, plecs_edges)}
            if case == "sequence":
                error = edge_errors(edges, expected_sequence_edges())
                entry["maxEdgeErrorFromSchedule_s"] = error
                ok_l &= error is not None and error <= EDGE_LIMIT
            ok_l &= entry["deadTime"]["overlapRows"] == 0
            ok_l &= entry["deadTime"]["lowBodyDiodeConducts"] is not False
            entry["pass"] = bool(ok_l)
            passed &= ok_l
            case_report[label] = entry
            print(case, label, "pass" if ok_l else "FAIL", flush=True)
        if case == "sequence":
            case_report["plecsMaxEdgeErrorFromSchedule_s"] = edge_errors(
                plecs_edges, expected_sequence_edges())
        report["cases"][case] = case_report
    report["pass"] = bool(passed)
    args.report.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print("overall", "pass" if passed else "FAIL")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
