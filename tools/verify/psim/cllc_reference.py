"""Run the owner PSIM CLLC references and the corresponding LitzSim fixtures."""

import argparse
import ast
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import re
import shutil
from statistics import median
import subprocess
import sys
import tempfile
from time import perf_counter, sleep

from boost_427 import INSTALL, load_api


HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "release-criterion"))
from windows_bench import WindowsBench


CASES = {
    "open": Path("CLLC_11kW.psimsch"),
    "current": Path("Battery/CurrentLoop/CLLC_CurrentLoop.psimsch"),
}
# The fixtures transcribe these schematic and parameter revisions.
INPUT_HASHES = {
    "open": (
        "b575c61219f0aef429047bcaeb2874afe7e8dfe56dc4adb41a71fbded96db670",
        "e2f869db4963eaec6b7fd570937f89c5b1fce8be360c593d7dfeb27061c39329",
    ),
    "current": (
        "1f5bec606a4a6ad6bcb29a486d352bad799ef59e0f797e5f7a198eb69987cc40",
        "63da3025f8d06f4cd3155d9fef72888a9f7d38c6101ed7cf9199719aee5ced66",
    ),
}


def inspect_reference(psim, root, relative, work):
    source = root / relative
    copy = work / source.name
    inputs = {}
    for entry in (source, source.with_name("parameters-main.txt"), source.with_name("CLLLC_table.tbl")):
        shutil.copyfile(entry, work / entry.name)
        inputs[entry.name] = hashlib.sha256((work / entry.name).read_bytes()).hexdigest()
    export = copy.with_suffix(".py")
    if not psim.PsimConvertToPython(str(copy), str(export)):
        raise RuntimeError(f"PSIM did not export {relative}")
    settings, components = {}, []
    # The export is read as data. Do not execute the generated Python.
    for call in ast.walk(ast.parse(export.read_text(encoding="utf-8-sig"))):
        if not isinstance(call, ast.Call) or not isinstance(call.func, ast.Attribute):
            continue
        if call.func.attr == "PsimSetElmValue":
            _, _, key, value = call.args
            settings[ast.literal_eval(key)] = ast.literal_eval(value)
        elif call.func.attr == "PsimCreateNewElement":
            _, kind, name = call.args
            kind, name = ast.literal_eval(kind), ast.literal_eval(name)
            if kind in {"WIRE", "TEXTLINK", "DRAW", "TEXT"}:
                continue
            values = {
                field.arg: ast.literal_eval(field.value)
                for field in call.keywords
                if isinstance(field.value, (ast.Constant, ast.List))
            }
            components.append(dict(kind=kind, name=name, **values))
    return dict(settings=settings, components=components, inputSha256=inputs)


def timed(command, folder, log):
    start = perf_counter()
    with log.open("wb") as output:
        # subprocess.run terminates only the process it created if the timeout expires.
        subprocess.run(command, cwd=folder, stdout=output, stderr=subprocess.STDOUT,
                       timeout=1800, check=True)
    return perf_counter() - start


def run_psim(executable, schematic, graph, diagnostics, work, log):
    command = [str(executable), "-i", str(schematic), "-o", str(graph), "-m", str(diagnostics)]
    with log.open("wb") as output:
        start = perf_counter()
        with subprocess.Popen(command, cwd=work, stdout=output, stderr=subprocess.STDOUT) as child:
            try:
                while perf_counter() - start < 300:
                    status = child.poll()
                    try:
                        messages = diagnostics.read_text(errors="replace")
                    except (FileNotFoundError, PermissionError):
                        # PSIM can briefly take an exclusive write lock on its log.
                        messages = ""
                    if "Simulation Successful" in messages and graph.is_file():
                        elapsed = perf_counter() - start
                        try:
                            status = child.wait(timeout=1)
                        except subprocess.TimeoutExpired:
                            # Some long PSIM jobs finish writing but leave PsimCmd running.
                            child.kill()
                            child.wait()
                            return elapsed, messages, True
                        if status:
                            raise RuntimeError(f"PSIM exited {status}. See {log}")
                        return elapsed, messages, False
                    if status is not None:
                        raise RuntimeError(f"PSIM exited without successful output. See {log}")
                    sleep(.02)
                raise TimeoutError(f"PSIM did not report success within 300 s. See {log}")
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait()


def run_case(name, executable, schematic, cli, work, bench, cpu):
    psim_times, litzsim_times, warnings, psim_did_not_exit = [], [], {}, []
    fixture = HERE / f"cllc-reference-{name}.litzsim"
    with bench.lock(120), bench.keep_awake(), bench.pinned(cpu):
        for index in range(1, 4):
            graph = work / f"psim-{index}.smv"
            diagnostics = work / f"psim-{index}-messages.txt"
            elapsed, messages, did_not_exit = run_psim(
                executable, schematic, graph, diagnostics, work, work / f"psim-{index}.log")
            psim_times.append(elapsed)
            if did_not_exit:
                psim_did_not_exit.append(index)
            warnings[f"psim-{index}"] = sum(
                bool(re.search(r"\bwarning\b", line, re.IGNORECASE))
                for line in messages.splitlines()
            )
            print(f"{name} PSIM {index}: {psim_times[-1]:.3f} s", flush=True)

            wave = work / f"litzsim-{index}.litzwave"
            log = work / f"litzsim-{index}.json"
            litzsim_times.append(timed([str(cli), "run", str(fixture), str(wave)], work, log))
            reply = json.loads(log.read_text(encoding="utf-8"))
            expected = .003 if name == "open" else .04
            if not reply["ok"] or reply["stopTime_s"] != expected or not wave.is_file():
                raise RuntimeError(f"LitzSim did not reach {expected} s. See {log}")
            warnings[f"litzsim-{index}"] = len(reply["warnings"])
            print(f"{name} LitzSim {index}: {litzsim_times[-1]:.3f} s", flush=True)
    return dict(psimSeconds=psim_times, litzsimSeconds=litzsim_times,
                psimMedian=median(psim_times), litzsimMedian=median(litzsim_times),
                warnings=warnings, psimDidNotExit=psim_did_not_exit)


@contextmanager
def comparison_work(reference, prefix, output):
    repository = HERE.parents[2]
    if output is not None:
        work = output.resolve()
        if work.is_relative_to(reference) or work.is_relative_to(repository):
            raise ValueError("The output directory must be outside both inputs")
        work.mkdir()
        print(f"Working directory: {work}", flush=True)
        yield work
    else:
        parent = Path(tempfile.gettempdir()).resolve()
        if parent.is_relative_to(reference) or parent.is_relative_to(repository):
            raise ValueError("The system temporary directory must be outside both inputs")
        with tempfile.TemporaryDirectory(prefix=prefix, dir=parent) as directory:
            work = Path(directory)
            print(f"Working directory: {work}", flush=True)
            yield work


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path, help="owner PSIM reference folder")
    parser.add_argument("cli", type=Path, help="GNU release litzsim.exe")
    parser.add_argument("--install", type=Path, default=INSTALL)
    parser.add_argument("--case", choices=CASES, action="append", help="default: both")
    parser.add_argument("--cpu", type=int, default=9)
    parser.add_argument("--work-dir", type=Path,
                        help="keep results in a new directory outside both inputs")
    args = parser.parse_args()
    root, install = args.reference.resolve(strict=True), args.install.resolve(strict=True)
    with comparison_work(root, "litzsim-cllc-reference-", args.work_dir) as work:
        psim = load_api(install)
        bench = WindowsBench()
        report = dict(psimVersion=psim.get_psim_version_name(), logicalCpu=args.cpu, cases={})
        inventories = {}
        for relative in sorted(path.relative_to(root) for path in root.rglob("*.psimsch")):
            folder = work / relative.with_suffix("")
            folder.mkdir(parents=True)
            inventory = inspect_reference(psim, root, relative, folder)
            inventories[relative] = inventory
            (folder / "inventory.json").write_text(json.dumps(inventory, indent=2), encoding="utf-8")
        for name in args.case or CASES:
            relative = CASES[name]
            folder = work / relative.with_suffix("")
            hashes = inventories[relative]["inputSha256"]
            if (hashes[relative.name], hashes["parameters-main.txt"]) != INPUT_HASHES[name]:
                raise ValueError(f"{relative} or its parameters differ from the fixture source")
            report["cases"][name] = run_case(
                name, install / "PsimCmd.exe", folder / relative.name,
                args.cli.resolve(strict=True), folder, bench, args.cpu)
            (work / "timings.json").write_text(json.dumps(report, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
