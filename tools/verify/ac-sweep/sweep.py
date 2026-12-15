"""Run the #751 experiment from the repository root with the local release CLI."""
import argparse
import json
import math
from pathlib import Path
import struct
import subprocess
from time import perf_counter

import numpy as np

ROOT = Path(__file__).resolve().parents[3]
CLI = ROOT / "target/release/litzsim"
# Example, split net, returned channel, nominal switching Hz, peak, warmup, minimum wait.
CASES = {
    "plant": ("buck-analog-open-loop", "command", "VC_V", 100000, .01, .005, .005),
    "loop": ("buck-voltage-loop", "voltage_sense", "VS_out", 10000, .05, .03, .02),
    "clllc": ("clllc-current-loop", "freq", "PI_out", 108546, 200, .003, .003),
}


def circuit(kind):
    name, net, channel, _, _, warm, _ = CASES[kind]
    doc = json.loads((ROOT / "examples" / (name + ".litzsim")).read_text(encoding="utf8"))
    doc.pop("routes", None)
    doc.setdefault("variables", {}).update(toneHz=100, peak=1)
    for part in doc["parts"].values():
        part.pop("record", None)
    if kind != "plant":
        doc["parts"][channel.split("_")[0]]["record"] = {"output": True}
    for i, (key, block, params) in enumerate([
        ("FREQ", "constant", {"value": "toneHz"}),
        ("TONE", "mathFunction", {"inputCount": 1,
          "expression": f"peak*sin(2*pi*x*max(0,t-{warm}))"}),
        ("ADD", "sum", {"inputs": "|++", "iconShape": "round"}),
    ]):
        doc["parts"][key] = {"type": block, "parameters": params}
        doc["layout"][key] = {"x": i * 8, "y": 60}
    doc["parts"]["ADD"]["record"] = {"output": True}
    driver, sink = doc["nets"][net]
    doc["nets"].update({net: [driver, "ADD.in1"], "tone": ["TONE.out", "ADD.in2"],
                        "freqIn": ["FREQ.out", "TONE.in1"], "injected": ["ADD.out", sink]})
    return doc


def components(path, channels, f, start, end):
    return window_components(*read_wave(path), channels, f, start, end)


def read_wave(path):
    with path.open("rb") as stream:
        tag, rows, size = struct.unpack("<8sQI", stream.read(20))
        if tag != b"LITZWV02":
            raise ValueError(tag)
        names = [c["name"] for c in json.loads(stream.read(size))]
        data = np.fromfile(stream, "<f8").reshape(rows, len(names))
    return names, data


def window_components(names, data, channels, f, start, end):
    times = data[:, 0]
    if times[0] > start or times[-1] < end:
        raise ValueError("incomplete window")
    # Clip the original segments, keeping both limits at a jump.
    i = times.searchsorted(start, "right") - 1
    j = times.searchsorted(end, "left")
    t = times[i:j+1].copy()
    y = data[i:j+1, [names.index(c) for c in channels]]
    for a, b, edge in [(0, 1, start), (-1, -2, end)]:
        y[a] += (y[b] - y[a]) * ((edge - t[a]) / (t[b] - t[a]))
        t[a] = edge
    # Two-point Gauss integration on each linear segment. Zero widths contribute zero.
    dt = np.diff(t)
    mid = t[:-1] + dt / 2
    y -= y[0].copy()
    avg = (y[1:] + y[:-1]) / 2
    offset = 1 / math.sqrt(12)
    dy = np.diff(y, axis=0) * offset
    return sum(np.einsum("i,ij->j", dt * np.exp(-2j*np.pi*f*(mid + sign*dt*offset)),
                         avg + sign*dy) for sign in (-1, 1)) / (end-start)


def polar(z):
    return [float(20*np.log10(abs(z))), float(np.angle(z, deg=True))]


def run(kind, folder, f, amplitude, cycles):
    _, _, response, _, _, warm, wait = CASES[kind]
    doc = circuit(kind)
    start = warm + max(3/f, wait)
    stop = start + cycles/f
    step = doc["simulation"]["timeStep_s"]
    doc["simulation"].update(stopTime_s=(math.ceil(stop/step)+1)*step,
                             outputStart_s=math.floor((start-2*step)/step)*step)
    file = folder / (kind + ".litzsim")
    file.write_text(json.dumps(doc), encoding="utf8")
    spec = dict(version=1, targets={k: dict(op="setVariable", name=k) for k in ("toneHz", "peak")},
                cases=[dict(caseId="tone", values=dict(toneHz=f, peak=amplitude))],
                measures=[dict(id="bias", channel="ADD_out", stat="average", from_s=start, to_s=stop)])
    cases = folder / "cases.json"
    cases.write_text(json.dumps(spec), encoding="utf8")
    t0 = perf_counter()
    proc = subprocess.run([CLI, "batch", file, "--cases", cases, "--jobs", "1"], capture_output=True)
    seconds = perf_counter() - t0
    if proc.returncode:
        raise RuntimeError((proc.stdout + proc.stderr).decode("utf8"))
    row = json.loads(proc.stdout)["rows"][0]
    path = Path(row["runDirectory"]) / "result.litzwave"
    u, v = components(path, ["ADD_out", response], f, start, stop)
    ratio = v/u if kind == "plant" else -v/u
    return dict(hz=f, peak=amplitude, cycles=cycles, response=polar(ratio),
                amps=[abs(u), abs(v)], bias=row["measures"]["bias"], warnings=row["warnings"],
                stop=doc["simulation"]["stopTime_s"], seconds=seconds, total=perf_counter()-t0)


def frequencies(kind):
    fs = CASES[kind][3]
    return [100*10**(i/10) for i in range(30) if 100*10**(i/10) < fs/2] + [fs/2]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=[*CASES, "sensitivity", "smoke"])
    args = parser.parse_args()
    folder = ROOT / "tmp/ac-sweep" / args.kind
    folder.mkdir(parents=True, exist_ok=True)
    if args.kind == "sensitivity":
        points = [("plant", f, a, n) for f in (1000, 10000)
                  for a, n in ((.005, 8), (.01, 4), (.005, 4))]
    elif args.kind == "smoke":
        points = [(k, 1000, CASES[k][4], 8) for k in CASES]
    else:
        points = [(args.kind, f, CASES[args.kind][4], 8) for f in frequencies(args.kind)]
    with (folder / "results.jsonl").open("w", encoding="utf8") as output:
        for kind, f, a, n in points:
            result = run(kind, folder, f, a, n)
            print(json.dumps(result), file=output, flush=True)
            print(kind, f, result["response"], result["seconds"], flush=True)
