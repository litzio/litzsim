"""Compare compensator-ratio estimates with fresh LitzSim AC measurements (#799)."""
import cmath
import json
import math
from pathlib import Path
import subprocess
import sys
from tempfile import mkdtemp

ROOT = Path(__file__).resolve().parents[3]
CASES = {
    # Example, split net, start Hz, total points, base peak
    "sample": ("buck-ac-sweep", None, 50, 28, .05),
    "filter": ("buck-s-variables", "duty", 50, 25, .005),
    "current": ("clllc-current-loop", "freq", 100, 21, 200),
}


def prepare(kind):
    name, net, *_ = CASES[kind]
    doc = json.loads((ROOT / "examples" / (name + ".litzsim")).read_text(encoding="utf8"))
    if net:
        doc.pop("routes", None)
        doc["parts"]["INJ"] = {"type": "acInjection", "parameters": {}}
        doc["layout"]["INJ"] = {"x": 0, "y": 60}
        driver, sink = doc["nets"][net]
        doc["nets"][net] = [driver, "INJ.in"]
        doc["nets"]["injected"] = ["INJ.out", sink]
    return doc


def measure(cli, work, kind, label, doc):
    _, _, start, count, peak = CASES[kind]
    path = work / f"{kind}-{label}.litzsim"
    path.write_text(json.dumps(doc), encoding="utf8")
    cmd = [cli, "ac-sweep", path, "--inject", "INJ", "--loop", "--from-hz", str(start),
           "--points", str(count), "--peak", str(peak), "--jobs", "4"]
    result = json.loads(subprocess.check_output(cmd))
    if (not result["ok"] or not result["rows"]
            or result["rows"][-1]["frequency_Hz"] != result["reference_Hz"] / 10):
        raise ValueError(label)
    path.with_suffix(".json").write_text(json.dumps(result), encoding="utf8")
    return result


def integral(hz, sampled):
    s = 2j * math.pi * hz
    period = 1 / 10000
    return period / (1 - cmath.exp(-s * period)) if sampled else 1 / s


def response(kind, doc, hz, continuous=False):
    if kind == "filter":
        v = doc["variables"]
        wc = 2 * math.pi * {"2*pi*5k": 5000, "2*pi*10k": 10000, "2*pi*20k": 20000}[v["wc"]]
        s = 2j * math.pi * hz
        return (v["Kp"] + v["Ki"] / s) * wc / (s + wc)
    pi = doc["parts"]["PI"]["parameters"]
    return pi["kp"] + pi["ki"] * integral(hz, kind == "sample" and not continuous)


def curve(result):
    points = []
    for row in result["rows"]:
        if row["status"] != "completed" or row["reasons"]:
            raise ValueError((row["frequency_Hz"], row.get("error"), row["reasons"]))
        phase = row["phase_deg"]
        if points:
            phase += 360 * round((points[-1][2] - phase) / 360)
        points.append((row["frequency_Hz"], row["gain_dB"], phase))
    return points


def goal(doc, points, hz, margin):
    for (f, g, p), (h, k, q) in zip(points, points[1:]):
        if f <= hz <= h:
            t = math.log(hz / f) / math.log(h / f)
            gain, phase = g + t * (k - g), p + t * (q - p)
            factor = cmath.rect(10 ** (-gain / 20), math.radians(margin - 180 - phase))
            target = response("sample", doc, hz) * factor
            b = integral(hz, True)
            ki = target.imag / b.imag
            kp = target.real - ki * b.real
            return kp, ki
    raise ValueError("outside measured band")


def predict(kind, base, changed, points, continuous=False):
    result = []
    for hz, gain, phase in points:
        ratio = response(kind, changed, hz, continuous) / response(kind, base, hz, continuous)
        phase += math.degrees(cmath.phase(ratio))
        previous = result[-1][2] if result else 0
        phase -= 360 * math.ceil((phase - previous - 180) / 360)
        result.append((hz, gain + 20 * math.log10(abs(ratio)), phase))
    return result


def crossings(points, index, level):
    hits = []
    for i, a in enumerate(points):
        if a[index] == level:
            if not i or points[i - 1][index] != level:
                hits.append((a[0], a[3 - index]))
        elif i and (a[index] - level) * (points[i - 1][index] - level) < 0:
            b = points[i - 1]
            t = (level - b[index]) / (a[index] - b[index])
            other = 3 - index
            hits.append((b[0] * (a[0] / b[0]) ** t, b[other] + t * (a[other] - b[other])))
    return hits


def margins(points):
    gain = crossings(points, 1, 0)
    phase = crossings(points, 2, -180)
    hz, angle = min(gain, key=lambda hit: hit[1], default=(None, None))
    return (hz, 180 + angle if angle is not None else None,
            min((-db for _, db in phase), default=None))


def compare(estimate, actual):
    measured = curve(actual)
    if [p[0] for p in estimate] != [p[0] for p in measured]:
        raise ValueError("different frequency grids")
    db = max(abs(a[1] - b[1]) for a, b in zip(estimate, measured))
    deg = max(abs((a[2] - b[2] + 180) % 360 - 180) for a, b in zip(estimate, measured))
    f, pm, gm = margins(estimate)
    s = actual["summary"]
    hz, angle, gain = s["gainCrossover_Hz"], s["phaseMargin_deg"], s["gainMargin_dB"]
    df = abs(f / hz - 1) * 100 if f and hz else math.inf
    dp = abs(pm - angle) if None not in (pm, angle) else math.inf
    passed = db <= .5 and deg <= 3 and df <= 2 and dp <= 2
    print("PASS" if passed else "FAIL", "max dB/deg, fc %, PM deg:", db, deg, df, dp)
    print("estimate / actual (Hz, deg, dB):", (f, pm, gm), (hz, angle, gain))
    print("all 0 dB:", crossings(estimate, 1, 0),
          [(p["frequency_Hz"], p["phaseMargin_deg"] - 180) for p in actual["crossings"]
           if p["kind"] == "gain" and p["status"] == "confirmed"])
    return passed


def main(cli, work):
    work.mkdir(parents=True, exist_ok=True)
    work = Path(mkdtemp(prefix="tuning-", dir=work))
    print("Output:", work)
    passed = True
    for kind in CASES:
        base = prepare(kind)
        original = measure(cli, work, kind, "base", base)
        points = curve(original)
        print(kind, len(points), "baseline:", margins(points))
        if kind == "sample":
            kp, ki = goal(base, points, 120, 94)
            print("120 Hz: 94 deg", kp, ki, "75 deg", goal(base, points, 120, 75))
            variants = {"kp": {"kp": .05}, "ki": {"ki": 62.5}, "up": {"ki": 143.75},
                        "goal": {"kp": kp, "ki": ki}}
        elif kind == "filter":
            variants = {"low": {"wc": "2*pi*5k"}, "high": {"wc": "2*pi*20k"}}
        else:
            variants = {"low": {"kp": 300}, "high": {"kp": 1200}}
        for name, values in variants.items():
            changed = prepare(kind)
            params = changed["variables"] if kind == "filter" else changed["parts"]["PI"]["parameters"]
            params.update(values)
            estimate = predict(kind, base, changed, points)
            actual = measure(cli, work, kind, name, changed)
            print(kind, name, "warnings:", [r["warnings"] for r in actual["rows"] if r["warnings"]])
            if not compare(estimate, actual):
                passed = False
            if kind == "sample":
                print("continuous approximation")
                compare(predict(kind, base, changed, points, True), actual)
    if not passed:
        raise SystemExit("Compensator comparison failed")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(), ROOT / "tmp")
