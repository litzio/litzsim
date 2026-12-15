"""Reproduce the #804 spike with a local release CLI and NumPy."""
from copy import deepcopy
import json
from pathlib import Path
import subprocess
import sys
from tempfile import mkdtemp
from time import perf_counter

import numpy as np

import tuning
from sweep import read_wave

# Fixed before the comparison: absolute percentage points and relative fraction.
MAX_OS, MAX_TIME = 5, .20
H = .0001
T0 = .04
COUNT = 400


def simulate(cli, work, name, doc, *args):
    path = work / (name + ".litzsim")
    path.write_text(json.dumps(doc), encoding="utf8")
    wave = path.with_suffix(".litzwave")
    cmd = ["ac-sweep", path, *args, "--jobs", "2"] if args else ["run", path, wave]
    start = perf_counter()
    result = json.loads(subprocess.check_output([cli, *cmd]))
    print(name, "seconds", round(perf_counter() - start, 3), flush=True)
    if args:
        if not result["ok"] or any(r["warnings"] for r in result["rows"]):
            raise ValueError("Check sweep points")
        return tuning.curve(result)
    print("step", result["integrationStep"]["applied_s"], "warnings", result["warnings"])
    return read_wave(wave)


def step(before, after, time=T0):
    return {"type": "step", "parameters": {"before": before, "after": after, "stepTime_s": time}}


def mean_bins(wave, channel, edges):
    names, data = wave
    t, y = data[:, 0], data[:, names.index(channel)]
    area = np.r_[0, np.cumsum(np.diff(t) * (y[:-1] + y[1:]) / 2)]
    if edges[-1] > t[-1] + 1e-12 or edges[0] < t[0]:
        raise ValueError("Incomplete interval")
    i = np.searchsorted(t, edges, side="right") - 1
    integral = area[i] + (edges - t[i]) * (y[i] + np.interp(edges, t, y)) / 2
    return np.diff(integral) / np.diff(edges)


def metrics(y, load=False):
    target = 2.5 if load else 2.75
    band = .02 * (2.5 if load else .25)
    outside = np.flatnonzero(abs(y - target) > band)
    first = int(outside[-1]) + 1 if outside.size else 0
    peak = np.argmax(abs(y - target) if load else y)
    return dict(under=float(max(0., 2.5 - min(y))), over=float(max(0., max(y) - target)),
                peak_ms=(int(peak) + .5) / 10, peak_V=float(y[peak]),
                settled_ms=first / 10 if len(y) - first >= 10 else None)


def estimate(points, omit_low=False, extra_delay=0):
    # Unit step by Fourier inversion. Midpoint quadrature in Hz, box average over H.
    hz, db, phase = np.array(points).T
    f = np.arange(.25, hz[-1], .5)
    if omit_low:
        f = f[f >= hz[0]]
    gain, angle = (np.interp(np.log(f), np.log(hz), a) for a in (db, phase))
    loop = 10**(gain / 20) * np.exp(1j * (np.deg2rad(angle) - 2 * np.pi * f * extra_delay))
    closed = loop / (1 + loop)
    low = f < hz[0]
    closed[low] = 1 + (closed[low] - 1) * f[low] / hz[0]
    t = (np.arange(COUNT) + .5) * H
    osc = np.exp(2j * np.pi * t[:, None] * f)
    unit = .5 + np.sum((osc * closed).imag * np.sinc(f * H) * .5 / (np.pi * f), axis=1)
    return 2.5 + .25 * unit


def main(cli):
    temp = tuning.ROOT / "tmp"
    temp.mkdir(exist_ok=True)
    work = Path(mkdtemp(prefix="step-", dir=temp))
    print(work)
    base = tuning.prepare("sample")
    points = simulate(cli, work, "loop", base, "--inject", "INJ", "--loop", "--from-hz", "50",
                      "--per-decade", "20", "--peak", ".05", "--warmup-s", ".04", "--min-settle-s", ".04")
    if len(points) != 28 or points[-1][0] != 1000:
        raise ValueError("Expected 50 Hz to 1 kHz")
    goal = tuning.goal(base, points, 120, 94)
    print("goal", goal)
    for label, (kp, ki) in zip(("base", "goal", "slow"), ((.025, 125), goal, (.025, 62.5))):
        doc = deepcopy(base)
        doc["parts"]["PI"]["parameters"].update(kp=kp, ki=ki)
        curve = tuning.predict("sample", base, doc, points)
        print(label, tuning.margins(curve), tuning.crossings(curve, 2, -180))
        doc["simulation"]["stopTime_s"] = T0 + COUNT * H
        for load in (False, True):
            case = deepcopy(doc)
            if load:
                case.pop("routes", None)
                case["parts"]["R1"] = {"type": "variableResistor", "parameters": {}}
                case["parts"]["LOAD"] = step(10, 5)
                case["layout"]["LOAD"] = {"x": 0, "y": 60}
                case["nets"]["load"] = ["LOAD.out", "R1.r"]
            else:
                case["parts"]["REF"] = step(2.5, 2.75)
            name = label + ("-load" if load else "-ref")
            wave = simulate(cli, work, name, case)
            y = mean_bins(wave, "VC_V", np.arange(2 * COUNT + 1) * H)
            actual = metrics(y[COUNT:], load)
            print(actual, "short 4 ms", metrics(y[COUNT:COUNT + 40], load))
            print("startup max mV at 10/40 ms (last 2 ms)",
                  [float(max(abs(y[i-20:i] - 2.5)) * 1000) for i in (100, COUNT)])
            if not load:
                names, data = wave
                print("last cycle p-p mV", 1000 * np.ptp(
                    data[data[:, 0] >= T0 + (COUNT - 1) * H, names.index("VC_V")]))
                start = perf_counter()
                predicted = estimate(curve)
                m = metrics(predicted)
                print("inverse + metrics ms", (perf_counter() - start) * 1000)
                os = abs(actual["over"] - m["over"]) * 400
                dt = (abs(m["settled_ms"] / actual["settled_ms"] - 1)
                      if actual["settled_ms"] and m["settled_ms"] is not None else np.inf)
                print("estimate", m, "errors", os, dt, "pass", os <= MAX_OS and dt <= MAX_TIME)
                print("40 ms V, omit low / estimate / actual", estimate(curve, True)[-1],
                      predicted[-1], y[-1])
                print("sensitivity only: extra PWM period", metrics(estimate(curve, extra_delay=H)))
    for name, signal, times in [("clllc-current-loop", "CS_out", [.005, .006, .011, .012]),
                                ("pfc-stage", "Cdc_V", [.02, .04, .12, .14])]:
        path = tuning.ROOT / "examples" / (name + ".litzsim")
        doc = json.loads(path.read_text(encoding="utf8"))
        if name.startswith("clllc"):
            doc["parts"]["REF"] = step(6, 6.6, .006)
            doc["simulation"]["stopTime_s"] = .012
        wave = simulate(cli, work, name, doc)
        print(signal, "first, last means", mean_bins(wave, signal, np.array(times))[[0, -1]])
        names, data = wave
        tail = data[data[:, 0] >= times[-2], names.index(signal)]
        print("last range", min(tail), max(tail))


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
