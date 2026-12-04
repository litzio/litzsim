"""Independent continuous equations for the registered open-loop inputs."""
import math

import numpy as np
from scipy.integrate import solve_ivp


class Trajectory:
    def __init__(self, step, precision, max_step=math.inf):
        self.step = step
        self.tol = precision
        self.max_step = max_step
        self.rows = []

    def segment(self, a, b, y, rhs, output, events=()):
        for event in events:
            event.terminal = True
        sol = solve_ivp(rhs, (a, b), y, method="DOP853", rtol=self.tol,
                        atol=self.tol * .01, dense_output=True, events=events,
                        max_step=self.max_step)
        if not sol.success:
            raise RuntimeError(sol.message)
        end = sol.t[-1]
        t = np.linspace(a, end, max(2, math.ceil((end - a) / self.step) + 1))
        self.rows.append((t, *output(t, sol.sol(t))))
        hit = next((i for i, roots in enumerate(sol.t_events) if roots.size), None)
        return end, sol.y[:, -1], hit

    def output(self, channels):
        return dict(zip(("time", *channels), np.concatenate(self.rows, axis=1)))


def root(function, direction):
    function.direction = direction
    return function


def rectifier(name, stop, spacing, tol):
    if name == "bridge":
        t = np.linspace(0, stop, round(stop / spacing) + 1)
        return {"time": t, "R_V": abs(np.sin(2 * np.pi * 1000 * t))}
    tr = Trajectory(spacing, tol, 25e-6 if name == "clamp" else math.inf)
    t, y = 0., [0.]
    mode = 1 if name != "clamp" else 0
    if name == "clamp":
        def current(t, v):
            return (5 * np.sin(2 * np.pi * 1000 * t) - v) / 100 - v / 10000

        while t < stop:
            if mode:
                end, y, hit = tr.segment(
                    t, stop, [2 * mode], lambda t, y: [0.],
                    lambda t, y: (y[0], np.maximum(current(t, y[0]), 0),
                                  np.maximum(-current(t, y[0]), 0)),
                    (root(lambda t, y: current(t, y[0]) * mode, -1),))
                mode = 0
            else:
                end, y, hit = tr.segment(
                    t, stop, y, lambda t, y: [current(t, y[0]) / 1e-7],
                    lambda t, y: (y[0], np.zeros_like(t), np.zeros_like(t)),
                    (root(lambda t, y: y[0] - 2, 1), root(lambda t, y: y[0] + 2, -1)))
                if hit is not None:
                    mode = 1 if hit == 0 else -1
            if end <= t:
                raise ValueError("clamp reference did not advance")
            t = end
        return tr.output(("C_V", "D_A", "E_A"))
    omega = 2 * np.pi * 50
    cap, load = .00047, 100.
    sine = lambda t: 325 * np.sin(omega * t)
    if name == "half":
        vs = sine
        def current(t):
            return vs(t) / load + cap * 325 * omega * np.cos(omega * t)
    else:
        vs = lambda t: abs(sine(t))
    # Limit the ODE integration mesh as well as the output mesh: no missed
    # rising contact and falling extinction within a mains half period.
    for edge in np.linspace(0, stop, round(stop / .00025) + 1)[1:]:
        while t < edge - 1e-16:
            if mode and name == "half":
                end, y, hit = tr.segment(t, edge, [0.], lambda t, y: [0.],
                                           lambda t, y: (vs(t), current(t)),
                                           (root(lambda t, y: current(t), -1),))
                y = [vs(end)]
            elif mode:
                end, y, hit = tr.segment(
                    t, edge, y, lambda t, y: [((vs(t) - y[0]) / .5 - y[0] / load) / cap],
                    lambda t, y: (y[0], (vs(t) - y[0]) / .5 * np.sign(sine(t))),
                    (root(lambda t, y: vs(t) - y[0], -1),))
            else:
                end, y, hit = tr.segment(
                    t, edge, y, lambda t, y: [-y[0] / (cap * load)],
                    lambda t, y: (y[0], np.zeros_like(t)),
                    (root(lambda t, y: vs(t) - y[0], 1),))
            if hit is not None:
                mode = 1 - mode
            elif end <= t:
                raise ValueError("rectifier reference did not advance")
            t = end
    return tr.output(("C_V", "D_A") if name == "half" else ("CB_V", "IAC_A"))


def switched(name, stop, spacing, tol):
    tr = Trajectory(spacing, tol)
    n = 2 if name == "interleave" else 1
    config = {
        # Period, high duty, L, C, load, initial output, input
        "boost": (1e-5, .3, 1e-5, 1e-5, 100., 20., 12.),
        "bridgeboost": (5e-5, .5, .001, 1e-4, 200., 100., 100.),
        "sync": (1e-5, .45, 1e-5, 1e-4, 200., 5., 12.),
        "interleave": (1e-5, .3, 1e-5, 1e-4, 20., 0., 12.),
    }
    period, duty, inductance, cap, load, initial, amplitude = config[name]
    is_boost = name in ("boost", "bridgeboost")
    y = np.r_[np.zeros(n), initial]
    offsets = (.0, duty, .5, .95) if name == "sync" else (
        (.0, duty, .5, .5 + duty) if n == 2 else (.0, duty))
    boundaries = [period * (k + off) for k in range(round(stop / period)) for off in offsets]
    boundaries.append(stop)
    source = (lambda t: amplitude * abs(math.sin(2 * math.pi * 50 * t))) if name == "bridgeboost" else lambda t: amplitude
    for t, end in zip(boundaries, boundaries[1:]):
        phase = ((t + end) / 2 / period) % 1
        high = [phase < duty] + ([.5 <= phase < .5 + duty] if n == 2 else [])
        low = name == "sync" and .5 <= phase < .95
        status = ["high" if gate else "low" if low else
                  "positive" if i > 0 else "negative" if i < 0 and name == "sync"
                  else "open" for gate, i in zip(high, y)]

        def rhs(t, y):
            src, v = source(t), y[-1]
            dv = -v / load
            currents = []
            for i, mode in zip(y, status):
                if is_boost:
                    if mode == "positive":
                        dv += i
                    delta = {"high": src, "positive": src - v, "open": 0.}[mode]
                else:
                    if mode != "open":
                        dv += i
                    delta = {"high": src - v, "low": -v, "positive": -v,
                             "negative": src - v, "open": 0.}[mode]
                currents.append(delta / inductance)
            return [*currents, dv / cap]

        while t < end - 1e-17:
            if is_boost and status[0] == "open" and source(t) > y[-1]:
                status[0] = "positive"
            transitions = []
            for idx, mode in enumerate(status):
                if mode in ("positive", "negative"):
                    transitions.append((idx, "open", root(lambda t, y, k=idx: y[k],
                                                           -1 if mode == "positive" else 1)))
                elif is_boost and mode == "open":
                    transitions.append((idx, "positive", root(lambda t, y: source(t) - y[-1], 1)))
            start = t
            t, y, hit = tr.segment(t, end, y, rhs, lambda t, y: (y[-1], *y[:n]),
                                   [item[2] for item in transitions])
            if hit is not None:
                idx, status[idx], _ = transitions[hit]
                y[idx] = 0.
            elif t <= start:
                raise ValueError("switched reference did not advance")
    names = {"boost": ("VC_V", "L1_A"),
             "bridgeboost": ("CO_V", "LB_A"), "sync": ("VC_V", "L1_A"),
             "interleave": ("C_V", "L0_A", "L1_A")}
    return tr.output(names[name])
