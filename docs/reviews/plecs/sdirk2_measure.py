"""Run #240 with the same comparison executable and calculate its metrics."""
import argparse
import ctypes
from ctypes import wintypes
import hashlib
import json
from pathlib import Path
import statistics
import subprocess

import numpy as np
from scipy.optimize import brentq

from run_comparison import CASES, REPO
from run_demo_baseline import CIRCUIT
from summarize import electrical_metrics, read_wave, right_grid


METHODS = ("be", "trap", "sdirk2")


def fixtures(work):
    lc = json.loads((REPO / "examples/rlc.litzsim").read_text(encoding="utf-8"))
    period = 2 * np.pi * .001
    lc["simulation"] = {"timeStep_s": period / 100, "stopTime_s": 4 * period}
    lc["parts"]["V1"]["parameters"] = {"voltage_V": 0, "internalResistance_ohm": 0}
    lc["parts"]["C1"]["parameters"] = {
        "capacitance_F": .001, "initialVoltage_V": 1, "esr_ohm": 0,
    }
    lc["parts"]["L1"]["record"] = {"current": True}
    del lc["parts"]["R1"], lc["layout"]["R1"], lc["nets"]["mid"]
    lc["nets"]["input"] = ["V1.p", "L1.p"]
    cases = {"lc": lc}
    for name, source in [
        ("half", REPO / "examples/half-wave.litzsim"),
        ("sync", REPO / "examples/synchronous-buck.litzsim"),
        ("pfc", CASES["pfc"]), ("boost", CIRCUIT),
    ]:
        cases[name] = json.loads(source.read_text(encoding="utf-8"))
        if name in ("half", "sync"):
            fine = json.loads(json.dumps(cases[name]))
            fine["simulation"]["timeStep_s"] *= .5
            cases[name + "-fine"] = fine
    for name, document in cases.items():
        source = work / f"{name}.litzsim"
        source.write_text(json.dumps(document), encoding="utf-8")
        settings = document["simulation"]
        h, stop = settings["timeStep_s"], settings["stopTime_s"]
        settings["outputStep_s"] = 2 * h
        (work / f"{name}-sparse.litzsim").write_text(json.dumps(document), encoding="utf-8")
        grid = np.arange(round(stop / h) + 1) * h
        grid[-1] = stop
        yield name, source, grid


def process_cpu(handle):
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.GetProcessTimes.argtypes = (wintypes.HANDLE, *([ctypes.POINTER(wintypes.FILETIME)] * 4))
    created, exited, system, user = (wintypes.FILETIME() for _ in range(4))
    if not kernel.GetProcessTimes(handle, ctypes.byref(created), ctypes.byref(exited),
                                  ctypes.byref(system), ctypes.byref(user)):
        raise ctypes.WinError(ctypes.get_last_error())
    return sum((t.dwHighDateTime << 32) | t.dwLowDateTime for t in (system, user)) / 1e7


def run(exe, method, source, output, audit=False):
    if output.exists():
        output.unlink()
    args = [str(exe), method, str(source), str(output)]
    with subprocess.Popen(args + (["--audit"] if audit else []), encoding="utf-8",
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        stdout, stderr = proc.communicate()
        cpu = process_cpu(int(proc._handle))
        if not stdout.strip():
            raise RuntimeError(stderr)
        return cpu, proc.returncode, json.loads(stdout)


def half_reference(grid):
    r, esr, c, w = 100., .05, .00047, 2 * np.pi * 50
    pole = 1 / (esr * c)
    gain = 325 / (esr * c)
    source = lambda t: 325 * np.sin(w * t)
    particular = lambda t: gain * (pole * np.sin(w*t) - w*np.cos(w*t)) / (pole**2+w**2)
    voltage, current = np.zeros_like(grid), np.zeros_like(grid)
    turn_on, state, turn_ons = 0., 0., []
    for cycle in range(3):
        charge = lambda t: particular(t) + (state-particular(turn_on))*np.exp(-pole*(t-turn_on))
        branch_current = lambda t: (source(t)-charge(t))/esr + source(t)/r
        turn_off = brentq(branch_current, .02*cycle+.005, .02*cycle+.010,
                         xtol=1e-16)
        on = (grid >= turn_on) & (grid < turn_off)
        voltage[on] = source(grid[on])
        current[on] = branch_current(grid[on])
        held = charge(turn_off)
        discharge = lambda t: held * np.exp(-(t-turn_off)/((r+esr)*c))
        next_on = (brentq(lambda t: source(t)-discharge(t)*r/(r+esr), .02*(cycle+1),
                         .02*(cycle+1)+.005, xtol=1e-16) if cycle < 2 else np.inf)
        off = (grid >= turn_off) & (grid < next_on)
        voltage[off] = discharge(grid[off])*r/(r+esr)
        if cycle < 2:
            turn_ons.append(next_on)
            state = discharge(next_on)
        turn_on = next_on
    return voltage, current, np.array(turn_ons)


def sync_reference(grid):
    l, c, r = 1.4985507246376809e-5, 1e-5, 120.
    alpha = 1/(2*r*c)
    omega = np.sqrt(1/(l*c)-alpha**2)
    state = np.array([0., 22.])
    currents, voltages = np.full_like(grid, np.nan), np.full_like(grid, np.nan)
    last = 0.
    for cycle in range(6):
        for slot, (end, drive) in enumerate(zip((2.7, 3., 10.), (48., None, 0.))):
            final = cycle == 5 and slot == 2
            end = grid[-1] if final else (10*cycle+end)*1e-6
            if slot == 1:
                drive = 0. if state[0] > 0 else 48.
            a = state[1]-drive
            b = ((state[0]-state[1]/r)/c+alpha*a)/omega

            def advance(dt):
                sin, cos = np.sin(omega*dt), np.cos(omega*dt)
                decay = np.exp(-alpha*dt)
                v = a*cos+b*sin
                out = drive+decay*v
                return np.array([c*decay*(omega*(b*cos-a*sin)-alpha*v)+out/r, out])

            use = (grid >= last) & ((grid <= end) if final else (grid < end))
            currents[use], voltages[use] = advance(grid[use]-last)
            state, last = advance(end-last), end
    if not np.all(np.isfinite(voltages)) or not np.all(np.isfinite(currents)):
        raise ValueError("incomplete independent synchronous buck grid")
    return voltages, currents


def mean(t, x):
    return np.trapezoid(x, t) / (t[-1]-t[0])


def pfc_metrics(grid, values):
    original = electrical_metrics("pfc", grid, values)
    peak_to_peak = [np.ptp(values[0, start:stop+1])
                    for start, stop in ((20_000, 40_000), (120_000, 140_000))]
    return np.column_stack((original, peak_to_peak))


def metrics(case, grid, wave, work):
    w = right_grid(wave, grid)
    base = case.removesuffix("-fine")
    if base == "lc":
        state = w["VC_V"] + 1j*w["L1_A"]
        phase = np.unwrap(np.angle(state))[-1] - np.angle(state[0]) + 8*np.pi
        return {"amplitude": abs(state[-1]), "phase_error_rad": phase}
    if base == "half":
        v, current, events = half_reference(grid)
        i = wave["D_A"]
        t = wave["time"]
        rising = t[1:][(i[1:] > 0) & (i[:-1] <= 0) & (t[1:] > .001)]
        errors = [float(np.max(np.abs(w["D_A"][pair]-current[pair])))
                  for event in events if (pair := (grid >= event) & (grid <= event+100e-6)).any()]
        return {
            "metrics": [mean(grid, w["C_V"]), np.ptp(w["C_V"])],
            "reference": [mean(grid, v), np.ptp(v)],
            "extra": {"reference_turn_on_s": events.tolist(), "observed_turn_on_s": rising.tolist(),
                      "reconduction_max_error_A": errors},
        }
    if base == "sync":
        v, i = sync_reference(grid)
        summarize = lambda v, i: [mean(grid, v), np.sqrt(mean(grid, i**2)), np.ptp(v)]
        away = np.abs(np.remainder(grid, 1e-5) - 3e-6) > 1e-12
        away &= (np.remainder(grid, 1e-5) > 1e-12) & (np.remainder(grid, 1e-5) < 1e-5-1e-12)
        gate = np.remainder(grid, 1e-5) > 3e-6
        return {"metrics": summarize(w["VC_V"], w["L1_A"]), "reference": summarize(v, i),
                "extra": {"cmp_wrong_samples": int(np.sum(w["CMP1_out"][away] != gate[away]))}}
    if base == "pfc":
        values = np.array([w[k] for k in ("Cdc_V", "L1_A", "L2_A", "Iref_out")])
        summarize = lambda data: pfc_metrics(grid, data)
    else:
        values = np.array([w["VC_V"]])
        first = round(.098 / (grid[1]-grid[0]))
        summarize = lambda data: np.array([mean(grid[first:], data[0, first:]),
                                           np.ptp(data[0, first:])])
    refs = {}
    for mode in ("dopri", "fine", "finer"):
        path = work / f"{base}-{mode}.npz"
        if path.exists():
            with np.load(path) as ref:
                np.testing.assert_allclose(grid, ref["time"], rtol=0., atol=1e-14)
                refs[mode] = summarize(ref["values"]).tolist()
    return {"metrics": summarize(values).tolist(), "plecs": refs}


def checks(exe, work, case, source, grid, method, first_wave):
    audit_path = work / f"{case}-{method}-audit.wave"
    _, status, receipt = run(exe, method, source, audit_path, audit=True)
    if status:
        return {"audit_error": receipt}
    report = receipt["audit"]
    sample = read_wave(first_wave)
    sparse_path = work / f"{case}-{method}-sparse.wave"
    _, sparse_status, sparse_receipt = run(exe, method, work / f"{case}-sparse.litzsim", sparse_path)
    if sparse_status:
        shared_sample_difference = sparse_receipt
    else:
        axis = np.unique(np.r_[grid[::2], grid[-1]])
        a, b = right_grid(sample, axis), right_grid(read_wave(sparse_path), axis)
        shared_sample_difference = max(float(np.max(np.abs(a[k]-b[k]))) for k in a if k != "time")
    report["audit_byte_identical"] = first_wave.read_bytes() == audit_path.read_bytes()
    report["sparse_shared_sample_max_diff"] = shared_sample_difference
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--case", action="append")
    args = parser.parse_args()
    work, exe = args.work.resolve(), args.exe.resolve()
    work.mkdir(parents=True, exist_ok=True)
    for case, source, grid in fixtures(work):
        if args.case and case not in args.case:
            continue
        results = {method: {"cpu_s": [], "errors": []} for method in METHODS}
        for round_no in range(3):
            for method in METHODS[round_no:] + METHODS[:round_no]:
                result = results[method]
                path = work / f"{case}-{method}-{round_no}.wave"
                cpu, status, receipt = run(exe, method, source, path)
                result["cpu_s"].append(cpu)
                if status:
                    result["errors"].append(receipt)
        for method, result in results.items():
            result["cpu_median_s"] = statistics.median(result["cpu_s"])
            if result["errors"]:
                continue
            paths = [work / f"{case}-{method}-{j}.wave" for j in range(3)]
            result["rounds_identical"] = len({hashlib.sha256(p.read_bytes()).digest() for p in paths}) == 1
            result["audit"] = checks(exe, work, case, source, grid, method, paths[0])
            result.update(metrics(case, grid, read_wave(paths[0]), work))
        (work / f"{case}-summary.json").write_text(json.dumps(results, indent=2), encoding="utf-8")
        print(case, {m: r["cpu_median_s"] for m, r in results.items()}, flush=True)


if __name__ == "__main__":
    main()
