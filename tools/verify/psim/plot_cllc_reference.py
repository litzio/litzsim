"""Summarize and plot the recorded CLLC comparison from cllc_reference.py."""

import argparse
import json
from pathlib import Path
import struct

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np

from boost_427 import INSTALL, load_api
from cllc_reference import CASES


STEADY = {
    "Tank current (A)": ("I(Ls1)", "Ls1_A"),
    "Primary winding current (A)": ("i_pri", "Pri_A"),
    "Rectifier output current (A)": ("i_sec", "Sec_A"),
    "Inverter voltage (V)": ("v_inv", "Inv_V"),
    "Output voltage (V)": ("Vo", "Vo_V"),
}
STARTUP = {
    "Frequency command (kHz)": ("f_sw", "Frequency_out"),
    "Filtered charging current (A)": ("I_avg", "Filtered_out"),
    "Current reference (A)": ("I_ref_A", "Reference_out"),
}
WINDOWS = {"open": (.0028, .003), "current": (.038, .04)}


def read_psim(psim, path):
    result = psim.PsimReadGraphFile(str(path))
    if not result.Result:
        raise RuntimeError(result.ErrorMessage)
    wave = {channel.Name: np.array(channel.Values[:channel.Rows]) for channel in result.Graph}
    wave["time"] = wave.pop("Time")
    return wave


def read_litzsim(path):
    with path.open("rb") as src:
        tag, rows, length = struct.unpack("<8sQI", src.read(20))
        if tag != b"LITZWV02":
            raise ValueError("Unexpected LitzSim waveform format")
        names = [channel["name"] for channel in json.loads(src.read(length))]
    samples = np.memmap(path, dtype="<f8", offset=20+length, mode="r",
                        shape=(rows, len(names)))
    return dict(zip(names, samples.T, strict=True))


def window(time, values, start, end):
    # Retain both sides of a repeated timestamp inside the interval. At
    # its boundaries use the inside limit. Interpolate only when needed.
    i = np.searchsorted(time, start, side="right")
    j = np.searchsorted(time, end, side="left")
    first = np.interp(start, time[i-1:i+1], values[i-1:i+1])
    last = np.interp(end, time[j-1:j+1], values[j-1:j+1])
    return np.r_[start, time[i:j], end], np.r_[first, values[i:j], last]


def metrics(time, values, interval):
    t, y = window(time, values, *interval)
    duration = t[-1] - t[0]
    return dict(mean=float(np.trapezoid(y, t) / duration),
                rms=float(np.sqrt(np.trapezoid(y*y, t) / duration)),
                peak=float(np.max(np.abs(y))), ripple=float(np.ptp(y)))


def differences(psim, litzsim):
    return {
        metric: {
            "absolute": litzsim[metric] - value,
            "relativePercent": (None if abs(value) < 1e-9 or
                                (metric == "mean" and abs(value) < .01*psim["rms"])
                                else 100*(litzsim[metric] - value)/abs(value)),
        }
        for metric, value in psim.items()
    }


def plot(work, name, p, l, channels, bounds, *, startup=False):
    fig, axes = plt.subplots(len(channels), 1, figsize=(9.6, 1.53*len(channels)+.48),
                             sharex=True, layout="constrained")
    factor = 1e3 if startup else 1e6
    for axis, (label, keys) in zip(axes, channels.items(), strict=True):
        ys = []
        for wave, key, engine, color, style in (
            (p, keys[0], "PSIM 2026.1", "#333333", "-"),
            (l, keys[1], "LitzSim", "#1770a8", "--"),
        ):
            index = (wave["time"] >= bounds[0]) & (wave["time"] <= bounds[1])
            t, y = wave["time"][index], wave[key][index]
            if startup:
                # 2 us display stride for the smooth startup channels.
                stride = max(1, round(2e-6/np.median(np.diff(t))))
                keep = np.r_[np.arange(0, len(t)-1, stride), len(t)-1]
                t, y = t[keep], y[keep]
            y = y/1000 if label.endswith("(kHz)") else y
            axis.plot(t * factor, y, style, color=color, linewidth=1.05, label=engine)
            ys.append(y)
        if np.ptp(np.concatenate(ys)) < 1e-8:
            center = float(np.mean(ys[0]))
            axis.set_ylim(center-.01, center+.01)
            axis.ticklabel_format(useOffset=False)
        axis.set_ylabel(label.replace(" current", "\ncurrent")
                        .replace(" voltage", "\nvoltage").replace(" command", "\ncommand"),
                        fontsize=9)
        axis.set_xlim(*(np.array(bounds)*factor))
        axis.grid(alpha=.24)
    axes[0].legend(loc="upper right", ncols=2, fontsize=8)
    axes[-1].set_xlabel("Time (ms)" if startup else "Time (µs)")
    fig.savefig(work / f"cllc-reference-{name}.png", dpi=160)
    plt.close(fig)


def summarize(psim, work, name):
    folder = work / CASES[name].with_suffix("")
    start, end = WINDOWS[name]
    endpoints = {}
    for index in range(1, 4):
        p = read_psim(psim, folder / f"psim-{index}.smv")
        l = read_litzsim(folder / f"litzsim-{index}.litzwave")
        for engine, wave in (("psim", p), ("litzsim", l)):
            time = wave["time"]
            # Fixed-step PSIM records its last print-grid point. Permit one
            # simulation step of roundoff, but reject a truncated waveform.
            if abs(time[-1]-end) > 1.01e-8 or np.any(np.diff(time) < 0):
                raise ValueError(f"{engine} {name} pass {index} has unexpected time data")
            endpoints[f"{engine}-{index}"] = float(time[-1])

    channels = dict(STEADY)
    if name == "current":
        channels["Rectifier output current (A)"] = ("I_charge", "Charge_out")
    report = dict(windowSeconds=[start, end], waveformEndSeconds=endpoints, signals={})
    for label, (pk, lk) in channels.items():
        a = metrics(p["time"], p[pk], (start, end))
        b = metrics(l["time"], l[lk], (start, end))
        report["signals"][label] = dict(psim=a, litzsim=b, difference=differences(a, b))
    plot(work, name+"-steady", p, l, channels, (end-35e-6, end))
    if name == "current":
        plot(work, "current-startup", p, l, STARTUP, (0, end), startup=True)
        report["startup"] = {}
        common = np.arange(200e-9, end+.1e-9, 200e-9)
        for label, (pk, lk) in STARTUP.items():
            a = np.interp(common, p["time"], p[pk])
            b = np.interp(common, l["time"], l[lk])
            report["startup"][label] = dict(
                rmse=float(np.sqrt(np.mean((a-b)**2))),
                maxAbs=float(np.max(np.abs(a-b))),
                checkpoints={
                    str(t): [float(np.interp(t, p["time"], p[pk])),
                             float(np.interp(t, l["time"], l[lk]))]
                    for t in (0, .006, .022, .04)
                },
            )
        f_psim = np.interp(common, p["time"], p["f_sw"])
        f_litzsim = np.interp(common, l["time"], l["Frequency_out"])
        p_edges = p["time"][1:][np.diff(p["S1"]) > .5]
        l_edges = l["time"][1:][np.diff(l["Gate_out"]) > .5]
        report["switchingPhase"] = dict(
            integratedCommandDifferenceCycles=float(np.trapezoid(f_litzsim-f_psim, common)),
            lastTenRisingEdgeDelta_s=(l_edges[-10:]-p_edges[-10:]).tolist(),
        )
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="directory kept by cllc_reference.py --work-dir")
    parser.add_argument("--install", type=Path, default=INSTALL)
    args = parser.parse_args()
    psim = load_api(args.install)
    timings = json.loads((args.work / "timings.json").read_text(encoding="utf-8"))
    report = {name: summarize(psim, args.work, name) for name in timings["cases"]}
    (args.work / "metrics.json").write_text(json.dumps(report, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
