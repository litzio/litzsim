"""Compare AC responses with independent PSIM 2026.1 schematics."""
import json
from pathlib import Path
import sys
import subprocess

from sweep import CASES, ROOT, frequencies

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "psim"))
from sampler_read_time import Schematic, load_api, INSTALL, read_psim


def build(api, kind, points):
    loop = kind == "loop"
    _, _, _, fs, peak, _, _ = CASES[kind]
    s = Schematic(api, 5e-8 if loop else 1e-8, .15)
    e, w = s.element, s.wire

    def source(x, y, name, value=None):
        if value is None:
            e("VSIN", name, PORTS=[x, y, x, y+50], Peak_Amplitude="0", DC_Offset="0",
              Frequency="100", Phase_Angle="0", Tstart="0")
        else:
            e("VDC", name, PORTS=[x, y, x, y+50], Amplitude=str(value))
        e("Ground", "G" + name, PORTS=[x, y+50])

    source(400, 90, "Vin", 5 if loop else 12)
    w((400, 90), (480, 90))
    e("MULTI_MOSFET", "Q1", SubType="Ideal", DIRECTION=270,
      PORTS=[480, 90, 530, 90, 510, 110], On_Resistance="0", Rd="0", Initial_Position="0" if loop else "1")
    w((530, 90), (550, 90), (580, 90))
    e("MULTI_DIODE", "D1", SubType="Ideal", DIRECTION=270,
      PORTS=[550, 140, 550, 90], Diode_Voltage_Drop="0", Rd="0")
    e("Ground", "GD", PORTS=[550, 140])
    e("L", "L1", PORTS=[580, 90], Inductance="1m" if loop else "100u",
      Initial_Current="0" if loop else "1.85")
    w((630, 90), (650, 90), (690, 90), (730, 90))
    e("C", "C1", PORTS=[650, 90], DIRECTION=90, Capacitance="100u" if loop else "220u",
      Init__Cap__Voltage="0" if loop else "5")
    e("Ground", "GC", PORTS=[650, 140])
    e("R", "R1", PORTS=[690, 90], DIRECTION=90, Resistance="10" if loop else "2.5")
    e("Ground", "GR", PORTS=[690, 140])
    e("ONCTRL", "ON1", PORTS=[510, 180, 510, 150])
    w((510, 150), (510, 110))
    w((510, 180), (510, 270), (460, 270))
    e("COMP", "CMP", PORTS=[410, 260, 410, 280, 460, 270], Vlower="0", Vupper="1")
    e("VTRI", "Ramp", PORTS=[410, 300, 410, 350], Duty_Cycle="1", Frequency=str(fs),
      Phase_Delay="0", Tstart="0", V_peak_to_peak="1", DC_Offset="0")
    w((410, 280), (410, 300))
    e("Ground", "GT", PORTS=[410, 350])
    if loop:
        e("VSEN", "VS", PORTS=[730, 90, 730, 110, 780, 100], Gain="1")
        e("Ground", "GS", PORTS=[730, 110])
        w((780, 100), (810, 100), (810, 420), (180, 420))
        source(160, 460, "Test")
        w((160, 460), (160, 440))
        e("SUM2P", "Inject", XFLIP=1, PORTS=[180, 420, 160, 440, 140, 420])
        e("ACSWEEP_OUT2", "Loop", PORTS=[140, 380, 180, 380])
        w((180, 380), (180, 420))
        w((140, 380), (140, 420), (100, 420), (100, 340), (140, 340))
        s.block("ZOH", "Sample", 140, 340, Sampling_Frequency=str(fs))
        w((190, 340), (230, 340), (230, 280))
        source(150, 260, "Ref", 2.5)
        w((150, 260), (210, 260))
        e("SUM2", "Err", PORTS=[210, 260, 230, 280, 250, 260])
        w((250, 260), (290, 260))
        s.block("PI_Z", "Control", 290, 260, fs=str(fs), k="0.025", T="0.0002",
                V_lower="0", V_upper="1")
        w((340, 260), (410, 260))
    else:
        e("ACSWEEP_OUT", "Plant", PORTS=[730, 90])
        source(200, 260, "Duty", 5/12)
        w((200, 260), (280, 260))
        source(300, 300, "Test")
        w((300, 300), (300, 280))
        e("SUM2P", "Inject", PORTS=[280, 260, 300, 280, 320, 260])
        w((320, 260), (410, 260))

    e(".ACSWEEP", "AC1", POINT=[200, 70], Start_Frequency=str(points[0]), End_Frequency=str(points[-1]),
      No__of_Points="2", Flag_for_Points="0", Source_Name="Test",
      Start_Amplitude=str(peak), End_Amplitude=str(peak),
      Freq__for_extra_Points=" ".join(f"{f:.10g}" for f in points[1:-1]))
    return s



def measure(api, kind, points, folder):
    folder.mkdir(parents=True, exist_ok=True)
    sch = folder / "buck.psimsch"
    build(api, kind, points).save(sch)
    graph = folder / "buck.smv"
    with (folder / "cmd.log").open("wb") as log:
        subprocess.run([INSTALL / "PsimCmd.exe", "-i", sch, "-o", graph,
                        "-m", folder / "messages.txt"], cwd=folder,
                       stdout=log, stderr=subprocess.STDOUT, timeout=300, check=True)
    messages = (folder / "cmd.log").read_text(errors="replace")
    if "Simulation Successful" not in messages:
        raise RuntimeError(f"Check {folder / 'cmd.log'}")
    result = read_psim(api, graph)
    print(result, flush=True)
    return result, messages


def gate_train(case, n, peak):
    """One repeating modulation cycle. Integrate the actual held input."""
    import cmath
    from math import sin, tau
    f = 100000 / n
    for _ in range(12):
        t, line = 0., 0j
        gates = {"GateN": [], "GateP": []} if case == "clllc" else {"Switch": []}
        for i in range(n):
            u = peak * sin(tau * f * t)
            if case == "clllc":
                period = 1 / (100000 + u)
                gates["GateN"].extend([t + 2e-7, t + period / 2])
                gates["GateP"].extend([t + period / 2 + 2e-7, t + period])
            else:
                period = 1e-5
                gates["Switch"].extend([t, t + (.5 + u) * period])
            w = -1j * tau * f
            line += 2 * f * u * cmath.exp(w*t) * (cmath.exp(w*period)-1) / w
            t += period
        if abs(f*t-1) < 1e-12:
            return f, {k: ",".join(f"{360*x*f:.12g}" for x in v) for k, v in gates.items()}, line
        f = 1/t
    raise ValueError("Non-repeating PWM")


def transient(api, path, step, stop, case, f, peak, gates):
    if case == "clllc":
        from cllc_427 import create_cllc
        create_cllc(api, path, gating=(f, gates), step=step, stop=stop)
        return
    s = Schematic(api, step, stop)
    index = 0
    vertical = ((0, 0), (0, 50))

    def add(kind, name, nets, shape=((0, 0), (50, 0)), **params):
        nonlocal index
        x, y = 120 + 180*(index % 5), 120 + 120*(index // 5)
        index += 1
        pins = [(x+a, y+b) for a, b in shape]
        s.element(kind, name, PORTS=[v for p in pins for v in p], **params)
        for label, p in zip(nets.split(), pins, strict=True):
            s.element("Ground" if label == "g" else "LABEL", label, PORTS=list(p))

    boost = case == "boost"
    add("VDC", "Vin", "vin g", vertical, Amplitude=24 if boost else 12)
    add("L", "L1", "vin sw" if boost else "sw out", Inductance=1e-4, Initial_Current=0, Current_Flag=1)
    add("MULTI_MOSFET", "Q", "sw g gate" if boost else "vin sw gate", (*vertical, (-20, 30)),
        SubType="Ideal", On_Resistance=0, Rd=0, Diode_Voltage_Drop=0)
    add("MULTI_DIODE", "D", "sw out" if boost else "g sw",
        SubType="Ideal", Rd=0, Diode_Voltage_Drop=0)
    add("C", "C1", "out g", Capacitance=1e-4 if boost else 220e-6, Init__Cap__Voltage=0 if boost else 5)
    add("R", "R1", "out g", Resistance=10 if boost else 5/3)
    if boost:
        add("GATING", "Drive", "gate", ((0, 0),), Frequency=f, NoOfPoints=len(gates["Switch"].split(",")), Switching_Points=gates["Switch"])
    else:
        add("VSEN", "Sense", "out g sense", ((0, 0), (0, 20), (50, 10)), Gain=1)
        add("VDC", "Ref", "ref g", vertical, Amplitude=5)
        add("SUM2", "Error", "ref sense error", ((0, 0), (20, 20), (40, 0)))
        # Shift the integrator origin and both limits by the initial duty.
        add("PI", "PI1", "error before", Gain=.02, Time_Constant=.0004, Vlower=.05-5/12, Vupper=.95-5/12)
        add("VSIN", "Inject", "test g", vertical, Peak_Amplitude=abs(peak), DC_Offset=5/12,
            Frequency=f, Phase_Angle=0 if peak > 0 else 180, Tstart=0)
        add("SUM2P", "Add", "before test after", ((0, 0), (20, 20), (40, 0)))
        add("VTRI", "Ramp", "tri g", vertical, Duty_Cycle=1, Frequency=100000,
            Phase_Delay=0, Tstart=0, V_peak_to_peak=1, DC_Offset=0)
        add("COMP", "Cmp", "after tri cmd", ((0, 0), (0, 20), (50, 10)), Vlower=0, Vupper=1)
        add("ONCTRL", "Ctrl", "cmd gate", ((0, 0), (0, -30)))
        for key in ["before", "after"]:
            add("VP", "V"+key, key, ((0, 0),))
    s.save(path)


def compare_transient(api, folder, case, n):
    import numpy as np
    step, peak = {"analog": (7.8125e-8, .004), "boost": (1e-7, .02), "clllc": (2e-8, 1000.)}[case]
    folder.mkdir(exist_ok=True, parents=True)
    tones = []
    for sign in [1, -1]:
        f, gates, u = gate_train(case, n, peak * sign)
        stop = .024 if case == "boost" else .012
        sch = folder / f"test{sign}.psimsch"
        graph = sch.with_suffix(".smv")
        transient(api, sch, step, stop, case, f, peak*sign, gates)
        with sch.with_suffix(".log").open("wb") as log:
            subprocess.run([INSTALL / "PsimCmd.exe", "-i", sch, "-o", graph,
                            "-m", sch.with_suffix(".txt")], cwd=folder, stdout=log,
                           stderr=subprocess.STDOUT, timeout=60, check=True)
        if "Simulation Successful" not in sch.with_suffix(".log").read_text(errors="replace"):
            raise RuntimeError(f"Check {sch.stem}.log")
        raw = read_psim(api, graph)
        t = np.asarray(raw["Time"])
        mask = t > stop - .004 + step/2
        kernel = np.exp(-2j*np.pi*f*t[mask])*np.hanning(mask.sum())
        kernel *= 2 / np.abs(kernel).sum()
        def line(name):
            return kernel @ np.asarray(raw[name])[mask]
        if case == "analog":
            tones.append([-line("Vbefore"), line("Vafter")])
        else:
            tones.append([line("Ibat" if case == "clllc" else "I(L1)"), u])
    y, x = np.subtract(*tones)
    result = dict(hz=f, peak=peak, gain=float(20*np.log10(abs(y/x))), phase=float(np.angle(y/x, deg=True)))
    print(case, result, flush=True)
    (folder / "result.json").write_text(json.dumps(result), encoding="utf8")



if __name__ == "__main__":
    api = load_api(INSTALL)
    print(api.get_psim_version_name())
    for case in sys.argv[1:] or ["plant", "loop", "independent"]:
        work = ROOT / "tmp/ac-sweep" / ("psim-" + case)
        if case in ("boost", "analog", "clllc"):
            for count in (50, 20, 10):
                compare_transient(api, work / str(count), case, count)
            continue
        if case == "independent":
            # A one-point request returned a zero frequency. Request two identical
            # endpoints, always use the first, and retain warnings from both.
            result, messages = {}, ""
            for i, f in enumerate(frequencies("loop")):
                pair, log = measure(api, "loop", [f, f], work / str(i))
                for name, values in pair.items():
                    result.setdefault(name, []).append(values[0])
                messages += log
            (work / "cmd.log").write_text(messages, encoding="utf8")
        elif case in ("plant", "loop"):
            result, messages = measure(api, case, frequencies(case), work)
        else:
            raise ValueError(case)
        (work / "graph.json").write_text(json.dumps(result), encoding="utf8")
