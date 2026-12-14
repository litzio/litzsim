"""Measure the OBC examples with a Release CLI and NumPy 2. Run from the repo root."""

import argparse
import json
from pathlib import Path
import shutil
import struct
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter

import numpy as np


def command(cli, *args):
    result = subprocess.run([cli, *args], stdout=subprocess.PIPE, check=True)
    reply = json.loads(result.stdout)
    if not reply["ok"]:
        raise RuntimeError(reply)
    return reply


def measure(cli, work, name, long=False):
    source = Path("examples") / f"{name}.litzsim"
    if long:
        path = work / source.name
        shutil.copyfile(source, path)
        source = path
        ops = work / "settings.json"
        ops.write_text(json.dumps([
            dict(op="setSimulation", key="stopTime_s", value=0.18),
            dict(op="setSimulation", key="outputStep_s", value=1e-6),
        ]), encoding="utf-8")
        rev = command(cli, "inspect", path, "--json", "--only", "revision")["revision"]
        command(cli, "apply", path, "--expect", rev, "--ops", ops, "--only", "receipt")
    dest = work / (name + ("-long" if long else "") + ".litzwave")
    start = perf_counter()
    result = command(cli, "run", source, dest)
    print(dest.stem, f"{perf_counter()-start:.4f} s", result["warnings"], flush=True)
    with dest.open("rb") as stream:
        magic, rows, size = struct.unpack("<8sQI", stream.read(20))
        if magic != b"LITZWV02":
            raise ValueError(magic)
        names = [c["name"] for c in json.loads(stream.read(size))]
        data = np.fromfile(stream, "<f8").reshape(rows, len(names))
    if data[-1, 0] != json.loads(source.read_bytes())["simulation"]["stopTime_s"]:
        raise ValueError(f"Incomplete {name}")
    # Keep both limits for integration, including transitions on the output grid.
    return dict(zip(names, data.T))


def line(w):
    t = w["time"]
    v = w["Link_V"]
    i = w["X1/Line_out"]
    print(f"  Link range {v.min():.5f}..{v.max():.5f} V")
    print("  start_ms  Vdc_V  Ipk_A  angle_deg  PF  battery_A")
    for ms in range(0, 180, 20):
        keep = (t >= ms/1000 - 1e-12) & (t <= (ms+20)/1000 + 1e-12)
        theta = 100*np.pi*t[keep]
        current = i[keep]

        def avg(y):
            return np.trapezoid(y, t[keep]) / .02

        d = 2*avg(current*np.sin(theta))
        q = 2*avg(current*np.cos(theta))
        values = [avg(v[keep]), np.hypot(d, q), np.degrees(np.arctan2(q, d)),
                  d / np.sqrt(2*avg(current**2))]
        if "Bat_A" in w:
            values.append(avg(w["Bat_A"][keep]))
        print(" ", ms, np.round(values, 6).tolist())


def step(w):
    t = w["time"]
    signal = w["X2/AVG_out" if "X2/AVG_out" in w else "X1/AVG_out"]
    for ms in [3, 4, 7]:
        keep = (t >= ms/1000 - 1e-12) & (t <= (ms+1)/1000 + 1e-12)
        values = [np.trapezoid(w[k][keep], t[keep])*1000
                  for k in ("Bat_A", "Link_V") if k in w]
        print(f"  {ms}..{ms+1} ms, battery A [link V]", np.round(values, 6).tolist())
    # A centered 100 us integral removes residual carrier ripple in the feedback.
    us = np.arange(8001)
    right = np.r_[t[1:] > t[:-1], True]
    y = np.interp(us*1e-6, t[right], signal[right])
    smooth = np.convolve(y, np.r_[.5, np.ones(99), .5]/100, "valid")
    post = smooth[4000-50:]
    crossings = [int(np.flatnonzero(post >= a)[0]) for a in (6.1, 6.5, 6.9)]
    print("  10/50/90% us", crossings, "rise", crossings[2]-crossings[0],
          "startup peak", round(signal[t < .004].max(), 5))
    return us[50:-50]/1000, smooth


def plot(path, cases):
    import matplotlib.pyplot as plt

    fig, axes = plt.subplots(2, 2, figsize=(11, 6.1), layout="constrained")
    for pair, (w, battery, system) in enumerate(cases):
        style = dict(color=["#17528a", "#db661d"][pair], lw=[1.6, 2][pair],
                     ls=["-", "--"][pair], label=["Switching", "Average / EDF"][pair])
        t = w["time"]*1000
        axes[0, 0].plot(t, w["Link_V"], **style)
        axes[0, 1].plot(t, w["X1/Line_out"], **style)
        axes[1, 0].plot(*battery, **style)
        axes[1, 1].plot(*system, **style)
    for ax, title, span in zip(axes.flat, [
            "PFC   /   DC link (V)", "PFC   /   Grid current (A)",
            "CLLC   /   Filtered current (A)", "OBC   /   Filtered current (A)"],
            [(0, 180), (160, 180), (3.5, 8), (3.5, 8)]):
        ax.set_title(title, loc="left", weight="bold")
        ax.set(xlim=span, xlabel="Time (ms)")
        ax.grid(alpha=.2)
        ax.spines[["right", "top"]].set_visible(False)
    axes[0, 0].axvline(20, color="gray", ls=":")
    axes[0, 1].legend(frameon=False, loc="upper right")
    for ax in axes[1]:
        ax.set_ylim(5.90, 7.18)
        ax.plot([3.5, 4, 4, 8], [6, 6, 7, 7], color="gray", ls=":")
    fig.savefig(path, dpi=145)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("--long", action="store_true", help="also run 180 ms OBC cases")
    parser.add_argument("--plot", type=Path, help="overlay PNG (requires Matplotlib)")
    args = parser.parse_args()
    Path("tmp").mkdir(exist_ok=True)
    with TemporaryDirectory(dir="tmp") as folder:
        cases = []
        for pfc, cllc, obc in [("switch", "switch", "switch"), ("average", "edf", "fast")]:
            def run(name, long=False):
                return measure(args.cli, Path(folder), name, long)

            w = run("pfc-dq-" + pfc)
            line(w)
            cases.append((w, step(run("cllc-" + cllc)), step(run("obc-" + obc))))
            if args.long:
                line(run("obc-" + obc, True))
        for i in (1, 2):
            t, reference = cases[0][i]
            error = cases[1][i][1] - reference
            print(["CLLC", "OBC"][i-1], "peak feedback difference from 4 ms (A)",
                  np.max(np.abs(error[t >= 4])))
        if args.plot:
            plot(args.plot, cases)


if __name__ == "__main__":
    main()
