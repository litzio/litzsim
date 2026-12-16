"""#834. From repository root: python -B tools/verify/plant_response.py [case ...]."""
import argparse
import csv
import json
from pathlib import Path
import shutil
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter

import numpy as np

from pwm_average import read, require

CLI = Path("tmp/bin/litzsim.exe").resolve()
# Example, reference clock, command, direct injection net, physical output
CASES = {
    "buck": ("buck-ac-sweep", 10000, "PI_out", "duty", "VC_V"),
    "outer": ("buck-dual-loop", 100000, "I_REF_out", "current_reference", "C1_V"),
    "inner": ("buck-dual-loop", 100000, "PI_I_out", "duty", "CS_out"),
    "clllc": ("clllc-current-loop", 90000, "PI_out", "freq", "CS_out"),
}


def cli(*args):
    p = subprocess.run([CLI, *map(str, args)], capture_output=True)
    require(not p.returncode, (p.stderr + p.stdout).decode()[:1000])
    result = json.loads(p.stdout)
    require(result["ok"], result)
    return result


def insert(doc, name, net, source, x):
    pins = doc["nets"][net]
    require(source in pins, pins)
    pins[pins.index(source)] = name + ".out"
    doc["nets"][name] = [source, name + ".in"]
    doc["parts"][name] = dict(type="acInjection", parameters={})
    doc["layout"][name] = dict(x=x, y=0)
    doc.get("routes", {}).pop(net, None)


def prepare(case, folder):
    example, _, command, net, output = CASES[case]
    path = folder / "copy.litzsim"
    shutil.copyfile(Path("examples") / (example + ".litzsim"), path)
    feedback = "INJ"
    doc = read(path)
    if case in ("outer", "inner"):
        pi = "PI_V" if case == "outer" else "PI_I"
        result = cli("tuning-map", path, "--block", pi, "--copies")
        feedback = result["selection"]["injection"]
        require(result["selection"]["role"] == case, result["selection"])
        if case == "inner":
            op = result["operatingPoint"]
            require(not op["saturated"], op)
            print("fixed current (A)", op["value"], file=sys.stderr)
        doc = result["sweep"]
    if case == "clllc":
        insert(doc, feedback, "current", "CS.out", 120)
    if output == "CS_out":
        doc["parts"]["CS"]["record"] = dict(output=True)
    insert(doc, "Direct", net, command.removesuffix("_out") + ".out", 130)
    path.write_text(json.dumps(doc), encoding="utf-8")
    return path, feedback, doc["simulation"]


def sweep(path, case, feedback, f, peak=None, wait=None):
    _, clock, _, _, output = CASES[case]
    mode = ["--inject", feedback, "--loop"] if feedback else [
        "--inject", "Direct", "--input", "Direct_out", "--output", output]
    args = ["--from-hz", f, "--to-hz", f, "--jobs", 1]
    if peak is not None:
        args.extend(["--peak", peak])
    if wait is not None:
        args.extend(["--min-settle-s", wait])
    result = cli("ac-sweep", path, *mode, *args)
    require(result["reference_Hz"] == clock, result["reference_Hz"])
    row = result["rows"][0]
    require(not row["solverWarnings"], row["solverWarnings"])
    return row, result["peak"]


def waveform(row, simulation):
    folder = Path(row["runDirectory"])
    step = read(folder / "status.json")["integrationStep"]
    require(step["applied_s"] == simulation["timeStep_s"], step)
    with (folder / "result.litzwave").open("rb") as stream:
        magic, rows, size = struct.unpack("<8sQI", stream.read(20))
        require(magic == b"LITZWV02", magic)
        names = [c["name"] for c in json.loads(stream.read(size))]
        data = np.fromfile(stream, "<f8").reshape(rows, len(names))
    require(np.isfinite(data).all(), "nonfinite")
    return dict(zip(names, data.T))


def grid(clock):
    edge = clock // 10
    sensitivity = {500 if clock == 10000 else 4000, edge, clock // 3}
    if clock == 90000:
        sensitivity.update((1000, 1600))
    points = [100, 160, 250, 320, 400, 500, 630, 800, 1000, 1600,
              2500, 3200, 4000, 5000, 6300, 8000, 10000, 16000, 25000]
    for f in sorted({x for x in points if x < clock / 3} | {edge, clock // 3}):
        yield f, 1
        if f in sensitivity:
            yield f, 0.5
            yield f, 2


def pair(path, case, feedback, f, peaks):
    loop, a = sweep(path, case, feedback, f, peaks[0])
    direct, b = sweep(path, case, None, f, peaks[1], loop["settle_s"])
    require(loop["settle_s"] == direct["settle_s"], "different windows")
    return loop, direct, (a, b)


def difference(a, b):
    ratio = a / b
    return 20 * np.log10(abs(ratio)), np.angle(ratio, deg=True)


def exceeds(diff, db=1, deg=5):
    return abs(diff[0]) > db or abs(diff[1]) > deg


def tones(wave, names, f, start, end):
    """Integrate linear segments with two Gauss points, excluding zero-width jumps."""
    t = wave["time"]
    require(t[0] <= start < end <= t[-1] and np.all(np.diff(t) >= 0), "window")
    i = np.searchsorted(t, start, side="right") - 1
    j = np.searchsorted(t, end)
    t = t[i:j+1]
    dt = np.diff(t)
    sparse = dt.max() * f >= 0.5
    # The two boundary intervals have strictly positive duration.
    left, right = (start-t[0])/dt[0], (end-t[-2])/dt[-1]
    h = np.diff(np.clip(t, start, end))
    mid = np.maximum(t[:-1], start) + h/2
    delta = 1 / np.sqrt(12)
    phase = -2j*np.pi*f
    weights = [np.exp(phase*(mid + k*h)) * h/(end-start) for k in (-delta, delta)]
    peaks = []
    for name in names:
        x = wave[name][i:j+1].copy()
        boundaries = (x[0] + left*(x[1]-x[0]), x[-2] + right*(x[-1]-x[-2]))
        x[0], x[-1] = boundaries
        x -= x[0]
        avg, slope = (x[:-1]+x[1:])/2, delta*np.diff(x)
        peaks.append(np.sum(weights[0]*(avg-slope) + weights[1]*(avg+slope)))
    # RMS after removing DC and the coherent tone from the last channel.
    dc = np.sum(avg*h)/(end-start)
    residual = np.sum(h*((avg-dc)**2 + slope**2))/(end-start) - abs(peaks[-1])**2/2
    return peaks, np.sqrt(max(0, residual)), sparse


def measure(row, sim, names, loop):
    wave = waveform(row, sim)
    f = row["frequency_Hz"]
    start = sim["stopTime_s"] + row["settle_s"]
    end = start + 8/f
    mid = (start+end)/2
    full, noise, sparse = tones(wave, names, f, start, end)
    first = tones(wave, names, f, start, mid)[0]
    last = tones(wave, names, f, mid, end)[0]

    def ratios(x):
        y, u = x[:2]
        return [-y/u, y/x[2], -x[2]/u] if loop else [y/u]

    values = ratios(full)
    halves = [difference(a, b) for a, b in zip(ratios(first), ratios(last))]
    ref = 10**(row["gain_dB"]/20) * np.exp(1j*np.deg2rad(row["phase_deg"]))
    reported = row["halfWindowDifference"]
    require(not exceeds(difference(values[0], ref), 0.001, 0.01) and
            np.allclose(np.abs(halves[0]), [reported["gain_dB"], reported["phase_deg"]],
                        atol=0.01), (ref, values, halves, reported))
    return values, halves, full, noise, sparse


def held_sine(f, clock, start, peak):
    """Component of the added sine as sampled at PWM period starts."""
    end = start + 8/f
    edges = np.arange(np.floor(start*clock), np.ceil(end*clock)+1) / clock
    omega = 2*np.pi*f
    values = peak * np.sin(omega*edges[:-1])
    e = np.exp(-1j*omega*np.clip(edges, start, end))
    return np.sum(values*np.diff(e))*2/(-1j*omega*(end-start))


def reference(case, f):
    """Ideal CCM. Linearized trailing edge, divided by a held command."""
    if case == "clllc":
        return None
    period = 1/CASES[case][1]
    vin, duty, inductance, c, r = ((5, 0.5, 1e-3, 100e-6, 10) if case == "buck"
                                   else (12, 5/12, 100e-6, 220e-6, 5/3))
    s = 2j*np.pi*f
    z = np.exp(s*period)
    edge = np.exp(-s*period*duty) / ((1-1/z)/(s*period))
    v = vin*edge / (1 + s*inductance/r + s*s*inductance*c)
    if case == "buck":
        return v
    if case == "inner":
        return v*(1/r + s*c)

    # x = [iL, vC] at cycle start. A duty change moves both the falling
    # edge and the current measurement halfway through the on-time.
    a = np.array([[0, -1/inductance], [1/c, -1/(r*c)]])
    lambdas, vectors = np.linalg.eig(a)

    def transition(t):
        return (vectors * np.exp(lambdas*t)) @ np.linalg.inv(vectors)

    b = transition((1-duty)*period)[:, 0] * (period*vin/inductance)
    x = np.linalg.solve(z*np.eye(2) - transition(period), b)
    sample = (transition(duty*period/2) @ x)[0] + (vin-5)*period/(2*inductance)
    pi = 0.262 + 823*period/(1-1/z)
    return v*pi / (1 + pi*sample/z)


def compare(case, f, scale, loop, direct, peaks, feedback, sim):
    _, clock, command, _, output = CASES[case]
    labels = [feedback+"_in", feedback+"_out", command]
    (_, plant, _), (lh, ph, ch), (y, _, m), noise, sparse = measure(loop, sim, labels, True)
    names = [output, "Direct_out"]
    if case != "clllc":
        names.append(command)
    (baseline,), (dh,), dx, _, dsparse = measure(direct, sim, names, False)
    small = abs(y) < 0.001*peaks[0]
    require((exceeds(lh) or sparse or small) == ("weakResponse" in loop["warnings"]), lh)
    require((exceeds(dh) or dsparse) == ("weakResponse" in direct["warnings"]), dh)
    delta = difference(plant, baseline)
    out = dict(case=case, Hz=f, scale=scale, wait=round(loop["settle_s"]*f),
               aboveBand=int(f > clock/10), mismatch=int(exceeds(delta)),
               feedbackPeak=peaks[0], directPeak=peaks[1],
               command=abs(m), residual=noise, snr=20*np.log10(abs(m)/np.sqrt(2)/noise),
               output=abs(y), directCommand=abs(dx[1]), small=int(small),
               sparse=int(sparse or dsparse), clipped=int("clipped" in loop["warnings"]),
               directClipped=int("clipped" in direct["warnings"]),
               weak=int("weakResponse" in loop["warnings"]),
               directWeak=int("weakResponse" in direct["warnings"]),
               settled=int(not exceeds(lh, 0.2, 2)),
               retryPlant=int(exceeds(ph, 0.2, 2)), retryComp=int(exceeds(ch, 0.2, 2)))

    def add(key, diff):
        out[key+"dB"], out[key+"deg"] = diff

    add("plant", difference(plant, 1))
    add("delta", delta)
    for key, diff in zip(["loopHalf", "plantHalf", "compHalf", "directHalf"], [lh, ph, ch, dh]):
        add(key, diff)
    ref = reference(case, f)
    if ref is not None:
        start = loop["settle_s"]
        epoch = sim["stopTime_s"]
        require(np.isclose(epoch*clock, round(epoch*clock), rtol=0), "off-clock start")
        # The PI/limiter term is already held. Replace only the added term
        # in Direct_out with its period-start samples, including partial periods.
        sine = held_sine(f, clock, start, peaks[1]) * np.exp(-2j*np.pi*f*epoch)
        raw_sine = -1j * peaks[1] * np.exp(-2j*np.pi*f*epoch)
        require(abs((dx[1]-dx[2])/raw_sine - 1) < 1e-4, "unexpected direct injection")
        held = dx[0] / (dx[2] + sine)
        add("held", difference(plant, held))
        add("vsLC", difference(plant, ref))
        add("heldLC", difference(held, ref))
    else:
        for key in ("held", "vsLC", "heldLC"):
            add(key, (None, None))
    return out


def timing(count):
    """Same injection and limits. Change only the requested measurement pair."""
    times = {2: [], 3: []}
    for i in range(count):
        for n in ([2, 3] if i % 2 == 0 else [3, 2]):
            with TemporaryDirectory(dir="tmp") as temp:
                path = Path(temp) / "copy.litzsim"
                shutil.copyfile("examples/buck-ac-sweep.litzsim", path)
                args = ["--loop"] if n == 3 else ["--output", "PI_out"]
                start = perf_counter()
                r = cli("ac-sweep", path, "--inject", "INJ", "--from-hz", 100,
                        "--to-hz", 100, "--jobs", 1, "--peak", 0.04984575837307148,
                        "--min-settle-s", 0, *args)
                times[n].append((perf_counter()-start)*1000)
                w = waveform(r["rows"][0], read(path)["simulation"])
                require(len(w) == n+1 and "PI_out" in w and "INJ_out" in w, list(w))
    for n, values in times.items():
        print(n, "channels, ms", np.round(values, 1), "median", np.median(values),
              file=sys.stderr)


def run(case, only):
    with TemporaryDirectory(dir="tmp") as folder:
        path, fb, sim = prepare(case, Path(folder))
        auto = None
        for f, scale in grid(CASES[case][1]):
            if only and f not in only:
                continue
            with TemporaryDirectory(dir=folder) as temp:
                copy = Path(shutil.copyfile(path, Path(temp) / path.name))
                peaks = [p*scale for p in auto] if auto else (None, None)
                loop, direct, actual = pair(copy, case, fb, f, peaks)
                auto = auto or actual
                yield compare(case, f, scale, loop, direct, actual, fb, sim)
                if case == "inner" and f == 6300 and scale == 1:
                    again, _ = sweep(copy, case, fb, f, actual[0], 9/f)
                    values, halves, *_ = measure(again, sim, [fb+"_in", fb+"_out", "PI_I_out"], True)
                    print("inner 6300 Hz, 9 cycles: plant, half differences",
                          difference(values[1], 1), halves, file=sys.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cases", nargs="*", help=", ".join(CASES))
    parser.add_argument("--hz", type=int, action="append", help="restrict to an existing grid point")
    parser.add_argument("--timing", type=int, help="run only the channel timing test, N pairs")
    args = parser.parse_args()
    if args.timing:
        timing(args.timing)
        return
    writer = None
    for case in args.cases or CASES:
        require(case in CASES, case)
        for data in run(case, args.hz):
            if writer is None:
                writer = csv.DictWriter(sys.stdout, fieldnames=list(data), lineterminator="\n")
                writer.writeheader()
            writer.writerow(data)
            sys.stdout.flush()
    require(writer is not None, "no matching frequencies")


if __name__ == "__main__":
    main()
