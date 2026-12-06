"""Compare the #341 transfer function buck with PLECS 5.0 over localhost RPC.

The PLECS reference is the installed `buck_converter_with_digital_controls`
demo with its PID controller set to the continuous configuration, the
integrator limits at +-1e9 and the scope replaced by output ports
(litzsim_341_buck_transfer_function.plecs, made by `--prepare`). LitzSim runs
examples/buck-transfer-function.litzsim. The acceptance limits are fixed in
docs/spikes/2026-12-06-transfer-function.md before this comparison.
"""
import argparse
import ctypes
from ctypes import wintypes
import json
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter
from uuid import uuid4

import numpy as np

from run_comparison import HERE, REPO, rpc
from summarize import read_wave

DEMO = "buck_converter_with_digital_controls"
MODEL = "litzsim_341_buck_transfer_function"
EXAMPLE = REPO / "examples/buck-transfer-function.litzsim"
PERIOD = 1e-5
STOP = 5e-3
GRID = 10e-9
WINDOW = (4.9e-3, 5.0e-3)
# Denominator floors: 1% of the rated 15 V and 5 A.
FLOORS = {"vout": 0.15, "il": 0.05}
LIMITS = {"level": 0.01, "ripple": 0.05, "modulation": 0.01, "startup_V": 0.15}
PLECS_SETTINGS = {
    "product": {"Solver": "dopri", "MaxStep": 1e-3, "RelTol": 1e-6},
    "precise": {"Solver": "dopri", "MaxStep": 10e-9, "RelTol": 1e-8},
}
LITZSIM_STEPS = {"trap20": 20e-9, "trap10": 10e-9}
OUTPUTS = ("vout", "il", "m")


def replace_once(text, pattern, replacement):
    updated, count = re.subn(pattern, replacement, text, flags=re.MULTILINE)
    if count != 1:
        raise ValueError(f"installed {DEMO} does not match {pattern!r} ({count} matches)")
    return updated


def prepare_model(source):
    """The installed demo with the continuous PID, finite integrator limits
    and the scope's three inputs on output ports 1-3 (Vout, IL, m)."""
    model = source.read_text(encoding="ascii")
    model = replace_once(model, rf'^  Name\s+"{DEMO}"$', f'  Name          "{MODEL}"')
    # Configuration 1 is "Continuous"; the demo selects 2, "Discrete".
    model = replace_once(model, r'(Variable\s+"Configuration"\n\s+Value\s+)"2"', r'\1"1"')
    model = replace_once(model, r'(Variable\s+"UpperLimit"\n\s+Value\s+)"inf"', r'\1"1e9"')
    model = replace_once(model, r'(Variable\s+"LowerLimit"\n\s+Value\s+)"-inf"', r'\1"-1e9"')
    terminals = "".join(f'  Terminal {{\n    Type Output\n    Index "{i}"\n  }}\n'
                        for i in range(1, len(OUTPUTS) + 1))
    model = replace_once(model, r'^  Schematic \{$', terminals + "  Schematic {")
    ports = "\n".join(f"""    Component {{
      Type          Output
      Name          "{name}"
      Show          on
      Position      [{520 + 40 * i}, 75]
      Direction     right
      Flipped       off
      LabelPosition south
      Parameter {{
        Variable      "Index"
        Value         "{i}"
        Show          off
      }}
      Parameter {{
        Variable      "Width"
        Value         "-1"
        Show          off
      }}
    }}""" for i, name in enumerate(OUTPUTS, 1))
    model = replace_once(model, r'^    Component \{\n      Type\s+Scope\n'
                         r'      Name\s+"Scope"\n(?:(?!^    \}).*\n)*    \}', ports)
    # The scope's inputs 1-3 are the inductor current, m and Vout.
    for terminal, name in (("1", "il"), ("2", "m"), ("3", "vout")):
        model = replace_once(model, rf'DstComponent\s+"Scope"\n(\s+)DstTerminal\s+{terminal}\n',
                             rf'DstComponent  "{name}"\n\1DstTerminal   1\n')
    model = re.sub(r'(?m)^DemoSignature "[^"\n]*"\n?$', "", model)
    return model


kernel = ctypes.WinDLL("kernel32", use_last_error=True)
kernel.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
kernel.OpenProcess.restype = wintypes.HANDLE
kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
kernel.GetProcessTimes.argtypes = (wintypes.HANDLE, *([ctypes.POINTER(wintypes.FILETIME)] * 4))


def cpu_seconds(handle):
    created, exited, system, user = (wintypes.FILETIME() for _ in range(4))
    if not kernel.GetProcessTimes(handle, ctypes.byref(created), ctypes.byref(exited),
                                  ctypes.byref(system), ctypes.byref(user)):
        raise ctypes.WinError(ctypes.get_last_error())
    return sum((t.dwHighDateTime << 32) | t.dwLowDateTime for t in (system, user)) / 1e7


def litzsim_input(step, path):
    circuit = json.loads(EXAMPLE.read_text(encoding="utf-8"))
    simulation = circuit["simulation"]
    simulation.pop("outputStep_s", None)
    simulation["timeStep_s"] = step
    simulation["integrationMethod"] = "trapezoidal"
    path.write_text(json.dumps(circuit, indent=2) + "\n", encoding="utf-8")
    return path


def run_litzsim(cli, label, step, work):
    source = litzsim_input(step, work / f"{label}.litzsim")
    out = work / f"{label}.wave"
    out.unlink(missing_ok=True)
    started = perf_counter()
    with subprocess.Popen([str(cli), "run", str(source), str(out), "--no-audit"],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding="utf-8") as proc:
        stdout, stderr = proc.communicate()
        # CPython on Windows retains the process handle after exit.
        cpu = cpu_seconds(int(proc._handle))
    elapsed = perf_counter() - started
    if proc.returncode:
        raise RuntimeError(f"{label}: {stdout or stderr}")
    wave = read_wave(out)
    if wave["time"][-1] != STOP:
        raise RuntimeError(f"{label}: stopped at {wave['time'][-1]}")
    audited = work / f"{label}-audit.wave"
    audited.unlink(missing_ok=True)
    audit = subprocess.run([str(cli), "run", str(source), str(audited)],
                           capture_output=True, encoding="utf-8", check=True)
    counters = json.loads(audit.stdout).get("audit", {}).get("workCounters", {})
    rows = {"time": wave["time"], "vout": wave["C1_V"], "il": wave["L1_A"], "m": wave["LIM_out"]}
    return rows, {"cpu_s": cpu, "wall_s": elapsed, "rows": int(wave["time"].size),
                  "workCounters": counters}


def run_plecs(work, pid):
    model = (HERE / f"{MODEL}.plecs").read_text(encoding="ascii")
    server = kernel.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
    if not server:
        raise ctypes.WinError(ctypes.get_last_error())
    results = {}
    try:
        with TemporaryDirectory(dir=work) as tmp:
            name = f"{MODEL}_{uuid4().hex}"
            own = Path(tmp) / f"{name}.plecs"
            own.write_text(model.replace(f'Name          "{MODEL}"', f'Name          "{name}"', 1),
                           encoding="ascii")
            rpc("plecs.load", str(own))
            try:
                for label, opts in PLECS_SETTINGS.items():
                    start_cpu, started = cpu_seconds(server), perf_counter()
                    result = rpc("plecs.simulate", name, {"SolverOpts": {"TimeSpan": STOP, **opts}})
                    cpu, elapsed = cpu_seconds(server) - start_cpu, perf_counter() - started
                    time = np.asarray(result["Time"])
                    values = np.asarray(result["Values"])
                    if not np.all(np.isfinite(values)) or time[-1] != STOP:
                        raise RuntimeError(f"PLECS {label} did not complete")
                    rows = {"time": time, **dict(zip(OUTPUTS, values))}
                    results[label] = (rows, {"cpu_s": cpu, "wall_s": elapsed,
                                             "rows": int(time.size)})
            finally:
                rpc("plecs.close", name)
    finally:
        kernel.CloseHandle(server)
    return results


def sample(rows, times, side):
    """Values at `times`, linear between rows. Rows within 1 fs of a time are
    at that time; `side` then selects the first (left) or last (right)."""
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
    for key in OUTPUTS:
        value = rows[key]
        interpolated = value[left] + weight * (value[right] - value[left])
        out[key] = np.where(at_row, value[chosen], interpolated)
    return out


def window_rows(rows, start, end):
    """The 10 ns grid (right value at the start, left at the end) merged with
    the rows inside, so both sides of each event are kept."""
    count = round((end - start) / GRID)
    grid = start + GRID * np.arange(count + 1)
    grid[-1] = end
    values = sample(rows, grid, "right")
    left_end = sample(rows, grid[-1:], "left")
    for key in values:
        values[key][-1] = left_end[key][0]
    time = rows["time"]
    inside = (time > start + 1e-15) & (time < end - 1e-15)
    joined = {key: np.concatenate([values[key], rows[key][inside]]) for key in values}
    joined["time"] = np.concatenate([grid, time[inside]])
    order = np.argsort(joined["time"], kind="stable")
    return {key: value[order] for key, value in joined.items()}


def metrics(rows):
    result = {}
    start, end = WINDOW
    span = end - start
    window = window_rows(rows, start, end)
    for key in ("vout", "il"):
        x = window[key]
        result[f"{key}_mean"] = np.trapezoid(x, window["time"]) / span
        result[f"{key}_rms"] = np.sqrt(np.trapezoid(x * x, window["time"]) / span)
        result[f"{key}_peak"] = np.max(x)
        ripples = []
        for k in range(round(span / PERIOD)):
            a, b = start + k * PERIOD, start + (k + 1) * PERIOD
            inside = (window["time"] >= a - 1e-15) & (window["time"] <= b + 1e-15)
            ripples.append(np.ptp(x[inside]))
        result[f"{key}_ripple"] = float(np.mean(ripples))
    averages = []
    for k in range(round(STOP / PERIOD)):
        period = window_rows(rows, k * PERIOD, (k + 1) * PERIOD)
        averages.append(np.trapezoid(period["m"], period["time"]) / PERIOD)
    result["m_period_mean"] = np.array(averages)
    result["startup_vout_max_V"] = float(np.max(rows["vout"]))
    return result


def compare(reference, candidate, scale=1.0):
    table, passed = [], True
    for key, ref in reference.items():
        value = candidate[key]
        if key == "m_period_mean":
            differences = np.abs(value - ref)
            worst = int(np.argmax(differences))
            error, limit = float(differences[worst]), LIMITS["modulation"] * scale
            ref, value = float(ref[worst]), float(value[worst])
            key = f"m_period_mean (worst period {worst})"
        elif key == "startup_vout_max_V":
            error, limit = abs(value - ref), LIMITS["startup_V"] * scale
        else:
            quantity, _, kind = key.partition("_")
            error = abs(value - ref) / max(abs(ref), FLOORS[quantity])
            limit = (LIMITS["ripple"] if kind == "ripple" else LIMITS["level"]) * scale
        ok = bool(error <= limit)
        passed &= ok
        table.append({"metric": key, "reference": float(ref), "value": float(value),
                      "error": float(error), "limit": limit, "ratio": float(error / limit),
                      "pass": ok})
    return passed, table


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepare", type=Path, metavar="DEMO_PLECS",
                        help=f"write {MODEL}.plecs from the installed {DEMO}.plecs and exit")
    parser.add_argument("--cli", type=Path)
    parser.add_argument("--work", type=Path)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--plecs-pid", type=int, help="process listening on RPC port 1080")
    args = parser.parse_args()
    if args.prepare:
        (HERE / f"{MODEL}.plecs").write_text(prepare_model(args.prepare), encoding="ascii",
                                              newline="\n")
        return 0
    if not (args.cli and args.work and args.report and args.plecs_pid):
        parser.error("--cli, --work, --report and --plecs-pid are required to compare")
    args.work.mkdir(parents=True, exist_ok=True)
    plecs = run_plecs(args.work, args.plecs_pid)
    reference = metrics(plecs["precise"][0])
    report = {"plecs": {label: info for label, (_, info) in plecs.items()}}
    admitted, table = compare(reference, metrics(plecs["product"][0]), scale=0.2)
    report["productVsPrecise"] = {"pass": admitted, "table": table}
    print("PLECS product vs precise (1/5 limits):", "pass" if admitted else "FAIL", flush=True)
    passed = admitted
    for label, step in LITZSIM_STEPS.items():
        rows, info = run_litzsim(args.cli, label, step, args.work)
        ok, table = compare(reference, metrics(rows))
        report[label] = {"pass": ok, **info, "table": table}
        passed &= ok
        print(label, "pass" if ok else "FAIL", flush=True)
    report["pass"] = bool(passed)
    args.report.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print("overall", "pass" if passed else "FAIL")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
