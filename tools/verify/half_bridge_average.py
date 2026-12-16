"""#829. Run at repository root with the Release CLI in tmp/bin."""
import argparse
from copy import deepcopy
from dataclasses import dataclass
import json
import re
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

import numpy as np

from pwm_average import add, flatten, ids, node, one, par, prepare, read, require, run, wire


def example(name):
    path = Path("examples") / (name+".litzsim")
    raw = read(path)
    cli = Path("tmp/bin/litzsim.exe").resolve()
    result = subprocess.check_output([cli, "inspect", path, "--json", "--only",
                                      "flat,instances,variables"])
    info = json.loads(result)
    doc = info["flat"]  # The core expands instances and evaluates static parameters.
    scopes = {k: v["variables"] for k, v in info.get("instances", {}).items()}
    scopes[""] = {k: x["value"] for k, x in info.get("variables", {}).items()
                  if x["kind"] == "number"}
    doc.update(version=raw["version"], simulation=raw["simulation"], layout={})
    for i, (k, part) in enumerate(doc["parts"].items()):
        doc["layout"][k] = dict(x=6*i, y=0)
        scope = k.rpartition("/")[0]
        if part["type"] == "mathFunction":
            # Runtime expressions retain references to local numeric variables.
            params = part["parameters"]
            for key, value in scopes[scope].items():
                params["expression"] = re.sub(rf"\b{re.escape(key)}\b", f"({value})",
                                              params["expression"])
        if part["type"] == "label":
            params = part["parameters"]
            params["text"] = scope + "/" + params["text"].strip()
    flatten(doc)
    names = {k: k.replace("/", "_") for k in doc["parts"]}
    require(len(set(names.values())) == len(names), "ambiguous path")
    for part in doc["parts"].values():
        for clock in ("soc", "sampleClock"):
            spec = part["parameters"].get(clock, {})
            if "pwm" in spec:
                spec["pwm"] = names[spec["pwm"]]
    for key in ("parts", "layout"):
        doc[key] = {names[k]: v for k, v in doc[key].items()}
    doc["nets"] = {f"n{i}": [names[k]+"."+pin for k, pin in map(lambda s: s.split("."), pins)]
                   for i, pins in enumerate(doc["nets"].values()) if len(pins) >= 2}
    return prepare(doc)


def driver(doc, pin):
    choices = [s for s in doc["nets"][node(doc, pin)]
               if s.endswith((".out", ".gateA", ".gateB", ".gateC", ".gateD"))]
    require(len(choices) == 1, "unknown gate driver")
    return choices[0].split(".")[0]


def inputs(doc, cmp):
    return tuple(node(doc, cmp+suffix) for suffix in (".plus", ".minus"))


def carrier(doc, cmp):
    for side in (".plus", ".minus"):
        k = driver(doc, cmp+side)
        if doc["parts"][k]["type"] == "carrier":
            return doc["parts"][k]["parameters"], side == ".plus"
    return None, False


def gate(doc, hi, lo):
    """Return (frequency, command net or number, duty expression, dead fraction, reason)."""
    p = doc["parts"]
    a, b = driver(doc, hi+".g"), driver(doc, lo+".g")
    kinds = p[a]["type"], p[b]["type"]
    require("phaseShiftPwm" not in kinds, "phase shift / variable frequency")
    inv = False
    dead = 0
    if kinds == ("pwm", "comparator"):
        # High pulse [0,D], low pulse [threshold-phase,1-phase].
        c, reverse = carrier(doc, b)
        require(reverse and c["waveform"] == 1, "not an inverted rising ramp")
        cmd = p[driver(doc, b+".minus")]
        require(cmd["type"] == "constant", "unknown blanking")
        f, d = (p[a]["parameters"][k] for k in ("frequency_Hz", "duty"))
        q = (cmd["parameters"]["value"]-c["offset"])/c["amplitude_pp"]+.5
        gap = c["phase_deg"]/360
        require(f == c["frequency_Hz"] and d+gap <= q+1e-14 and q < 1,
                "overlap or clock mismatch")
        dead = q-d
    elif "not" in kinds:
        if kinds[0] == "not":
            a, b, inv = b, a, True
        require(node(doc, b+".in") == node(doc, a+".out"), "not complementary")
    else:
        require(kinds == ("comparator", "comparator") and
                inputs(doc, a) == inputs(doc, b)[::-1] and len(set(inputs(doc, a))) == 2,
                "not complementary")
    kind, params = p[a]["type"], p[a]["parameters"]
    formula = "min(1,max(0,x))"
    if kind == "comparator":
        c, reverse = carrier(doc, a)
        if c is None:
            return 0, None, None, 0, "polarity comparator without carrier"
        f = c["frequency_Hz"]
        d = inputs(doc, a)[int(reverse)]
        formula = f"min(1,max(0,0.5+(x-({c['offset']}))/{c['amplitude_pp']}))"
        inv ^= reverse
        detail = f"carrier phase {c['phase_deg']} deg"
    else:
        require(kind in ("pwm", "dutyPwm"), "unsupported drive")
        f = params["frequency_Hz"]
        d = params["duty"] if kind == "pwm" else node(doc, a+".duty")
        detail = f"{kind}, blanking {dead/f*1e9:.3g} ns total"
    return f, d, "1-"+formula if inv else formula, dead, detail


def block(doc, kind, *nodes, **parameters):
    k = add(doc, kind, **parameters)
    for j, n in enumerate(nodes, 1):
        doc["nets"][n].append(k+(".in"+str(j) if kind == "mathFunction" else ".in"))
    return wire(doc, k+".out")


def calc(doc, expression, *nodes):
    return block(doc, "mathFunction", *nodes, inputCount=len(nodes), expression=expression)


def drop(doc, keys):
    for k in keys:
        del doc["parts"][k], doc["layout"][k]
    for pins in doc["nets"].values():
        pins[:] = [pin for pin in pins if pin.split(".")[0] not in keys]


def replace(doc, hi, lo, mid, top, bottom, drive, fault):
    f, cmd, formula, dead, _ = drive
    nets, p = doc["nets"], doc["parts"]

    def branch(kind, a, b, signal=None):
        k = add(doc, kind, gain=1)
        nets[a].append(k+".p")
        nets[b].append(k+".n")
        if signal is None:
            return wire(doc, k+".out")
        nets[signal].append(k+".in")

    if isinstance(cmd, str):
        if any(p[driver(doc, k+".g")]["type"] == "dutyPwm" for k in (hi, lo)):
            pwm = next(driver(doc, k+".g") for k in (hi, lo)
                       if p[driver(doc, k+".g")]["type"] == "dutyPwm")
            source = p[driver(doc, pwm+".duty")]
            fixed = dict(mode="fixed", frequency_Hz=f, phase_deg=0)
            # A synchronous PI already supplies the new value on this tick.
            if source["type"] != "pi" or source["parameters"].get("sampleClock") != fixed:
                cmd = block(doc, "sampler", cmd, soc=fixed)
    else:
        cmd = block(doc, "constant", value=cmd)
    rho, rlo = [p[k]["parameters"].get("onResistance_ohm") or 1e-5 for k in (hi, lo)]
    drop(doc, {hi, lo})
    duty = calc(doc, formula, cmd)
    v = branch("voltageSensor", top, bottom)
    inner = wire(doc)
    i = branch("currentSensor", inner, mid)
    if dead:
        # During blanking the upper body diode conducts only for negative pole current.
        duty = calc(doc, f"x1+{dead}*min(1,max(0,-1e6*x2))", duty, i)
    if fault == "invert":
        duty = calc(doc, "1-x", duty)
    pole = calc(doc, f"x1*x2-(x1*{rho}+(1-x1)*{rlo})*x3", duty, v, i)
    branch("signalVoltage", inner, bottom, pole)
    if fault != "omit":
        branch("signalCurrent", top, bottom, calc(doc, "x1*x2", duty, i))


def average(source, fault=None):
    doc = deepcopy(source)
    nets, p = doc["nets"], doc["parts"]
    mos = ids(doc, "nmos")
    diodes = ids(doc, "diode")
    plans, reports = [], []
    # Look through series meters for recognition only. Never erase their branch.
    groups = {n: n for n in nets}
    for meter in ids(doc, "ammeter", "currentSensor"):
        a, b = (groups[node(doc, meter+pin)] for pin in (".p", ".n"))
        groups = {n: a if group == b else group for n, group in groups.items()}
    for mid in dict.fromkeys(groups.values()):
        pins = [pin for n in nets if groups[n] == mid for pin in nets[n]]
        upper = [k for k in mos if k+".s" in pins]
        lower = [k for k in mos if k+".d" in pins]
        if not (upper and lower):
            for k, suffix in [(k, ".k") for k in upper] + [(k, ".a") for k in lower]:
                for d in diodes:
                    if d+suffix in pins:
                        reports.append((k, d, "reject", "diode"))
            continue
        hi, lo = upper[0], lower[0]
        try:
            require(len(upper) == len(lower) == 1, "ambiguous midpoint")
            top, bottom = node(doc, hi+".d"), node(doc, lo+".s")
            require(len({groups[top], mid, groups[bottom]}) == 3, "shorted rails")
            drive = gate(doc, hi, lo)
            if drive[0] <= 1000:
                detail = f"low frequency {drive[0]:g} Hz" if drive[0] else drive[-1]
                reports.append((hi, lo, "keep", detail))
                continue
            mid = node(doc, hi+".s")
            require(len(nets[mid]) == 3 and lo+".d" in nets[mid],
                    "meter between switches or extra midpoint branch")
            plans.append((hi, lo, mid, top, bottom, drive))
        except ValueError as exc:
            reports.append((hi, lo, "reject", str(exc)))
    gate_logic = set()
    for plan in plans:
        hi, lo, *_, drive = plan
        if any(set((hi, lo)).intersection(other[:2]) for other in plans if other != plan):
            reports.append((hi, lo, "reject", "shared switch"))
            continue
        reports.append((hi, lo, "replace", f"{drive[0]} Hz {drive[-1]}"))
        for k in (hi, lo):
            key = driver(doc, k+".g")
            gate_logic.add(key)
            if p[key]["type"] == "comparator":
                for side in (".plus", ".minus"):
                    src = driver(doc, key+side)
                    if p[src]["type"] == "carrier":
                        gate_logic.add(src)
        replace(doc, *plan, fault)
    # Remove only unused gate logic. A PWM may still supply a sampling clock.
    clocks = {x["parameters"].get(key, {}).get("pwm") for x in p.values()
              for key in ("soc", "sampleClock")}
    while True:
        unused = {k for k in gate_logic-clocks
                  if all(k+".out" not in pins or len(pins) < 2 for pins in nets.values())}
        if not unused:
            break
        drop(doc, unused)
        gate_logic -= unused
    doc["nets"] = {n: pins for n, pins in nets.items() if len(pins) > 1}
    return doc, reports


@dataclass
class Case:
    name: str
    source: dict
    period: float
    voltage: str
    step: float
    ac: bool = False

    @property
    def h(self):
        return self.source["simulation"]["timeStep_s"]

    def trace(self, doc, folder, dt, short=False):
        doc = deepcopy(doc)
        sim = doc["simulation"]
        sim.pop("outputStep_s", None)
        sim.update(timeStep_s=dt)
        if short:
            sim.update(stopTime_s=100*self.period)
        w, _ = run(doc, folder)
        t = w["time"]
        edges = np.arange(round(t[-1]/self.period)+1)*self.period
        # Integrate linear segments, including when the grid straddles a PWM boundary.
        j = np.searchsorted(t, edges, side="right").clip(1, len(t)-1)
        delta = np.maximum(0, edges-t[j-1])

        def cycles(x):
            area = np.r_[0, np.cumsum(np.diff(t)*(x[1:]+x[:-1])/2)]
            partial = delta*(x[j-1]+np.interp(edges, t, x))/2
            return np.diff(area[j-1]+partial)/self.period

        w = {k.replace("/", "_"): v for k, v in w.items()}
        currents = [cycles(w[k+"_A"]) for k in ids(self.source, "inductor")]
        if self.ac:
            currents = [sum(currents)]  # Both phase inductors point from line to bridge.
        return np.array([cycles(w[self.voltage+"_V"]), *currents])

    def levels(self, y):
        return np.r_[y[0].mean(), rms(y[1]) if self.ac else y[1:].mean(axis=1)]

    def metrics(self, y):
        v = y[0]
        k = round(self.step/self.period)
        n = round(.02/self.period) if self.ac else 50
        pre = self.levels(y[:, k-n:k])
        final = self.levels(y[:, -n:])
        if self.ac:
            moving = np.r_[0, np.cumsum(v)]
            recovery = (moving[k+1:]-moving[k+1-n:-n])/n
            ripple = 2*abs(np.fft.rfft(v[-n:])[2])/n
            levels = final
        else:
            recovery = v[k:]
            ripple = None
            levels = np.r_[pre, final]
        outside = np.flatnonzero(abs(recovery-final[0]) > .0025*abs(final[0]))
        end = outside[-1]+2 if outside.size else 1
        ms = end*self.period*1000 if end <= recovery.size else np.nan
        return levels, pre[0], max(0, pre[0]-min(v[k:])), ms, ripple

    def assess(self, base, y):
        ref, voltage, sag, ms, _ = self.metrics(base)
        values, _, drop_v, duration, ripple = self.metrics(y)
        err = np.r_[relative(values, ref), 100*abs(sag-drop_v)/abs(voltage), relative(duration, ms)]
        passed = np.all(err[:-2] <= 1) and err[-2] <= .2 and err[-1] <= 10
        if self.ac:
            n = round(.02/self.period)
            rmse = 100*rms(y[1, -n:]-base[1, -n:])/rms(base[1, -n:])
            print("NRMSE %, 100Hz V", np.round([rmse, ripple], 6), end=" ")
        print("levels/sag V/ms", np.r_[values, drop_v, duration], "errors", err,
              "PASS" if passed else "FAIL", flush=True)
        return passed


def relative(x, ref):
    return 100*abs(x-ref)/np.maximum(1e-15, abs(ref))


def rms(x):
    return np.sqrt(np.mean(x*x))


def load_step(doc, before, after, when):
    k = one(doc, "resistor")
    doc["parts"][k].update(type="variableResistor", parameters={})
    step = add(doc, "step", before=before, after=after, stepTime_s=when)
    wire(doc, step+".out", k+".r")


def development():
    d = example("synchronous-buck")
    load_step(d, 1, .75, .003)
    d["simulation"]["stopTime_s"] = .006
    yield Case("buck", d, 5e-6, one(d, "capacitor"), .003)
    d = example("pfc")
    d["simulation"]["stopTime_s"] = .24
    yield Case("pfc", d, 16e-6, one(d, "capacitor"), .04, True)


def sweep(case, folder, counts):
    avg, reports = average(case.source)
    print(case.name, reports, flush=True)
    require(any(row[2] == "replace" for row in reports), "no replacement")
    base = case.trace(case.source, folder, case.h)
    print(case.name, "SW", case.metrics(base), flush=True)
    verify_source(case, base, folder)
    if case.ac:
        n = round(.02/case.period)
        print("previous line cycle SW", case.levels(base[:, -2*n:-n]))
    short = case.trace(case.source, folder, case.h, True)
    traces = {"switch": base}
    for fault, model in [("normal", avg), ("invert", average(case.source, "invert")[0]),
                         ("omit", average(case.source, "omit")[0])]:
        steps = [case.h]
        if fault == "normal":
            steps += [case.period/m for m in (20, 8, 4, 2, 1, .5, .25) if case.period/m > case.h]
            steps += [case.period*m for m in (8, 16, 32, 64)]
        for dt in steps:
            print(case.name, fault, dt*1e6, "us", end=" ", flush=True)
            prediction = passed = False
            try:
                test = case.trace(model, folder, dt, True)
                diff = relative(case.levels(test[:, -50:]), case.levels(short[:, -50:]))
                prediction = np.all(diff <= 1)
                print("short", diff, end=" ", flush=True)
            except ValueError as exc:
                print("short failure", exc)
            try:
                y = case.trace(model, folder, dt)
                passed = case.assess(base, y)
                if fault == "normal" and dt == case.period/2:
                    traces["average"] = y
                if fault == "omit":
                    traces["omit"] = y
            except ValueError as exc:
                print("full failure", exc, flush=True)
            counts[int(prediction), int(passed)] += 1
            print("verdict", case.name, fault, dt*1e6, bool(prediction), bool(passed), flush=True)
            if dt >= 4*case.period and not passed:
                break
    return traces


def two_stage():
    # 24 V -> synchronous boost -> common DC link -> synchronous buck.
    d = dict(version=23, parts={}, nets={}, layout={},
             simulation=dict(timeStep_s=1e-7, stopTime_s=.02, integrationMethod="trapezoidal"))
    rail = add(d, "dc", voltage_V=24)
    bus = add(d, "capacitor", capacitance_F=220e-6, initialVoltage_V=48, esr_ohm=0)
    out = add(d, "capacitor", capacitance_F=100e-6, initialVoltage_V=12, esr_ohm=0)
    first = add(d, "inductor", inductance_H=100e-6, initialCurrent_A=1, dcr_ohm=.15)
    last = add(d, "inductor", inductance_H=47e-6, initialCurrent_A=2, dcr_ohm=.1)
    load = add(d, "resistor", resistance_ohm=6)
    a, b, c, e = [add(d, "nmos") for _ in range(4)]
    wire(d, rail+".p", first+".p")
    wire(d, first+".n", a+".s", b+".d")
    wire(d, bus+".p", a+".d", c+".d")
    wire(d, last+".p", c+".s", e+".d")
    wire(d, last+".n", out+".p", load+".p")
    wire(d, add(d, "ground")+".ref", rail+".n", b+".s", e+".s", bus+".n", out+".n", load+".n")
    for pos, neg, duty in [(b, a, .5), (c, e, .25)]:
        pwm = add(d, "pwm", frequency_Hz=100000, duty=duty)
        inv = add(d, "not")
        wire(d, pwm+".out", pos+".g", inv+".in")
        wire(d, inv+".out", neg+".g")
    load_step(d, 6, 4, .01)
    return Case("cascade", prepare(d), 1e-5, out, .01)


def holdout():
    d = example("pfc-dq-switch")
    d["simulation"]["stopTime_s"] = .24
    yield Case("dq", d, 16e-6, one(d, "capacitor"), .02, True)
    yield two_stage()


def rejection():
    d = example("synchronous-buck")
    par(d, "constant")["value"] = .2  # Overlap with the 27.5% upper gate.
    for name, source in [("overlap", d), ("resonant", example("cllc-switch")),
                         ("diode", example("interleaved-buck"))]:
        _, reports = average(source)
        print(name, reports)
        require(reports and all(row[2] == "reject" for row in reports), name)


def benchmark(case, folder):
    avg, reports = average(case.source)
    coarse = case.period/2
    times = []
    print(case.name, reports, flush=True)
    for _ in range(5):
        row = []
        for doc, dt in [(case.source, case.h), (avg, case.h), (avg, coarse)]:
            model = deepcopy(doc)
            model["simulation"].update(timeStep_s=dt, outputStep_s=coarse)
            _, ms = run(model, folder)
            row.append(ms[0])
        print("ms", np.array(row), flush=True)
        times.append(row)
    a, b, c = np.median(times, axis=0)
    print("median", a, b, c, "ratios", a/b, b/c, a/c, "range/median %",
          100*np.ptp(times, axis=0)/[a, b, c], flush=True)


def sampled(folder, counts):
    # Diagnostic fixture only. Replace fixed gating in the test bench with current control.
    case = next(development())
    doc = case.source
    pwm = one(doc, "pwm")
    cmp = one(doc, "comparator")
    low = node(doc, cmp+".out")
    high = node(doc, pwm+".out")
    drop(doc, {cmp, one(doc, "constant"), one(doc, "carrier")})
    nets = doc["nets"]
    inv = add(doc, "not")
    nets[low].append(inv+".out")
    nets[high].append(inv+".in")
    freq = 1/case.period
    doc["parts"][pwm].update(type="dutyPwm", parameters=dict(frequency_Hz=freq))
    pin = one(doc, "inductor")+".n"
    out = node(doc, pin)
    sensor = add(doc, "currentSensor", gain=1)
    nets[out].remove(pin)
    nets[out].append(sensor+".n")
    wire(doc, pin, sensor+".p")
    clock = dict(mode="fixed", frequency_Hz=freq, phase_deg=0)
    signal = wire(doc, sensor+".out")
    sample = block(doc, "sampler", signal, soc=clock)
    error = calc(doc, "2.7-x", sample)
    pi = block(doc, "pi", error, kp=.04, ki=1000, initialIntegral=.275, min=0, max=.95,
               sampleClock=clock)
    nets[pi].append(pwm+".duty")
    doc["nets"] = {n: pins for n, pins in nets.items() if pins}
    plain, reports = average(doc)
    print("sampled", reports)
    corrected = deepcopy(plain)
    v = add(corrected, "voltageSensor", gain=1)
    corrected["nets"][out].append(v+".p")
    corrected["nets"][node(doc, one(doc, "ground")+".ref")].append(v+".n")
    # Approximate D = Vo/Vin, then subtract half the current rise.
    scale = 2*freq*par(doc, "inductor")["inductance_H"]
    vin = par(doc, "dc")["voltage_V"]
    valley = calc(corrected, f"x1-({vin}-x2)*x2/({vin}*{scale})", signal, wire(corrected, v+".out"))
    pin = one(doc, "sampler")+".in"
    corrected["nets"][signal].remove(pin)
    corrected["nets"][valley].append(pin)
    predictions = []
    for short in (True, False):
        base = case.trace(doc, folder, case.h, short)
        print("sampled SW", case.levels(base[:, -50:]) if short else case.metrics(base))
        for model in (plain, corrected):
            y = case.trace(model, folder, case.h, short)
            if short:
                diff = relative(case.levels(y[:, -50:]), case.levels(base[:, -50:]))
                predictions.append(np.all(diff <= 1))
                print("short errors", diff)
            else:
                counts[int(predictions.pop(0)), int(case.assess(base, y))] += 1


def reverse_current(folder):
    case = next(development())
    doc = case.source
    supply = add(doc, "signalCurrent", gain=1)
    for pin, end in [(".n", ".p"), (".p", ".n")]:
        doc["nets"][node(doc, case.voltage+pin)].append(supply+end)
    wire(doc, add(doc, "constant", value=6)+".out", supply+".in")
    for gap in (50e-9, 0):
        par(doc, "carrier")["phase_deg"] = gap*360/case.period
        cmd = driver(doc, one(doc, "comparator")+".minus")
        doc["parts"][cmd]["parameters"]["value"] = .275+2*gap/case.period
        avg, reports = average(doc)
        print("reverse", reports)
        for model in (doc, avg):
            y = case.trace(model, folder, case.h)
            print("reverse last 50", case.levels(y[:, -50:]))


def phase(folder):
    case = list(development())[1]
    for angle in (180, 0):
        doc = case.source
        doc["parts"][ids(doc, "carrier")[1]]["parameters"]["phase_deg"] = angle
        doc["simulation"].pop("outputStep_s", None)
        wave, _ = run(doc, folder)
        line = sum(wave[k+"_A"] for k in ids(doc, "inductor"))
        t = np.arange(32*1250)*case.h+.22
        tail = np.interp(t, wave["time"], line).reshape(-1, 32)
        print("phase", angle, "within-period rms A", rms(tail-tail.mean(axis=1, keepdims=True)),
              "line rms A", rms(tail.mean(axis=1)))


def delay(folder):
    doc = average(two_stage().source)[0]
    source = ids(doc, "signalVoltage")[0]
    doc["parts"][source]["record"] = dict(voltage=True)
    command = driver(doc, source+".in")
    doc["parts"][command]["record"] = dict(output=True)
    doc["simulation"].update(stopTime_s=20e-6, timeStep_s=5e-6)
    wave, _ = run(doc, folder)
    print("cascade: time, command, first pole", wave["time"], wave[command+"_out"],
          wave[source+"_V"])


def verify_source(case, base, folder):
    # Check that expansion and renaming preserved the original switched waveforms.
    paths = {"pfc": "pfc", "dq": "pfc-dq-switch", "buck": "synchronous-buck"}
    if case.name not in paths:
        return
    raw = prepare(read("examples/"+paths[case.name]+".litzsim"))
    for key, sub in raw.get("subcircuits", {}).items():
        raw["subcircuits"][key] = prepare(sub)
    if case.name == "buck":
        load_step(raw, 1, .75, .003)
    raw["simulation"] = case.source["simulation"]
    original = case.trace(raw, folder, case.h)
    print("max abs cycle delta after expansion", case.name, abs(original-base).max(axis=1))


def draw(traces, path):
    import matplotlib.pyplot as plt

    fig, axes = plt.subplots(1, 3, figsize=(13, 4), layout="constrained")
    for ax, (name, title, row, start, end) in zip(axes, [
            ("pfc", "Two-phase PFC  /  load step", 0, 30, 120),
            ("cascade", "Boost + buck  /  load step", 0, 9.8, 11.6),
            ("dq", "DQ PFC  /  final line cycle", 1, 220, 240)]):
        case, curves = traces[name]
        for key, color, style, label in [
                ("switch", "#143c67", "-", "Switching"),
                ("average", "#e17614", "--", "Average"),
                ("omit", "#9b3176", ":", "Missing rail current")]:
            if key == "omit" and name != "dq":
                continue
            y = curves[key][row]
            ax.plot((np.arange(y.size)+.5)*case.period*1000, y, style,
                    lw=2.8 if key == "switch" else 1.8, label=label, color=color)
        if start < 1000*case.step:
            ax.axvline(case.step*1000, color="#657888", lw=1, ls=":")
        ax.set_xlim(start, end)
        ax.set_xlabel("Time (ms)")
        ax.set_ylabel("Line current (A)" if row else "Output voltage (V)")
        ax.set_title(title, loc="left", weight="bold", color="#143c67", pad=12)
        ax.spines[["top", "right"]].set_visible(False)
        ax.grid(alpha=.2)
    fig.legend(*axes[-1].get_legend_handles_labels(), loc="outside lower center",
               frameon=False, ncol=3)
    fig.savefig(path, dpi=145)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("group", choices=["dev", "holdout", "reject", "time", "diagnostics", "all"])
    parser.add_argument("--plot", type=Path, help="write the summary plot with all")
    args = parser.parse_args()
    np.set_printoptions(precision=6, linewidth=160)
    with TemporaryDirectory(dir="tmp") as work:
        folder = Path(work)
        if args.group in ("all", "reject"):
            rejection()
        if args.group == "time":
            for case in (*development(), *holdout()):
                benchmark(case, folder)
        traces = {}
        counts = np.zeros((2, 2), dtype=int)
        for group, cases in [("dev", development), ("holdout", holdout)]:
            if args.group in ("all", group):
                for case in cases():
                    traces[case.name] = (case, sweep(case, folder, counts))
        if args.group in ("all", "diagnostics"):
            sampled(folder, counts)
            reverse_current(folder)
            phase(folder)
            delay(folder)
        if counts.sum():
            print("short x full (fail, pass)", counts)
        if args.plot:
            require(args.group == "all", "plot requires all")
            draw(traces, args.plot)
