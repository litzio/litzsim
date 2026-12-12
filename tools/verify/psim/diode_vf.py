"""Generate matching PSIM 2026.1 and LitzSim circuits for #435."""
import argparse
import json
from pathlib import Path
import subprocess

import numpy as np

from boost_427 import INSTALL, load_api, run_cli
from sampler_read_time import Schematic, read_litzsim, read_psim

VF = 0.7
# case: (step, stop, diode Rd)
CASES = {"half": (100e-9, 5e-3, .05), "bridge": (100e-9, 5e-3, 1e-5),
         "boost": (5e-9, 200e-6, .05)}


def circuits(psim, case, step, stop, rd, equivalent):
    s = Schematic(psim, step, stop)
    if not psim.PsimSetElmValue(s.sch, None, "TIMESTEPTYPE", "0"):
        raise RuntimeError("Cannot set fixed time step")
    parts = {"G": {"type": "ground", "parameters": {}}}
    nets = {"g": ["G.ref"]}

    def part(name, kind, nodes, pins="pn", record=(), **parameters):
        parts[name] = {"type": kind, "parameters": parameters}
        if record:
            parts[name]["record"] = dict.fromkeys(record, True)
        for node, pin in zip(nodes, pins, strict=True):
            nets.setdefault(node, []).append(f"{name}.{pin}")

    i = 0

    def element(kind, name, nodes, offsets=((0, 0), (50, 0)), **values):
        # Same named-net convention as cllc_427.
        nonlocal i
        i += 1
        pins = [[120 + 180 * (i % 5) + x, 120 + 110 * (i // 5) + y] for x, y in offsets]
        s.element(kind, name, PORTS=sum(pins, []), **values)
        for node, point in zip(nodes, pins, strict=True):
            s.element("Ground" if node == "g" else "LABEL", node, PORTS=point)

    def diode(name, a, k):
        element("MULTI_DIODE", name, (a, k), SubType="Ideal", Rd=rd,
                Diode_Voltage_Drop=VF, Current_Flag=1, Voltage_Flag=1)
        params = {"onResistance_ohm": rd}
        if equivalent:
            part("V" + name, "dc", (name + "mid", k), voltage_V=VF)
            k = name + "mid"
        else:
            params["forwardVoltage_V"] = VF
        part(name, "diode", (a, k), "ak", ("current", "voltage"), **params)

    vertical = ((0, 0), (0, 50))
    if case == "boost":
        element("VDC", "Vs", ("src", "g"), vertical, Amplitude=12)
        part("Vs", "dc", ("src", "g"), voltage_V=12)
        element("R", "DCR", ("src", "ind"), Resistance=.1)
        element("L", "L1", ("ind", "sw"), Inductance=10e-6, Initial_Current=0, Current_Flag=1)
        part("L1", "inductor", ("src", "sw"), record=("current",),
             inductance_H=10e-6, initialCurrent_A=0, dcr_ohm=.1)
        element("MULTI_MOSFET", "Q1", ("sw", "g", "gate"), (*vertical, (-20, 30)),
                SubType="Ideal", On_Resistance=1e-5, Rd=1e-5, Diode_Voltage_Drop=0)
        part("Q1", "nmos", ("sw", "g", "gate"), "dsg", onResistance_ohm=1e-5)
        element("GATING", "PWM", ("gate",), ((0, 0),), Frequency=100000, Switching_Points="0,108")
        part("PWM", "pwm", ("gate",), ("out",), frequency_Hz=100000, duty=.3)
        diode("D1", "sw", "out")
        cap, initial, load = 10e-6, 20, 100
    else:
        neg = "acn" if case == "bridge" else "g"
        element("VSIN", "Vs", ("src", neg), vertical, Peak_Amplitude=10, Frequency=1000,
                Phase_Angle=0, DC_Offset=0, Tstart=0)
        part("Vs", "sine", ("src", neg), amplitude_V=10, frequency_Hz=1000)
        element("R", "Rs", ("src", "acp"), Resistance=1)
        part("Rs", "resistor", ("src", "acp"), resistance_ohm=1)
        diode("D1", "acp", "out")
        if case == "bridge":
            diode("D2", neg, "out")
            diode("D3", "g", "acp")
            diode("D4", "g", neg)
        cap, initial, load = 47e-6, 0, 20

    element("C", "C1", ("out", "g"), Capacitance=cap, Init__Cap__Voltage=initial)
    part("C1", "capacitor", ("out", "g"), record=("voltage",),
         capacitance_F=cap, initialVoltage_V=initial, esr_ohm=0)
    element("R", "R1", ("out", "g"), Resistance=load)
    part("R1", "resistor", ("out", "g"), resistance_ohm=load)
    element("VP", "Vout", ("out",), ((0, 0),))
    return s, {"version": 20, "simulation": {"timeStep_s": step, "stopTime_s": stop,
                "outputStep_s": step}, "layout": {}, "parts": parts, "nets": nets}


def run(psim, cli, work, case, step, stop, rd, equivalent):
    sch, doc = circuits(psim, case, step, stop, rd, equivalent)
    stem = work / f"{case}-{step:g}"
    path = Path(str(stem) + ".psimsch")
    sch.save(path)
    graph = Path(str(stem) + ".smv")
    messages = Path(str(stem) + ".txt")
    run_cli([INSTALL / "PsimCmd.exe", "-i", path, "-o", graph, "-m", messages, "-t", str(stop)],
            work, Path(str(stem) + ".log"))
    if "Simulation Successful" not in messages.read_text(errors="replace"):
        raise RuntimeError(f"PSIM failed, see {messages}")
    p = read_psim(psim, graph)
    path = Path(str(stem) + ".litzsim")
    path.write_text(json.dumps(doc, indent=2), encoding="utf-8")
    wave = Path(str(stem) + ".litzwave")
    reply = subprocess.run([cli, "run", path, wave], capture_output=True, encoding="utf-8")
    if reply.returncode or not json.loads(reply.stdout)["ok"]:
        raise RuntimeError(reply.stdout + reply.stderr)
    l = read_litzsim(wave)
    if json.loads(reply.stdout)["warnings"]:
        raise RuntimeError(reply.stdout)
    # PSIM starts at h. Use the last (right-limit) LitzSim row per grid time.
    times = np.asarray(l["time"])
    keep = np.flatnonzero(np.r_[np.diff(times) > 0, True])[1:]
    grid = step * np.arange(1, round(stop / step) + 1)
    for t in (p["Time"], times[keep]):
        np.testing.assert_allclose(t, grid, rtol=0, atol=1e-14)
    channels = {"Vout": "C1_V"}
    for name in doc["parts"]:
        if name.startswith(("D", "L")):
            channels[f"I({name})"] = name + "_A"
    print(f"{case} {step:g} s, {len(grid)} samples")
    results = {}
    for name, key in channels.items():
        results[name] = (stats(np.asarray(p[name])), stats(np.asarray(l[key])[keep]))
        print(name, "PSIM", results[name][0], "LitzSim", results[name][1])
    return results


def stats(x):
    return np.array([x.mean(), np.sqrt(np.mean(x*x)), np.max(np.abs(x)), np.ptp(x)])


def compare(label, pairs):
    errors = []
    for reference, actual in pairs:
        if not np.all(reference > 0):
            raise ValueError(f"Invalid reference: {reference}")
        errors.append(100 * np.abs(actual / reference - 1))
    worst = np.max(errors, axis=0)
    print(label, "max % (mean, RMS, peak, p-p)", worst)
    if not np.all(worst <= [1, 1, 1, 5]):
        raise ValueError(f"Outside accuracy limits: {label}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("work", type=Path, help="new output directory")
    parser.add_argument("--equivalent", action="store_true", help="use a series DC source for Vf")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True)
    psim = load_api(INSTALL)
    for case, (h, stop, rd) in CASES.items():
        coarse, fine = [run(psim, args.cli.resolve(), work, case, step, stop, rd, args.equivalent)
                        for step in (h, h / 2)]
        compare(case + " h", coarse.values())
        compare(case + " h/2", fine.values())
        for index, tool in enumerate(("PSIM", "LitzSim")):
            compare(case + " " + tool, ((fine[k][index], coarse[k][index]) for k in fine))
