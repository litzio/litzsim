"""Run each local model against PLECS 5.0 and the LitzSim Release CLI."""
import argparse
from datetime import datetime
import json
import os
from pathlib import Path
import statistics
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter
from uuid import uuid4
from urllib.request import Request, urlopen

import numpy as np


HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
CASES = {
    "bridge_rl": REPO / "tests/fixtures/bridge-rl.litzsim",
    "buck": REPO / "examples/buck.litzsim",
    "buck_analog_pi": REPO / "examples/buck-analog-pi.litzsim",
    "pfc": REPO / "examples/pfc.litzsim",
}
INTEGRATION_METHODS = {"be": "backwardEuler", "trap": "trapezoidal"}


def method_input(source, output, method):
    circuit = json.loads(source.read_text(encoding="utf-8"))
    circuit["simulation"]["integrationMethod"] = INTEGRATION_METHODS[method]
    output.write_text(json.dumps(circuit, indent=2) + "\n", encoding="utf-8")
    return output


class RpcError(Exception):
    pass


def rpc(method, *params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
    request = Request("http://localhost:1080", data=body.encode("utf-8"),
                      headers={"Content-Type": "application/json"})
    with urlopen(request, timeout=180) as response:
        message = json.load(response)
    if "error" in message:
        raise RpcError(message["error"]["message"])
    return message["result"]


def run_plecs(case, source, work, repeat):
    settings = json.loads(source.read_text(encoding="utf-8"))["simulation"]
    stop = settings["stopTime_s"]
    step = settings["timeStep_s"]
    output_step = settings.get("outputStep_s", step)
    grid = [i * output_step for i in range(round(stop / output_step) + 1)]
    grid[-1] = stop

    basename = "litzsim_226_" + case
    model_text = (HERE / (basename + ".plecs")).read_text(encoding="ascii")
    with TemporaryDirectory(dir=work) as tmp:
        # The unique name prevents addressing a model from another session.
        name = basename + "_" + uuid4().hex
        own_file = Path(tmp) / (name + ".plecs")
        own_file.write_text(model_text.replace(f'Name "{basename}"', f'Name "{name}"', 1),
                            encoding="ascii")
        if "plecs.simulate" not in rpc("system.listMethods"):
            raise RuntimeError("PLECS RPC is unavailable")
        rpc("plecs.load", str(own_file))
        try:
            for solver in ("dopri", "discrete"):
                opts = {"Solver": solver, "TimeSpan": stop, "FixedStep": step, "Timeout": 90}
                durations = []
                result = None
                errors = []
                for _ in range(repeat):
                    started = perf_counter()
                    try:
                        result = rpc("plecs.simulate", name, {"SolverOpts": {
                            **opts, "OutputTimes": grid, "OutputTimesOption": "specified"
                        }})
                    except RpcError as fault:
                        errors.append(str(fault).replace(name, basename))
                    durations.append(perf_counter() - started)
                stem = work / f"{case}-{solver}"
                save_timing(stem, durations, errors)
                if result is not None:
                    save_plecs_data(stem, result, grid)
                    try:
                        native = rpc("plecs.simulate", name, {"SolverOpts": opts})
                    except RpcError as fault:
                        print(stem.name, "native:", str(fault).replace(name, basename), flush=True)
                    else:
                        save_plecs_data(work / (stem.name + "-native"), native)
        finally:
            rpc("plecs.close", name)


def save_plecs_data(stem, result, grid=None):
    time = np.asarray(result["Time"])
    values = np.asarray(result["Values"])
    if values.ndim != 2 or values.shape[1] != time.size or not np.all(np.isfinite(values)):
        raise ValueError(f"{stem.name}: invalid output dimensions or samples")
    if grid is not None and (time.size != len(grid) or not np.allclose(time, grid, rtol=0, atol=1e-14)):
        raise ValueError(f"{stem.name}: unexpected output time grid")
    np.savez_compressed(stem.with_suffix(".npz"), time=time, values=values)


def save_timing(stem, durations, errors, solve=None):
    result = {"measured_at": datetime.now().astimezone().isoformat(timespec="seconds"),
              "rpc_or_cli_seconds": durations, "median_s": statistics.median(durations),
              "errors": errors}
    if solve:
        result["solve_seconds"] = solve
        result["median_solve_s"] = statistics.median(solve)
    stem.with_suffix(".json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    print(stem.name, json.dumps(result), flush=True)


def run_cli(case, source, work, repeat, cli, label, trace):
    durations, errors, solve = [], [], []
    stem = work / f"{case}-{label}"
    for index in range(repeat):
        wave = work / f"{stem.name}-{index + 1}.wave"
        if wave.exists():
            raise FileExistsError(f"{wave.name}: use a fresh output directory or label")
        started = perf_counter()
        proc = subprocess.run([str(cli), "run", str(source), str(wave), "--no-audit"],
                              capture_output=True, encoding="utf-8", timeout=300)
        durations.append(perf_counter() - started)
        if proc.returncode:
            errors.append(json.loads(proc.stdout or proc.stderr))
        else:
            response = json.loads(proc.stdout)
            if "solveSeconds" in response:
                solve.append(response["solveSeconds"])
    save_timing(stem, durations, errors, solve)
    if trace:
        env = dict(os.environ, LITZSIM_COMPARE_TRACE=str(stem.with_suffix(".trace")))
        proc = subprocess.run(
            [str(cli), "run", str(source), str(work / f"{stem.name}-trace.wave"), "--no-audit"],
            env=env, capture_output=True, encoding="utf-8", timeout=300,
        )
        if proc.returncode and not errors:
            raise RuntimeError(proc.stdout or proc.stderr)
        if not stem.with_suffix(".trace").is_file():
            raise RuntimeError("use a comparison CLI prepared by prepare_cli.py")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", choices=CASES)
    parser.add_argument("--work", type=Path, required=True, help="fresh output directory")
    parser.add_argument("--repeat", type=int, default=3)
    parser.add_argument("--cli", type=Path, help="Release CLI executable")
    parser.add_argument("--label", default="be", help="label for the selected CLI")
    parser.add_argument("--method", choices=INTEGRATION_METHODS, default="be")
    parser.add_argument("--skip-plecs", action="store_true")
    parser.add_argument("--trace", action="store_true", help="capture one untimed mode trace")
    args = parser.parse_args()
    if args.repeat < 1 or ((args.skip_plecs or args.trace) and not args.cli):
        parser.error("select a runner and at least one repetition")
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    source = CASES[args.case]
    if not args.skip_plecs:
        run_plecs(args.case, source, work, args.repeat)
    if args.cli:
        with TemporaryDirectory(dir=work) as tmp:
            circuit = method_input(source, Path(tmp) / source.name, args.method)
            run_cli(args.case, circuit, work, args.repeat, args.cli.resolve(), args.label, args.trace)


if __name__ == "__main__":
    main()
