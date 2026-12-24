"""Build the matched-resistance OBC circuits for PSIM 2026.1."""

import argparse
import math
from pathlib import Path

from boost_427 import INSTALL, load_api
from cllc_reference import timed
from obc_physics import DC
from sampler_read_time import Schematic

VERT = ((0, 0), (0, 50))


def labelled_parts(schematic):
    """Connect by net label so the schematic needs no routed wires."""
    index = 0

    def add(kind, name, nets, offsets=((0, 0), (50, 0)), **parameters):
        nonlocal index
        x, y = 140 + 200 * (index % 6), 120 + 130 * (index // 6)
        index += 1
        pins = [[x + dx, y + dy] for dx, dy in offsets]
        schematic.element(
            kind,
            name,
            PORTS=[coordinate for pin in pins for coordinate in pin],
            **parameters,
        )
        for net, pin in zip(nets.split(), pins, strict=True):
            schematic.element("Ground" if net == "g" else "LABEL", net, PORTS=pin)

    return add


def ac_filter(add, battery):
    add(
        "VSIN",
        "Grid",
        "line g",
        VERT,
        Peak_Amplitude=230 * 2**0.5,
        Frequency=50,
        Phase_Angle=0,
        DC_Offset=0,
        Tstart=0,
    )
    add("VP", "Vac", "line", ((0, 0),))
    add("ISEN", "Sense", "line input ig", ((0, 0), (40, 0), (20, 10)), Gain=1)
    add("VP", "CSg", "ig", ((0, 0),))
    add("L", "Lf", "input bus", Inductance=0.0001, Initial_Current=0)
    add("R", "Rd", "bus damp", Resistance=3.6)
    for label, node, cap, ic in [
        ("Cf", "bus", 6.6e-6, 0),
        ("Cd", "damp", 13.2e-6, 0),
        ("C2", "bat", 10.5e-6, battery),
    ]:
        add("R", "ESR" + label, node + " n" + label, Resistance=1e-6)
        add(
            "C",
            label,
            "n" + label + " g",
            Capacitance=cap,
            Init__Cap__Voltage=ic,
            Current_Flag=1,
            Voltage_Flag=1,
        )
    add("VSEN", "VS", "bus g meas", ((0, 0), (0, 20), (50, 10)), Gain=1)
    add("L", "Lo", "bat cable", Inductance=1e-5, Initial_Current=0, Current_Flag=1)
    add("R", "Rb", "cable battery", Resistance=0.1)
    add("VDC", "Bat", "battery g", VERT, Amplitude=battery)


def bridges(add, case):
    """Secondary c,d then primary a,b. Primary switches use opposed devices."""
    add("L", "Ls", "na pri", Inductance=13e-6, Initial_Current=0, Current_Flag=1)
    add(
        "TF_IDEAL",
        "T1",
        "pri nb nc nd",
        (*VERT, (50, 0), (50, 50)),
        Np__primary_=1,
        Ns__secondary_=1,
    )
    for n in ["na", "nb", "nc", "nd"]:
        add("VP", "V" + n, n, ((0, 0),))
    for i, mid in enumerate(["nc", "nd", "na", "nb"]):
        for side in [0, 1]:
            label = "ABCDEFGH"[2 * i + side]
            gate = "gate" + label
            if case in DC:
                source, _, phases = DC[case]
                invert = side ^ (i >= 2 and source < 0)
                angle = (phases[i] + 180 * invert) % 360
                points = (
                    [angle, angle + 180]
                    if angle <= 180
                    else [0, angle - 180, angle, 360]
                )
                add(
                    "GATING",
                    "G" + label,
                    gate,
                    ((0, 0),),
                    Frequency=120000,
                    NoOfPoints=len(points),
                    Switching_Points=",".join(f"{p:.6f}" for p in points),
                )
                initial = points[0] == 0
            else:
                initial = label in "ACEH"
            # The ideal MOSFET still measures 10 microohms in both directions.
            top = "bat" if i < 2 else "bus"
            u, w = (mid, "g") if side else (top, mid)
            for num, (dr, src) in enumerate(
                [(u, w)] if i < 2 else [(u, "ss" + label), (w, "ss" + label)]
            ):
                rn = "rr" + label + str(num)
                add("R", "Ron" + label + str(num), dr + " " + rn, Resistance=0.00999)
                dr = rn
                add(
                    "MULTI_MOSFET",
                    "Q" + label + str(num),
                    f"{dr} {src} {gate}",
                    (*VERT, (-20, 30)),
                    SubType="Ideal",
                    On_Resistance=0,
                    Rd=0,
                    Diode_Voltage_Drop=0,
                    Initial_Position=int(initial),
                )


def modulation(add, battery, closed):
    def math_block(label, a, z, expr):
        if " " in a:
            add(
                "FCN_MATH2",
                label,
                a + " " + z,
                ((0, 0), (0, 20), (50, 10)),
                Expression_f_x1_x2_=expr,
            )
        else:
            add("FCN_MATH", label, a + " " + z, Expression_f_x_=expr)

    add("Time", "Clock", "clk", ((0, 0),))
    math_block("Angle", "clk", "deg", "360*(x*120000+1e-9-floor(x*120000+1e-9))")
    math_block("Polarity", "clk", "pol", "sin(314.1592653589793*x)>0")
    if closed:
        math_block(
            "Error",
            "clk ig",
            "err",
            "(22.62741699796952*sin(314.1592653589793*x1)-x2)*sign(sin(314.1592653589793*x1))",
        )
        add(
            "PI",
            "PI",
            "err corr",
            Gain=0.2,
            Time_Constant=0.0004,
            Vlower=-15,
            Vupper=15,
        )
    else:
        math_block("Zero", "clk", "corr", "0*x")
    # Hold voltage and correction on the same A rising edge.
    add("SAMP", "SampleV", "meas cmdA held", ((0, 0), (30, 20), (50, 0)))
    add("SAMP", "SamplePI", "corr cmdA heldpi", ((0, 0), (30, 20), (50, 0)))
    math_block("Ratio", "held", "ratio", f"min(1,abs(x)/{battery})")
    a = 2 * math.pi * 120000 * 13e-6 * 16 / 230
    math_block(
        "Base",
        "ratio",
        "base",
        f"iif({a}<=(1-x)*1.570796326795,{a * 180 / math.pi},90*(1-sqrt(max(0,1-{4 * a / math.pi}*x-(1-x)^2))))",
    )
    math_block("Phi", "base heldpi", "phi", "min(80,max(0,x1+x2))")
    math_block("Width", "ratio", "width", "180*x")
    math_block("Shift", "ratio phi", "shift", "90*(1+x1)-x2")
    math_block("Leg1", "deg", "cmdA", "x<180")
    math_block("Leg2", "deg width", "cmdC", "(x1>=x2)&&(x1<x2+180)")
    math_block("Leg4", "deg shift", "leg4", "(x1>=x2)&&(x1<x2+180)")
    math_block("Swap", "leg4 pol", "cmdG", "iif(x2>0,x1,1-x1)")
    math_block("Opposite", "cmdG", "cmdE", "1-x")
    for label, other in zip("ACEG", "BDFH"):
        math_block("Inv" + label, "cmd" + label, "cmd" + other, "1-x")
        for letter in [label, other]:
            add(
                "ONCTRL",
                "On" + letter,
                "cmd" + letter + " gate" + letter,
                ((0, 0), (30, 0)),
                DIRECTION=90,
            )
        add("VP", "G" + label, "cmd" + label, ((0, 0),))
    for n in (["err", "heldpi"] if closed else []) + [
        "held",
        "width",
        "shift",
        "corr",
        "pol",
    ]:
        add("VP", "V" + n, n, ((0, 0),))


def build(api, case, battery, step_ns, output_probe):
    dc = case in DC
    schematic = Schematic(api, step_ns / 1e9, 0.002 if dc else 0.04)
    if not api.PsimSetElmValue(schematic.sch, None, "TIMESTEPTYPE", "0"):
        raise RuntimeError("PSIM could not select fixed time steps")
    add = labelled_parts(schematic)
    if dc:
        source, battery, _ = DC[case]
        add("VDC", "V1", "vin g", VERT, Amplitude=source)
        add("IP", "Iin", "vin bus", ((0, 0), (40, 0)))
        add(
            "VDC", "Bat", "bout g" if output_probe else "bat g", VERT, Amplitude=battery
        )
        if output_probe:
            add("IP", "Iout", "bat bout", ((0, 0), (40, 0)))
    else:
        ac_filter(add, battery)
    bridges(add, case)
    if not dc:
        modulation(add, battery, case == "pi")
    return schematic


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", choices=[*DC, "open", "pi"])
    parser.add_argument("output", type=Path)
    parser.add_argument("--install", type=Path, default=INSTALL)
    parser.add_argument("--battery", type=int, choices=[370, 400, 470], default=400)
    parser.add_argument(
        "--step-ns", type=int, choices=[25, 50, 100], default=100, help="AC only"
    )
    parser.add_argument("--run", action="store_true")
    parser.add_argument(
        "--output-probe", action="store_true", help="DC power table only"
    )
    args = parser.parse_args()
    if args.output_probe and args.case not in DC:
        parser.error("--output-probe requires a DC case")
    work = args.output.resolve()
    work.mkdir(parents=True, exist_ok=True)
    dc = args.case in DC
    step = 20 if dc else args.step_ns
    name = args.case if dc else f"{args.case}-{args.battery}"
    if args.output_probe:
        name += "-power"
    path = work / f"{name}-{step}ns.psimsch"
    install = args.install.resolve()
    api = load_api(install)
    build(api, args.case, args.battery, step, args.output_probe).save(path)
    print(path)
    if args.run:
        status = path.with_suffix(".txt")
        timed(
            [
                install / "PsimCmd.exe",
                "-i",
                path,
                "-o",
                path.with_suffix(".smv"),
                "-m",
                status,
            ],
            work,
            path.with_suffix(".log"),
        )
        if "Simulation Successful" not in status.read_text(errors="replace"):
            raise RuntimeError(f"PSIM did not report success. See {status}")


if __name__ == "__main__":
    main()
