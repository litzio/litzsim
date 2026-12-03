"""Reproduce #239 with two Release CLIs built in this worktree."""
import argparse
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter
from uuid import uuid4

import numpy as np

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "reviews/plecs"))
from run_comparison import CASES, HERE, rpc
from run_demo_baseline import CIRCUIT, prepare_model
from summarize import electrical_metrics, read_wave, right_grid

KERNEL = ctypes.WinDLL("kernel32", use_last_error=True)
KERNEL.GetProcessTimes.argtypes = (wintypes.HANDLE, *([ctypes.POINTER(wintypes.FILETIME)] * 4))
KERNEL.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
KERNEL.OpenProcess.restype = wintypes.HANDLE
KERNEL.CloseHandle.argtypes = (wintypes.HANDLE,)
KERNEL.SetProcessAffinityMask.argtypes = (wintypes.HANDLE, ctypes.c_size_t)


def cpu(handle):
    creation, exit_time, system, user = (wintypes.FILETIME() for _ in range(4))
    if not KERNEL.GetProcessTimes(handle, ctypes.byref(creation), ctypes.byref(exit_time),
                                  ctypes.byref(system), ctypes.byref(user)):
        raise ctypes.WinError(ctypes.get_last_error())
    return sum((t.dwHighDateTime << 32) | t.dwLowDateTime for t in (system, user)) / 1e7


def simulate(args, runner, source, label, method=None, audit=True, trace=False, counts=False):
    wave = args.work / f"{label}.wave"
    env = {k: v for k, v in os.environ.items() if not k.startswith("LITZSIM_SPIKE_")}
    if method:
        env["LITZSIM_SPIKE_METHOD"] = method
    if trace:
        env["LITZSIM_SPIKE_TRACE"] = str(wave.with_suffix(".trace"))
    if counts:
        env["LITZSIM_SPIKE_COUNTS"] = "1"
    start = perf_counter()
    with subprocess.Popen([str(runner), "run", str(source), str(wave),
                           "--audit" if audit else "--no-audit"],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          encoding="utf-8", env=env) as proc:
        if not KERNEL.SetProcessAffinityMask(int(proc._handle), 1 << args.cpu):
            raise ctypes.WinError(ctypes.get_last_error())
        data, diagnostics = proc.communicate()
        result = {"exit": proc.returncode, "cpu": cpu(int(proc._handle)),
                  "wall": perf_counter() - start}
    wave.with_suffix(".json").write_text(data, encoding="utf-8")
    wave.with_suffix(".counts").write_text(diagnostics, encoding="utf-8")
    print(label, result, flush=True)
    if result["exit"] and data:
        print(label, "diagnostic", json.loads(data).get("error", {}), flush=True)
    return result


def grid_for(source):
    config = json.loads(source.read_text(encoding="utf-8"))["simulation"]
    stop = config["stopTime_s"]
    out = config.get("outputStep_s", config["timeStep_s"])
    grid = np.arange(round(stop / out) + 1) * out
    grid[-1] = stop
    return config, grid


def values(case, wave, grid):
    wave = right_grid(read_wave(wave), grid)
    if case == "pfc":
        names = ("Cdc_V", "L1_A", "L2_A", "Iref_out")
    elif case == "demo_boost":
        names = ("VC_V",) if "VC_V" in wave else ("C1_V",)
    else:
        names = ("VC_V",)
    return np.array([wave[name] for name in names])


def metrics(case, grid, series):
    if case == "demo_boost":
        first = round(0.098 / (grid[1] - grid[0]))
        t, v = grid[first:], series[0, first:]
        return np.array([np.trapezoid(v, t) / (t[-1] - t[0]), np.ptp(v)])
    original = electrical_metrics(case, grid, series)
    if case == "buck_analog_pi":
        rms = np.sqrt(np.trapezoid(series[0] ** 2, grid) / grid[-1])
        return np.r_[original, rms]
    extra = []
    for first, last in [(20_000, 40_000), (120_000, 140_000)]:
        t = grid[first:last + 1]
        v, i1, i2 = series[:3, first:last + 1]
        rms = [np.sqrt(np.trapezoid(i * i, t) / (t[-1] - t[0]))
               for i in (i1 + i2, i1, i2)]
        extra.append([np.ptp(v), *rms])
    return np.c_[original, extra]


def compare_trace(a, b):
    def read(path):
        rows = [line.split(",") for line in path.read_text(encoding="utf-8").splitlines()]
        return np.array([float(r[0]) for r in rows]), [r[1:] for r in rows]

    at, fields_a = read(a)
    bt, fields_b = read(b)
    result = {}
    for kind in ("root", "mode"):
        ix = [i for i, r in enumerate(fields_a) if (r[0] == "root") == (kind == "root")]
        jx = [i for i, r in enumerate(fields_b) if (r[0] == "root") == (kind == "root")]
        left, right = [fields_a[i] for i in ix], [fields_b[i] for i in jx]
        dt = np.abs(at[ix[:len(jx)]] - bt[jx[:len(ix)]]) * 1e12
        result[kind] = {"counts": [len(ix), len(jx)], "sequence_equal": left == right}
        if left == right:
            result[kind].update(max_ps=float(dt.max(initial=0.)), beyond_quarter_ps=int((dt > 0.25).sum()))
        mismatch = next((i for i, (l, r) in enumerate(zip(left, right))
                         if l != r or dt[i] > 0.25), None)
        if mismatch is not None:
            result[kind]["first_mismatch"] = [
                [at[ix[mismatch]], left[mismatch]], [bt[jx[mismatch]], right[mismatch]]
            ]
    return result


def baseline(args):
    source = CASES["pfc"]
    simulate(args, args.prototype, source, "counts-main", trace=True, counts=True)


def natural_check(args):
    source = CASES["buck"]
    for label, method in (("natural-main", None), ("natural-prototype", "be")):
        simulate(args, args.prototype, source, label, method, trace=True, counts=True)
    result = compare_trace(args.work / "natural-main.trace",
                           args.work / "natural-prototype.trace")
    print(json.dumps(result, indent=2))

def backward_euler(args):
    source = CASES["pfc"]
    config, grid = grid_for(source)
    result = {"main": [], "prototype": []}
    variants = [(args.main, "main", None), (args.prototype, "prototype", "be")]
    for iteration in range(4):
        for runner, label, method in variants[::(-1 if iteration % 2 else 1)]:
            sample = simulate(args, runner, source, f"{label}-{iteration}", method)
            if iteration:
                result[label].append(sample)
    simulate(args, args.prototype, source, "counts-prototype", "be", trace=True, counts=True)
    if not (args.work / "counts-main.wave").exists():
        baseline(args)
    result["trace"] = compare_trace(args.work / "counts-main.trace",
                                    args.work / "counts-prototype.trace")
    half = json.loads(source.read_text(encoding="utf-8"))
    half["simulation"]["timeStep_s"] = config["timeStep_s"] / 2
    half["simulation"]["outputStep_s"] = config.get("outputStep_s", config["timeStep_s"])
    half_path = args.work / "pfc-half.litzsim"
    half_path.write_text(json.dumps(half), encoding="utf-8")
    simulate(args, args.main, half_path, "main-half")
    numbers = [metrics("pfc", grid, values("pfc", args.work / f"{label}.wave", grid))
               for label in ("main-1", "prototype-1", "main-half")]
    main, prototype, half = numbers
    error, grid_delta = abs(prototype - main), abs(half - main)
    result["metrics"] = dict(
        main=main.tolist(), prototype=prototype.tolist(), half=half.tolist(),
        relative=(error / abs(main)).tolist(), grid_delta=grid_delta.tolist(),
        passed=((error <= grid_delta * 0.1) | (error <= abs(main) * 1e-8)).tolist(),
    )
    return result


def dopri(args, case, config, grid):
    with TemporaryDirectory(dir=args.work) as tmp:
        name = "litzsim_239_" + uuid4().hex
        model = Path(tmp) / f"{name}.plecs"
        if case == "demo_boost":
            name = prepare_model(args.demo, model)
        else:
            base = "litzsim_226_" + case
            text = (HERE / (base + ".plecs")).read_text(encoding="ascii")
            model.write_text(text.replace(f'Name "{base}"', f'Name "{name}"', 1), encoding="ascii")
        server = KERNEL.OpenProcess(0x1000, False, args.plecs_pid)
        if not server:
            raise ctypes.WinError(ctypes.get_last_error())
        try:
            rpc("plecs.load", str(model.resolve()))
            try:
                opts = {"Solver": "dopri", "TimeSpan": float(grid[-1]),
                        "FixedStep": config["timeStep_s"], "Refine": 1,
                        "OutputTimes": grid.tolist(), "OutputTimesOption": "specified"}
                samples = []
                for iteration in range(4):
                    start, cpu_start = perf_counter(), cpu(server)
                    data = rpc("plecs.simulate", name, {"SolverOpts": opts})
                    sample = {"cpu": cpu(server) - cpu_start, "wall": perf_counter() - start}
                    if iteration:
                        samples.append(sample)
                np.testing.assert_allclose(data["Time"], grid, rtol=0, atol=1e-14)
                return samples, metrics(case, grid, np.asarray(data["Values"]))
            finally:
                rpc("plecs.close", name)
        finally:
            KERNEL.CloseHandle(server)


def exponential(args):
    result = {}
    cases = dict(pfc=CASES["pfc"], buck_analog_pi=CASES["buck_analog_pi"], demo_boost=CIRCUIT)
    for case, source in cases.items():
        config, grid = grid_for(source)
        result[case] = row = {"main": [], "exponential": []}
        variants = [(args.main, "main", None), (args.prototype, "exponential", "exp")]
        for i in range(4):
            for runner, label, method in variants[::(-1 if i % 2 else 1)]:
                sample = simulate(args, runner, source, f"{case}-{label}-{i}", method, audit=False)
                if i:
                    row[label].append(sample)
        simulate(args, args.prototype, source, f"{case}-exp-counts", "exp", audit=False, counts=True)
        if args.plecs_pid and (case != "demo_boost" or args.demo):
            try:
                durations, reference = dopri(args, case, config, grid)
                row.update(dopri=durations, dopri_metrics=reference.tolist())
            except Exception as error:
                row["dopri_failure"] = type(error).__name__
        for label in ("main", "exponential"):
            if all(sample["exit"] == 0 for sample in row[label]):
                data = values(case, args.work / f"{case}-{label}-1.wave", grid)
                number = metrics(case, grid, data)
                row[label + "_metrics"] = number.tolist()
                if "dopri_metrics" in row:
                    row[label + "_dopri_delta_pct"] = (
                        100 * (number - reference) / abs(reference)
                    ).tolist()
        print(case, json.dumps(row), flush=True)
        (args.work / "exponential-summary.json").write_text(json.dumps(result, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("task", choices=("counts", "be", "exp", "natural"))
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--main", type=Path, required=True)
    parser.add_argument("--prototype", type=Path, required=True)
    parser.add_argument("--cpu", type=int, default=11)
    parser.add_argument("--plecs-pid", type=int)
    parser.add_argument("--demo", type=Path)
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    if args.task == "counts":
        baseline(args)
    elif args.task == "natural":
        natural_check(args)
    elif args.task == "be":
        result = backward_euler(args)
        print(json.dumps(result, indent=2))
        (args.work / "be-summary.json").write_text(json.dumps(result, indent=2))
    else:
        exponential(args)


if __name__ == "__main__":
    main()
