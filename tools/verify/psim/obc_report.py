"""Measure matched OBC PSIM runs and isolate gate timing from held commands."""

import argparse
import json
from pathlib import Path

import numpy as np
from boost_427 import INSTALL, load_api
from obc_physics import DC, PERIOD, RON, initial_state, intervals, systems
from sampler_read_time import read_psim
from scipy.linalg import expm


def replay(data, battery):
    # Reuse only the power stage. The PSIM trace already contains PI feedback.
    matrices = systems(battery, False)
    time = data["Time"]
    a, c, e, g = (data["G" + key] for key in "ACEG")
    switches = (
        np.flatnonzero(
            (np.diff(a) != 0)
            | (np.diff(c) != 0)
            | (np.diff(e) != 0)
            | (np.diff(g) != 0)
        )
        + 1
    )
    boundaries = np.r_[0, time[switches], 0.04]
    indices = np.r_[0, switches]
    recorded = zip(
        boundaries[:-1], boundaries[1:], (e - g)[indices], (a - c)[indices], strict=True
    )

    def commanded():
        starts = np.r_[0, np.flatnonzero(np.diff(a) > 0.5) + 1]
        starts = starts[time[starts] < 0.04 - 1e-13]
        if len(starts) != 4800:
            raise ValueError("Expected 4800 PWM periods")
        for cycle, index in enumerate(starts):
            width = data["Vwidth"][index] / 360
            shift = data["Vshift"][index] / 360
            polarity = 1 if cycle % 2400 < 1200 else -1
            for left, right, primary, secondary in intervals(width, shift, polarity):
                yield (
                    (cycle + left) * PERIOD,
                    (cycle + right) * PERIOD,
                    primary,
                    secondary,
                )

    def peak(spans):
        state = initial_state(battery)
        maximum = 0.0
        for start, end, primary, secondary in spans:
            matrix, _ = matrices[primary, secondary]
            state = expm(matrix * (end - start)) @ state
            if end >= 0.02:
                maximum = max(maximum, abs(state[3]))
        return maximum

    return {"gate_peak_A": peak(recorded), "angle_peak_A": peak(commanded())}


def measure(data, case, battery):
    dc = case in DC
    start, end = (0.00175, 0.002) if dc else (0.02, 0.04)
    time = data["Time"]
    if abs(time[-1] - end) > 1e-12:
        raise ValueError("Unexpected stop time")
    window = time >= start - 1e-13

    def mean(signal):
        return np.trapezoid(signal[window], time[window]) / (end - start)

    series = data["I(Ls)"]
    stats = {
        "Ls_mean_A": mean(series),
        "Ls_rms_A": np.sqrt(mean(series**2)),
        "Ls_peak_A": max(abs(series[window])),
        "Ls_pp_A": np.ptp(series[window]),
    }
    loss = RON * mean(series**2)
    if dc:
        source, battery, _ = DC[case]
        stats["input_A"] = mean(data["Iin"])
        power = source * stats["input_A"]
        if "Iout" not in data:
            return stats
        output = battery * mean(data["Iout"])
    else:
        grid, charge, voltage = data["CSg"], data["I(Lo)"], data["Vac"]
        power = mean(grid * voltage)
        output = battery * mean(charge)
        loss += 0.1 * mean(charge**2) + 3.6 * mean(data["I(Cd)"] ** 2)
        loss += 1e-6 * sum(mean(data[f"I({name})"] ** 2) for name in ("Cf", "Cd", "C2"))
        stats.update(
            grid_rms_A=np.sqrt(mean(grid**2)),
            grid_peak_A=max(abs(grid[window])),
            pf=power / np.sqrt(mean(grid**2) * mean(voltage**2)),
            Lo_mean_A=mean(charge),
            Lo_max_A=max(charge[window]),
        )
    stats.update(input_W=power, output_W=output, loss_W=loss)
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("graph", type=Path, help="Unrenamed .smv from build_obc.py")
    parser.add_argument("--install", type=Path, default=INSTALL)
    parser.add_argument(
        "--replay", action="store_true", help="AC gate and command peaks"
    )
    args = parser.parse_args()
    case, value, *_ = args.graph.stem.split("-")
    battery = DC[case][1] if case in DC else int(value)
    api = load_api(args.install.resolve())
    data = {
        key: np.asarray(values)
        for key, values in read_psim(api, args.graph.resolve()).items()
    }
    result = measure(data, case, battery)
    if args.replay and case not in DC:
        result.update(replay(data, battery))
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
