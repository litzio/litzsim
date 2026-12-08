"""Measure #427 on every registered and unregistered example."""
import argparse
import json
from pathlib import Path
from statistics import median
import subprocess
import sys
from time import perf_counter

import numpy as np

from fixtures import cases
from verification import cli_path, json_bytes, write_report
from windows_bench import WindowsBench


TOOLS = Path(__file__).resolve().parents[1]
ROOT = TOOLS.parents[1]
sys.path[:0] = [str(TOOLS / "plecs"), str(TOOLS / "psim")]
from boost_427 import STOP, blocked_ripple
from spike_427 import delta, metrics
from summarize import read_wave, read_wave_stop, right_grid


def execute(cli, side, source, wave, roff="1e7", product=False):
    subcommand = "run" if side == "main" else "run-rsm"
    options = [] if side == "main" else [roff, "--damp"]
    if product:
        subcommand = "run"
        options = ["--kernel", "exact"] if side == "main" else []
    wave.unlink(missing_ok=True)
    start = perf_counter()
    result = subprocess.run([str(cli), subcommand, str(source), str(wave),
                             *options, "--no-audit"], capture_output=True, timeout=120)
    elapsed = perf_counter() - start
    if result.returncode:
        raise ValueError((result.stdout + result.stderr).decode("utf-8", errors="replace").strip())
    if not np.isclose(read_wave_stop(wave), read_document(source)["simulation"]["stopTime_s"],
                      rtol=0, atol=1e-14):
        raise ValueError("Waveform is missing the requested stop time")
    return elapsed


def read_document(source):
    return json.loads(source.read_text(encoding="utf-8-sig"))


def measures(t, y):
    a, b = y[:-1], y[1:]
    rms = np.sqrt(np.sum(np.diff(t) * (a*a + a*b + b*b) / 3) / (t[-1] - t[0]))
    return np.array([np.trapezoid(y, t) / (t[-1] - t[0]), rms, np.max(np.abs(y)), np.ptp(y)])


def comparison(rsm, main, doc):
    # Compare recorded continuous controls, electrical probes and device values.
    binary = {"pwm", "dutyPwm", "digitalPwm", "comparator", "not"}
    result = {}
    for name in sorted((main.keys() & rsm.keys()) - {"time"}):
        part = name.rsplit("_", 1)[0]
        if doc["parts"].get(part, {}).get("type") in binary:
            continue
        got, expected = [measures(w["time"], w[name]) for w in (rsm, main)]
        # For symmetric/flat references express small mean/ripple differences
        # on the scale of the signal. Ideally zero channels use absolute units.
        scale = np.abs(expected)
        scale[scale < 0.01 * scale[2]] = scale[2]
        if scale[2] < 1e-9:
            result[name] = {"absoluteDelta": (got - expected).tolist()}
        else:
            result[name] = {"percent": (100 * (got - expected) / scale).tolist()}
    relative = {name: np.abs(d["percent"]) for name, d in result.items() if "percent" in d}
    return {
        "channels": result,
        "maxMeanRmsPeak": max(((float(max(a[:3])), name) for name, a in relative.items()), default=None),
        "maxRipple": max(((float(a[3]), name) for name, a in relative.items()), default=None),
        "unmatchedChannels": sorted(main.keys() ^ rsm.keys()),
    }


def paired(work, source, cli, sides, repeats, product):
    doc = read_document(source)
    stem = source.stem
    wave = {s: work / f"{stem}-{s}.wave" for s in sides}
    output = {s: [] for s in sides}
    errors = {}
    for n in range(repeats + 1):
        for side in sides[::1 if n % 2 == 0 else -1]:
            if side in errors:
                continue
            try:
                output[side].append(execute(cli[side], side, source, wave[side], product=product))
            except (ValueError, OSError, subprocess.TimeoutExpired) as error:
                errors[side] = str(error)
    report = {"settings": doc["simulation"], "sides": {}}
    for side, timings in output.items():
        report["sides"][side] = ({"error": errors[side]} if side in errors else {
            "medianSeconds": median(timings[1:]),
            "samplesSeconds": timings[1:],
        })
    if len(sides) == 2 and not errors:
        report["comparison"] = comparison(read_wave(wave["rsm"]), read_wave(wave["main"]), doc)
    return report


def boost(work, cli, graphs, report, product):
    doc, step, _ = cases()["boost"]
    doc["parts"]["PWM"]["record"]["output"] = False
    windows = [("full", 0., STOP), ("lastPeriod", STOP - 1e-5, STOP)]
    for label, width in (("100ns", step), ("50ns", step / 2)):
        with np.load(graphs / f"psim-{label}.npz") as data:
            graph = dict(data)
        initial = {"time": 0., "L1_A": 0., "VC_V": 20.}
        reference = metrics({name: np.r_[value, graph[name]] for name, value in initial.items()}, windows)
        doc["simulation"].update(timeStep_s=width, stopTime_s=STOP, integrationMethod="trapezoidal")
        source = work / f"boost-{label}.litzsim"
        source.write_bytes(json_bytes(doc))
        for off in (("1e7",) if product else ("1e6", "1e7", "1e8")):
            wave = work / f"boost-{label}-{off}.wave"
            seconds = execute(cli, "rsm", source, wave, off, product)
            actual = read_wave(wave)
            right_grid(actual, width * np.arange(round(STOP / width) + 1))
            report[wave.stem] = {
                "rsm": blocked_ripple(actual), "psim": blocked_ripple(graph),
                "relativeToPsimPercent": delta(metrics(actual, windows), reference),
                "wallSeconds": seconds,
            }


def cllc_observations(wave, psim):
    names = ("I(L1)", "I(L2)", "Ibat") if psim else ("I1_A", "L2_A", "Ibat_A")
    time = wave["Time" if psim else "time"]
    # Both outputs include 10 and 20 us. Keep duplicate event times in the
    # integral so the left and right limits are weighted on the right side.
    begin = np.searchsorted(time, 10e-6 - 1e-16)
    stop = np.searchsorted(time, 20e-6 + 1e-16, side="right")
    current = [measures(time[begin:stop], wave[key][begin:stop]) for key in names]
    gates = []
    for half in range(4):
        at = (5 * half + .2) * 1e-6
        # PSIM exports one value per tick. Use the last completed tick strictly
        # before turn-on. LitzSim exports the left limit at the gate timestamp.
        row = np.searchsorted(time, at - 1e-16) - int(psim)
        if not psim and abs(time[row] - at) > 1e-15:
            raise ValueError(f"Missing LitzSim gate grid at {at}")
        pair = ("Ah", "Bl") if half % 2 else ("Al", "Bh")
        gates.append([float(wave[f"V(Q{k})" if psim else f"Vds{k}_V"][row]) for k in pair])
    return {
        "primaryMean_A": float(current[0][0]), "secondaryMean_A": float(current[1][0]),
        "primaryRipple_A": float(current[0][3]), "secondaryRipple_A": float(current[1][3]),
        "primaryRms_A": float(current[0][1]), "primaryPeak_A": float(current[0][2]),
        "secondaryRms_A": float(current[1][1]), "secondaryPeak_A": float(current[1][2]),
        "chargePower_W": 400 * float(current[2][0]), "gateBeforeVds_V": gates,
    }


def cllc(work, graphs, report):
    psim = read_document(graphs / "cllc-psim.json")
    result = {"psimVersion": psim["psim"], "sides": {}}
    with np.load(graphs / "20us.npz") as wave:
        result["sides"]["PSIM"] = {
            **cllc_observations(wave, True),
            "wall20us": psim["cases"]["20us"]["medianSeconds"],
            "wall1ms": psim["cases"]["1ms"]["medianSeconds"],
        }
    for side in ("rsm", "main"):
        run = report["cllc-esr-20us.litzsim"]["sides"][side]
        if "error" in run:
            result["sides"][side] = run
            continue
        wave = read_wave(work / f"cllc-esr-20us-{side}.wave")
        values = cllc_observations(wave, False)
        values["wall20us"] = run["medianSeconds"]
        if side == "rsm":
            values["wall1ms"] = report["cllc-esr-1ms.litzsim"]["sides"][side].get("medianSeconds")
        result["sides"][side] = values
    report["cllcAgainstPsim"] = result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("--rsm", required=True, type=cli_path)
    parser.add_argument("--main", required=True, type=cli_path)
    parser.add_argument("--product", action="store_true", help="use #428 run and --kernel exact")
    parser.add_argument("--cpu", type=int, default=9)
    parser.add_argument("--repeat", type=int, default=3)
    parser.add_argument("--match", default="")
    parser.add_argument("--boost-psim", type=Path)
    parser.add_argument("--cllc-psim", type=Path)
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    cli = {"rsm": args.rsm, "main": args.main}
    sources = sorted((ROOT / "examples").rglob("*.litzsim"))
    for label, stop in (("20us", 20e-6), ("1ms", 1e-3)):
        doc = read_document(ROOT / "tests/fixtures/cllc-esr.litzsim")
        doc["parts"]["L2"]["record"] = {"current": True}
        doc["simulation"].update(timeStep_s=20e-9, stopTime_s=stop, integrationMethod="trapezoidal")
        source = args.work / f"cllc-esr-{label}.litzsim"
        source.write_bytes(json_bytes(doc))
        sources.append(source)
    platform = WindowsBench()
    output = args.work / "examples.json"
    report = read_document(output) if output.exists() else {}
    with platform.lock(120), platform.keep_awake(), platform.pinned(args.cpu):
        for source in sources:
            if args.match in str(source.relative_to(ROOT) if source.is_relative_to(ROOT) else source):
                sides = ("rsm",) if source.stem == "cllc-esr-1ms" else ("rsm", "main")
                key = source.relative_to(ROOT / "examples").as_posix() if source.is_relative_to(ROOT / "examples") else source.name
                report[key] = paired(args.work, source, cli, sides, args.repeat, args.product)
                print(key, report[key]["sides"], flush=True)
                write_report(output, report)
        if args.boost_psim:
            boost(args.work, args.rsm, args.boost_psim, report.setdefault("boostAgainstPsim", {}), args.product)
            write_report(output, report)
        if args.cllc_psim:
            cllc(args.work, args.cllc_psim, report)
            write_report(output, report)


if __name__ == "__main__":
    main()
