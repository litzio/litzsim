"""Generate and compare the #427 DCM boost on Windows PSIM 2026.1."""
import argparse
import json
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
from time import perf_counter


SCRIPT = Path(__file__).resolve()
INSTALL = Path("C:/Altair/Altair_PSIM_2026.1")
SCHEMATIC = SCRIPT.with_name("boost-427.psimsch")
STOP = .002


def load_api(install):
    sys.path.insert(0, str(install / "Python/Source/psimapipy-sources"))
    from Psim_Class import PSIM

    psim = PSIM(str(install))
    if not psim.IsValid():
        raise RuntimeError("PSIM Python API did not load")
    return psim


def create_boost(psim, path):
    sch = psim.PsimFileNew()

    def element(kind, name="", **values):
        # Native wire creation returns -2 on success.
        if psim.PsimCreateNewElement(sch, kind, name, **values) == -1:
            raise RuntimeError(f"PSIM could not create {kind} {name}")

    element("SIMCONTROL", POINT=[90, 40])
    for name, value in (
        ("TIMESTEPTYPE", "0"), ("TIMESTEP", "1e-7"), ("TOTALTIME", "0.002"),
        ("PRINTTIME", "0"), ("PRINTSTEP", "1"), ("SAVEFLAG", "0"), ("LOADFLAG", "0"),
    ):
        if not psim.PsimSetElmValue(sch, None, name, value):
            raise RuntimeError(f"PSIM could not set {name}")
    element("VDC", "V1", PORTS=[100, 120], Amplitude=12)
    element("L", "L1", PORTS=[150, 120], Inductance="10u", Initial_Current=0, Current_Flag=1)
    element("MULTI_MOSFET", "Q1", PORTS=[260, 120])
    element("MULTI_DIODE", "D1", PORTS=[310, 120], Current_Flag=1, Voltage_Flag=1)
    element("C", "C1", PORTS=[410, 120], DIRECTION=90, Capacitance="10u", Init__Cap__Voltage=20)
    element("R", "R1", PORTS=[490, 120], DIRECTION=90, Resistance=100)
    element("GATING", "PWM", PORTS=[190, 150], Frequency=100000, Switching_Points="0,108")
    element("VP", "Vout", PORTS=[450, 120])
    element("Ground", "GND", PORTS=[100, 170])
    for x1, y1, x2, y2 in (
        (100, 120, 150, 120), (200, 120, 260, 120), (260, 120, 310, 120),
        (360, 120, 410, 120), (410, 120, 450, 120), (450, 120, 490, 120),
        (190, 150, 240, 150), (100, 170, 260, 170), (260, 170, 410, 170),
        (410, 170, 490, 170),
    ):
        element("WIRE", X1=x1, Y1=y1, X2=x2, Y2=y2)
    if not psim.PsimFileSave(sch, str(path)):
        raise RuntimeError(f"PSIM could not save {path}")


def run_cli(command, work, log):
    with log.open("wb") as output:
        start = perf_counter()
        child = subprocess.Popen(command, cwd=work, stdout=output, stderr=subprocess.STDOUT)
        try:
            status = child.wait(timeout=30)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
            raise RuntimeError(f"PID {child.pid} did not exit in 30 s. See {log}.") from None
        seconds = perf_counter() - start
    if status:
        raise RuntimeError(f"PID {child.pid} exited {status}. See {log}.")
    return seconds


def blocked_ripple(wave):
    import numpy as np

    time, diode = wave["time"], wave["D1_V"]
    sw = diode + wave["VC_V"]
    single = np.r_[True, np.diff(time) > 0] & np.r_[np.diff(time) > 0, True]
    blocked = (diode < 0) & (sw >= 0)
    ripples = []
    for cycle in range(200):
        fall, rise = (cycle + .3) / 100_000, (cycle + 1) / 100_000
        low = np.flatnonzero(single & (time > fall) & (time < rise))
        # Use the contiguous blocking tail of the gate-low interval.
        conducting = np.flatnonzero(~blocked[low])
        tail = low[conducting[-1] + 1:] if conducting.size else low
        if tail.size >= 2:
            ripples.append((float(np.ptp(sw[tail])), cycle + 1))
    return {"dcmPeriods": len(ripples), "maxBlockedRipple_V_andPeriod": max(ripples, default=None)}


def compare(args):
    import numpy as np

    sys.path.insert(0, str(SCRIPT.parents[1] / "release-criterion"))
    from fixtures import cases
    from spike_427 import metrics, delta
    from verification import json_bytes, write_report
    from windows_bench import WindowsBench
    from summarize import read_wave

    psim = load_api(args.install)
    work = args.compare.resolve()
    work.mkdir(parents=True, exist_ok=True)
    circuit = work / SCHEMATIC.name
    shutil.copyfile(SCHEMATIC, circuit)
    doc, step, _ = cases()["boost"]
    doc["parts"]["PWM"]["record"]["output"] = False
    windows = [("full", 0., STOP), ("lastPeriod", STOP - 1e-5, STOP)]
    report = {"psimVersion": psim.get_psim_version_name(), "grids": {}}
    platform = WindowsBench()
    with platform.lock(120), platform.keep_awake(), platform.pinned(args.cpu) as cpu:
        report["logicalCpu"] = cpu
        for label, width in (("100ns", step), ("50ns", step / 2)):
            doc["simulation"].update(timeStep_s=width, stopTime_s=STOP, integrationMethod="trapezoidal")
            source = work / f"input-{label}.litzsim"
            source.write_bytes(json_bytes(doc))
            graph, errors = (work / f"psim-{label}.{suffix}" for suffix in ("smv", "txt"))
            damped, main = (work / f"{side}-{label}.wave" for side in ("damped", "main"))
            commands = {
                "PSIM": [str(args.install / "PsimCmd.exe"), "-i", str(circuit), "-o", str(graph),
                         "-m", str(errors), "-t", str(STOP), "-s", str(width), "-pt", "0", "-ps", "1"],
                "damped": [str(args.head), "run-rsm", str(source), str(damped), "1e7", "--damp", "--no-audit"],
                "main": [str(args.main), "run", str(source), str(main), "--no-audit"],
            }
            if args.product:
                commands["damped"] = [str(args.head), "run", str(source), str(damped)]
                commands["main"] = [str(args.main), "run", str(source), str(main),
                                    "--kernel", "exact", "--no-audit"]
            outputs = {"PSIM": graph, "damped": damped, "main": main}
            seconds = {side: [] for side in commands}
            print(f"{label}: PSIM / damped / main warm-up and five timed runs", flush=True)
            for round_index in range(6):
                order = tuple(commands)
                offset = round_index % len(order)
                for side in order[offset:] + order[:offset]:
                    outputs[side].unlink(missing_ok=True)
                    if side == "PSIM":
                        errors.unlink(missing_ok=True)
                    log = work / f"{side}-{label}-{round_index}.log"
                    elapsed = run_cli(commands[side], work, log)
                    if not outputs[side].is_file():
                        raise RuntimeError(f"No output from {side}. See {log} and {errors}.")
                    if round_index:
                        seconds[side].append(elapsed)
            graph_result = psim.PsimReadGraphFile(str(graph))
            if not graph_result.Result:
                raise RuntimeError(graph_result.ErrorMessage)
            names = {"Time": "time", "I(L1)": "L1_A", "I(D1)": "D1_A",
                     "V(D1)": "D1_V", "Vout": "VC_V"}
            psim_wave = {names[c.Name]: np.array(c.Values[:c.Rows]) for c in graph_result.Graph}
            waves = {"PSIM": psim_wave, "damped": read_wave(damped), "main": read_wave(main)}
            for side, wave in waves.items():
                if set(wave) != set(names.values()) or not np.isclose(wave["time"][-1], STOP, rtol=0, atol=1e-14):
                    raise RuntimeError(f"{side} output channels or stop time do not match")
            expected_time = width * np.arange(1, round(STOP / width) + 1)
            np.testing.assert_allclose(psim_wave["time"], expected_time, rtol=0, atol=1e-14)
            values = {side: metrics(wave, windows) for side, wave in waves.items() if side != "PSIM"}
            # PSIM exports its first fixed-step endpoint; supply the known storage at t=0.
            initial = {"time": 0., "L1_A": 0., "VC_V": 20.}
            values["PSIM"] = metrics({name: np.r_[value, psim_wave[name]] for name, value in initial.items()},
                                     windows)
            report["grids"][label] = {
                "metrics": {side: {k: v.tolist() for k, v in value.items()} for side, value in values.items()},
                "relativeToPsimPercent": {side: delta(values[side], values["PSIM"]) for side in ("damped", "main")},
                "wallSeconds": seconds, "wallMedianSeconds": {k: statistics.median(v) for k, v in seconds.items()},
                "dcms": {side: blocked_ripple(wave) for side, wave in waves.items()},
                "rows": {side: len(wave["time"]) for side, wave in waves.items()},
                "psimFirstSample": {name: float(values[0]) for name, values in psim_wave.items()},
            }
            np.savez(work / f"psim-{label}.npz", **psim_wave)
            write_report(work / "compare.json", report)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group(required=True)
    modes.add_argument("--create", action="store_true", help="generate the repository schematic")
    modes.add_argument("--compare", type=Path, metavar="WORK")
    parser.add_argument("--install", type=lambda value: Path(value).resolve(), default=INSTALL)
    parser.add_argument("--head", type=lambda value: Path(value).resolve())
    parser.add_argument("--main", type=lambda value: Path(value).resolve())
    parser.add_argument("--product", action="store_true", help="use #428 run and --kernel exact")
    parser.add_argument("--cpu", type=int, default=9)
    args = parser.parse_args()
    if args.create:
        create_boost(load_api(args.install), SCHEMATIC)
    elif args.head and args.main:
        compare(args)
    else:
        parser.error("--compare requires --head and --main")
