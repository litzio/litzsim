"""Write the 13 registered h0 inputs under a specified directory."""
import argparse
from copy import deepcopy
import json
from pathlib import Path
import re


ROOT = Path(__file__).resolve().parents[3]
CORE = ROOT / "crates/litzsim-core/tests"


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def write(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def fixture(name):
    source = (CORE / "engine_benchmarks.rs").read_text(encoding="utf-8")
    return json.loads(re.search(rf"fn {name}\([^)]*\) -> Value \{{\s+json!\((.*?)\)\r?\n\}}",
                                source, re.S)[1].replace('"esr_ohm":esr', '"esr_ohm":0'))


def parameters(doc, part, **values):
    doc["parts"][part]["parameters"].update(values)


def record(doc, part, quantity):
    doc["parts"][part].setdefault("record", {})[quantity] = True


def example(name):
    return read(ROOT / "examples" / (name + ".litzsim"))


def solver_fixture(name):
    return read(ROOT / "tests/fixtures/solver" / (name + ".litzsim"))


def cases():
    dual = example("buck-dual-loop")
    parameters(dual, "L1", initialCurrent_A=0.25)
    parameters(dual, "LOAD", before=100, after=100)
    pi = example("buck-analog-pi")
    parameters(pi, "L1", initialCurrent_A=1.85)
    for part in ("R1", "R2"):
        parameters(pi, part, resistance_ohm=200)
    boost = example("boost-dcm")
    parameters(boost, "V1", voltage_V=12)
    parameters(boost, "L1", inductance_H=1e-5)
    parameters(boost, "C1", initialVoltage_V=20, esr_ohm=0)
    parameters(boost, "R1", resistance_ohm=100)
    parameters(boost, "PWM", duty=0.3)
    record(boost, "D1", "voltage")
    record(boost, "D1", "current")
    sync = solver_fixture("synchronous-buck")
    parameters(sync, "V1", voltage_V=12)
    parameters(sync, "L1", inductance_H=1e-5)
    parameters(sync, "C1", capacitance_F=1e-4, initialVoltage_V=5, esr_ohm=0)
    parameters(sync, "R1", resistance_ohm=200)
    parameters(sync, "CMD", value=0.45)
    parameters(sync, "CAR1", phase=0.5)
    sync["parts"].pop("PWM")
    sync["layout"].pop("PWM")
    sync["parts"]["CAR0"] = deepcopy(sync["parts"]["CAR1"])
    parameters(sync, "CAR0", phase=0)
    sync["parts"]["CMP0"] = deepcopy(sync["parts"]["CMP1"])
    sync["nets"].update(gate=["CMP0.out", "Q1.g"], carrier0=["CAR0.out", "CMP0.minus"])
    for pins in sync["nets"].values():
        if "CAR1.out" in pins:
            pins[:] = ["CAR1.out", "CMP1.minus"]
        if "CMD.out" in pins:
            pins[:] = ["CMD.out", "CMP1.plus", "CMP0.plus"]
    clamp = read(CORE / "dependent-clamp.litzsim")
    bridge, bridge_boost, half = (fixture(name) for name in
                                  ("capacitor_bridge", "bridge_boost", "half_wave"))
    record(bridge, "CB", "voltage")
    record(bridge_boost, "CO", "voltage")
    record(half, "C", "voltage")
    return {
        "dual": (dual, 100e-9, .004), "pi": (pi, 78.125e-9, .03),
        "buck1": (solver_fixture("buck"), 100e-9, .001), "buck20": (solver_fixture("buck"), 100e-9, .02),
        "clamp": (clamp, 1e-6, .005), "boost": (boost, 100e-9, .002),
        "bridge": (solver_fixture("diode-bridge"), 7e-6, .05),
        "capbridge": (bridge, 10e-6, .2), "bridgeboost": (bridge_boost, 1e-6, .01),
        "half": (half, 1e-6, .2), "sync": (sync, 10e-9, .0002),
        "interleave": (solver_fixture("interleaved-buck"), 10e-9, .0004),
        "pfc": (example("pfc"), 1e-6, .14),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    output = parser.parse_args().output
    output.mkdir(parents=True, exist_ok=True)
    for name, (document, step, stop) in cases().items():
        document["simulation"].update(timeStep_s=step, stopTime_s=stop)
        path = output / f"{name}-1.litzsim"
        if path.exists():
            raise FileExistsError(path)
        write(path, document)


if __name__ == "__main__":
    main()
