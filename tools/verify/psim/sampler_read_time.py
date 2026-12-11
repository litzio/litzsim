"""Compare when PSIM and LitzSim samplers read their inputs (#545).

Four small circuits run with the same time steps in PSIM 2026.1 and in one or
more LitzSim CLIs. The script prints the sampled values at chosen instants
next to the analytical value.

1. ramp (1e5/s) -> ZOH 100 kHz
2. sine -> R-C, voltage sensor -> ZOH and sensor -> gain 2 -> ZOH, 20 kHz
3. ramp -> ZOH A 100 kHz, with and without ZOH B 40 kHz on the same ramp
4. step 0 -> 1e5 at 10 us -> integrator (measured only)

In LitzSim each sampler and the integrator drive a signal voltage source,
so they lie on the power path. `--observe` also runs recording-only copies.
"""

import argparse
import json
import math
from pathlib import Path
import struct
import subprocess
import tempfile

from boost_427 import INSTALL, load_api
from cllc_reference import run_psim


SLOPE = 1e5
SINE_HZ, SINE_V, R_OHM, C_F = 1000.0, 10.0, 1.0, 100e-6
RC_SAMPLE_HZ = 20000.0


# ---------------------------------------------------------------- PSIM

class Schematic:
    def __init__(self, psim, step, stop):
        self.psim, self.sch = psim, psim.PsimFileNew()
        self.element("SIMCONTROL", POINT=[40, 40])
        for name, value in (("TIMESTEP", repr(step)), ("TOTALTIME", repr(stop)),
                            ("PRINTTIME", "0"), ("PRINTSTEP", "1"),
                            ("SAVEFLAG", "0"), ("LOADFLAG", "0")):
            if not psim.PsimSetElmValue(self.sch, None, name, value):
                raise RuntimeError(f"PSIM could not set {name}")

    def element(self, kind, name="", **values):
        # Native wire creation returns -2 on success.
        if self.psim.PsimCreateNewElement(self.sch, kind, name, **values) == -1:
            raise RuntimeError(f"PSIM could not create {kind} {name}")

    def wire(self, *points):
        for (x1, y1), (x2, y2) in zip(points, points[1:]):
            self.element("WIRE", X1=x1, Y1=y1, X2=x2, Y2=y2)

    def probe(self, name, at):
        self.element("VP", name, PORTS=list(at))

    def block(self, kind, name, x, y, **values):
        """A two-port control block from (x, y) to (x + 50, y)."""
        self.element(kind, name, PORTS=[x, y, x + 50, y], **values)

    def ramp(self, x, y):
        """Time -> gain SLOPE. Output at (x + 100, y)."""
        self.element("Time", "Clock", PORTS=[x, y])
        self.wire((x, y), (x + 50, y))
        self.block("P", "Slope", x + 50, y, Gain=repr(SLOPE))
        return x + 100, y

    def save(self, path):
        if not self.psim.PsimFileSave(self.sch, str(path)):
            raise RuntimeError(f"PSIM could not save {path}")


def psim_case(psim, case, step, stop, *, second=True):
    s = Schematic(psim, step, stop)
    if case in ("ramp", "two"):
        x, y = s.ramp(100, 100)
        s.wire((x, y), (x + 20, y), (x + 50, y))
        s.probe("Ramp", (x + 20, y))
        s.block("ZOH", "ZA", x + 50, y, Sampling_Frequency="100000")
        s.wire((x + 100, y), (x + 120, y))
        s.probe("A", (x + 120, y))
        if case == "two" and second:
            s.wire((x + 20, y), (x + 20, y + 60), (x + 50, y + 60))
            s.block("ZOH", "ZB", x + 50, y + 60, Sampling_Frequency="40000")
            s.wire((x + 100, y + 60), (x + 120, y + 60))
            s.probe("B", (x + 120, y + 60))
    elif case == "rc":
        s.element("VSIN", "Vs", PORTS=[100, 100, 100, 150], DIRECTION=0,
                  Peak_Amplitude=repr(SINE_V), Frequency=repr(SINE_HZ), Phase_Angle="0",
                  DC_Offset="0", Tstart="0")
        s.element("Ground", "G1", PORTS=[100, 150])
        s.wire((100, 100), (150, 100))
        s.element("R", "R1", PORTS=[150, 100], DIRECTION=0, Resistance=repr(R_OHM))
        s.wire((200, 100), (250, 100))
        s.element("C", "C1", PORTS=[250, 100], DIRECTION=90, Capacitance=repr(C_F))
        s.probe("Vc", (250, 100))  # the node voltage the sensor measures
        s.wire((100, 150), (250, 150), (300, 150), (300, 120))
        s.wire((250, 100), (300, 100))
        s.element("VSEN", "VS", PORTS=[300, 100, 300, 120, 350, 110], Gain="1")
        s.wire((350, 110), (370, 110), (400, 110))
        s.probe("Sensor", (370, 110))
        s.block("ZOH", "ZA", 400, 110, Sampling_Frequency=repr(RC_SAMPLE_HZ))
        s.wire((450, 110), (470, 110))
        s.probe("A", (470, 110))
        s.wire((370, 110), (370, 180), (400, 180))
        s.block("P", "K", 400, 180, Gain="2")
        s.wire((450, 180), (470, 180), (500, 180))
        s.probe("Gain", (470, 180))
        s.block("ZOH", "ZB", 500, 180, Sampling_Frequency=repr(RC_SAMPLE_HZ))
        s.wire((550, 180), (570, 180))
        s.probe("B", (570, 180))
    elif case == "integrator":
        s.element("VSTEP", "Step", PORTS=[100, 100, 100, 150], Vstep=repr(SLOPE),
                  Tstep="1e-05", T_transition="0")
        s.element("Ground", "G1", PORTS=[100, 150])
        s.wire((100, 100), (130, 100), (150, 100))
        s.probe("Input", (130, 100))
        s.block("I", "Int", 150, 100, Initial_Output_Value="0", Time_Constant="1",
                Vlower="-1e9", Vupper="1e9")
        s.wire((200, 100), (220, 100))
        s.probe("Integral", (220, 100))
    else:
        raise ValueError(case)
    return s


def read_psim(psim, path):
    result = psim.PsimReadGraphFile(str(path))
    if not result.Result:
        raise RuntimeError(result.ErrorMessage)
    return {c.Name: list(c.Values[:c.Rows]) for c in result.Graph}


def run_psim_case(psim, work, case, step, stop, **kwargs):
    stem = f"{case}-{step:g}" + ("-alone" if kwargs.get("second") is False else "")
    path = work / f"{stem}.psimsch"
    psim_case(psim, case, step, stop, **kwargs).save(path)
    graph = work / f"{stem}.smv"
    run_psim(INSTALL / "PsimCmd.exe", path, graph, work / f"{stem}-messages.txt",
             work, work / f"{stem}.log")
    wave = read_psim(psim, graph)
    wave["time"] = wave.pop("Time")
    return wave


def psim_at(wave, name, time):
    """PSIM keeps one value per step. Take the row at `time`."""
    index = min(range(len(wave["time"])), key=lambda i: abs(wave["time"][i] - time))
    if abs(wave["time"][index] - time) > 1e-12:
        raise ValueError(f"no PSIM row at {time}")
    return wave[name][index]


# ------------------------------------------------------------- LitzSim

def litzsim_case(case, step, stop, *, second=True, observe=False):
    # A fixed DC loop keeps a recording-only copy a valid electrical circuit.
    parts = {"G": {"type": "ground", "parameters": {}},
             "V0": {"type": "dc", "parameters": {"voltage_V": 1}},
             "R0": {"type": "resistor", "parameters": {"resistance_ohm": 1}}}
    nets = {"gnd": ["G.ref", "V0.n", "R0.n"], "dc": ["V0.p", "R0.p"]}
    zoh = lambda hz: {"type": "sampler", "parameters": {  # noqa: E731
        "soc": {"mode": "fixed", "frequency_Hz": hz, "phase_deg": 0}}, "record": {"output": True}}

    def load(name, signal):
        # Puts the block on the power path unless this is the recording-only copy.
        if observe:
            return
        parts[f"V{name}"] = {"type": "signalVoltage", "parameters": {}}
        parts[f"R{name}"] = {"type": "resistor", "parameters": {"resistance_ohm": 1}}
        nets[signal].append(f"V{name}.in")
        nets[f"load{name}"] = [f"V{name}.p", f"R{name}.p"]
        nets["gnd"] += [f"V{name}.n", f"R{name}.n"]

    if case in ("ramp", "two"):
        parts["Ramp"] = {"type": "ramp", "parameters": {
            "startTime_s": 0, "slope_per_s": SLOPE, "finalValue": 1e9}, "record": {"output": True}}
        parts["A"] = zoh(100000)
        nets["ramp"] = ["Ramp.out", "A.in"]
        nets["a"] = ["A.out"]
        load("A", "a")
        if case == "two" and second:
            parts["B"] = zoh(40000)
            nets["ramp"].append("B.in")
            nets["b"] = ["B.out"]
            load("B", "b")
    elif case == "rc":
        parts.update({
            "Vs": {"type": "sine", "parameters": {"amplitude_V": SINE_V, "frequency_Hz": SINE_HZ}},
            "R1": {"type": "resistor", "parameters": {"resistance_ohm": R_OHM}},
            "C1": {"type": "capacitor", "parameters": {"capacitance_F": C_F, "initialVoltage_V": 0}},
            "VS": {"type": "voltageSensor", "parameters": {"gain": 1}, "record": {"output": True}},
            "K": {"type": "gain", "parameters": {"gain": 2}, "record": {"output": True}},
            "A": zoh(RC_SAMPLE_HZ), "B": zoh(RC_SAMPLE_HZ),
        })
        nets["in"] = ["Vs.p", "R1.p"]
        nets["cap"] = ["R1.n", "C1.p", "VS.p"]
        nets["gnd"] += ["Vs.n", "C1.n", "VS.n"]
        nets["sense"] = ["VS.out", "A.in", "K.in"]
        nets["gain"] = ["K.out", "B.in"]
        nets["a"], nets["b"] = ["A.out"], ["B.out"]
        load("A", "a")
        load("B", "b")
    elif case == "integrator":
        parts["Step"] = {"type": "step", "parameters": {
            "stepTime_s": 1e-5, "before": 0, "after": SLOPE}, "record": {"output": True}}
        parts["Int"] = {"type": "integrator", "parameters": {
            "initialValue": 0, "min": -1e9, "max": 1e9}, "record": {"output": True}}
        nets["step"] = ["Step.out", "Int.in"]
        nets["int"] = ["Int.out"]
        load("Int", "int")
    else:
        raise ValueError(case)
    for name in [n for n, pins in nets.items() if len(pins) == 1]:
        del nets[name]  # an unconnected output needs no net
    return {"version": 19, "simulation": {"timeStep_s": step, "stopTime_s": stop},
            "layout": {}, "parts": parts, "nets": nets}


def read_litzsim(path):
    data = path.read_bytes()
    tag, rows, length = struct.unpack_from("<8sQI", data)
    if tag != b"LITZWV02":
        raise ValueError("Unexpected LitzSim waveform format")
    names = [c["name"] for c in json.loads(data[20:20 + length])]
    width = len(names)
    values = struct.unpack_from(f"<{rows * width}d", data, 20 + length)
    return {name: values[i::width] for i, name in enumerate(names)}


def run_litzsim(cli, work, case, step, stop, **kwargs):
    stem = f"{case}-{step:g}-{cli.stem}" + "".join(f"-{k}{v}" for k, v in sorted(kwargs.items()))
    circuit = work / f"{stem}.litzsim"
    circuit.write_text(json.dumps(litzsim_case(case, step, stop, **kwargs)), encoding="utf-8")
    wave = work / f"{stem}.litzwave"
    reply = subprocess.run([str(cli), "run", str(circuit), str(wave)], capture_output=True,
                           text=True, encoding="utf-8", check=False)
    if reply.returncode or not json.loads(reply.stdout)["ok"]:
        raise RuntimeError(f"{stem}: {reply.stdout}{reply.stderr}")
    return read_litzsim(wave)


def litzsim_at(wave, name, time):
    """Right limit at `time`: the last row of that instant."""
    rows = [i for i, t in enumerate(wave["time"]) if abs(t - time) <= 1e-15]
    if not rows:
        raise ValueError(f"no LitzSim row at {time}")
    return wave[name][rows[-1]]


# -------------------------------------------------------------- report

def rc_exact(t):
    """Capacitor voltage of the sine-driven RC from zero, exact."""
    w, tau = 2 * math.pi * SINE_HZ, R_OHM * C_F
    a = SINE_V / (1 + (w * tau) ** 2)
    return a * (math.sin(w * t) - w * tau * math.cos(w * t) + w * tau * math.exp(-t / tau))


def cases(steps):
    """(case, kwargs, step, stop, PSIM name, LitzSim name, instants, analytical, node).

    `node` names the PSIM node voltage and the gain that a sensor path is
    compared with. The PSIM voltage sensor outputs it one time step late.
    """
    ramp = [10e-6 * k for k in range(1, 5)]
    rc = [k / RC_SAMPLE_HZ for k in (1, 2, 4, 8)]
    for step in steps["ramp"]:
        yield "ramp", {}, step, 40e-6, "A", "A_out", ramp, lambda t: SLOPE * t, None
    for step in steps["rc"]:
        yield "rc", {}, step, 400e-6, "A", "A_out", rc, rc_exact, ("Vc", 1)
        yield "rc", {}, step, 400e-6, "B", "B_out", rc, lambda t: 2 * rc_exact(t), ("Vc", 2)
    a_times = [10e-6 * k for k in range(1, 7)]
    for step in steps["two"]:
        for second in (False, True):
            yield ("two", {"second": second}, step, 60e-6, "A", "A_out", a_times,
                   lambda t: SLOPE * t, None)
    for step in steps["integrator"]:
        yield ("integrator", {}, step, 30e-6, "Integral", "Int_out", [10e-6, 20e-6, 30e-6],
               lambda t: max(0.0, SLOPE * (t - 10e-6)), None)


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("cli", type=Path, nargs="+", help="LitzSim CLI executables to compare")
    parser.add_argument("--install", type=lambda v: Path(v).resolve(), default=INSTALL)
    parser.add_argument("--observe", action="store_true",
                        help="also run LitzSim with recording-only samplers")
    parser.add_argument("--json", type=Path, help="write all values to this file")
    args = parser.parse_args()
    psim = load_api(args.install)
    steps = {"ramp": (10e-6, 1e-6), "rc": (50e-6, 5e-6), "two": (10e-6, 1e-6),
             "integrator": (10e-6, 1e-6)}
    variants = [dict()] + ([dict(observe=True)] if args.observe else [])
    report, runs = [], {}

    def cached(key, run):
        if key not in runs:
            runs[key] = run()
        return runs[key]

    with tempfile.TemporaryDirectory(prefix="litzsim-545-") as directory:
        work = Path(directory)
        for case, kwargs, step, stop, psim_name, litz_name, times, exact, node in cases(steps):
            key = (case, tuple(sorted(kwargs.items())), step)
            p = cached(key + ("PSIM",),
                       lambda: run_psim_case(psim, work, case, step, stop, **kwargs))
            litz = {}
            for cli in args.cli:
                for variant in variants:
                    if variant and case == "integrator":
                        continue
                    label = cli.stem + ("+observe" if variant else "")
                    litz[label] = cached(key + (label,), lambda: run_litzsim(
                        cli.resolve(), work, case, step, stop, **kwargs, **variant))
            for t in times:
                row = dict(case=case + "".join(f" {k}={v}" for k, v in kwargs.items()),
                           channel=litz_name, step=step, time=t, exact=exact(t),
                           psim=psim_at(p, psim_name, t))
                if node:
                    row["psimNode"] = node[1] * psim_at(p, node[0], t)
                row.update({label: litzsim_at(w, litz_name, t) for label, w in litz.items()})
                report.append(row)
    labels = list(dict.fromkeys(k for row in report for k in row
                                if k not in ("case", "channel", "step", "time", "exact", "psim",
                                             "psimNode")))
    print("| case | channel | step | t | analytical | PSIM | PSIM node | "
          + " | ".join(labels) + " |")
    print("|" + "---|" * (7 + len(labels)))
    for row in report:
        cells = [row["case"], row["channel"], f"{row['step']*1e6:g} µs", f"{row['time']*1e6:g} µs",
                 f"{row['exact']:.6g}", f"{row['psim']:.6g}",
                 f"{row['psimNode']:.6g}" if "psimNode" in row else "–"]
        cells += [f"{row[k]:.6g}" if k in row else "–" for k in labels]
        print("| " + " | ".join(cells) + " |")
    if args.json:
        args.json.write_text(json.dumps(report, indent=1), encoding="utf-8")


if __name__ == "__main__":
    main()
