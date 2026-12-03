"""Capture same-grid DOPRI references for the #240 PFC and boost runs."""
import argparse
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from uuid import uuid4

import numpy as np

from run_comparison import CASES, HERE, rpc, save_plecs_data
from run_demo_baseline import CIRCUIT, prepare_model


def reference(case, work, boost):
    settings = json.loads((CASES["pfc"] if case == "pfc" else CIRCUIT).read_text(
        encoding="utf-8"))["simulation"]
    stop, step = settings["stopTime_s"], settings["timeStep_s"]
    grid = np.arange(round(stop / step) + 1) * step
    grid[-1] = stop
    with TemporaryDirectory(dir=work) as tmp:
        name = f"litzsim_240_{uuid4().hex}"
        model = Path(tmp) / f"{name}.plecs"
        if case == "pfc":
            original = (HERE / "litzsim_226_pfc.plecs").read_text(encoding="ascii")
            model.write_text(original.replace('"litzsim_226_pfc"', f'"{name}"', 1),
                             encoding="ascii")
        else:
            prepare_model(boost, model)
        rpc("plecs.load", str(model))
        try:
            for label, precision in [
                ("dopri", {}),
                ("fine", {"RelTol": 1e-7, "AbsTol": 1e-9, "MaxStep": 2e-6}),
                ("finer", {"RelTol": 1e-9, "AbsTol": 1e-11, "MaxStep": 1e-6}),
            ]:
                data = rpc("plecs.simulate", name, {"SolverOpts": {
                    "Solver": "dopri", "TimeSpan": stop, "Refine": 1,
                    "OutputTimes": grid.tolist(), "OutputTimesOption": "specified", **precision,
                }})
                save_plecs_data(work / f"{case}-{label}", data, grid)
                print(case, label, flush=True)
        finally:
            rpc("plecs.close", name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("boost_model", type=Path)
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    for case in ("pfc", "boost"):
        reference(case, work, args.boost_model)


if __name__ == "__main__":
    main()
