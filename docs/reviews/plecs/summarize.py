"""Summarize the outputs of run_comparison.py on a common recording grid."""
import argparse
import json
import os
from pathlib import Path
import struct

import numpy as np

from run_comparison import CASES


WAVE_PREFIX = struct.Struct("<8sQI")
WAVE_VALUE = struct.Struct("<d")


def read_wave_header(source):
    prefix = source.read(WAVE_PREFIX.size)
    if len(prefix) != WAVE_PREFIX.size:
        raise ValueError("truncated LitzSim waveform header")
    magic, rows, header_length = WAVE_PREFIX.unpack(prefix)
    if magic != b"LITZWV02":
        raise ValueError("unexpected LitzSim waveform format")
    payload_size = os.fstat(source.fileno()).st_size - WAVE_PREFIX.size - header_length
    if payload_size < 0:
        raise ValueError("truncated LitzSim waveform header")
    names = [entry["name"] for entry in json.loads(source.read(header_length))]
    if not names or len(names) != len(set(names)) or payload_size != rows * len(names) * WAVE_VALUE.size:
        raise ValueError("invalid LitzSim waveform dimensions")
    return rows, names


def read_wave_stop(path):
    with path.open("rb") as source:
        rows, names = read_wave_header(source)
        if not rows or "time" not in names:
            raise ValueError("LitzSim waveform has no time sample")
        source.seek(((rows - 1) * len(names) + names.index("time")) * WAVE_VALUE.size, os.SEEK_CUR)
        return WAVE_VALUE.unpack(source.read(WAVE_VALUE.size))[0]


def read_wave(path):
    with path.open("rb") as source:
        rows, names = read_wave_header(source)
        wave = np.frombuffer(source.read(), dtype="<f8").reshape(rows, len(names)).T
    return dict(zip(names, wave))


def right_grid(wave, grid):
    time = wave["time"]
    index = np.searchsorted(time, grid + 1e-14, side="right") - 1
    if np.any(index < 0) or not np.allclose(time[index], grid, rtol=0, atol=1e-14):
        raise ValueError("LitzSim wave is missing a requested grid sample")
    return {name: vector[index] for name, vector in wave.items()}


def electrical_metrics(case, grid, values):
    stop = grid[-1]
    if case == "bridge_rl":
        current = values[0]
        return np.array([np.trapezoid(current, grid) / stop,
                         np.sqrt(np.trapezoid(current**2, grid) / stop), current.max()])
    if case != "pfc":
        voltage = values[0]
        return np.array([np.trapezoid(voltage, grid) / stop, np.ptp(voltage)])
    windows = []
    for first, last in [(20_000, 40_000), (120_000, 140_000)]:
        time = grid[first:last + 1]
        voltage, i1, i2, reference = values[:4, first:last + 1]
        line_voltage = 339.4112549695428 * np.sin(2 * np.pi * 50 * time)
        line_current = i1 + i2
        pf = np.trapezoid(line_voltage * line_current, time) / np.sqrt(
            np.trapezoid(line_voltage**2, time) * np.trapezoid(line_current**2, time))
        rmse = []
        for phase in (i1, i2):
            error = phase - reference
            periods = error[np.arange(0, last - first, 16)[:, None] + np.arange(17)]
            rmse.append(np.sqrt(np.mean((np.trapezoid(periods, axis=1) / 16)**2)))
        windows.append([np.trapezoid(voltage, time) / (time[-1] - time[0]),
                        np.max(np.abs(voltage - 400)), pf, *rmse])
    return np.array(windows)


def transitions(time, state, stop):
    # Retain the last state among timestamps indistinguishable within 1 fs.
    latest = np.r_[np.diff(time) > 1e-15, True]
    keep = latest & (time < stop - 1e-15)
    time, state = time[keep], state[:, keep]
    changes = state[:, 1:] != state[:, :-1]
    return {"count": int(changes.any(axis=0).sum()),
            "per_channel": changes.sum(axis=1).tolist(),
            "first_us": (time[1:][changes.any(axis=0)][:6] * 1e6).tolist()}


def plecs_events(case, native, stop):
    t, s = native["time"], native["values"]
    if case == "bridge_rl":
        on = s[2::2].astype(bool)
        overlap = np.all(on, axis=0)
        i = s[0, overlap]
        j = (100 / .5) * np.sin(2 * np.pi * 50 * t[overlap])
        expected = np.array([i + j, i - j, i - j, i + j]) / 2
        return {"closed": transitions(t, on, stop),
                "overlap_ms": (t[1:][np.diff(overlap)] * 1e3).tolist(),
                "minimum_norm_error_A": float(np.max(abs(s[1::2, overlap] - expected)))}
    if case == "pfc":
        gate = s[4:10].astype(bool)
        result = {"gate": transitions(t, gate, stop)}
        if s.shape[0] == 16:
            result["closed"] = transitions(t, gate | s[10:16].astype(bool), stop)
        return result
    gate, diode, body = s[1:4].astype(bool)
    return {"gate": transitions(t, gate[None, :], stop),
            "closed": transitions(t, np.array([diode, gate | body]), stop)}


def litzsim_events(path, stop):
    times = []
    modes = []
    gates = []
    for line in path.read_text(encoding="utf-8").splitlines():
        time, *devices = line.split(",")
        state = {name: (int(gate), int(mode))
                 for name, gate, mode in (field.split(":") for field in devices)}
        times.append(float(time))
        gates.append([gate for name, (gate, _) in state.items() if name.startswith("Q")])
        modes.append([mode for name, (_, mode) in state.items() if name.startswith(("D", "Q"))])
    times = np.array(times)
    result = {"closed": transitions(times, np.array(modes).T, stop)}
    if gates[0]:
        result["gate"] = transitions(times, np.array(gates).T, stop)
    return result


def summarize(case, work):
    source = json.loads(CASES[case].read_text(encoding="utf-8"))
    config = source["simulation"]
    stop = config["stopTime_s"]
    step = config.get("outputStep_s", config["timeStep_s"])
    grid = np.arange(round(stop / step) + 1) * step
    grid[-1] = stop
    output = {}
    numbers = {}
    for method in ("dopri", "discrete", "be", "trap"):
        stem = work / f"{case}-{method}"
        timing = stem.with_suffix(".json")
        if not timing.is_file():
            continue
        output[method] = result = json.loads(timing.read_text(encoding="utf-8"))
        measured_be = work / f"{case}-be_solve.json"
        if method == "be" and measured_be.is_file():
            measured = json.loads(measured_be.read_text(encoding="utf-8"))
            result["median_solve_s"] = measured.get("median_solve_s")
        if method in ("dopri", "discrete"):
            if not stem.with_suffix(".npz").is_file():
                continue
            with np.load(stem.with_suffix(".npz")) as data:
                np.testing.assert_allclose(data["time"], grid, rtol=0, atol=1e-14)
                values = data["values"]
            if case == "bridge_rl":
                result["branch_A_at_10ms"] = values[1::2, np.argmin(abs(grid - .01))].tolist()
            native = work / (stem.name + "-native.npz")
            if native.is_file():
                with np.load(native) as data:
                    result["events"] = plecs_events(case, data, stop)
        else:
            trace = stem.with_suffix(".trace")
            if trace.is_file():
                result["events"] = litzsim_events(trace, stop)
            path = work / (stem.name + "-1.wave")
            if not path.is_file():
                continue
            wave = right_grid(read_wave(path), grid)
            names = ("Cdc_V", "L1_A", "L2_A", "Iref_out") if case == "pfc" else ("VC_V",)
            values = np.array([wave[name] for name in names])
        numbers[method] = electrical_metrics(case, grid, values)
        result["metrics"] = numbers[method].tolist()
    if "dopri" in numbers:
        reference = numbers["dopri"]
        for method, metrics in numbers.items():
            if method != "dopri":
                output[method]["delta_percent"] = (100 * (metrics - reference) / abs(reference)).tolist()
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("cases", choices=CASES, nargs="+")
    args = parser.parse_args()
    print(json.dumps({case: summarize(case, args.work) for case in args.cases}, indent=2))


if __name__ == "__main__":
    main()
