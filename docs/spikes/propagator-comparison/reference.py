"""Fixtures and independent references for #256."""
import argparse
import copy
import json
from math import cos, exp, pi, sin, sqrt
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from uuid import uuid4

import numpy as np
from scipy.integrate import solve_ivp
from scipy.optimize import brentq

SPIKES = Path(__file__).resolve().parent
ROOT = SPIKES.parents[2]
sys.path.insert(0, str(ROOT / "docs/reviews/plecs"))
from run_comparison import HERE, rpc, save_plecs_data

CASES = {"pfc": (1e-6, .14), "slr": (1e-5, .024),
         "half50": (2e-5, .06), "half0": (2e-5, .06)}
FACTORS = (1, 2, 4)


def grid_for(case):
    h, stop = CASES[case]
    grid = np.arange(round(stop / (4*h)) + 1) * (4*h)
    grid[-1] = stop
    return grid


def load_example(name):
    return json.loads((ROOT / "examples" / f"{name}.litzsim").read_text(encoding="utf-8"))


def fixtures(work):
    bridge = load_example("diode-bridge")
    rlc = load_example("rlc")
    parts = {name: rlc["parts"][name] for name in ("V1", "L1", "C1", "R1", "GND")}
    parts.update({name: bridge["parts"][name] for name in ("D1", "D2", "D3", "D4")})
    parts["L1"]["record"] = {"current": True}
    parts["C1"]["record"] = {"voltage": True}
    parts["R1"]["record"] = {"voltage": True}
    layout = rlc["layout"] | bridge["layout"]
    layout.pop("VC")
    slr = {"version": 5, "layout": {name: layout[name] for name in parts},
           "parts": parts, "nets": {
        "input": ["V1.p", "L1.p"],
        "tank": ["L1.n", "C1.p"],
        "acPlus": ["C1.n", "D1.a", "D4.k"],
        "acMinus": ["GND.ref", "V1.n", "D2.a", "D3.k"],
        "dcPlus": ["R1.p", "D1.k", "D2.k"],
        "dcMinus": ["R1.n", "D3.a", "D4.a"],
    }}
    half50 = load_example("half-wave")
    half50["parts"]["R"]["record"] = {"voltage": True}
    half0 = copy.deepcopy(half50)
    half0["parts"]["C"]["parameters"]["esr_ohm"] = 0
    for case, circuit in (("pfc", load_example("pfc")), ("slr", slr),
                          ("half50", half50), ("half0", half0)):
        h, stop = CASES[case]
        for factor in FACTORS:
            circuit["simulation"] = {"timeStep_s": h*factor, "stopTime_s": stop}
            (work / f"{case}-{factor}.litzsim").write_text(
                json.dumps(circuit, indent=2) + "\n", encoding="utf-8")


def pfc(work):
    grid = grid_for("pfc")
    stop = CASES["pfc"][1]
    basename = "litzsim_226_pfc"
    original = (HERE / f"{basename}.plecs").read_text(encoding="ascii")
    with TemporaryDirectory(dir=work) as tmp:
        name = f"litzsim_256_{uuid4().hex}"
        own_model = Path(tmp) / f"{name}.plecs"
        own_model.write_text(original.replace(f'Name "{basename}"', f'Name "{name}"', 1),
                             encoding="ascii")
        rpc("plecs.load", str(own_model))
        try:
            for label, relative, absolute, step in (
                ("fine", 1e-7, 1e-9, 2e-6), ("finer", 1e-9, 1e-11, 1e-6)
            ):
                data = rpc("plecs.simulate", name, {"SolverOpts": {
                    "Solver": "dopri", "TimeSpan": stop, "Refine": 1,
                    "OutputTimes": grid.tolist(), "OutputTimesOption": "specified",
                    "RelTol": relative, "AbsTol": absolute, "MaxStep": step,
                }})
                save_plecs_data(work / f"pfc-{label}", data, grid)
        finally:
            rpc("plecs.close", name)


def slr(grid, max_step=None):
    # The ideal bridge reflects R=1 ohm to the AC side in either polarity and
    # gives |i|R at the load. The 5 V voltage step excites the series tank.
    l, c, r, source = .001, .001, 1., 5.
    if max_step is None:
        decay = r/(2*l)
        wd = sqrt(1/(l*c) - decay**2)
        current = source/(l*wd) * np.exp(-decay*grid) * np.sin(wd*grid)
        capacitor = source*(1 - np.exp(-decay*grid) *
                              (np.cos(wd*grid) + decay/wd*np.sin(wd*grid)))
    else:
        result = solve_ivp(lambda t, y: ((source-r*y[0]-y[1])/l, y[0]/c),
                           (0, grid[-1]), [0., 0.], method="DOP853", t_eval=grid,
                           max_step=max_step, rtol=1e-11, atol=1e-12)
        if not result.success:
            raise RuntimeError(result.message)
        current, capacitor = result.y
    return np.array([capacitor, current, r*np.abs(current)])


def half(grid, esr, max_step=None):
    amplitude, w, r, c = 325., 2*pi*50, 100., .00047
    period = 2*pi/w
    def source(t):
        return amplitude*sin(w*t)
    def source_prime(t):
        return amplitude*w*cos(w*t)

    output = np.empty((2, grid.size))
    mask = np.zeros(grid.size, dtype=bool)
    turn_on, u_on = 0., 0.
    for cycle in range(round(grid[-1] / period)):
        start = cycle*period
        if max_step is None:
            if esr:
                tau = esr*c
                def particular(t):
                    return amplitude/(1+(w*tau)**2)*(sin(w*t)-w*tau*cos(w*t))
                def on(t):
                    return particular(t)+(u_on-particular(turn_on))*exp(-(t-turn_on)/tau)
            else:
                on = source
        else:
            def slope(t, y):
                return [(source(t)-y[0])/(esr*c) if esr else source_prime(t)]
            on_result = solve_ivp(slope, (turn_on, start+period/2), [u_on],
                                  method="DOP853", dense_output=True,
                                  max_step=max_step, rtol=1e-11, atol=1e-12)
            if not on_result.success:
                raise RuntimeError(on_result.message)
            def on(t):
                return on_result.sol(t)[0]

        def diode(t):
            return source(t)/r+((source(t)-on(t))/esr if esr else c*source_prime(t))
        turn_off = brentq(diode, start+period/4, start+period/2, xtol=1e-15)
        u_off = on(turn_off)
        end = min(start+period+period/4, grid[-1])
        if max_step is None:
            def off(t):
                return u_off*exp(-(t-turn_off)/((r+esr)*c))
        else:
            off_result = solve_ivp(lambda t, y: [-y[0]/((r+esr)*c)],
                                   (turn_off, end), [u_off],
                                   method="DOP853", dense_output=True,
                                   max_step=max_step, rtol=1e-11, atol=1e-12)
            if not off_result.success:
                raise RuntimeError(off_result.message)
            def off(t):
                return off_result.sol(t)[0]

        on_ix = (grid >= turn_on) & (grid < turn_off)
        output[:, on_ix] = [[source(t) for t in grid[on_ix]], [diode(t) for t in grid[on_ix]]]
        mask |= on_ix
        next_on = (brentq(lambda t: source(t)-off(t)*r/(r+esr), start+period, end,
                          xtol=1e-15) if end > start+period else np.inf)
        off_ix = (grid >= turn_off) & (grid < next_on)
        output[0, off_ix] = [off(t)*r/(r+esr) for t in grid[off_ix]]
        output[1, off_ix] = 0.
        mask |= off_ix
        if np.isfinite(next_on):
            u_on, turn_on = off(next_on), next_on
    assert mask.all() and np.isfinite(output).all()
    return output


def local_references(work):
    for case in ("slr", "half50", "half0"):
        grid = grid_for(case)
        h, _ = CASES[case]
        for label, step in (("exact", None), ("fine", h/8), ("finer", h/16)):
            values = slr(grid, step) if case == "slr" else half(
                grid, .05 if case == "half50" else 0., step)
            np.savez_compressed(work / f"{case}-{label}.npz", time=grid, values=values)


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("work", type=Path)
    args.add_argument("action", choices=("fixtures", "pfc", "local"))
    opts = args.parse_args()
    opts.work.mkdir(parents=True, exist_ok=True)
    {"fixtures": fixtures, "local": local_references, "pfc": pfc}[opts.action](opts.work.resolve())
