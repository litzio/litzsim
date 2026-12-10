"""Rebuild the two reference fixtures using the LitzSim CLI editing operations."""

import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory


class Circuit:
    def __init__(self):
        self.ops = []
        self.nets = {}

    def add(self, kind, prefix, name, at, pins, *, parameters=None, record=(), rotate=0):
        self.ops.append(dict(op="add", type=kind, grid=at))
        self.ops.append(dict(op="rename", id=prefix + "1", newId=name))
        self.ops.extend(dict(op="rotate", id=name) for _ in range(rotate))
        for key, value in (parameters or {}).items():
            self.ops.append(dict(op="setParameter", id=name, key=key, value=value))
        for quantity in record:
            self.ops.append(dict(op="setRecording", id=name, quantity=quantity, enabled=True))
        for pin, net in pins.items():
            self.nets.setdefault(net, []).append(f"{name}.{pin}")

    def pair(self, kind, prefix, name, at, p, n, **kwargs):
        self.add(kind, prefix, name, at, dict(p=p, n=n), **kwargs)

    def block(self, kind, prefix, name, at, source, target, parameters=None, *, record=()):
        self.add(kind, prefix, name, at, {"in": source, "out": target},
                 parameters=parameters, record=record)

    def save(self, cli, path, *, stop, output, step=10e-9):
        for pins in self.nets.values():
            for pin in pins[1:]:
                self.ops.append(dict(op="connect", a=pins[0], b=pin))
        for key, value in dict(timeStep_s=step, stopTime_s=stop, outputStep_s=output).items():
            self.ops.append(dict(op="setSimulation", key=key, value=value))
        with (
            TemporaryDirectory(prefix=".litzsim-save-", dir=path.parent) as temp,
            subprocess.Popen([cli, "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             text=True, encoding="utf-8",
                             env={**os.environ, "TMP": temp, "TEMP": temp, "TMPDIR": temp}) as server,
        ):
            def request(**payload):
                server.stdin.write(json.dumps(payload) + "\n")
                server.stdin.flush()
                reply = json.loads(server.stdout.readline())
                if not reply["ok"]:
                    raise RuntimeError(reply["error"])
                return reply

            try:
                empty = request(op="new")
                edited = request(op="apply", document=empty["document"],
                                 expectedRevision=empty["revision"], ops=self.ops)
                request(op="save", file=str(path), document=edited["document"])
            finally:
                server.stdin.close()


def plant(c, battery):
    c.pair("dc", "V", "Bus", (2, 12), "bus", "g", parameters=dict(voltage_V=400))
    c.add("ground", "GND", "PrimaryRef", (2, 23), dict(ref="g"))
    c.add("ground", "GND", "SecondaryRef", (79, 23), dict(ref="ret"))
    for name, at, drain, source, gate in (
        ("HighA", (9, 7), "bus", "legA", "pos"),
        ("LowA", (9, 17), "legA", "g", "neg"),
        ("HighB", (19, 7), "bus", "legB", "neg"),
        ("LowB", (19, 17), "legB", "g", "pos"),
    ):
        # 100 uohm in the PSIM bridge, 10 uohm in the default kernel.
        c.pair("resistor", "R", "Series" + name, (at[0], at[1] - 4), drain, name,
               parameters=dict(resistance_ohm=90e-6), rotate=1)
        c.add("nmos", "Q", name, at, dict(d=name, s=source, g=gate))
    c.pair("voltmeter", "VM", "Inv", (24, 12), "legA", "legB")
    cap = "1/(4*pi*pi*100k*100k*10u)"
    for name, at, p, n, value, initial, rotate in (
        ("Cr1", (29, 8), "legA", "c1", cap, 0, 3),
        ("Cr2", (60, 8), "l2", "acA", cap, 0, 3),
        ("Co", (79, 14), "out", "ret", 22e-6, 400 if battery else 0, 0),
    ):
        c.pair("capacitor", "C", name, at, p, n, rotate=rotate,
               parameters=dict(capacitance_F=value, initialVoltage_V=initial, esr_ohm=0))
    for name, at, p, n, value, rotate in (
        ("Ls1", (35, 8), "c1", "pri", 10e-6, 0),
        ("Lm", (39, 14), "pri", "legB", 60e-6, 1),
        ("Ls2", (54, 8), "sec", "l2", 10e-6, 0),
    ):
        c.pair("inductor", "L", name, at, p, n, rotate=rotate,
               parameters=dict(inductance_H=value), record=("current",) if name == "Ls1" else ())
    c.pair("ammeter", "AM", "Pri", (43, 8), "pri", "priMeter")
    c.add("idealTransformer", "T", "Transformer", (48, 10),
          dict(p1="priMeter", n1="legB", p2="sec", n2="acB"))
    for name, at, a, k in (
        ("DAp", (66, 9), "acA", "rect"), ("DBp", (71, 9), "acB", "rect"),
        ("DAn", (66, 17), "ret", "acA"), ("DBn", (71, 17), "ret", "acB"),
    ):
        c.add("diode", "D", name, at, dict(a=a, k=k))
    c.pair("voltmeter", "VM", "Vo", (89, 14), "out", "ret")
    if battery:
        c.add("currentSensor", "CS", "Charge", (75, 6), dict(p="rect", n="out", out="sense"),
              record=("output",))
        c.pair("dc", "V", "Bat", (84, 14), "out", "ret", parameters=dict(voltage_V=400),
               record=("current",))
    else:
        c.pair("ammeter", "AM", "Sec", (75, 6), "rect", "out")
        c.pair("resistor", "R", "Load", (84, 14), "out", "ret", rotate=1,
               parameters=dict(resistance_ohm="400*400/11000"))


def controller(c, battery):
    if battery:
        c.add("ramp", "RAMP", "Reference", (53, 38), dict(out="iref"),
              parameters=dict(startTime_s=.006, slope_per_s="27.5/16m", finalValue=27.5),
              record=("output",))
        c.block("transferFunction", "TF", "Filtered", (72, 32), "sense", "filtered",
                dict(expression="(2*pi*2000)/(s+2*pi*2000)"), record=("output",))
        c.add("sum", "SUM", "Error", (63, 32), dict(in1="filtered", in2="iref", out="error"),
              parameters=dict(inputs="+-", iconShape="rectangular"))
        c.block("pi", "PI", "Trim", (54, 32), "error", "trim",
                dict(kp=55, ki=27500, min=-1000, max=1000), record=("output",))
        c.add("constant", "CONST", "StartHz", (35, 38), dict(out="start"),
              parameters=dict(value=150000))
        c.add("ramp", "RAMP", "Decrease", (35, 44), dict(out="delta"),
              parameters=dict(slope_per_s="-49900/6m", finalValue=-49900))
        c.add("sum", "SUM", "Frequency", (42, 32),
              dict(in1="start", in2="delta", in3="trim", out="hz"),
              parameters=dict(inputs="+++", iconShape="rectangular"), record=("output",))
    else:
        c.add("constant", "CONST", "Frequency", (42, 32), dict(out="hz"),
              parameters=dict(value=100000), record=("output",))

    c.block("gain", "GAIN", "Angular", (49, 48), "hz", "rads", dict(gain="2*pi"))
    # sin(theta mod 2*pi) = sin(theta). Keep phase continuous instead of clamping it.
    c.block("integrator", "INT", "Angle", (57, 48), "rads", "angle", dict(min=0, max=1e9))
    c.block("sin", "SIN", "Sine", (65, 48), "angle", "sine")
    c.add("constant", "CONST", "Zero", (65, 53), dict(out="zero"))
    c.add("comparator", "CMP", "Gate", (73, 48), dict(plus="sine", minus="zero", out="pos"),
          record=("output",))
    c.block("not", "NOT", "Complement", (81, 48), "pos", "neg")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("out", type=Path, help="existing directory for the new fixtures")
    parser.add_argument("--case", choices=("open", "current"))
    args = parser.parse_args()
    for name, stop, output in (("open", .003, 10e-9), ("current", .04, 200e-9)):
        if args.case is not None and name != args.case:
            continue
        c = Circuit()
        plant(c, battery=name == "current")
        controller(c, battery=name == "current")
        c.save(args.cli.resolve(), args.out.resolve() / f"cllc-reference-{name}.litzsim",
               stop=stop, output=output)


if __name__ == "__main__":
    main()
