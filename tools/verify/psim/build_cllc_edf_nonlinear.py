"""Build the eight-state EDF control circuit from the owner's steady state."""

import argparse
import hashlib
from pathlib import Path
import runpy
import shutil

from build_cllc_reference import Circuit
from cllc_edf import SCHEMATIC, STOP, command, external_work


MODEL_HASH = "91416cfdb9a823c62f4733912fecd8576489b206c5e4efb611b6bb6591d24ff8"
STATES = ("I1Real", "I2Real", "V1Real", "V2Real", "I1Imag", "I2Imag", "V1Imag", "V2Imag")


def formula(c, name, at, inputs, expression, *, record=()):
    pins = {f"in{i}": net for i, net in enumerate(inputs, 1)}
    c.add("mathFunction", "MATH", name, at, dict(pins, out=name),
          parameters=dict(inputCount=len(inputs), expression=expression), record=record)


def nonlinear(c, x, inductance, magnetizing, capacitance, amplitude):
    i1r, i2r, v1r, v2r, i1i, i2i, v1i, v2i = STATES
    formula(c, "I2Magnitude", (48, 32), (i2r, i2i), "sqrt(x1*x1+x2*x2)")
    formula(c, "BatteryCurrent", (61, 32), ("I2Magnitude",), "2/pi*x1", record=("output",))
    diagonal = inductance + magnetizing
    det = diagonal**2 - magnetizing**2
    a, b = diagonal / det, magnetizing / det
    for offset, (i1, i2, v1, v2, j1, j2, w1, w2, drive, sign) in enumerate((
        (i1r, i2r, v1r, v2r, i1i, i2i, v1i, v2i, amplitude, "+"),
        (i1i, i2i, v1i, v2i, i1r, i2r, v1r, v2r, 0, "-"),
    )):
        primary = f"({drive} - 0.0002*x1 - x2)"
        rectifier = f"(-{amplitude}*x3/x5 - x4)"
        for row, (state, inputs, expression) in enumerate((
            (i1, (i1, v1, i2, v2, "I2Magnitude", "hz", j1),
             f"{a}*{primary} + {b}*{rectifier} {sign} 2*pi*x6*x7"),
            (i2, (i1, v1, i2, v2, "I2Magnitude", "hz", j2),
             f"{b}*{primary} + {a}*{rectifier} {sign} 2*pi*x6*x7"),
            (v1, (i1, "hz", w1), f"x1/{capacitance} {sign} 2*pi*x2*x3"),
            (v2, (i2, "hz", w2), f"x1/{capacitance} {sign} 2*pi*x2*x3"),
        )):
            at = (9 + 37*offset, 5 + 6*row)
            derivative = "Rate" + state
            formula(c, derivative, at, inputs, expression)
            c.block("integrator", "INT", state, (at[0]+12, at[1]), derivative, state,
                    dict(initialValue=float(x[STATES.index(state)]), min=-1e9, max=1e9))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path, help="owner PSIM reference folder")
    parser.add_argument("cli", type=Path)
    parser.add_argument("out", type=Path, help="existing directory for the generated circuit")
    parser.add_argument("--delta", type=float, choices=(100, -3000), default=100)
    args = parser.parse_args()
    reference = args.reference.resolve(strict=True)
    out = args.out.resolve(strict=True)
    if out.is_relative_to(reference):
        raise ValueError("The reference folder is read only")
    work = external_work(reference)
    model_path = work / "edf_model.py"
    shutil.copyfile(reference / SCHEMATIC.with_name(model_path.name), model_path)
    if hashlib.sha256(model_path.read_bytes()).hexdigest() != MODEL_HASH:
        raise ValueError("EDF model differs from the verified source")
    try:
        model = runpy.run_path(str(model_path))
    except ModuleNotFoundError as error:
        if error.name not in {"numpy", "scipy"}:
            raise
        parser.exit(2, f"Skipping nonlinear EDF due to missing {error.name}\n")
    c = Circuit()
    command(c, args.delta)
    nonlinear(c, model["x"], model["L"], model["Lm"], model["C"], model["E"])
    suffix = "small" if args.delta == 100 else "large"
    c.save(args.cli.resolve(strict=True), out / f"cllc-edf-nonlinear-{suffix}.litzsim",
           stop=STOP, output=10e-9)


if __name__ == "__main__":
    main()
