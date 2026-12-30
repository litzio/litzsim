"""Build and run the #427 Coss ESR CLLC in PSIM 2026.1."""
import argparse
import json
from pathlib import Path
from statistics import median

import numpy as np

from boost_427 import INSTALL, load_api, run_cli


FIXTURE = Path(__file__).resolve().parents[3] / "tests/fixtures/cllc-esr.litzsim"
STEP = 20e-9


def create_cllc(psim, path, *, gating=None, step=STEP, stop=20e-6):
    parts = json.loads(FIXTURE.read_text(encoding="utf-8"))["parts"]
    sch = psim.PsimFileNew()

    def element(kind, name="", **values):
        if psim.PsimCreateNewElement(sch, kind, name, **values) == -1:
            raise RuntimeError(f"PSIM could not create {kind} {name}")

    element("SIMCONTROL", POINT=[90, 40])
    for name, value in {
        "TIMESTEPTYPE": 0, "TIMESTEP": step, "TOTALTIME": stop,
        "PRINTTIME": 0, "PRINTSTEP": 1, "SAVEFLAG": 0, "LOADFLAG": 0,
    }.items():
        if not psim.PsimSetElmValue(sch, None, name, str(value)):
            raise RuntimeError(f"PSIM could not set {name}")

    # Give each device a local position and connect its actual port coordinates
    # with named nets. Collapse the fixture's ideal ammeters into their wires.
    index = 0

    def component(kind, name, nets, offsets=((0, 0), (50, 0)), **values):
        nonlocal index
        x, y = 120 + 180 * (index % 5), 120 + 105 * (index // 5)
        index += 1
        pins = [(x + dx, y + dy) for dx, dy in offsets]
        element(kind, name, PORTS=[value for point in pins for value in point], **values)
        for net, point in zip(nets, pins, strict=True):
            element("Ground" if net == "g" else "LABEL", net, PORTS=list(point))

    for name, a, b in (("Bus", "bus", "g"), ("Bat", "battery", "bn")):
        component("VDC", name, (a, b), ((0, 0), (0, 50)),
                  Amplitude=parts[name]["parameters"]["voltage_V"])
    component("IP", "Ibat", ("bp", "battery"), ((0, 0), (40, 0)))
    for name, a, b in (("L1", "primaryL", "primaryDot"), ("Lm", "primaryDot", "legB"),
                       ("L2", "secondaryL", "secondaryDot")):
        params = parts[name]["parameters"]
        component("L", name, (a, b), Inductance=params["inductance_H"],
                  Initial_Current=params["initialCurrent_A"], Current_Flag=1)
    component("TF_IDEAL", "T1", ("primaryDot", "legB", "secondaryDot", "recB"),
              ((0, 0), (0, 50), (50, 0), (50, 50)),
              Np__primary_=parts["T1"]["parameters"]["turnsRatio"], Ns__secondary_=1)
    for name, a, b in (
        ("Cr1", "legA", "primaryL"), ("Cr2", "recA", "secondaryL"),
        ("CAh", "bus", "legA"), ("CAl", "legA", "g"),
        ("CBh", "bus", "legB"), ("CBl", "legB", "g"),
    ):
        params = parts[name]["parameters"]
        component("C", name, (a, name + "esr"), Capacitance=params["capacitance_F"],
                  Init__Cap__Voltage=params["initialVoltage_V"])
        component("R", name + "R", (name + "esr", b), Resistance=params["esr_ohm"])
    for name, a, b, gate in (
        ("QAh", "bus", "legA", "GateP"), ("QBl", "legB", "g", "GateP"),
        ("QBh", "bus", "legB", "GateN"), ("QAl", "legA", "g", "GateN"),
    ):
        component("MULTI_MOSFET", name, (a, b, gate), ((0, 0), (0, 50), (-20, 30)),
                  SubType="Ideal", Voltage_Flag=1, On_Resistance=0, Rd=0, Diode_Voltage_Drop=0)
    rate, gates = gating or (100000, {"GateN": "7.2,180", "GateP": "187.2,360"})
    for name, points in gates.items():
        component("GATING", name, (name,), ((0, 0),), Frequency=rate,
                  NoOfPoints=len(points.split(",")), Switching_Points=points)
    for name, a, b in (("DAp", "recA", "bp"), ("DBp", "recB", "bp"),
                       ("DnA", "bn", "recA"), ("DnB", "bn", "recB")):
        component("MULTI_DIODE", name, (a, b), SubType="Ideal", Rd=0, Diode_Voltage_Drop=0, Initial_Position=int(name in ("DAp", "DnB")))
    if not psim.PsimFileSave(sch, str(path)):
        raise RuntimeError(f"PSIM could not save {path}")


def simulate(psim, install, work, circuit, name, stop, cpu):
    from windows_bench import WindowsBench

    graph = work / f"{name}.smv"
    errors = work / f"{name}-errors.txt"
    command = [str(install / "PsimCmd.exe"), "-i", str(circuit), "-o", str(graph),
               "-m", str(errors), "-t", str(stop), "-s", str(STEP), "-pt", "0", "-ps", "1"]
    platform = WindowsBench()
    timings = []
    with platform.lock(120), platform.keep_awake(), platform.pinned(cpu):
        for run in range(4):
            graph.unlink(missing_ok=True)
            errors.unlink(missing_ok=True)
            timings.append(run_cli(command, work, work / f"{name}-{run}.log"))
            if not graph.exists():
                raise RuntimeError(f"No PSIM graph. See {errors}")
    result = psim.PsimReadGraphFile(str(graph))
    if not result.Result:
        raise RuntimeError(result.ErrorMessage)
    wave = {c.Name: np.array(c.Values[:c.Rows]) for c in result.Graph}
    np.testing.assert_allclose(wave["Time"], STEP * np.arange(1, round(stop / STEP) + 1),
                               rtol=0, atol=1e-14)
    np.savez(work / f"{name}.npz", **wave)
    return {"medianSeconds": median(timings[1:]), "samplesSeconds": timings[1:],
            "channels": list(wave)}


def main():
    import sys

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=lambda value: Path(value).resolve())
    parser.add_argument("--install", type=lambda value: Path(value).resolve(), default=INSTALL)
    parser.add_argument("--cpu", type=int, default=9)
    args = parser.parse_args()
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "release-criterion"))
    args.work.mkdir(parents=True, exist_ok=True)
    psim = load_api(args.install)
    circuit = args.work / "cllc-esr.psimsch"
    create_cllc(psim, circuit)
    report = {"psim": psim.get_psim_version_name(), "cases": {}}
    for name, stop in (("20us", 20e-6), ("1ms", 1e-3)):
        print(f"PSIM CLLC {name}", flush=True)
        report["cases"][name] = simulate(psim, args.install, args.work, circuit, name, stop, args.cpu)
        (args.work / "cllc-psim.json").write_text(json.dumps(report, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
