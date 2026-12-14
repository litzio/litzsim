"""Summarize the saved sweeps and redraw the figure next to this script."""
import json
from pathlib import Path
import re

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np

from sweep import CASES, ROOT, frequencies

DATA = ROOT / "tmp/ac-sweep"


def buck(f):
    s = 2j * np.pi * f
    vin, load, inductance, cap, esr = 12, 2.5, 100e-6, 220e-6, 0
    h = vin * (1 + s*cap*esr) / (1 + s*(inductance/load + cap*esr)
                                 + s*s*inductance*cap*(1 + esr/load))
    return np.array([20*np.log10(abs(h)), np.angle(h, deg=True)])


def psim(kind, f, independent=False):
    folder = DATA / ("psim-" + ("independent" if independent else kind))
    graph = json.loads((folder / "graph.json").read_text())
    if not np.allclose(f, graph["Frequency"], rtol=1e-7):
        raise ValueError("different frequency grids")
    messages = (folder / "cmd.log").read_text(errors="replace")
    warned = sorted({np.argmin(abs(f - float(hz))) for hz in re.findall(r"Frequency = ([\d.]+)", messages)})
    print("PSIM warnings (Hz)", f[warned])
    return np.array([graph[f"{col}({kind.title()})"] for col in ("amp", "phase")]), warned


def crossover(f, values):
    db, phase = values
    i = np.flatnonzero((db[:-1] >= 0) & (db[1:] < 0))[0]
    weight = db[i] / (db[i] - db[i+1])
    print("first crossing (Hz), margin (deg)", f[i]*(f[i+1]/f[i])**weight,
          180 + phase[i] + weight*(phase[i+1] - phase[i]))


def panel(kind, axes, title):
    f = np.array(frequencies(kind))
    rows = [json.loads(line) for line in (DATA / kind / "results.jsonl").read_text().splitlines()]
    if [r["hz"] for r in rows] != f.tolist():
        raise ValueError("incomplete sweep")
    seconds = sum(r["seconds"] for r in rows)
    duration = sum(r["stop"] for r in rows)
    saving = seconds * (len(f)-1) * CASES[kind][5] / duration
    print(kind, len(f), "CLI, total, estimated saving (s)", seconds,
          sum(r["total"] for r in rows), saving)
    if kind == "plant":
        extra = (DATA / "sensitivity/results.jsonl").read_text().splitlines()
        print("sensitivity: Hz, peak, cycles, dB, deg")
        for r in rows + [json.loads(line) for line in extra]:
            if r["hz"] in (1000, 10000):
                print(r["hz"], r["peak"], r["cycles"], *r["response"])
    y = np.array([r["response"] for r in rows]).T
    band = f <= CASES[kind][3]/10
    if kind != "plant":
        crossover(f, y)
    refs = {}
    if kind == "plant":
        refs["CCM"] = buck(f)
    warned = []
    if kind != "clllc":
        refs["PSIM"], warned = psim(kind, f, independent=kind == "loop")
        if kind == "loop":
            crossover(f, refs["PSIM"])
            refs["PSIM continuous"], _ = psim(kind, f)
    for name, ref in refs.items():
        delta = abs(y - ref)
        delta[1] = abs((delta[1]+180) % 360 - 180)
        print(name, "max in band (dB, deg)", np.max(delta[:, band], axis=1),
              "outside at (Hz)", f[band & ((delta[0] > 1) | (delta[1] > 5))])
    for line in zip(f, *y, *(series for ref in refs.values() for series in ref)):
        print(" ".join(f"{x:.3f}" for x in line))
    axes[0].set_title(title, fontsize=12, fontweight="bold", pad=10)
    for i, ax in enumerate(axes):
        def display(v):
            return np.unwrap(v, period=360) if i else v
        ax.axvspan(CASES[kind][3]/10, f[-1]*1.12, color="#f0f2f6")
        ax.axhline(-180 if i else 0, color="#91a1b5", lw=1)
        if "CCM" in refs:
            dense = np.geomspace(f[0], f[-1], 500)
            ax.plot(dense, display(buck(dense)[i]), "--", color="#43826b", label="CCM")
        ax.semilogx(f, display(y[i]), ".-", lw=1.6, color="#1856ab", label="LitzSim")
        if "PSIM" in refs:
            v = display(refs["PSIM"][i])
            ax.plot(f, v, "o", ms=5, mfc="none", color="#d66621", label="PSIM")
            ax.plot(f[warned], v[warned], "x", ms=7, color="#bd223a", label="PSIM warning")
        ax.set_xlim(90, f[-1]*1.12)
        ax.spines[["top", "right"]].set_visible(False)
        ax.grid(color="#52647a", alpha=.15)
    axes[1].set_xlabel("Frequency (Hz)")


if __name__ == "__main__":
    fig, axes = plt.subplots(2, 3, figsize=(11.6, 5.6), sharex="col")
    for i, (kind, title) in enumerate(zip(CASES, ["Buck · duty to output", "Buck · loop", "CLLLC · loop"])):
        panel(kind, axes[:, i], title)
    axes[0, 0].set_ylabel("Gain (dB)")
    axes[1, 0].set_ylabel("Phase (°)")
    fig.legend(*axes[0, 0].get_legend_handles_labels(), loc="upper center", ncol=4, frameon=False)
    fig.tight_layout(rect=[0, 0, 1, .94])
    fig.savefig(Path(__file__).with_name("response.png"), dpi=125)
