"""Run the local PLECS 5.0 boost demo and the LitzSim comparison kernel."""

import argparse
from pathlib import Path
import json
import re
import shutil
import statistics
import subprocess
from tempfile import TemporaryDirectory
from uuid import uuid4

import numpy as np

from run_comparison import HERE, REPO, method_input, rpc, save_plecs_data
from summarize import read_wave, right_grid

MODEL = "boost_converter"
CIRCUIT = REPO / "tests/fixtures/demo-boost.litzsim"
METHODS = ("dopri", "be", "discrete", "trap")
WINDOW_START = 0.098
ERROR_LIMITS_PERCENT = np.array([1.0, 5.0])


def build_runner(output):
    source = output / "runner"
    source.mkdir()
    shutil.copyfile(HERE / "demo_runner.rs", source / "main.rs")
    shutil.copyfile(REPO / "Cargo.lock", source / "Cargo.lock")
    core = json.dumps((REPO / "crates/litzsim-core").as_posix())
    (source / "Cargo.toml").write_text(f"""[package]
name = "plecs-demo-runner"
version = "0.0.0"
edition = "2024"

[[bin]]
name = "plecs-demo-runner"
path = "main.rs"

[dependencies]
litzsim-core = {{ path = {core} }}

[workspace]
""", encoding="utf-8")
    target = source / "target"
    subprocess.run(["cargo", "build", "--release", "--manifest-path", str(source / "Cargo.toml"),
                    "--target-dir", str(target)], check=True)
    return target / "release/plecs-demo-runner.exe"


def replace_once(text, pattern, replacement):
    updated, count = re.subn(pattern, replacement, text, flags=re.MULTILINE)
    if count != 1:
        raise ValueError(f"Installed {MODEL} does not match {pattern!r} ({count} matches)")
    return updated


def prepare_model(source, output):
    model = source.read_text(encoding="ascii")
    name = output.stem
    model = replace_once(model, rf'^  Name\s+"{MODEL}"$', f'  Name "{name}"')
    model = replace_once(model, r'^      Type\s+Mosfet$', "      Type MosfetWithDiode")
    model = replace_once(model, r'^  Schematic \{$', """  Terminal {
    Type Output
    Index "1"
  }
  Schematic {""")
    # Remove both scope inputs, leaving electrical measurements and wiring intact.
    for meter in ("Am1", "Vm1"):
        model = replace_once(model, rf'^    Connection \{{\n'
                             rf'      Type\s+Signal\n      SrcComponent\s+"{meter}"\n'
                             r'(?:(?!^    \}).*\n)*?      DstComponent\s+"Scope"\n'
                             r'      DstTerminal\s+\d+\n    \}\n', "")
    model = replace_once(model, r'^    Component \{\n      Type\s+Scope\n'
                         r'      Name\s+"Scope"\n(?:(?!^    \}).*\n)*    \}', """    Component {
      Type Output
      Name "v_out"
      Show on
      Position [440, 75]
      Direction right
      Flipped off
      LabelPosition south
      Parameter {
        Variable "Index"
        Value "1"
        Show off
      }
    }""")
    # PLECS expects the component list before the connection list.
    model = replace_once(model, r"^    Annotation \{$", """    Connection {
      Type Signal
      SrcComponent "Vm1"
      SrcTerminal 3
      DstComponent "v_out"
      DstTerminal 1
    }
    Annotation {""")
    model = re.sub(r'(?m)^DemoSignature "[^"\n]*"\n?$', "", model)
    output.write_text(model, encoding="ascii")
    return name


def run_plecs(name, method, grid, step, cpu_seconds, server):
    opts = {"Solver": method, "TimeSpan": float(grid[-1]), "FixedStep": step, "Refine": 1,
            "OutputTimes": grid.tolist(), "OutputTimesOption": "specified"}
    start = cpu_seconds(server)
    result = rpc("plecs.simulate", name, {"SolverOpts": opts})
    return cpu_seconds(server) - start, result


def run_litzsim(runner, circuit, output, cpu_seconds):
    with subprocess.Popen([str(runner), str(circuit), str(output)],
                          stderr=subprocess.PIPE, text=True, encoding="utf-8") as proc:
        _, diagnostics = proc.communicate()
        if proc.returncode:
            raise RuntimeError(diagnostics)
        if diagnostics:
            print(diagnostics.rstrip())
        # CPython on Windows retains the original process handle after exit.
        return cpu_seconds(int(proc._handle))


def compare(source, output, runner, pid):
    import ctypes
    from ctypes import wintypes

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
    kernel.GetProcessTimes.argtypes = (wintypes.HANDLE, *([ctypes.POINTER(wintypes.FILETIME)] * 4))

    def cpu_seconds(handle):
        created, exited, system, user = (wintypes.FILETIME() for _ in range(4))
        if not kernel.GetProcessTimes(handle, ctypes.byref(created), ctypes.byref(exited),
                                      ctypes.byref(system), ctypes.byref(user)):
            raise ctypes.WinError(ctypes.get_last_error())
        return sum((t.dwHighDateTime << 32) | t.dwLowDateTime for t in (system, user)) / 1e7

    settings = json.loads(CIRCUIT.read_text(encoding="utf-8"))["simulation"]
    step, stop = settings["timeStep_s"], settings["stopTime_s"]
    grid = np.arange(round(stop / step) + 1) * step
    grid[-1] = stop
    durations = {method: [] for method in METHODS}
    measurements = {method: [] for method in METHODS}
    inputs = {method: method_input(CIRCUIT, output / f"{method}.litzsim", method)
              for method in ("be", "trap")}
    server = kernel.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
    if not server:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        with TemporaryDirectory(prefix="litzsim-plecs-") as tmp:
            model = Path(tmp) / f"litzsim_232_{uuid4().hex}.plecs"
            name = prepare_model(source, model)
            rpc("plecs.load", str(model))
            try:
                for trial in range(1, 4):
                    for method in METHODS:
                        stem = output / f"{method}-{trial}"
                        if method in ("dopri", "discrete"):
                            cpu, result = run_plecs(name, method, grid, step, cpu_seconds, server)
                            save_plecs_data(stem, result, grid)
                            voltage, = np.asarray(result["Values"])
                        else:
                            path = stem.with_suffix(".litzwave")
                            cpu = run_litzsim(runner, inputs[method], path, cpu_seconds)
                            voltage = right_grid(read_wave(path), grid)["VC_V"]
                        first = round(WINDOW_START / step)
                        t, v = grid[first:], voltage[first:]
                        if not np.all(np.isfinite(v)):
                            raise ValueError(f"{stem.name}: non-finite voltage")
                        measurements[method].append([np.trapezoid(v, t) / (t[-1] - t[0]), np.ptp(v)])
                        durations[method].append(cpu)
                        print(f"{method} {trial}: {cpu:.6f} CPU s", flush=True)
            finally:
                rpc("plecs.close", name)
    finally:
        kernel.CloseHandle(server)

    reference = np.median(measurements["dopri"], axis=0)
    summary = {}
    for method in METHODS:
        metrics = np.median(measurements[method], axis=0)
        delta = 100 * (metrics - reference) / abs(reference)
        summary[method] = {
            "average_V": float(metrics[0]),
            "ripple_pp_V": float(metrics[1]),
            "delta_percent": delta.tolist(),
            "within_limits": bool(np.all(abs(delta) <= ERROR_LIMITS_PERCENT)),
            "cpu_seconds": durations[method],
            "median_cpu_seconds": statistics.median(durations[method]),
            "measurements_V": measurements[method],
        }
    result = json.dumps(summary, indent=2)
    (output / "summary.json").write_text(result + "\n", encoding="utf-8")
    print(result)


def main():
    parser = argparse.ArgumentParser(description="Compare a locally installed PLECS 5.0 boost demo.")
    parser.add_argument("--demos", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True, help="fresh result and build directory")
    parser.add_argument("--plecs-pid", type=int, required=True, help="process listening on RPC port 1080")
    args = parser.parse_args()
    models = list(args.demos.rglob(f"{MODEL}.plecs"))
    if len(models) != 1:
        parser.error(f"expected one {MODEL}.plecs within --demos, found {len(models)}")
    output = args.work.resolve()
    output.mkdir(parents=True)
    runner = build_runner(output)
    compare(models[0], output, runner, args.plecs_pid)


if __name__ == "__main__":
    main()
