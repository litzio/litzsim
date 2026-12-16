"""#822. Run at repository root with Python 3, NumPy and the v0.10 CLI."""
import argparse
from copy import deepcopy
import json
from pathlib import Path
import struct
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter

import numpy as np


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def ids(doc, *types):
    return [k for k, v in doc["parts"].items() if v["type"] in types]


def one(doc, *types):
    matches = ids(doc, *types)
    require(len(matches) == 1, f"expected one {types}, got {matches}")
    return matches[0]


def par(doc, *types):
    return doc["parts"][one(doc, *types)]["parameters"]


def add(doc, kind, **params):
    parts = doc["parts"]
    k = f"Avg{len(parts)}"
    while k in parts:
        k += "x"
    parts[k] = dict(type=kind, parameters=params)
    doc["layout"][k] = dict(x=6*len(parts), y=40)
    return k


def wire(doc, *pins):
    nets = doc["nets"]
    name = f"wire{len(nets)}"
    while name in nets:
        name += "x"
    nets[name] = list(pins)
    return name


def node(doc, pin):
    matches = [n for n, pins in doc["nets"].items() if pin in pins]
    require(len(matches) == 1, f"missing or duplicate {pin}")
    return matches[0]


def flatten(doc):
    # Merge labels by text. Routes and layout are not under test.
    for field in ("routes", "bends"):
        doc.pop(field, None)
    nets = doc["nets"]
    groups = {}
    for k in ids(doc, "label"):
        text = doc["parts"][k]["parameters"]["text"].strip().lower()
        groups.setdefault(text, []).append(k)
    for group in groups.values():
        keep = node(doc, group[0]+".p")
        for k in group:
            name = node(doc, k+".p")
            if name != keep:
                nets[keep].extend(nets.pop(name))
            nets[keep].remove(k+".p")
            del doc["parts"][k], doc["layout"][k]


def average(source, *, correct=False, hold=True):
    """Recognize a single diode cell, preserving the controller and storage."""
    doc = deepcopy(source)
    p, nets = doc["parts"], doc["nets"]
    require(not any(x.get("disabled") for x in p.values()), "disabled part")
    require(not doc.get("subcircuits"), "subcircuit")
    flatten(doc)
    q, d, l, c, v, g = [one(doc, k) for k in
                        ("nmos", "diode", "inductor", "capacitor", "dc", "ground")]
    pwm = one(doc, "pwm", "dutyPwm")
    load = one(doc, "resistor", "variableResistor")
    allowed = {"nmos", "diode", "inductor", "capacitor", "dc", "ground", "pwm",
               "dutyPwm", "resistor", "variableResistor", "voltmeter", "currentSensor",
               "voltageSensor", "pi", "sampler", "sum", "constant", "limiter", "step", "ramp"}
    require(all(x["type"] in allowed for x in p.values()), "unsupported part")
    gate = node(doc, q+".g")
    require(set(nets[gate]) == {q+".g", pwm+".out"}, "gate not exclusively PWM")
    vin, out, ref = [node(doc, pin) for pin in (v+".p", c+".p", g+".ref")]
    buck = node(doc, q+".d") == vin
    require(not (correct and buck), "valley estimate is for boost only")
    sw = node(doc, q+(".s" if buck else ".d"))
    require(len({vin, out, ref, sw}) == 4, "shorted rails")
    expect = {v+".n": ref, c+".n": ref, load+".p": out, load+".n": ref,
              d+".a": ref if buck else sw, d+".k": sw if buck else out}
    if not buck:
        expect[q+".s"] = ref
    a, b = (sw, out) if buck else (vin, sw)
    cs = ids(doc, "currentSensor")
    if cs:
        sense = one(doc, "currentSensor")
        require(par(doc, "currentSensor").get("gain", 1) == 1, "sensor gain")
        mid = node(doc, sense+(".p" if buck else ".n"))
        require(mid not in (vin, out, ref, sw) and len(nets[mid]) == 2, "sensor branch")
        expect[sense+".p"], expect[sense+".n"] = (mid, b) if buck else (a, mid)
        a, b = (a, mid) if buck else (mid, b)
    expect[l+".p"], expect[l+".n"] = a, b
    for pin, dest in expect.items():
        require(node(doc, pin) == dest, "unsupported orientation or connection at "+pin)
    require(len(nets[sw]) == 3, "extra switch-node branch")
    for pin in (q+".d", q+".s", d+".a", d+".k"):
        nets[node(doc, pin)].remove(pin)
    del nets[gate]
    ron = par(doc, "nmos").get("onResistance_ohm") or 1e-5
    rd = par(doc, "diode").get("onResistance_ohm") or 1e-5
    vf = par(doc, "diode").get("forwardVoltage_V", 0)
    for k in (q, d):
        del p[k], doc["layout"][k]

    def math(expr, *inputs):
        k = add(doc, "mathFunction", inputCount=len(inputs), expression=expr)
        for j, name in enumerate(inputs, start=1):
            nets[name].append(f"{k}.in{j}")
        return wire(doc, k+".out")

    def port(kind, plus, minus, command):
        k = add(doc, kind, gain=1)
        nets[plus].append(k+".p")
        nets[minus].append(k+".n")
        nets[command].append(k+".in")

    if cs:
        current = node(doc, sense+".out")
    else:
        sense = add(doc, "currentSensor", gain=1)
        nets[a].remove(l+".p")
        nets[a].append(sense+".p")
        wire(doc, sense+".n", l+".p")
        current = wire(doc, sense+".out")

    freq = p[pwm]["parameters"]["frequency_Hz"]
    require(isinstance(freq, (float, int)) and freq > 0, "need numeric PWM frequency")
    fixed = dict(mode="fixed", frequency_Hz=freq, phase_deg=0)
    clocks = [x["parameters"][key] for x in p.values()
              for key in ("soc", "sampleClock") if key in x["parameters"]]
    center = any(s["mode"] == "onCenter" for s in clocks)
    for s in clocks:
        if s["mode"] == "fixed":
            require(s == fixed, "non-synchronous sample")
        else:
            require(s.get("pwm") == pwm and (s["mode"] == "onCenter" or
                    (s["mode"] == "pwm" and s["position"] == 0)), "unsupported clock")
            if not center:
                s.clear()
                s.update(fixed)
    if p[pwm]["type"] == "pwm":
        require(not clocks, "clock on standalone PWM")
        duty = wire(doc, add(doc, "constant", value=p[pwm]["parameters"]["duty"])+".out")
    else:
        duty = node(doc, pwm+".duty")
        if not center:
            nets[duty].remove(pwm+".duty")
        drivers = [pin.split(".")[0] for pin in nets[duty] if pin.endswith(".out")]
        require(len(drivers) == 1, "ambiguous duty")
        driver = p[drivers[0]]
        # The sampled PI already updates at period start. A second SOC
        # would read its left limit. A continuous PI needs a new hold.
        require(driver["type"] in ("pi", "step"), "unsupported duty driver")
        clock = driver["parameters"].get("sampleClock")
        if driver["type"] == "pi" and not clock and ids(doc, "sampler"):
            # Accept implicit inheritance only for a direct sampler -> sum -> PI.
            error = one(doc, "sum")
            sample = one(doc, "sampler")
            require(error+".out" in nets[node(doc, drivers[0]+".in")] and
                    any(pin.startswith(error+".in") for pin in nets[node(doc, sample+".out")]),
                    "unknown PI sample path")
            clock = p[sample]["parameters"]["soc"]
        if clock:
            require(clock == fixed or clock.get("position") == 0, "not at period start")
        elif hold:
            latch = add(doc, "sampler", soc=fixed)
            nets[duty].append(latch+".in")
            duty = wire(doc, latch+".out")
    if not center:
        del p[pwm], doc["layout"][pwm]
    duty = math("min(1,max(0,x))", duty)
    voltage = par(doc, "dc")["voltage_V"]
    require(all(isinstance(x, (int, float)) for x in (voltage, ron, rd, vf))
            and voltage > 0, "need numeric DC and device parameters")
    loss = f"((x1*{ron}+(1-x1)*{rd})*x2+(1-x1)*{vf})"
    if buck:
        drive = math(f"x1*{voltage}-{loss}", duty, current)
        port("signalCurrent", vin, ref, math("x1*x2", duty, current))
    else:
        sensor = add(doc, "voltageSensor", gain=1)
        nets[out].append(sensor+".p")
        nets[ref].append(sensor+".n")
        vo = wire(doc, sensor+".out")
        drive = math(f"(1-x1)*x3+{loss}", duty, current, vo)
        port("signalCurrent", ref, out, math("(1-x1)*x2", duty, current))
        if correct:
            sampler = one(doc, "sampler")
            require(sampler+".in" in nets[current] and
                    par(doc, "sampler")["soc"] == fixed, "not a valley sample")
            scale = voltage/(2*freq*par(doc, "inductor")["inductance_H"])
            valley = math(f"x1-{scale}*(1-{voltage}/max(x2,{voltage}))", current, vo)
            nets[current].remove(sampler+".in")
            nets[valley].append(sampler+".in")
    port("signalVoltage", sw, ref, drive)
    return doc


def read(path):
    return json.loads(Path(path).read_bytes())


def run(doc, folder, repeats=1):
    src, dst = folder/"copy.litzsim", folder/"result.litzwave"
    src.write_text(json.dumps(doc), encoding="utf-8")
    times = []
    for _ in range(repeats):
        dst.unlink(missing_ok=True)
        cli = Path("tmp/bin/litzsim.exe").resolve()
        start = perf_counter()
        result = subprocess.run([cli, "run", src, dst], capture_output=True)
        times.append(1000*(perf_counter()-start))
        require(not result.returncode, (result.stdout+result.stderr).decode()[:500])
        reply = json.loads(result.stdout)
        require(reply["ok"], reply)
        if reply["warnings"]:
            print("warnings", [x["code"] for x in reply["warnings"]])
        require(np.isclose(reply["integrationStep"]["applied_s"],
                           doc["simulation"]["timeStep_s"], atol=1e-15), reply)
    with dst.open("rb") as stream:
        magic, rows, size = struct.unpack("<8sQI", stream.read(20))
        require(magic == b"LITZWV02", magic)
        names = [c["name"] for c in json.loads(stream.read(size))]
        data = np.fromfile(stream, "<f8").reshape(rows, len(names))
    require(data[-1, 0] == doc["simulation"]["stopTime_s"] and
            np.isfinite(data).all(), "incomplete or nonfinite")
    return dict(zip(names, data.T)), np.round(times, 2)


def prepare(doc):
    doc = deepcopy(doc)
    for item in doc["parts"].values():
        item.pop("record", None)
        if item["type"] == "capacitor":
            item["record"] = {"voltage": True}
        if item["type"] == "inductor":
            item["record"] = {"current": True}
    return doc


def cycles(doc, wave, period):
    t = wave["time"]
    idx = np.searchsorted(t, np.arange(round(t[-1]/period)+1)*period-1e-13)
    require(np.allclose(t[idx], np.arange(len(idx))*period, atol=1e-13, rtol=0),
            "missing cycle boundary")
    y = np.array([wave[one(doc, "capacitor")+"_V"], wave[one(doc, "inductor")+"_A"]])
    area = (y[:, 1:]+y[:, :-1])*np.diff(t)/(2*period)
    return np.add.reduceat(area, idx[:-1], axis=1)[:, :len(idx)-1]


def current_loop(sampled):
    # Rebuild the private test fixture from a tracked example if absent.
    seed = Path("tmp/seed") / ("boost-const.litzsim" if sampled else "boost-cont.litzsim")
    if seed.exists():
        return prepare(read(seed))
    doc = duty_step(True, .5, .5, .01)
    flatten(doc)
    doc["simulation"] = dict(timeStep_s=1e-7, stopTime_s=.02)
    par(doc, "inductor").update(initialCurrent_A=0)
    par(doc, "capacitor").update(initialVoltage_V=100)
    pwm = one(doc, "dutyPwm")
    del doc["nets"][node(doc, pwm+".duty")]
    for k in (one(doc, "step"), one(doc, "voltmeter")):
        for pins in doc["nets"].values():
            pins[:] = [pin for pin in pins if not pin.startswith(k+".")]
        del doc["parts"][k], doc["layout"][k]
    pin = one(doc, "inductor")+".p"
    inputs = doc["nets"][node(doc, pin)]
    meter = add(doc, "currentSensor", gain=1)
    inputs[inputs.index(pin)] = meter+".p"
    wire(doc, meter+".n", pin)
    if sampled:
        sampler = add(doc, "sampler", soc=dict(mode="pwm", pwm=pwm, position=0))
        wire(doc, meter+".out", sampler+".in")
        meter = sampler
    error = add(doc, "sum", inputs="|+-", iconShape="round")
    pi = add(doc, "pi", kp=.005, ki=10, initialIntegral=.5, min=0, max=.95)
    wire(doc, add(doc, "constant", value=4)+".out", error+".in1")
    wire(doc, meter+".out", error+".in2")
    wire(doc, error+".out", pi+".in")
    wire(doc, pi+".out", pwm+".duty")
    return doc


def cases():
    def example(name):
        return prepare(read(f"examples/{name}.litzsim"))

    buck = example("buck")
    boost = example("boost-dcm")
    for doc in (buck, boost):
        doc["simulation"]["stopTime_s"] = .012
    yield "buck", buck, None
    yield "dcm", boost, None
    heavy = deepcopy(boost)
    par(heavy, "resistor")["resistance_ohm"] = 8
    yield "ccm", heavy, None
    losses = deepcopy(buck)
    par(losses, "nmos").update(onResistance_ohm=.05)
    par(losses, "diode").update(onResistance_ohm=.03, forwardVoltage_V=.6)
    par(losses, "capacitor").update(esr_ohm=.08)
    yield "loss", losses, None
    light = deepcopy(buck)
    r = light["parts"][one(light, "resistor")]
    r.update(type="variableResistor", parameters={})
    step = add(light, "step", before=2, after=50, stepTime_s=.006)
    wire(light, step+".out", one(light, "variableResistor")+".r")
    yield "light", light, None
    for name, doc, target in [
        ("voltage", example("buck-voltage-loop"), 3),
        ("cont", current_loop(False), 4.4),
        ("valley", current_loop(True), 4.4),
    ]:
        doc["simulation"]["stopTime_s"] = .04
        ref = doc["parts"][one(doc, "constant")]
        start = ref["parameters"]["value"]
        ref.update(type="step", parameters=dict(before=start, after=target, stepTime_s=.02))
        yield name, doc, (.02, int(name != "voltage"), target-start)
    yield "dual", example("buck-dual-loop"), (.006, 1, 1)


def metrics(y, period, step):
    final = y[:, -10:].mean(axis=1)
    if not step:
        return final
    when, row, size = step
    k = round(when/period)
    delta = (y[row, k:]-final[row])/size
    outside = np.flatnonzero(abs(delta) > .02)
    end = 1 if not outside.size else outside[-1]+2
    return np.r_[y[:, k-10:k].mean(axis=1), final, max(0, delta.max())*100,
                 end*period*1e6 if end <= delta.size else np.nan]


def errors(x, ref):
    diff = np.divide(abs(x-ref)*100, abs(ref), where=ref != 0, out=np.full_like(x, np.inf))
    if len(x) > 2:
        diff[-2] = abs(x[-2]-ref[-2])
    return diff


def compare(folder, plot):
    traces = {}
    for name, doc, step in cases():
        period = 1/par(doc, "pwm", "dutyPwm")["frequency_Hz"]
        h = doc["simulation"]["timeStep_s"]
        n = round(.001/period)
        wave, _ = run(doc, folder)
        base = cycles(doc, wave, period)
        traces[name] = [base]
        ref = metrics(base, period, step)
        print(name, "SW", ref, "startup max", base[:, :n].max(axis=1),
              "i min last", wave[one(doc, "inductor")+"_A"][wave["time"] >= wave["time"][-1]-10*period].min())
        modes = [("avg", {})]
        if name == "valley":
            modes.append(("correct", dict(correct=True)))
        if name == "cont":
            modes.append(("free", dict(hold=False)))
        for mode, options in modes:
            avg = average(doc, **options)
            for dt in dict.fromkeys([h, period/20, period/5, period/2, period]):
                avg["simulation"]["timeStep_s"] = dt
                w, _ = run(avg, folder)
                y = cycles(avg, w, period)
                if round(dt*1e6, 5) == {"light": 2, "dual": .5, "valley": 5}.get(name):
                    traces[name].append(y)
                x = metrics(y, period, step)
                print(name, mode, round(dt*1e6, 4), x, "err", errors(x, ref),
                      "startup max diff", abs(y[:, :n]-base[:, :n]).max(axis=1), flush=True)
    if plot:
        draw(traces, plot)


def benchmark(folder):
    # Only length, time grid and recording change within a pair.
    lengths = {"buck": (1.2, 2), "ccm": (.06, .5), "dual": (12, .5),
               "voltage": (10, 5), "cont": (20, 5), "valley": (20, 5)}
    for name, source, _ in cases():
        if name not in lengths:
            continue
        short, us = lengths[name]
        fine = source["simulation"]["timeStep_s"]
        coarse = us*1e-6
        avg = average(source, correct=name == "valley")
        for ms in (short, 100):
            medians = []
            for model, dt, save in [(source, fine, None), (source, fine, coarse),
                                    (avg, fine, coarse), (avg, coarse, coarse)]:
                doc = deepcopy(model)
                sim = doc["simulation"]
                sim.update(stopTime_s=ms/1000, timeStep_s=dt)
                if save:
                    sim.update(outputStep_s=save)
                w, times = run(doc, folder, 3)
                medians.append(np.median(times))
                print(name, ms, len(w), len(w["time"]), dt, save, times, flush=True)
                del w
            print("median", name, ms, np.array(medians), medians[1]/medians[-1], flush=True)


def duty_step(boost, before, after, when):
    doc = prepare(read("examples/boost-dcm.litzsim" if boost else "examples/buck.litzsim"))
    pwm = one(doc, "pwm")
    doc["parts"][pwm]["type"] = "dutyPwm"
    del par(doc, "dutyPwm")["duty"]
    step = add(doc, "step", before=before, after=after, stepTime_s=when)
    wire(doc, step+".out", pwm+".duty")
    if boost:
        par(doc, "resistor").update(resistance_ohm=50)
        par(doc, "inductor").update(inductance_H=.0002, initialCurrent_A=3.24)
        par(doc, "capacitor").update(capacitance_F=.0001, initialVoltage_V=96)
    doc["simulation"]["stopTime_s"] = .03 if boost else .002
    return doc


def diagnostics(folder):
    doc = duty_step(True, .5, .52, .010003)
    for label, model in [("switch", doc), ("hold", average(doc)),
                         ("free", average(doc, hold=False))]:
        if label != "switch":
            model["simulation"]["timeStep_s"] = 5e-7
        w, _ = run(model, folder)
        y = cycles(doc, w, 1e-5)
        control = deepcopy(model)
        par(control, "step")["after"] = .5
        z, _ = run(control, folder)
        dv = y[0]-cycles(doc, z, 1e-5)[0]
        print("inverse", label, dv[999:1004], dv[1001:].min(), dv[-10:].mean())
        if label == "hold":
            model["parts"][one(model, "signalVoltage")]["record"] = {"voltage": True}
            z, _ = run(model, folder)
            print("sensor ramp", z["time"][:5], z[one(model, "signalVoltage")+"_V"][:5],
                  z[one(model, "capacitor")+"_V"][:5])
    doc = duty_step(False, 1.1, -.1, .001)
    for model in [doc, average(doc)]:
        w, _ = run(model, folder)
        print("clamp", cycles(doc, w, 1e-5)[:, [99, 199]])
    for name, source, _ in cases():
        if name == "dual":
            for model in [source, average(source)]:
                k = next(x for x in ids(model, "sampler")
                         if model["parts"][x]["parameters"]["soc"]["mode"] == "onCenter")
                model["parts"][k]["record"] = {"output": True}
                w, _ = run(model, folder)
                t = w["time"][1:][np.diff(w[k+"_out"]) != 0]
                print("center us", t[(t >= .006) & (t < .00605)]*1e6)
        if name == "light":
            w, _ = run(source, folder)
            i = w[one(source, "inductor")+"_A"]
            print("zero after step", w["time"][(w["time"] > .006) & (i < 1e-5)][0])
        if name in ("cont", "valley"):
            source["simulation"]["stopTime_s"] = .1
            avg = average(source, correct=name == "valley")
            avg["simulation"]["timeStep_s"] = 5e-6
            for model in (source, avg):
                w, _ = run(model, folder)
                print(name, "100 ms", metrics(cycles(source, w, 1e-5), 1e-5, (.02, 1, .4)))


def draw(traces, path):
    import matplotlib.pyplot as plt

    fig, axes = plt.subplots(1, 3, figsize=(13, 4), layout="constrained")
    for ax, name, title, row, when, left, right in [
        (axes[0], "dual", "Buck  /  load step", 1, 6, 5.9, 6.45),
        (axes[1], "valley", "Boost  /  valley sampling", 1, 20, 17, 40),
        (axes[2], "light", "Buck  /  light load", 0, 6, 5.9, 6.9),
    ]:
        ax.axvline(when, color="#8194a6", lw=1, ls=":")
        for y, style, color, label in zip(traces[name], ["-", "--", ":"],
                                         ["#174678", "#ce5514", "#008266"],
                                         ["Switching", "Average", "Valley correction"]):
            ax.plot((np.arange(y.shape[1])+.5)*.01, y[row], style, color=color,
                    label=label, lw=2.6 if style != "--" else 1.8)
        ax.set_xlim(left, right)
        ax.set_ylabel("Inductor current (A)" if row else "Output voltage (V)")
        ax.set_xlabel("Time (ms)")
        ax.set_title(title, loc="left", weight="bold", color="#153757", pad=12)
        ax.grid(alpha=.18)
        ax.spines[["top", "right"]].set_visible(False)
    axes[0].set_ylim(1.9, 3.15)
    axes[1].set_ylim(3.85, 5.2)
    axes[2].set_ylim(2, 11)
    handles, labels = axes[1].get_legend_handles_labels()
    fig.legend(handles, labels, loc="outside lower center", ncol=3, frameon=False)
    fig.savefig(path, dpi=155)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--time", action="store_true", help="only time the CLI")
    parser.add_argument("--plot", type=Path, help="save a cycle-average comparison")
    args = parser.parse_args()
    np.set_printoptions(precision=6, linewidth=180)
    with TemporaryDirectory(dir="tmp") as work:
        if args.time:
            benchmark(Path(work))
        else:
            compare(Path(work), args.plot)
            diagnostics(Path(work))
