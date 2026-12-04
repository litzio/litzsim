"""Apply the predeclared L3 metrics and run Windows CPU comparisons."""
import argparse
import ctypes as ct
from ctypes import wintypes
from datetime import datetime
import hashlib
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter

import numpy as np
from scipy.integrate import cumulative_trapezoid

from reference import CASES, FACTORS, grid_for
from summarize import read_wave, right_grid

METHODS = ("be", "trap", "exp", "pade")
SIGNALS = {"pfc": ("Cdc_V", "L1_A", "L2_A", "Iref_out"),
           "slr": ("C1_V", "L1_A", "R1_V"),
           "half50": ("R_V", "D_A"), "half0": ("R_V", "D_A")}


def stats(data, name, time, y, rating=None):
    duration = time[-1] - time[0]
    data[name+" mean"] = (np.trapezoid(y, time)/duration, .01, rating)
    data[name+" RMS"] = (np.sqrt(np.trapezoid(y*y, time)/duration), .01, None)
    data[name+" peak"] = (np.max(np.abs(y)), .01, None)


def power(data, time, voltage, current, rating):
    duration = time[-1] - time[0]
    p = np.trapezoid(voltage*current, time)/duration
    vrms = np.sqrt(np.trapezoid(voltage**2, time)/duration)
    irms = np.sqrt(np.trapezoid(current**2, time)/duration)
    vs = np.fft.rfft(voltage[:-1]) * (2/(len(time)-1))
    cs = np.fft.rfft(current[:-1]) * (2/(len(time)-1))
    q = (vs[1]*cs[1].conjugate()).imag/2
    data["P"] = (p, .01, None)
    data["Q"] = (q, .01, rating)
    data["PF"] = (p/(vrms*irms), .001, "absolute")
    data["THD"] = (np.linalg.norm(cs[2:51])/abs(cs[1]), .005, "absolute")


def metrics(case, time, values):
    if not np.isfinite(values).all():
        raise ValueError("nonfinite common-grid waveform")
    h = time[1]
    data = {}
    if case == "pfc":
        link, i1, i2, iref = values[:4]
        nover = round(.020/h)
        post_step = round(.040/h)
        rolling = cumulative_trapezoid(link, time, initial=0.)
        rolling = (rolling[nover:] - rolling[:-nover])/.020
        post_rolling = rolling[post_step:]
        out_of_band = np.flatnonzero(np.abs(post_rolling-400.) > 8.)
        first = int(out_of_band[-1]+1) if len(out_of_band) else 0
        data["settling"] = ((nover+first)*h if first < len(post_rolling) else None,
                            .05, None)
        data["overshoot"] = (max(0., max(link[post_step:])-400.), 4., "absolute")
        for lo, hi in ((20, 40), (120, 140)):
            begin, end = round(lo*1e-3/h), round(hi*1e-3/h)
            window = slice(begin, end+1)
            t, v, a, b, ref = time[window], link[window], i1[window], i2[window], iref[window]
            phase = {}
            stats(phase, "link", t, v)
            stats(phase, "line", t, a+b, 50.)
            phase["link deviation"] = (np.max(np.abs(v-400.)), .01, None)
            phase["link ripple"] = (np.ptp(v), .05, None)
            for label, current in (("phase1", a), ("phase2", b)):
                stats(phase, label, t, current, 25.)
                length = round(16e-6/h)
                periods = np.arange(0, len(t)-1, length)[:, None] + np.arange(length+1)
                tracking = np.trapezoid((current-ref)[periods], axis=1)/length
                phase[label+" tracking RMSE"] = (np.sqrt(np.mean(tracking**2)), .01, None)
                phase[label+" PWM ripple"] = (np.mean(np.ptp(current[periods], axis=1)), .05, None)
            power(phase, t, 240.*np.sqrt(2)*np.sin(2*np.pi*50*t), a+b, 12000.)
            data.update({f"{lo}–{hi}ms {key}": value for key, value in phase.items()})
    elif case == "slr":
        vc, i, vout = values
        stats(data, "tank voltage", time, vc)
        stats(data, "tank current", time, i, 5.)
        stats(data, "load", time, vout)
        for name, vector in (("tank voltage", vc), ("tank current", i), ("load", vout)):
            data[name+" ripple"] = (np.ptp(vector), .05, None)
        cross = np.flatnonzero(np.signbit(i[1:]) != np.signbit(i[:-1]))
        roots = time[cross] - i[cross]*h/(i[cross+1]-i[cross])
        data["resonant frequency"] = (1/(2*np.mean(np.diff(roots))) if len(roots) >= 3 else None,
                                      .005, None)
    else:
        for lo, hi in ((0, 20), (40, 60)):
            window = slice(round(lo*1e-3/h), round(hi*1e-3/h)+1)
            t, v, i = time[window], values[0][window], values[1][window]
            line = {}
            stats(line, "load", t, v)
            stats(line, "diode", t, i)
            line["load ripple"] = (np.ptp(v), .05, None)
            power(line, t, 325.*np.sin(2*np.pi*50*t), i, 1056.)
            data.update({f"{lo}–{hi}ms {key}": value for key, value in line.items()})
    return data


def errors(reference, measured):
    differences = {}
    for name, (value, tolerance, rating) in reference.items():
        actual = measured[name][0]
        # Settling or oscillation missing in either trace cannot certify the metric.
        if value is None or actual is None:
            differences[name] = None
            continue
        if rating == "absolute":
            limit = tolerance
            denominator = 1.
        else:
            denominator = (rating if rating is not None and abs(value) < .01*rating
                           else abs(value))
            limit = tolerance*denominator
        delta = abs(actual-value)
        differences[name] = {
            "value": float(actual), "reference": float(value),
            "delta": float(delta), "limit": float(limit),
            "ratio": float(delta/limit if limit else (0. if delta == 0. else np.inf)),
            "error": float(delta/denominator if denominator else delta),
            "absolute": rating == "absolute",
        }
    return differences


def reference_metrics(work, case):
    def read(label):
        with np.load(work / f"{case}-{label}.npz") as stored:
            return metrics(case, stored["time"], stored["values"])
    fine, finer = read("fine"), read("finer")
    comparisons = {"fine": errors(finer, fine)}
    base = finer
    if case != "pfc":
        base = read("exact")
        comparisons["exact"] = errors(base, finer)
    convergence = {label: max((row["ratio"] if row is not None else np.inf)
                              for row in differences.values())
                   for label, differences in comparisons.items()}
    return base, convergence


kernel = ct.WinDLL("kernel32", use_last_error=True)
kernel.GetProcessTimes.argtypes = [wintypes.HANDLE] + [ct.POINTER(wintypes.FILETIME)] * 4
kernel.GetSystemTimes.argtypes = [ct.POINTER(wintypes.FILETIME)] * 3


def count(filetime):
    return (filetime.dwHighDateTime << 32) + filetime.dwLowDateTime


def system_times():
    fields = [wintypes.FILETIME() for _ in range(3)]
    if not kernel.GetSystemTimes(*map(ct.byref, fields)):
        raise ct.WinError(ct.get_last_error())
    return np.array([count(field)*1e-7 for field in fields])


def invoke(exe, work, case, method, factor, repeat=1, instrument=False):
    circuit = work / f"{case}-{factor}.litzsim"
    wave = work / f"{case}-{method}-{factor}.wv"
    with TemporaryDirectory(dir=work) as temporary:
        new_wave = Path(temporary) / "run.wv"
        start = datetime.now().astimezone().isoformat(timespec="seconds")
        times_before = system_times()
        started = perf_counter()
        child = subprocess.Popen([str(exe), method, str(circuit), str(new_wave),
                                  str(repeat), str(int(instrument))], stdout=subprocess.PIPE,
                                 text=True, encoding="utf-8")
        output, _ = child.communicate()
        wall = perf_counter()-started
        times_after = system_times()
        fields = [wintypes.FILETIME() for _ in range(4)]
        if not kernel.GetProcessTimes(int(child._handle), *map(ct.byref, fields)):
            raise ct.WinError(ct.get_last_error())
        if new_wave.is_file():
            new_wave.replace(wave)
    cpu = (count(fields[2])+count(fields[3]))*1e-7
    idle, sys_kernel, sys_user = times_after - times_before
    system_other = max(0., sys_kernel+sys_user-idle-cpu)
    info = json.loads(output) if output.strip() else {"code": "runnerFailed"}
    return wave, {
        "status": child.returncode, "info": info, "repeat": repeat,
        "cpu_s": cpu/repeat, "wall_s": wall/repeat, "started": start,
        "other_cpu_s": system_other, "other_core_equivalents": system_other/wall,
    }


def sweep(exe, work, cases):
    for case in cases:
        path = work / f"{case}-sweep.json"
        runs = []
        for factor in FACTORS:
            for method in METHODS:
                _, run = invoke(exe, work, case, method, factor, instrument=True)
                runs.append({"method": method, "factor": factor, **run})
                print(case, factor, method, run["status"], flush=True)
        save(path, runs)


def gate_check(wave):
    def channel(base):
        matches = [name for name in wave if name == base or name.startswith(base+"_")]
        if len(matches) != 1:
            raise ValueError(f"expected a unique channel for {base}: {matches}")
        return wave[matches[0]]
    legs = [(channel(f"Cmp{i}H"), channel(f"Cmp{i}L")) for i in (1, 2, 3)]
    return all(np.isin(v, [0., 1.]).all() for leg in legs for v in leg) and all(
        not ((high == 1.) & (low == 1.)).any() for high, low in legs)


def analyze(work):
    results = {}
    for case in CASES:
        base, convergence = reference_metrics(work, case)
        runs = json.loads((work / f"{case}-sweep.json").read_text(encoding="utf-8"))
        qualified = max(convergence.values()) <= .1
        for run in runs:
            run["pass"] = False
            if run["status"] != 0:
                continue
            expected = CASES[case][0]*run["factor"]
            if run["info"]["step"]["applied_s"] != expected:
                raise ValueError(f"{case} applied step does not match the protocol")
            raw = read_wave(work / f"{case}-{run['method']}-{run['factor']}.wv")
            grid = grid_for(case)
            wave = right_grid(raw, grid)
            observation = metrics(case, grid, np.array([wave[name] for name in SIGNALS[case]]))
            differences = errors(base, observation)
            worst = max(differences, key=lambda name: differences[name]["ratio"]
                        if differences[name] is not None else np.inf)
            gate_ok = case != "pfc" or gate_check(raw)
            run.update({
                "errors": differences, "worst": worst, "gate_ok": gate_ok,
                "pass": bool(qualified and gate_ok and differences[worst] is not None
                             and differences[worst]["ratio"] <= 1.),
            })
        results[case] = {"convergence": convergence, "runs": runs}
    save(work / "accuracy.json", results)


def measure(exe, work):
    accuracy = json.loads((work / "accuracy.json").read_text(encoding="utf-8"))
    result = {}
    for case, data in accuracy.items():
        selected = {}
        for run in data["runs"]:
            if run["pass"]:
                selected[run["method"]] = run["factor"]
        order = [m for m in METHODS if m in selected]
        samples = []
        for round_no in range(max(3, len(order))):
            rotate = round_no % max(1, len(order))
            for method in order[rotate:] + order[:rotate]:
                factor = selected[method]
                repeat = 1 if case == "pfc" else 15
                wave = work / f"{case}-{method}-{factor}.wv"
                expected = hashlib.sha256(wave.read_bytes()).digest()
                _, run = invoke(exe, work, case, method, factor, repeat)
                if run["status"] != 0 or hashlib.sha256(wave.read_bytes()).digest() != expected:
                    raise RuntimeError("timed result differs from the instrumented waveform")
                samples.append({"round": round_no+1, "method": method, "factor": factor, **run})
                print(case, round_no+1, method, run["cpu_s"], flush=True)
        result[case] = samples
        save(work / "timing.json", result)


def save(path, data):
    def convert(value):
        if isinstance(value, np.generic):
            return value.item()
        raise TypeError(type(value))
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False, default=convert)+"\n",
                    encoding="utf-8")


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("work", type=Path)
    args.add_argument("exe", type=Path)
    args.add_argument("action", choices=("sweep", "analyze", "measure"))
    args.add_argument("--case", action="append", choices=tuple(CASES))
    opts = args.parse_args()
    if opts.action == "analyze":
        analyze(opts.work.resolve())
    elif opts.action == "sweep":
        sweep(opts.exe.resolve(), opts.work.resolve(), opts.case or CASES)
    else:
        measure(opts.exe.resolve(), opts.work.resolve())
