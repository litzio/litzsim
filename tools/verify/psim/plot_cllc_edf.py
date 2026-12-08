"""Measure the CLLC EDF comparison and render overlays from saved waveforms."""

import argparse
import json
from pathlib import Path

import numpy as np

from boost_427 import INSTALL, load_api
from cllc_edf import BASE_HZ, DELTA_HZ, STEP, STOP
from plot_cllc_reference import metrics, plt, read_litzsim, read_psim


PRE = (.01165, .01199)
POST = (.01765, STOP)


def cycles(wave, current, *, gate=None):
    time, i = wave["time"], wave[current]
    charge = np.r_[0, np.cumsum(np.diff(time) * (i[1:] + i[:-1]) / 2)]
    if gate:
        edges = np.flatnonzero(np.diff(wave[gate]) > .5) + 1
        limits, integrated = time[edges], charge[edges]
    else:
        # The command accumulates exactly 1176 cycles at 12 ms. Integrate on
        # common phase boundaries to keep saved gate timestamp quantization
        # from producing unequal averaging intervals.
        after_hz = BASE_HZ + DELTA_HZ
        before = np.arange(round(STEP*BASE_HZ)) / BASE_HZ
        after = STEP + np.arange(int((STOP-STEP)*after_hz)+1) / after_hz
        limits = np.r_[before, after]
        limits = limits[(limits >= time[0]) & (limits <= time[-1])]
        integrated = np.interp(limits, time, charge)
    return limits, np.diff(integrated) / np.diff(limits)


def switching_summary(wave, limits, averages, current):
    summaries = []
    for start, end in (PRE, POST):
        keep = (limits[:-1] >= start) & (limits[1:] <= end + 1e-14)
        boundary = np.r_[limits[:-1][keep], limits[1:][keep][-1]]
        summary = metrics(wave["time"], wave[current], (boundary[0], boundary[-1]))
        summary["intervalSeconds"] = [boundary[0], boundary[-1]]
        summary["cycles"] = int(np.count_nonzero(keep))
        summary["cycleMeanSpreadA"] = float(np.ptp(averages[keep]))
        summaries.append(summary)
    before, after = summaries
    times = (limits[:-1] + limits[1:]) / 2
    change = after["mean"] - before["mean"]
    progress = (averages - before["mean"]) / change
    thresholds = {}
    for threshold in (.1, .5, .9):
        index = np.flatnonzero((times >= STEP) & (progress >= threshold))[0]
        crossing = np.interp(threshold, progress[index-1:index+1], times[index-1:index+1])
        thresholds[str(threshold)] = float(crossing - STEP)
    return dict(before=before, after=after, deltaA=change, crossingsAfterStepSeconds=thresholds,
                riseTimeSeconds=thresholds["0.9"]-thresholds["0.1"])


def section_response(timings):
    sos = np.array(timings["sections"])
    s = 1j * np.geomspace(1, 1e8, 50000)
    b, a = sos[:, :3], sos[:, 3:]
    nearest = [0, 1, 2, 3]
    # Keep the first (constant numerator) section and swap the two complex zero pairs.
    swapped = [0, 2, 1, 3]
    report = {}
    for label, pairing in (("nearest", nearest), ("swapped", swapped)):
        transfer = np.array([np.polyval(b[k], s) / np.polyval(den, s)
                             for k, den in zip(pairing, a, strict=True)])
        report[label] = {}
        for order, stages in (("forward", transfer), ("reverse", transfer[::-1])):
            report[label][order] = np.max(np.abs(np.cumprod(stages, axis=0)), axis=1).tolist()
    return report


def inverter_edges(psim, litzsim):
    t, v, g = (psim[key] for key in ("time", "v_inv", "S1"))
    edges = np.flatnonzero(np.diff(g) != 0) + 1
    overshoots = np.flatnonzero(np.abs(v) > 401)
    aligned = np.intersect1d(edges, overshoots)
    scope = litzsim["time"] >= t[0]
    return dict(psimPeakV=float(np.max(np.abs(v))),
                psimSamplesAbove401V=len(overshoots),
                psimSamplesAbove401VAtGateEdge=len(aligned),
                litzsimPeakV=float(np.max(np.abs(litzsim["Inv_V"][scope]))))


def render(work, p, l, p_cycles, l_cycles):
    fig, axes = plt.subplots(2, 2, figsize=(11, 6.2), layout="constrained")
    raw = .01796, STOP
    for label, w, color, style, (edges, average), current, edf in (
        ("PSIM 2026.1", p, "#242424", "-", p_cycles, "i_sec", "EDF_delta_A"),
        ("LitzSim", l, "#1770a8", "--", l_cycles, "Charge_out", "EDFDeltaA_out"),
    ):
        centers = (edges[:-1] + edges[1:]) / 2
        keep = centers >= p["time"][0]
        axes[0, 0].plot(centers[keep]*1e3, average[keep], style, color=color, label=label)
        t = w["time"]
        keep = (t >= raw[0]) & (t <= raw[1])
        axes[0, 1].plot(t[keep]*1e3, w[current][keep], style, color=color)
        keep = np.flatnonzero(t >= p["time"][0])[::100]
        axes[1, 0].plot(t[keep]*1e3, w[edf][keep], style, color=color)
    common = np.arange(p["time"][0], STOP, 1e-7)
    error = np.interp(common, l["time"], l["EDFDeltaA_out"]) - np.interp(
        common, p["time"], p["EDF_delta_A"])
    axes[1, 1].plot(common*1e3, error*1e3, color="#1770a8")
    labels = ("Cycle-average charging current (A)", "Charging current (A)",
              "Linear EDF current change (A)", "LitzSim − PSIM EDF (mA)")
    for axis, label in zip(axes.flat, labels, strict=True):
        axis.set_ylabel(label)
        axis.set_xlabel("Time (ms)")
        axis.grid(alpha=.25)
    for axis in (axes[0, 0], axes[1, 0], axes[1, 1]):
        axis.axvline(STEP*1e3, color="#999999", linewidth=.8)
    axes[0, 0].legend()
    fig.savefig(work / "cllc-edf-overlay.png", dpi=160)
    plt.close(fig)
    return dict(rmseA=float(np.sqrt(np.mean(error**2))), maxAbsA=float(np.max(np.abs(error))))


def render_edges(work, psim, litzsim, fine):
    fig, axes = plt.subplots(1, 2, figsize=(10.8, 3.1), layout="constrained")
    spike = psim["time"][np.argmax(np.abs(psim["v_inv"]))]
    for label, w, gate, current, voltage, style in (
        ("PSIM 2026.1", psim, "S1", "i_sec", "v_inv", "k-"),
        ("LitzSim 10 ns", litzsim, "Gate_out", "Charge_out", "Inv_V", "b--"),
        ("LitzSim 2.5 ns", fine, "Gate_out", "Charge_out", "Inv_V", "r:"),
    ):
        if w is None:
            continue
        t = w["time"]
        if w is not fine:
            keep = np.abs(t-spike) <= 55e-9
            axes[0].plot((t[keep]-spike)*1e9, w[voltage][keep], style, marker=".", label=label)
        limits, average = cycles(w, current, gate=gate)
        centers = (limits[:-1] + limits[1:]) / 2
        keep = (centers >= POST[0]) & (centers <= STOP)
        axes[1].plot(centers[keep]*1e3, average[keep], style, label=label)
    axes[0].set(xlabel="Time from PSIM edge (ns)", ylabel="Inverter voltage (V)")
    axes[1].set(xlabel="Time (ms)", ylabel="Cycle-average charging current (A)")
    for axis in axes:
        axis.legend(fontsize=8)
        axis.grid(alpha=.25)
    fig.savefig(work / "cllc-edf-edges.png", dpi=160)
    plt.close(fig)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="temporary directory printed by cllc_edf.py")
    parser.add_argument("--install", type=Path, default=INSTALL)
    args = parser.parse_args()
    psim = load_api(args.install)
    report = dict(endSeconds={})
    for index in range(1, 4):
        p = read_psim(psim, args.work / f"psim-{index}.smv")
        l = read_litzsim(args.work / f"litzsim-{index}.litzwave")
        for engine, wave in (("psim", p), ("litzsim", l)):
            t = wave["time"]
            if abs(t[-1] - STOP) > 1e-12 or np.any(np.diff(t) < 0):
                raise ValueError(f"{engine} run {index} did not save through {STOP} s")
            report["endSeconds"][f"{engine}-{index}"] = float(t[-1])

    pc = cycles(p, "i_sec")
    lc = cycles(l, "Charge_out")
    report["switching"] = {
        "psim": switching_summary(p, *pc, "i_sec"),
        "litzsim": switching_summary(l, *lc, "Charge_out"),
    }
    report["switching"]["inverterEdges"] = inverter_edges(p, l)
    for engine, wave, gate, current in (("psim", p, "S1", "i_sec"),
                                         ("litzsim", l, "Gate_out", "Charge_out")):
        measured = switching_summary(wave, *cycles(wave, current, gate=gate), current)
        report["switching"][engine]["savedGateCycleMeanSpreadA"] = measured["after"]["cycleMeanSpreadA"]
    fine_path = args.work / "litzsim-fine.litzwave"
    fine = read_litzsim(fine_path) if fine_path.is_file() else None
    if fine is not None:
        if abs(fine["time"][-1] - STOP) > 1e-12:
            raise ValueError("LitzSim 2.5 ns diagnostic did not save through 18 ms")
        report["switching"]["fine"] = switching_summary(
            fine, *cycles(fine, "Charge_out"), "Charge_out")
    render_edges(args.work, p, l, fine)
    report["edf"] = {
        "psim": metrics(p["time"], p["EDF_delta_A"], POST),
        "litzsim": metrics(l["time"], l["EDFDeltaA_out"], POST),
        "intermediatePeak": [float(np.max(np.abs(l[f"EDF{i}_out"]))) for i in range(1, 5)],
        "error": render(args.work, p, l, pc, lc),
    }
    timings = json.loads((args.work / "timings.json").read_text(encoding="utf-8"))
    report["edf"]["cumulativeFrequencyGain"] = section_response(timings)
    (args.work / "metrics.json").write_text(json.dumps(report, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
