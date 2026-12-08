"""Collect the pre-registered CLLC DOPRI reference and LitzSim audit ladder."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from uuid import uuid4

import numpy as np

from run_comparison import HERE, REPO, RpcError, rpc, save_plecs_data
from summarize import read_wave

sys.path.insert(0, str(HERE.parent / "release-criterion"))
from verification import METHODS, check_l1, cli_command, cli_env, cli_reply, require_stop
from windows_bench import WindowsBench


STOP = 20e-6
STEPS_NS = (40, 20, 10, 5, 2.5)
GRID = np.arange(8001) * 2.5e-9
GRID[-1] = STOP
STATES = ("L1_A", "L2_A", "Lm_A", "Cr1_V", "Cr2_V", "CAh_V", "CAl_V", "CBh_V", "CBl_V")
MODEL = HERE / "litzsim_296_cllc.plecs"
SOURCE = REPO / "examples/reference/cllc.litzsim"
ESR_MODEL = HERE / "litzsim_296_cllc_esr.plecs"
ESR_SOURCE = REPO / "tests/fixtures/cllc-esr.litzsim"
COSS = STATES[5:]


def wait_for_benchmark(timeout):
    # Use the benchmark mutex only as a readiness check for untimed runs.
    with WindowsBench().lock(timeout):
        pass


def store(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def interpolate(time, values, grid):
    # At duplicate event times use the right row as the start of the next
    # segment and the left row as the end of the preceding segment.
    eps = 8 * np.spacing(STOP)
    left = np.searchsorted(time, grid + eps, side="right") - 1
    if np.any(left < 0) or grid[-1] > time[-1] + eps:
        raise ValueError("waveform does not cover the registered grid")
    right = np.minimum(left + 1, len(time) - 1)
    between = np.abs(time[left] - grid) > eps
    result = values[..., left].copy()
    fraction = (grid[between] - time[left[between]]) / (time[right[between]] - time[left[between]])
    result[..., between] += (values[..., right[between]] - result[..., between]) * fraction
    return result


def metrics(wave, *, terminal_voltages=False, coss_esr=0.0):
    names = (*STATES, "Ibat_A")
    values = np.asarray([wave[name] for name in names])
    if terminal_voltages:
        # LitzSim reports the physical part terminals, which include ESR.
        # The PLECS capacitor probe is inside the discrete series resistor.
        values[3:5] -= 0.6 * values[:2]
        if coss_esr:
            values[5:9] -= coss_esr * np.asarray([wave[name.replace("_V", "_A")] for name in COSS])
    samples = interpolate(wave["time"], values, GRID)
    drift = np.abs(np.diff(samples[:len(STATES), ::4000], axis=1))
    drift_i, drift_v = drift[:3].max(), drift[3:].max()
    primary, secondary, magnetizing = samples[:3, 4000:]
    battery = samples[-1, 4000:]
    time = GRID[4000:]
    duration = time[-1] - time[0]

    def rms(values):
        return float(np.sqrt(np.trapezoid(values**2, time) / duration))

    return {
        "maxPeriodCurrentChange_A": float(drift_i),
        "maxPeriodVoltageChange_V": float(drift_v),
        "settled": bool(drift_i <= 0.02 and drift_v <= 0.4),
        "primaryPeak_A": float(np.max(np.abs(primary))), "primaryRms_A": rms(primary),
        "secondaryRms_A": rms(secondary), "magnetizingPeak_A": float(np.max(np.abs(magnetizing))),
        "chargePower_W": float(400 * np.trapezoid(battery, time) / duration),
    }


def cli_contact(time, vds, current, start, end, eps):
    clamped = (np.abs(vds) <= 4e-6) & (current > 0)
    if not clamped[end]:
        return None
    first = end
    while first and time[first - 1] >= start - eps and clamped[first - 1]:
        first -= 1
    if first and abs(time[first - 1] - time[first]) <= eps:
        return float(time[first])

    # At the boundary of an ideal diode's on interval, both event sides can
    # report zero current. Require a native event pair at the first clamp
    # after a blocking sample, followed immediately by forward conduction.
    left, right = first - 2, first - 1
    if (left >= 1 and time[left] >= start - eps and time[left - 1] < time[left]
            and time[left] == time[right] and abs(vds[left - 1]) > 4e-6
            and np.all(np.abs(vds[left:first]) <= 4e-6)
            and np.all(current[left:first] == 0)):
        return float(time[right])
    return None


def cli_events(wave):
    time = wave["time"]
    eps = 8 * np.spacing(STOP)
    zvs = []
    for half, targets in enumerate((("Al", "Bh"), ("Ah", "Bl")) * 2):
        start = half * 5e-6
        gate = start + 200e-9
        gate_rows = np.flatnonzero(np.abs(time - gate) <= eps)
        if len(gate_rows) < 2 or time[gate_rows[0]] != time[gate_rows[1]]:
            zvs.append({"gate_s": gate, "reason": "gate left/right rows missing"})
            continue
        end = gate_rows[0]
        for device in targets:
            vds = wave[f"Vds{device}_V"]
            current = wave[f"D{device.lower()}_A"]
            zvs.append({"gate_s": gate, "device": device, "gateMinus_V": float(vds[end]),
                        "gateMinusBodyOn": bool(current[end] > 0),
                        "contact_s": cli_contact(time, vds, current, start, end, eps)})

    # Record rectifier rail transitions only when the native left/right rows
    # actually show them. Current may be exactly zero at the reversal.
    time_pairs = np.flatnonzero((np.diff(time) == 0) & (time[:-1] > 0) & (time[:-1] < STOP))
    voltage = wave["Vab_V"]
    receiver = []
    for row in time_pairs:
        states = [int(np.sign(v)) if abs(abs(v) - 400) <= 4e-6 else 0 for v in voltage[row:row + 2]]
        if states[0] != states[1]:
            receiver.append({"time_s": float(time[row]), "leftRail": states[0], "rightRail": states[1]})
    return {"zvs": zvs, "receiverRailTransitions": receiver}


def ladder(work, cli, methods, steps, input_path=SOURCE, lock_wait=120):
    failures = 0
    for method in methods:
        for step in steps:
            stem = work / f"{method}-{step:g}ns"
            # Keep the fractional step in the filename.
            source, wave = Path(str(stem) + ".litzsim"), Path(str(stem) + ".wave")
            if wave.exists():
                raise FileExistsError(f"{wave.name}: use a fresh output directory")
            document = json.loads(input_path.read_text(encoding="utf-8"))
            coss_esr = document["parts"]["CAh"]["parameters"]["esr_ohm"]
            document["simulation"].update(integrationMethod=method, timeStep_s=step * 1e-9)
            for name in STATES:
                part, quantity = name.split("_")
                document["parts"][part]["record"] = {"current" if quantity == "A" else "voltage": True}
            if coss_esr:
                for name in COSS:
                    document["parts"][name.removesuffix("_V")]["record"]["current"] = True
            store(source, document)
            wait_for_benchmark(lock_wait)
            print(stem.name, "started", flush=True)
            # The existing CLLC three-grid reference test takes about 20 minutes.
            process = subprocess.run(cli_command(cli, source, wave, True), env=cli_env(),
                                     capture_output=True, encoding="utf-8", check=False)
            try:
                reply = cli_reply(process.stdout, process.stderr, process.returncode)
                require_stop(STOP, wave, stem.name)
            except ValueError as error:
                failures += 1
                result = {"error": str(error)}
            else:
                data = read_wave(wave)
                audit = reply["audit"]
                result = {"applied_s": reply["integrationStep"]["applied_s"],
                          "l1": check_l1("cllc", audit),
                          **metrics(data, terminal_voltages=True, coss_esr=coss_esr),
                          **cli_events(data),
                          "maxCapacitorVoltageJump": audit["maxCapacitorVoltageJump"],
                          "maxInductorCurrentJump": audit["maxInductorCurrentJump"]}
            store(Path(str(stem) + ".json"), result)
            print(stem.name, "error" if "error" in result else "complete", flush=True)
    return int(failures != 0)


def reference(work, model_path=MODEL, lock_wait=120):
    failures = 0
    with TemporaryDirectory(dir=work) as folder:
        name = f"{model_path.stem}_{uuid4().hex}"
        path = Path(folder) / (name + ".plecs")
        model = model_path.read_text(encoding="ascii").replace(f'Name "{model_path.stem}"', f'Name "{name}"', 1)
        path.write_text(model, encoding="ascii")
        rpc("plecs.load", str(path))
        try:
            settings = (
                ("strict", {"RelTol": 1e-7, "AbsTol": 1e-9, "MaxStep": 2.5e-9}),
                ("tighter", {"RelTol": 1e-9, "AbsTol": 1e-11, "MaxStep": 1.25e-9}),
                ("product", {}),
            )
            if model_path == ESR_MODEL:
                settings += (("product-native", {}),)
            for label, extra in settings:
                wait_for_benchmark(lock_wait)
                try:
                    result = rpc("plecs.simulate", name, {"SolverOpts": {
                        **extra, "Solver": "dopri", "OutputTimes": GRID.tolist(), "Timeout": 90,
                        "OutputTimesOption": "specified" if label == "product" else "additional",
                    }})
                except RpcError as error:
                    failures += 1
                    diagnostic = str(error).replace(name, model_path.stem)
                    store(work / f"{label}.json", {"error": diagnostic})
                    print(label, diagnostic, flush=True)
                else:
                    save_plecs_data(work / label, result, GRID if label == "product" else None)
                    names = (*STATES, "DAp", "DBp", "DnA", "DnB", "Dah", "Dal",
                             "Dbh", "Dbl", "Gpos", "Gneg", "Ibat_A")
                    if model_path == ESR_MODEL:
                        names += tuple(name.replace("_V", "_A") for name in COSS)
                    wave = {"time": np.asarray(result["Time"]),
                            **dict(zip(names, np.asarray(result["Values"]), strict=True))}
                    store(work / f"{label}.json", metrics(wave))
        finally:
            rpc("plecs.close", name)
    return int(failures != 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--cli", type=Path)
    parser.add_argument("--esr", action="store_true", help="use the comparison-only Coss ESR circuit")
    parser.add_argument("--lock-wait", type=float, default=120)
    parser.add_argument("--method", choices=METHODS)
    parser.add_argument("--step-ns", type=float, choices=STEPS_NS, action="append")
    args = parser.parse_args()
    if (args.method or args.step_ns) and not args.cli:
        parser.error("--method and --step-ns require --cli")
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if args.cli:
        return ladder(work, args.cli.resolve(), (args.method,) if args.method else METHODS,
                      args.step_ns or STEPS_NS, ESR_SOURCE if args.esr else SOURCE, args.lock_wait)
    return reference(work, ESR_MODEL if args.esr else MODEL, args.lock_wait)


if __name__ == "__main__":
    sys.exit(main())
