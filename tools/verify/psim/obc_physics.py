"""Independent piecewise solutions for docs/reviews/obc-single-stage-psim.md."""

import argparse
import itertools
import json
import math
from pathlib import Path

import numpy as np
from scipy.linalg import expm

PERIOD = 1 / 120000
LS = 13e-6
RON = 0.06  # Four primary and two secondary conducting MOSFETs.
DC = {
    "A": (250, 400, (0, 128.343, -64.744, 97.403)),
    "Ap": (-250, 400, (0, 128.343, -64.744, 97.403)),
    "B": (325.27, 370, (0, 161.001, -40.107, 138.083)),
}


def dc_solution(case):
    """Fix the initial current by solving the affine one-period map."""
    source, battery, angles = DC[case]
    phases = np.array(angles)
    if source < 0:
        phases[2:] += 180
    edges = sorted({0, 360, *(phases % 360), *((phases + 180) % 360)})
    spans = []
    for start, end in itertools.pairwise(edges):
        c, d, a, b = (((start + end) / 2 - phases) % 360 < 180).astype(int)
        spans.append(((end - start) * PERIOD / 360, a - b, c - d))
    nodes, weights = np.polynomial.legendre.leggauss(8)
    tau = LS / RON

    def period(current):
        moments = np.zeros(4)
        peaks = []
        for duration, primary, secondary in spans:
            peaks.append(current)
            asymptote = (primary * source - secondary * battery) / RON
            samples = current + (current - asymptote) * np.expm1(
                -(nodes + 1) * duration / (2 * tau)
            )
            moments += (
                np.array([primary * samples, secondary * samples, samples, samples**2])
                @ weights
                * duration
                / (2 * PERIOD)
            )
            current += (current - asymptote) * math.expm1(-duration / tau)
        return current, moments, peaks

    initial = period(0)[0] / (-math.expm1(-PERIOD / tau))
    _, (input_mean, output_mean, mean, square), peaks = period(initial)
    return {
        "input_A": input_mean,
        "Ls_mean_A": mean,
        "Ls_rms_A": math.sqrt(square),
        "Ls_peak_A": max(map(abs, peaks)),
        "Ls_pp_A": np.ptp(peaks),
        "tau_us": tau * 1e6,
        "input_W": input_mean * source,
        "output_W": output_mean * battery,
        "loss_W": square * RON,
    }


def systems(battery, closed):
    """Linear state matrices indexed by primary and secondary bridge polarity."""
    # Unit rows select currents, capacitor voltages, grid oscillator, DC and PI state.
    grid, cf, cd, series, c2, charge, sine, cosine, one, _ = np.eye(10)
    esr = 1e-6
    voltage = 230 * math.sqrt(2) * sine
    omega = 100 * math.pi
    integrator = (500 if closed else 0) * (16 * math.sqrt(2) * sine - grid)
    matrices = {}
    for a in (-1, 1):
        for b in (-1, 0, 1):
            damp = (cf + esr * (grid - a * series) - cd) / (3.6 + 2 * esr)
            feed = grid - a * series - damp
            out = b * series - charge
            bus = cf + esr * feed
            link = c2 + esr * out
            matrix = np.array(
                [
                    (voltage - bus) / 100e-6,
                    feed / 6.6e-6,
                    damp / 13.2e-6,
                    (a * bus - b * link - RON * series) / LS,
                    out / 10.5e-6,
                    (link - battery * one - 0.1 * charge) / 10e-6,
                    omega * cosine,
                    -omega * sine,
                    0 * one,
                    integrator,
                ]
            )
            sensors = np.array(
                [grid, series, charge, voltage, damp, feed, out, bus, link]
            )
            matrices[a, b] = matrix, sensors
    return matrices


def intervals(width, shift, polarity):
    """Switch at commanded fractions of a cycle, without a time grid."""
    edges = sorted({0, 0.5, 1, width, 0.5 + width, shift, shift + 0.5})
    for left, right in itertools.pairwise(edges):
        mid = (left + right) / 2
        a = -polarity if shift <= mid < shift + 0.5 else polarity
        b = int(mid < 0.5) - int(width <= mid < width + 0.5)
        yield left, right, a, b


def command(state, bus, battery, polarity, closed):
    ratio = min(1, abs(bus) / battery)
    gain = 2 * math.pi * LS * 16 / (PERIOD * 230)
    phi = gain
    if gain > (1 - ratio) * math.pi / 2:
        phi = (
            math.pi
            / 2
            * (1 - math.sqrt(max(0, 1 - 4 * gain * ratio / math.pi - (1 - ratio) ** 2)))
        )
    if closed:
        error = (16 * math.sqrt(2) * state[6] - state[0]) * polarity
        phi += math.radians(0.2 * error + state[9])
    return ratio / 2, (1 + ratio) / 4 - min(80 / 360, max(0, phi / (2 * math.pi)))


def initial_state(battery):
    return np.array([0.0, 0, 0, 0, battery, 0, 0, 1, 1, 0])


def ac_solution(battery, closed, steps, trace):
    matrices = systems(battery, closed)
    state = initial_state(battery)
    bus = 0
    moments = np.zeros(10)
    peaks = np.zeros(3)
    low = high = 0
    rows = []
    weights = np.array([1] + [4 if n % 2 else 2 for n in range(1, steps)] + [1]) / (
        3 * steps
    )
    for cycle in range(4800):
        polarity = 1 if cycle % 2400 < 1200 else -1
        width, shift = command(state, bus, battery, polarity, closed)
        for left, right, a, b in intervals(width, shift, polarity):
            matrix, sensors = matrices[a, b]
            matrix = matrix.copy()
            matrix[-1] *= polarity
            duration = (right - left) * PERIOD
            # Sample the preceding topology's bus voltage at the next latch.
            if cycle < 2400:
                state = expm(matrix * duration) @ state
                bus = sensors[7] @ state
                continue
            advance = expm(matrix * (duration / steps))
            samples = [state]
            for _ in range(steps):
                samples.append(advance @ samples[-1])
            state = samples[-1]
            values = np.array(samples).T
            grid, series, charge, v, damp, feed, out, u, w = sensors @ values
            bus = u[-1]
            if (
                closed
                and np.max(
                    abs(
                        0.2 * (16 * math.sqrt(2) * values[6] - grid) * polarity
                        + values[9]
                    )
                )
                >= 15
            ):
                raise ValueError("PI saturation outside the linear reference model")
            peaks = np.maximum(peaks, np.max(np.abs([grid, series, charge]), axis=1))
            low = min(low, series.min())
            high = max(high, series.max())
            moments += (
                duration
                / 0.02
                * (
                    np.array(
                        [
                            grid**2,
                            series**2,
                            charge,
                            charge**2,
                            grid * v,
                            damp**2,
                            feed**2,
                            out**2,
                            v**2,
                            series,
                        ]
                    )
                    @ weights
                )
            )
            if trace:
                times = (cycle + np.linspace(left, right, steps + 1)) * PERIOD
                rows.append(
                    np.array(
                        [
                            times,
                            grid,
                            series,
                            charge,
                            a * u - 0.04 * series,
                            b * w + 0.02 * series,
                        ]
                    )
                )
    if trace:
        np.savez(
            trace,
            **dict(
                zip(
                    ["Time", "CSg", "Ls", "Lo", "VMab", "VMcd"],
                    np.hstack(rows),
                    strict=True,
                )
            ),
        )
    grid2, series2, mean, charge2, power, damp2, feed2, out2, v2, dc = moments
    loss = RON * series2 + 0.1 * charge2 + 3.6 * damp2 + 1e-6 * (feed2 + damp2 + out2)
    return {
        "grid_rms_A": math.sqrt(grid2),
        "grid_peak_A": peaks[0],
        "pf": power / math.sqrt(grid2 * v2),
        "Ls_mean_A": dc,
        "Ls_rms_A": math.sqrt(series2),
        "Ls_peak_A": peaks[1],
        "Ls_pp_A": high - low,
        "Lo_mean_A": mean,
        "Lo_max_A": peaks[2],
        "input_W": power,
        "output_W": battery * mean,
        "loss_W": loss,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", choices=[*DC, "open", "pi"])
    parser.add_argument("--battery", type=int, choices=[370, 400, 470], default=400)
    parser.add_argument("--steps", type=int, choices=[16, 32], default=32)
    parser.add_argument(
        "--trace", type=Path, help="AC samples for waveform comparison (.npz)"
    )
    args = parser.parse_args()
    if args.case in DC:
        result = dc_solution(args.case)
    else:
        result = ac_solution(args.battery, args.case == "pi", args.steps, args.trace)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
