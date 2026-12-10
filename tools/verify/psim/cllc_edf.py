"""Inspect the owner CLLC EDF schematic, build fixtures, and time both CLIs."""

import argparse
import json
from pathlib import Path
import shutil
from statistics import median
import tempfile

from boost_427 import INSTALL, load_api
from build_cllc_reference import Circuit, plant
from cllc_reference import HERE, WindowsBench, comparison_work, inspect_reference, run_psim, timed


SCHEMATIC = Path("Battery/EDF/CLLC_EDF.psimsch")
FIXTURE = "cllc-edf.litzsim"
BASE_HZ = 98000
DELTA_HZ = 100
STEP = .012
STOP = .018
HASHES = {
    "CLLC_EDF.psimsch": "d43955b4782c6b8546dfcc76f5eb4de803889af98173403873690771eac83531",
    "parameters-main.txt": "9dcc5f86aa5e9cfab18fb29b4b474c84eb89f7b44875af8926361a2d1195109d",
}


def sections(inventory):
    import numpy as np
    from scipy.signal import tf2zpk, zpk2sos

    block = next(part for part in inventory["components"] if part["name"] == "EDF_Gif")
    num, den = [np.trim_zeros(np.fromstring(block[key], sep=","), trim="f")
                for key in ("Coeff__Bn__B0", "Coeff__An__A0")]
    zeros, poles, _ = tf2zpk(num, den)
    sos = zpk2sos(zeros, poles, 1, analog=True, pairing="minimal")
    # Normalize each section to unit DC gain and put the dimensional gain last.
    sos[:, :3] *= (sos[:, 5] / sos[:, 2])[:, None]
    gain = float(block["Gain"]) * num[-1] / den[-1]
    reconstructed_num = np.array([gain])
    reconstructed_den = np.ones(1)
    for row in sos:
        reconstructed_num = np.convolve(reconstructed_num, np.trim_zeros(row[:3], trim="f"))
        reconstructed_den = np.convolve(reconstructed_den, row[3:])
    error = max(np.max(np.abs(reconstructed_num / (num * float(block["Gain"])) - 1)),
                np.max(np.abs(reconstructed_den / den - 1)))
    if error > 1e-12:
        raise ValueError(f"EDF section reconstruction error {error:g}")
    return sos, gain, float(error)


def command(c, delta):
    c.add("step", "STEP", "DeltaHz", (4, 33), dict(out="delta"),
          parameters=dict(before=0, after=delta, stepTime_s=STEP), record=("output",))
    c.add("constant", "CONST", "BaseHz", (4, 38), dict(out="base"),
          parameters=dict(value=BASE_HZ))
    c.add("sum", "SUM", "Frequency", (13, 33), dict(in1="base", in2="delta", out="hz"),
          parameters=dict(inputs="++", iconShape="rectangular"), record=("output",))


def switching(c):
    plant(c, battery=True)
    c.block("gain", "GAIN", "Angular", (23, 33), "hz", "rads", dict(gain="2*pi"))
    c.block("integrator", "INT", "Angle", (33, 33), "rads", "angle", dict(min=0, max=1e9))
    c.block("sin", "SIN", "Sine", (43, 33), "angle", "sine")
    c.add("constant", "CONST", "Zero", (43, 38), dict(out="zero"))
    c.add("comparator", "CMP", "Gate", (53, 33), dict(plus="sine", minus="zero", out="pos"),
          record=("output",))
    c.block("not", "NOT", "Complement", (63, 33), "pos", "neg", record=("output",))
    # Match the available PSIM electrical probes, including inverter voltage at commutation.
    for part, quantities in {"Lm": ("current", "voltage"), "Ls2": ("current",),
                             "Cr1": ("current", "voltage"), "Cr2": ("current", "voltage")}.items():
        for quantity in quantities:
            c.ops.append(dict(op="setRecording", id=part, quantity=quantity, enabled=True))


def linear(c, sos, gain):
    source = "delta"
    for index, row in enumerate(sos, 1):
        target = f"section{index}"
        c.block("transferFunction", "TF", f"EDF{index}", (10*index+3, 47), source, target,
                dict(numerator=row[:3].tolist(), denominator=row[3:].tolist()),
                record=("output",))
        source = target
    c.block("gain", "GAIN", "EDFDeltaA", (53, 47), source, "edf", dict(gain=gain),
            record=("output",))


def external_work(reference):
    parent = Path(tempfile.gettempdir()).resolve()
    if parent.is_relative_to(reference) or parent.is_relative_to(HERE.parents[2]):
        raise ValueError("The system temporary directory must be outside both inputs")
    work = Path(tempfile.mkdtemp(prefix="litzsim-cllc-edf-", dir=parent))
    print(f"Working directory: {work}", flush=True)
    return work


def litzsim_run(cli, fixture, work, name):
    wave, log = work / f"{name}.litzwave", work / f"{name}.json"
    elapsed = timed([str(cli), "run", str(fixture), str(wave)], work, log)
    result = json.loads(log.read_text(encoding="utf-8"))
    if not result["ok"] or result["stopTime_s"] != STOP or not wave.is_file():
        raise RuntimeError(f"LitzSim did not reach {STOP} s. See {log}")
    return elapsed, len(result["warnings"])


def fine_step(cli, work, sos, gain):
    c = Circuit()
    switching(c)
    command(c, DELTA_HZ)
    linear(c, sos, gain)
    fixture = work / "cllc-edf-fine.litzsim"
    c.save(cli, fixture, stop=STOP, output=10e-9, step=2.5e-9)
    elapsed, warnings = litzsim_run(cli, fixture, work, "litzsim-fine")
    print(f"LitzSim 2.5 ns diagnostic: {elapsed:.3f} s, {warnings} warnings", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path, help="owner PSIM reference folder")
    parser.add_argument("cli", type=Path, help="GNU release litzsim.exe")
    parser.add_argument("--install", type=Path, default=INSTALL)
    parser.add_argument("--cpu", type=int, default=9)
    parser.add_argument("--fixtures", type=Path, help="copy regenerated fixture to this directory")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--work-dir", type=Path,
                      help="keep results in a new directory outside both inputs")
    mode.add_argument("--fine-step", type=Path, metavar="WORK",
                      help="run only the 2.5 ns LitzSim diagnostic using a completed run directory")
    args = parser.parse_args()
    reference, cli = args.reference.resolve(strict=True), args.cli.resolve(strict=True)
    install = args.install.resolve(strict=True)
    fixture_dir = args.fixtures.resolve(strict=True) if args.fixtures else None
    if fixture_dir and fixture_dir.is_relative_to(reference):
        raise ValueError("The reference folder is read only")
    if args.fine_step:
        work = args.fine_step.resolve(strict=True)
        if work.is_relative_to(reference) or work.is_relative_to(HERE.parents[2]):
            raise ValueError("The diagnostic directory must be outside both inputs")
        import numpy as np

        timings = json.loads((work / "timings.json").read_text(encoding="utf-8"))
        fine_step(cli, work, np.array(timings["sections"]), timings["dcGain"])
        return
    with comparison_work(reference, "litzsim-cllc-edf-", args.work_dir) as work:
        psim = load_api(install)
        inventory = inspect_reference(psim, reference, SCHEMATIC, work)
        if any(inventory["inputSha256"].get(name) != value for name, value in HASHES.items()):
            raise ValueError("EDF schematic or parameters differ from the fixture source")
        sos, gain, error = sections(inventory)
        c = Circuit()
        switching(c)
        command(c, DELTA_HZ)
        linear(c, sos, gain)
        fixture = work / FIXTURE
        c.save(cli, fixture, stop=STOP, output=10e-9)
        if fixture_dir:
            shutil.copyfile(fixture, fixture_dir / FIXTURE)

        report = dict(psimVersion=psim.get_psim_version_name(), logicalCpu=args.cpu,
                      coefficientError=error, sections=sos.tolist(), dcGain=gain,
                      psim=[], litzsim=[])
        bench = WindowsBench()
        with bench.lock(120), bench.keep_awake(), bench.pinned(args.cpu):
            for index in range(1, 4):
                p = f"psim-{index}"
                elapsed, messages, killed = run_psim(
                    install / "PsimCmd.exe", work / SCHEMATIC.name, work / f"{p}.smv",
                    work / f"{p}-messages.txt", work, work / f"{p}.log")
                report["psim"].append(dict(seconds=elapsed, didNotExit=killed,
                                           warnings=messages.lower().count("warning")))
                print(f"PSIM {index}: {elapsed:.3f} s", flush=True)
                elapsed, warnings = litzsim_run(cli, fixture, work, f"litzsim-{index}")
                report["litzsim"].append(dict(seconds=elapsed, warnings=warnings))
                print(f"LitzSim {index}: {elapsed:.3f} s", flush=True)
                (work / "timings.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
        for engine in ("psim", "litzsim"):
            print(f"{engine} median: {median(run['seconds'] for run in report[engine]):.3f} s")


if __name__ == "__main__":
    main()
