"""Reproduce the #251 light-load PI buck comparison on Windows."""

import argparse
import ctypes
from ctypes import wintypes
from datetime import datetime
import json
import os
from pathlib import Path
import statistics
import subprocess
from tempfile import TemporaryDirectory
from uuid import uuid4

import numpy as np

from prepare_cli import replace_once
from run_comparison import CASES, HERE, RpcError, rpc, save_plecs_data
from summarize import read_wave, right_grid


METHODS = ("dopri", "be", "trap")
TOLERANCES = (1e-3, 1e-4, 1e-5, 1e-6)
WINDOWS = ((0.005, 0.010), (0.025, 0.030))
LIMITS = np.array([1, 5, 1, 1, 1, 1])
METRICS = ("voltage_mean_V", "voltage_ripple_Vpp", "current_mean_A",
           "current_rms_A", "current_peak_A", "pwm_mean")


def prepare_inputs(work, model, *, rated=False, pi_without_zc=False):
    example = CASES["buck_analog_pi"]
    circuit = json.loads(example.read_text(encoding="utf-8"))
    if not rated:
        for part in ("R1", "R2"):
            circuit["parts"][part]["parameters"]["resistance_ohm"] = 200
    source = work / ("rated-pi.litzsim" if rated else "light-pi.litzsim")
    source.write_text(json.dumps(circuit, indent=2), encoding="utf-8")

    basename = "litzsim_226_buck_analog_pi"
    original = (HERE / f"{basename}.plecs").read_text(encoding="ascii")
    text = replace_once(original, f'Name "{basename}"', f'Name "{model.stem}"')
    if not rated:
        for resistance in ("2.5", "5"):
            text = replace_once(text, f'Variable "R"\n        Value "{resistance}"',
                                'Variable "R"\n        Value "200"')
    if pi_without_zc:
        # Keep the original output clamp and conditional derivative while
        # testing the model without its two explicit C-Script events.
        text = replace_once(text, 'Variable "NumZCSignals"\n        Value "2"',
                            'Variable "NumZCSignals"\n        Value "0"')
        text = replace_once(text, r"ZCSignal(0) = raw - lower;\nZCSignal(1) = raw - upper;\n", "")
    # Clone the existing voltage probe, output and signal connection for L1.
    terminal = '  Terminal {\n    Type Output\n    Index "7"\n  }\n'
    text = replace_once(text, "  Schematic {", terminal + "  Schematic {")
    first = text.index('    Component {\n      Type PlecsProbe\n      Name "Probe_v_out"')
    last = text.index('    Component {\n      Type PlecsProbe\n      Name "Probe_gate"')
    probe = text[first:last].replace("v_out", "i_l").replace('"C1"', '"L1"')
    probe = probe.replace("Capacitor voltage", "Inductor current")
    probe = probe.replace('Value "1"', 'Value "7"').replace(", 65]", ", 245]")
    text = text[:last] + probe + text[last:]
    first = text.index('    Connection {\n      Type Signal\n      SrcComponent "Probe_v_out"')
    last = text.index('    Connection {\n      Type Signal\n      SrcComponent "Probe_gate"')
    text = text[:last] + text[first:last].replace("v_out", "i_l") + text[last:]
    model.write_text(text, encoding="ascii")
    return source, circuit["simulation"]


def run_plecs(name, work, label, options, tolerance, get_cpu, server, grid):
    start = get_cpu(server)
    try:
        result = rpc("plecs.simulate", name, {"SolverOpts": {**options, "RelTol": tolerance}})
    except RpcError as error:
        cpu = get_cpu(server) - start
        if "Encountered 1001 consecutive zero-crossings" not in str(error):
            raise
        message = str(error).replace(name, "light-pi")
        print(f"{label}: {message.splitlines()[0]}", flush=True)
        return cpu, None, message
    cpu = get_cpu(server) - start
    save_plecs_data(work / label, result, grid)
    voltage, pwm, _, _, _, _, current = np.asarray(result["Values"])
    return cpu, observe(grid, voltage, current, pwm), None


def run_cli(cli, method, source, path, get_cpu, audit=False):
    env = os.environ.copy()
    env.pop("LITZSIM_COMPARE_TRACE", None)
    env.pop("LITZSIM_COMPARE_TRAPEZOID", None)
    if method == "trap":
        env["LITZSIM_COMPARE_TRAPEZOID"] = "1"
    command = [str(cli), "run", str(source), str(path)]
    if not audit:
        command.append("--no-audit")
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          encoding="utf-8") as process:
        stdout, stderr = process.communicate()
        if process.returncode:
            raise RuntimeError(stdout or stderr)
        # CPython on Windows retains the original process handle after exit.
        cpu = get_cpu(int(process._handle))
    reply = json.loads(stdout)
    if audit:
        return reply["audit"]["workCounters"]
    if reply.get("auditStatus") != "skipped":
        raise ValueError("timed CLI run must skip audit")
    return cpu


def observe(grid, voltage, current, pwm):
    if not np.all(np.isfinite([voltage, current, pwm])):
        raise ValueError("non-finite waveform samples")
    if not np.all(np.isin(pwm, (0, 1))):
        raise ValueError("PWM must be the binary gate signal")
    np.testing.assert_allclose([voltage[0], current[0]], [5, 1.85], rtol=0, atol=1e-9)
    rows = []
    for start, end in WINDOWS:
        first, last = (np.argmin(abs(grid - edge)) for edge in (start, end))
        np.testing.assert_allclose(grid[[first, last]], [start, end], rtol=0, atol=1e-14)
        window = slice(first, last + 1)
        time, v, i, gate = (channel[window] for channel in (grid, voltage, current, pwm))
        duration = time[-1] - time[0]
        rows.append([np.trapezoid(v, time) / duration, np.ptp(v),
                     np.trapezoid(i, time) / duration,
                     np.sqrt(np.trapezoid(i**2, time) / duration), i.max(),
                     np.trapezoid(gate, time) / duration])
    return np.asarray(rows)


def solver_options(grid):
    return {"Solver": "dopri", "TimeSpan": float(grid[-1]), "Refine": 1, "Timeout": 90,
            "OutputTimes": grid.tolist(), "OutputTimesOption": "specified"}


def recording_grid(settings):
    stop, step = settings["stopTime_s"], settings["timeStep_s"]
    grid = np.arange(round(stop / step) + 1) * step
    grid[-1] = stop
    return grid


def verify_rated(work, model_dir):
    results = []
    for candidate, label in ((False, "rated-original"), (True, "rated-pi-without-zc")):
        model = model_dir / f"litzsim_251_rated_{uuid4().hex}.plecs"
        _, settings = prepare_inputs(work, model, rated=True, pi_without_zc=candidate)
        grid = recording_grid(settings)
        rpc("plecs.load", str(model))
        try:
            result = rpc("plecs.simulate", model.stem, {
                "SolverOpts": {**solver_options(grid), "RelTol": TOLERANCES[0]}})
            save_plecs_data(work / label, result, grid)
            results.append(result)
        finally:
            rpc("plecs.close", model.stem)
    # Identical recorded waveforms establish the 1e-4 metric gate and preserve
    # the original comparison's displayed deltas for any unchanged LitzSim run.
    if any(not np.array_equal(results[0][key], results[1][key]) for key in ("Time", "Values")):
        raise ValueError("rated waveforms differ; assess the acceptance criteria before use")
    print("rated original and candidate: identical recording grids and waveforms", flush=True)


def delta(values, reference):
    if values is None or reference is None:
        return None
    if np.any(reference == 0):
        raise ValueError("zero reference requires an absolute error criterion")
    return 100 * (values - reference) / abs(reference)


def within_limits(difference, limits):
    return None if difference is None else bool(np.all(abs(difference) <= limits))


def as_list(values):
    return None if values is None else values.tolist()


def compare(args, model, source, settings, get_cpu, server):
    grid = recording_grid(settings)
    options = solver_options(grid)
    durations = {method: [] for method in METHODS}
    observations = {method: [] for method in METHODS}
    dopri_errors = []
    binaries = {"be": args.be_cli, "trap": args.trap_cli}

    started = datetime.now().astimezone().isoformat(timespec="seconds")
    rpc("plecs.load", str(model))
    try:
        # Round 0 is the single warmup per method. Precision and audit runs
        # follow the timing rounds so they cannot warm or interrupt a round.
        for trial in range(4):
            for method in METHODS:
                label = f"{method}-{trial}"
                if method == "dopri":
                    cpu, values, error = run_plecs(model.stem, args.work, label, options,
                                                   TOLERANCES[0], get_cpu, server, grid)
                    dopri_errors.append(error)
                else:
                    wave = args.work / f"{label}.wave"
                    cpu = run_cli(binaries[method], method, source, wave, get_cpu)
                    channels = right_grid(read_wave(wave), grid)
                    values = observe(grid, channels["VC_V"], channels["L1_A"],
                                     channels["CMP1_out"])
                if trial:
                    durations[method].append(cpu)
                    observations[method].append(values)
                print(f"{label}: {cpu:.6f} CPU s", flush=True)
        stopped = datetime.now().astimezone().isoformat(timespec="seconds")
        medians = {method: (np.median(values, axis=0) if all(v is not None for v in values) else None)
                   for method, values in observations.items()}
        references = [medians["dopri"]]
        refinement_errors = []
        for tolerance in TOLERANCES[1:]:
            label = f"dopri-{tolerance:.0e}"
            _, values, error = run_plecs(model.stem, args.work, label, options,
                                         tolerance, get_cpu, server, grid)
            references.append(values)
            refinement_errors.append(error)
            if error is None:
                print(f"{label}: completed", flush=True)
    finally:
        rpc("plecs.close", model.stem)

    precise = references[-1]
    refinement = [delta(new, old) for old, new in zip(references, references[1:])]
    summary = {
        "timing_start": started, "timing_end": stopped,
        "pi_without_zc": args.pi_without_zc,
        "windows_s": WINDOWS, "metrics": METRICS, "limits_percent": LIMITS.tolist(),
        "dopri_refinement": {
            "relative_tolerances": TOLERANCES,
            "observations": [as_list(values) for values in references],
            "delta_from_previous_percent": [as_list(values) for values in refinement],
            "precision_within_refinement_limits": within_limits(refinement[-1], LIMITS / 10),
            "product_errors_warmup_and_rounds": dopri_errors,
            "refinement_errors": refinement_errors,
        },
        "methods": {},
    }
    for method, values in medians.items():
        product_delta = delta(values, references[0])
        precise_delta = delta(values, precise)
        summary["methods"][method] = {
            "observations": as_list(values),
            "round_observations": [as_list(row) for row in observations[method]],
            "delta_from_product_percent": as_list(product_delta),
            "delta_from_precise_percent": as_list(precise_delta),
            "within_product_limits": within_limits(product_delta, LIMITS),
            "within_precise_limits": within_limits(precise_delta, LIMITS),
            "cpu_seconds": durations[method],
            "median_cpu_seconds": statistics.median(durations[method]),
        }
    for method, cli in binaries.items():
        summary["methods"][method]["work_counters"] = run_cli(
            cli, method, source, args.work / f"{method}-audit.wave", get_cpu, audit=True)
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--plecs-pid", required=True, type=int, help="server listening on 1080")
    parser.add_argument("--work", required=True, type=Path, help="fresh output directory")
    parser.add_argument("--be-cli", required=True, type=Path, help="unmodified Release CLI")
    parser.add_argument("--trap-cli", required=True, type=Path, help="method-selection Release CLI")
    parser.add_argument("--pi-without-zc", action="store_true",
                        help="verify the rated model before using the PI without explicit zero crossings")
    args = parser.parse_args()
    args.work = args.work.resolve()
    args.be_cli = args.be_cli.resolve(strict=True)
    args.trap_cli = args.trap_cli.resolve(strict=True)
    if "plecs.simulate" not in rpc("system.listMethods"):
        parser.error("PLECS RPC is unavailable")
    args.work.mkdir(parents=True)

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
    kernel.GetProcessTimes.argtypes = (wintypes.HANDLE, *([ctypes.POINTER(wintypes.FILETIME)] * 4))

    def get_cpu(handle):
        created, exited, system, user = (wintypes.FILETIME() for _ in range(4))
        if not kernel.GetProcessTimes(handle, ctypes.byref(created), ctypes.byref(exited),
                                      ctypes.byref(system), ctypes.byref(user)):
            raise ctypes.WinError(ctypes.get_last_error())
        return sum((t.dwHighDateTime << 32) | t.dwLowDateTime for t in (system, user)) / 1e7

    server = kernel.OpenProcess(0x1000, False, args.plecs_pid)  # PROCESS_QUERY_LIMITED_INFORMATION
    if not server:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        with TemporaryDirectory(dir=args.work) as tmp:
            if args.pi_without_zc:
                verify_rated(args.work, Path(tmp))
            model = Path(tmp) / f"litzsim_251_{uuid4().hex}.plecs"
            source, settings = prepare_inputs(args.work, model, pi_without_zc=args.pi_without_zc)
            summary = compare(args, model, source, settings, get_cpu, server)
    finally:
        kernel.CloseHandle(server)
    (args.work / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
