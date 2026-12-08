"""Measure #427 against independent continuous boost modes and both ideal CLIs."""
import argparse
from copy import deepcopy
from itertools import product
import json
from pathlib import Path
import statistics
import subprocess

import numpy as np
from scipy.optimize import brentq

import bench_4pt
from continuous import switched
from fixtures import cases
from verification import cli_env, cli_path, digest, file_digest, json_bytes, require_stop, write_report
from windows_bench import WindowsBench
from summarize import read_wave


RON = 1e-5
PARTS = ("D1", "Q1")


class Segment:
    """Exact-in-time affine two-state flow from boost KCL and KVL."""

    def __init__(self, initial, gate, mode, roff):
        rd, rq = (RON if on else roff for on in (mode[0], gate or mode[1]))
        p = rq / (rd + rq)
        g = 1 / (rd + rq)
        parallel = rd * p
        # v_sw = parallel*i + p*v, i_d = p*i - g*v.
        l, c, load = 1e-5, 1e-5, 100.
        a = np.array([[-parallel / l, -p / l], [p / c, -(g + 1 / load) / c]])
        self.equilibrium = np.linalg.solve(a, [-12 / l, 0])
        tr, det = np.trace(a), np.linalg.det(a)
        discriminant = tr * tr - 4 * det
        if discriminant >= 0:
            fast = (tr - np.sqrt(discriminant)) / 2
            slow = det / fast
        else:
            fast = (tr - 1j * np.sqrt(-discriminant)) / 2
            slow = fast.conjugate()
        self.rates = np.array([fast, slow])
        delta = initial - self.equilibrium
        fast_part = ((a - slow * np.eye(2)) @ delta) / (fast - slow)
        self.weights = np.array([fast_part, delta - fast_part])
        self.sw = np.array([parallel, p])
        self.diode = np.array([p, -g])
        # OFF and ON of each passive junction share its zero boundary.
        self.guards = [self.diode * (1 if mode[0] else -1)]
        if not gate:
            self.guards.append(self.sw * (-1 if mode[1] else 1))

    def state(self, duration):
        return self.equilibrium + (np.exp(np.asarray(duration)[..., None] * self.rates)
                                   @ self.weights).real

    def loss(self, duration):
        roots = []
        for index, guard in enumerate(self.guards):
            # A sum of two real exponentials has at most one interior extremum.
            # For the complex pair enumerate all stationary phases in the window.
            rates = self.rates
            a, b = (self.weights @ guard) * rates
            times = [0., duration]
            if np.iscomplexobj(rates):
                phase = np.angle(a)
                omega = rates[0].imag
                phases = sorted([phase, phase + omega * duration])
                for k in range(int(np.floor(phases[0] / np.pi)) - 1,
                               int(np.ceil(phases[1] / np.pi)) + 1):
                    t = ((k + .5) * np.pi - phase) / omega
                    if 0 < t < duration:
                        times.append(t)
            elif a and b and np.sign(a) != np.sign(b):
                t = (np.log(abs(b)) - np.log(abs(a))) / (rates[0] - rates[1])
                if 0 < t < duration:
                    times.append(t)
            times.sort()
            margin = lambda t: self.state(t) @ guard
            for lo, hi in zip(times, times[1:]):
                if margin(hi) < 0:
                    root = brentq(margin, lo, hi, xtol=1e-17)
                    roots.append((root, index))
                    break
        return min(roots, default=(duration, None))


def reference(roff, spacing):
    time, state = 0., np.array([0., 20.])
    events, segments = [], []
    mode = (False, False)
    for half in range(400):
        cycle, phase = divmod(half, 2)
        gate = phase == 0
        end = (cycle + .3 if gate else cycle + 1) / 100_000
        previous = mode
        for d, q in product((False, True), (False,) if gate else (False, True)):
            segment = Segment(state, gate, (d, q), roff)
            if all(state @ guard >= 0 for guard in segment.guards):
                mode = (d, q)
                break
        else:
            raise ValueError(f"reference PWM right limit at {time}")
        for part, old, new in zip(PARTS, previous, mode):
            if new != old:
                events.append(dict(timeS=time, part=part, on=new, pwm=True))
        while time < end:
            segment = Segment(state, gate, mode, roff)
            duration, hit = segment.loss(end - time)
            if duration <= 0:
                raise ValueError(f"non-advancing reference at {time} in {mode}")
            interval_end = end if hit is None else time + duration
            ts = np.linspace(time, interval_end, max(2, int(np.ceil(duration / spacing)) + 1))
            values = segment.state(ts - time)
            # Record leakage along with the two storage coordinates.
            segments.append((ts, values[:, 0], values[:, 1], values @ segment.diode,
                             values @ segment.sw))
            state, time = segment.state(duration), interval_end
            if hit is not None:
                mode = tuple(not on if i == hit else on for i, on in enumerate(mode))
                events.append(dict(timeS=time, part=PARTS[hit], on=mode[hit], pwm=False))
    wave = dict(zip(("time", "L1_A", "VC_V", "D1_A", "Q1_V"), np.concatenate(segments, axis=1)))
    wave["D1_V"] = wave["Q1_V"] - wave["VC_V"]
    return wave, events


def metrics(wave, windows):
    result = {}
    for name, start, end in windows:
        time, i, v = (wave[key] for key in ("time", "L1_A", "VC_V"))
        selected = (time > start) & (time < end)
        t = np.r_[start, time[selected], end]
        i, v = (np.r_[np.interp(start, time, y), y[selected], np.interp(end, time, y)] for y in (i, v))
        a, b = i[:-1], i[1:]
        result[name] = np.array([np.trapezoid(v, t) / (end - start),
                                 np.sqrt(np.sum(np.diff(t) * (a*a + a*b + b*b) / 3) / (end - start)),
                                 np.max(np.abs(i)), np.ptp(v), np.ptp(i)])
    return result


def delta(actual, reference):
    return {window: (100 * (value / reference[window] - 1)).tolist()
            for window, value in actual.items()}


def event_comparison(actual, expected):
    groups = {}
    for part, on, pwm in product(PARTS, (False, True), (False, True)):
        def select(events):
            return [e for e in events if (e["part"], e["on"], e["pwm"]) == (part, on, pwm)]
        left, right = select(actual), select(expected)
        def by_cycle(events):
            grouped = {}
            for event in events:
                cycle = int(event["timeS"] * 100_000 + 1e-10)
                grouped.setdefault(cycle, []).append(event)
            return grouped
        a, b = by_cycle(left), by_cycle(right)
        signed, unmatched = [], []
        for cycle in sorted(a.keys() | b.keys()):
            l, r = a.get(cycle, []), b.get(cycle, [])
            signed.extend(x["timeS"] - y["timeS"] for x, y in zip(l, r))
            if len(l) != len(r):
                unmatched.append({"cycle": cycle + 1, "actual": l, "expected": r})
        groups[f"{part}/{on}/{pwm}"] = {
            "counts": [len(left), len(right)],
            "maxError_s": max(map(abs, signed), default=None),
            "firstActual": next(iter(left), None),
            "firstExpected": next(iter(right), None),
            "firstCountMismatch": next(iter(unmatched), None),
        }
    return groups


def compare_pwm(actual, main):
    def edges(wave):
        index = np.flatnonzero(np.diff(wave["PWM_out"])) + 1
        return wave["time"][index], wave["PWM_out"][index]
    actual_time, actual_level = edges(actual)
    main_time, main_level = edges(main)
    assert np.array_equal(actual_level, main_level)
    return {"edges": len(main_time), "maxTimeDifference_s": float(max(abs(actual_time - main_time)))}


def dcm(wave, events):
    # DCM is a positive interval with the gate and both junctions off.
    time = wave["time"]
    sw = wave["D1_V"] + wave["VC_V"]
    durations, windows, ringing = [], [], []
    mode = dict.fromkeys(PARTS, False)
    cursor = iter(events)
    event = next(cursor, None)
    for cycle in range(200):
        start, end = (cycle + .3) / 100_000, (cycle + 1) / 100_000
        while event is not None and event["timeS"] <= start:
            mode[event["part"]] = event["on"]
            event = next(cursor, None)
        left, duration, indices = start, 0., []
        while left < end:
            right = end if event is None else min(end, event["timeS"])
            if not any(mode.values()) and right > left:
                duration += right - left
                indices.extend(range(np.searchsorted(time, left, "right"),
                                     np.searchsorted(time, right, "left")))
            left = right
            if event is not None and event["timeS"] == right:
                mode[event["part"]] = event["on"]
                event = next(cursor, None)
        if indices:
            windows.extend(indices)
            ringing.append((float(np.ptp(sw[indices])), cycle + 1))
        durations.append(duration)
    indices = np.array(windows, dtype=int)
    deviation = sw[indices] - 12.
    first = indices[np.argmax(np.abs(deviation))]
    return {"cyclesWithBothOff": sum(d > 0 for d in durations),
        "minBothOff_s": min(durations), "maxBothOff_s": max(durations),
        "maxCycleSwRipple_V_andCycle": max(ringing),
        "firstD1Off_s": next(
        e["timeS"] for e in events if e["part"] == "D1" and not e["on"] and not e["pwm"]),
        "peakSwDeviation_V": float(sw[first] - 12.), "peakSwDeviation_s": float(time[first]),
        "diodeCurrentRange_A": [float(np.min(wave["D1_A"][indices])),
                                float(np.max(wave["D1_A"][indices]))]}


def command(cli, subcommand, source, wave, audit, extra=()):
    return [str(cli), subcommand, str(source), str(wave), *map(str, extra),
            "--audit" if audit else "--no-audit"]


def rsm_options(roff, damp):
    return (roff, "--damp") if damp else (roff,)


def run(cli, subcommand, source, wave, extra=()):
    wave.unlink(missing_ok=True)
    result = subprocess.run(command(cli, subcommand, source, wave, True, extra),
                            env=cli_env(), capture_output=True, encoding="utf-8", timeout=600)
    reply = json.loads(result.stdout)
    if reply["ok"]:
        require_stop(0.002, wave, subcommand)
    return reply


def accuracy(args):
    doc, h, stop = cases()["boost"]
    # #334 used format 7. Its example differs from main in version and layout.
    historical = json.loads(subprocess.check_output(
        ["git", "show", "866c392:examples/boost-dcm.litzsim"], encoding="utf-8"))
    historical_version = historical["version"]
    windows = [("full", 0., stop), ("lastPeriod", stop - 1e-5, stop)]
    ideal = metrics(switched("boost", stop, h / 20, 1e-12), windows)
    report = {"damped": args.damp,
              "metricOrder": ["VC_mean_V", "L1_rms_A", "L1_peak_A", "VC_pp_V", "L1_pp_A"],
              "idealContinuous": {k: v.tolist() for k, v in ideal.items()}, "grids": {}}
    references = {}
    for off in (1e6, 1e7, 1e8):
        coarse, coarse_events = reference(off, h / 20)
        wave, events = reference(off, h / 40)
        assert events == coarse_events
        values = metrics(wave, windows)
        refinement = delta(metrics(coarse, windows), values)
        assert max(abs(d) for value in refinement.values() for d in value) < .01
        references[off] = values, events, dcm(wave, events), refinement
    for grid, step in (("h", h), ("half", h / 2)):
        doc["simulation"].update(timeStep_s=step, stopTime_s=stop, integrationMethod="trapezoidal")
        source = args.work / f"input-{grid}.litzsim"
        source.write_bytes(json_bytes(doc))
        old = deepcopy(doc)
        old["version"], old["layout"] = historical_version, historical["layout"]
        old_source = args.work / f"input-334-{grid}.litzsim"
        old_source.write_bytes(json_bytes(old))
        current = {"inputSha256": digest(doc), "historicalInputSha256": digest(old), "finite": {}}
        report["grids"][grid] = current
        wave = args.work / f"main-{grid}.wave"
        reply = run(args.baseline, "run", source, wave)
        if not reply["ok"]:
            raise ValueError(reply)
        base = read_wave(wave)
        baseline = metrics(base, windows)
        current["main"] = {"rows": len(base["time"]), "metrics": {k: v.tolist() for k, v in baseline.items()},
                           "naturalEvents": reply["audit"]["commutation"]["naturalEvents"]}
        old_wave = args.work / f"334-{grid}.wave"
        current["334"] = run(args.historical, "run-f64", old_source, old_wave)
        if current["334"]["ok"]:
            current["334Metrics"] = {k: v.tolist() for k, v in metrics(read_wave(old_wave), windows).items()}
        for off, (values, events, leakage, refinement) in references.items():
            wave = args.work / f"rsm-{off:g}-{grid}.wave"
            reply = run(args.head, "run-rsm", source, wave, rsm_options(off, args.damp))
            data = {"reply": reply, "referenceMetrics": {k: v.tolist() for k, v in values.items()},
                    "referenceRefinementPercent": refinement, "referenceDcm": leakage,
                    "finiteReferenceVsMainPercent": delta(values, baseline),
                    "finiteReferenceVsIdealContinuousPercent": delta(values, ideal)}
            if reply["ok"]:
                sampled = read_wave(wave)
                assert list(sampled) == list(base)
                audit = reply["audit"]
                actual = metrics(sampled, windows)
                boundary = np.diff(sampled["time"]) == 0
                data.update(metrics={k: v.tolist() for k, v in actual.items()},
                            numericalErrorPercent=delta(actual, values),
                            events=event_comparison(audit["events"], events),
                            dcm=dcm(sampled, audit["events"]),
                            pwm=compare_pwm(sampled, base),
                            boundaryStorageDifference={
                                k: float(np.max(abs(np.diff(sampled[k])[boundary])))
                                for k in ("L1_A", "VC_V")})
            current["finite"][f"{off:g}"] = data
        write_report(args.work / "accuracy.json", report)


def cost(args):
    off = 1e7

    def timed_command(cli, source, wave, audit):
        if cli == args.head:
            return command(cli, "run-rsm", source, wave, audit, rsm_options(off, args.damp))
        return command(cli, "run", source, wave, audit)

    bench_4pt.cli_command = timed_command
    platform = WindowsBench()
    clis = {"baseline": args.baseline, "head": args.head}
    report = {"damped": args.damp, "processor": bench_4pt.processor_name(),
              "cliSha256": {side: file_digest(path) for side, path in clis.items()}, "grids": {}}
    with platform.lock(120), platform.keep_awake():
        platform.protect_children()
        with platform.pinned(args.cpu) as cpu:
            report["logicalCpu"] = cpu
            for grid in ("h", "half"):
                doc = json.loads((args.work / f"input-{grid}.litzsim").read_bytes())
                report["grids"][grid] = {}
                for off in ((1e6, 1e7, 1e8) if args.damp else (1e7,)):
                    result = bench_4pt.bench_case(platform, cpu, clis, f"{grid}/{off:g}", doc, args.work)
                    result["inputSha256"] = digest(doc)
                    accepted = [a for a in result["attempts"] if not a["rejected"]]
                    if len(accepted) == bench_4pt.PAIRS:
                        result["wallMedian_s"] = {
                            side: statistics.median(a["wall_s"][side] for a in accepted) for side in clis
                        }
                        spread = result["cpu_s"]
                        result["cpuRatio"] = spread["head"]["median"] / spread["baseline"]["median"]
                        result["passes427"] = result["cpuRatio"] <= 1.5
                    report["grids"][grid][f"{off:g}"] = result
                    write_report(args.work / "cost.json", report)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=cli_path, required=True)
    parser.add_argument("--historical", type=cli_path)
    parser.add_argument("--head", type=cli_path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--cost", action="store_true")
    parser.add_argument("--damp", action="store_true", help="use two BE half steps after each transition")
    parser.add_argument("--cpu", type=int)
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    if args.cost:
        cost(args)
    elif args.historical:
        with WindowsBench().lock(120):
            accuracy(args)
    else:
        parser.error("--historical is required for accuracy")


if __name__ == "__main__":
    main()
