"""Compare a comparator + NOT drive with two comparators on swapped inputs (#344).

Both circuits are the registered synchronous buck with the fixed PWM replaced
by a comparator. Variant `not` drives the low side with NOT of the high-side
comparator; variant `swapped` gives the low side its own comparator with plus
and minus exchanged. The comparison is a record, not an acceptance limit.

    python tools/verify/not-gate/compare_inverted.py --cli target/release/litzsim.exe
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys

import numpy as np

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(REPO / "tools/verify/plecs"))
from summarize import read_wave  # noqa: E402

PERIOD = 1e-5
STOP = 2e-4

def ramp(start, end):
    """A command that crosses the carrier continuously from start to end."""
    return {"type": "ramp", "parameters": {
        "startTime_s": 0, "slope_per_s": (end - start) / STOP, "finalValue": end - start,
        "offset": start}}


CASES = {
    # Sawtooth resets and a constant command.
    "sawtooth-constant": (1, {"type": "constant", "parameters": {"value": 0.3}}),
    "triangle-ramp": (0, ramp(0.2, 0.8)),
    # A low duty with a negative output: the inductor current rises through
    # zero with the low side on (#352).
    "triangle-ramp-low": (0, ramp(0.1, 0.9)),
    # The command follows the sawtooth over the first period, a sustained tie.
    "sawtooth-tie": (1, {"type": "ramp", "parameters": {
        "startTime_s": 0, "slope_per_s": 1 / PERIOD, "finalValue": 1, "offset": 0}}),
}


def circuit(waveform, command, variant):
    value = json.loads((REPO / "tests/fixtures/solver/synchronous-buck.litzsim").read_text(encoding="utf-8"))
    value["simulation"] = {"timeStep_s": 1e-7, "stopTime_s": STOP}
    parts, nets, layout = value["parts"], value["nets"], value["layout"]
    for removed in ("PWM", "CMP1"):
        parts.pop(removed)
        layout.pop(removed)
    for removed in ("gate", "carrier", "threshold", "lowgate"):
        nets.pop(removed)
    parts["CAR1"]["parameters"]["waveform"] = waveform
    if command["type"] == "ramp":
        # A ramp starts at zero; the sum adds its offset.
        parameters = dict(command["parameters"])
        offset = parameters.pop("offset")
        parts["RAMP"] = {"type": "ramp", "parameters": parameters}
        parts["OFFSET"] = {"type": "constant", "parameters": {"value": offset}}
        parts["CMD"] = {"type": "sum", "parameters": {"inputs": "|++", "iconShape": "round"}}
        nets["ramp"] = ["RAMP.out", "CMD.in1"]
        nets["offset"] = ["OFFSET.out", "CMD.in2"]
    else:
        parts["CMD"] = command
    recorded = {"output": True}
    parts["CMP_H"] = {"type": "comparator", "parameters": {}, "record": recorded}
    nets["command"] = ["CMD.out", "CMP_H.plus"]
    nets["carrier"] = ["CAR1.out", "CMP_H.minus"]
    if variant == "not":
        parts["LOW"] = {"type": "not", "parameters": {}, "record": recorded}
        nets["high"] = ["CMP_H.out", "Q1.g", "LOW.in"]
        nets["low"] = ["LOW.out", "Q2.g"]
    else:
        parts["LOW"] = {"type": "comparator", "parameters": {}, "record": recorded}
        nets["command"].append("LOW.minus")
        nets["carrier"].append("LOW.plus")
        nets["high"] = ["CMP_H.out", "Q1.g"]
        nets["low"] = ["LOW.out", "Q2.g"]
    return value


def edges(time, gate):
    index = np.flatnonzero(np.diff(gate) != 0) + 1
    return time[index], gate[index]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--work", type=Path, default=REPO / "target/not-gate-compare")
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    rows = []
    for case, (waveform, command) in CASES.items():
        waves = {}
        for variant in ("not", "swapped"):
            source = args.work / f"{case}-{variant}.litzsim"
            source.write_text(json.dumps(circuit(waveform, command, variant), indent=2),
                              encoding="utf-8")
            out = args.work / f"{case}-{variant}.litzwave"
            out.unlink(missing_ok=True)
            result = subprocess.run([str(args.cli.resolve()), "run", str(source), str(out)],
                                    capture_output=True, text=True)
            response = json.loads(result.stdout)
            if response["ok"]:
                waves[variant] = read_wave(out)
            else:
                waves[variant] = response["error"]
        record = {"case": case}
        if any(isinstance(wave, dict) and "code" in wave for wave in waves.values()):
            record.update({variant: wave for variant, wave in waves.items()
                           if isinstance(wave, dict) and "code" in wave})
            rows.append(record)
            continue
        for variant, wave in waves.items():
            high = edges(wave["time"], wave["CMP_H_out"])
            low = edges(wave["time"], wave["LOW_out"])
            same = (np.array_equal(high[0], low[0]) and np.array_equal(high[1], 1 - low[1]))
            overlap = np.any((wave["CMP_H_out"] == 1) & (wave["LOW_out"] == 1))
            gap = np.any((wave["CMP_H_out"] == 0) & (wave["LOW_out"] == 0))
            record[variant] = {"edges": int(high[0].size), "lowEdges": int(low[0].size),
                               "complementary": bool(same), "overlapRows": bool(overlap),
                               "gapRows": bool(gap), "rows": int(wave["time"].size),
                               "firstLowEdges_us": [round(t * 1e6, 6) for t in low[0][:4]],
                               "final": {name: float(wave[name][-1]) for name in ("L1_A", "VC_V")}}
        a, b = waves["not"], waves["swapped"]
        high_a, high_b = edges(a["time"], a["CMP_H_out"]), edges(b["time"], b["CMP_H_out"])
        low_a, low_b = edges(a["time"], a["LOW_out"]), edges(b["time"], b["LOW_out"])
        record["highEdgesEqual"] = bool(np.array_equal(high_a[0], high_b[0]))
        if low_a[0].size == low_b[0].size:
            record["lowEdgeMaxDiff_s"] = float(np.max(np.abs(low_a[0] - low_b[0]), initial=0))
        record["sameRows"] = bool(a["time"].size == b["time"].size
                                  and np.array_equal(a["time"], b["time"]))
        if record["sameRows"]:
            for name in ("L1_A", "VC_V"):
                record[f"{name}MaxDiff"] = float(np.max(np.abs(a[name] - b[name])))
        rows.append(record)
    print(json.dumps(rows, indent=2))


if __name__ == "__main__":
    main()
