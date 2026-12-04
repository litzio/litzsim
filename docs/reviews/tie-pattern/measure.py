
"""Reproduce #257 on Windows. No PLECS process or RPC is used."""
import ctypes as c
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from time import perf_counter
from datetime import datetime

ROOT = Path(__file__).resolve().parents[3]
WORK = ROOT / "target/diag257-current"
KEYS = ("propagation", "comparator", "roots", "right", "departure", "audit_output", "other")
kernel = c.WinDLL("kernel32", use_last_error=True)
kernel.GetProcessTimes.argtypes = [c.c_void_p] + [c.POINTER(c.c_uint64)] * 4
kernel.GetSystemTimes.argtypes = [c.POINTER(c.c_uint64)] * 3


def time_fields(method, count, *args):
    fields = [c.c_uint64() for _ in range(count)]
    if not method(*args, *(c.byref(x) for x in fields)):
        raise c.WinError(c.get_last_error())
    return [x.value / 1e7 for x in fields]


def prepare():
    WORK.mkdir(parents=True, exist_ok=True)
    text = (ROOT / "crates/litzsim-core/tests/engine_benchmarks.rs").read_text(encoding="utf-8")
    bridge = json.loads(re.search(r"fn bridge_boost\(\) -> Value \{\s*json!\((.*?)\)\s*\}", text, re.S)[1])
    bridge["simulation"]["stopTime_s"] = 0.01
    buck = json.loads((ROOT / "examples/buck-analog-pi.litzsim").read_text(encoding="utf-8"))
    for part in ("R1", "R2"):
        buck["parts"][part]["parameters"]["resistance_ohm"] = 200
    for label, doc in (("bridge", bridge), ("buck", buck)):
        (WORK / f"{label}.litzsim").write_text(json.dumps(doc), encoding="utf-8")


def run(tag, circuit, method, audit, binary="diag", mode=None):
    stamp = datetime.now().astimezone().isoformat(timespec="seconds")
    env = os.environ.copy()
    for key in ("LITZSIM_257_ROWS", "LITZSIM_257_PHASES", "LITZSIM_257_CYCLES", "LITZSIM_COMPARE_TRAPEZOID"):
        env.pop(key, None)
    if method == "trap":
        env["LITZSIM_COMPARE_TRAPEZOID"] = "1"
    if mode:
        env[f"LITZSIM_257_{mode}"] = "1"
    if mode == "CYCLES":
        env["LITZSIM_257_PHASES"] = "1"
    exe = WORK / (f"{binary}.exe" if binary == "diag" else f"main-{method}.exe")
    source = ROOT / "examples/pfc.litzsim" if circuit == "pfc" else WORK / f"{circuit}.litzsim"
    out = WORK / f"{tag}.litzwave"
    out.unlink(missing_ok=True)
    cmd = [exe, "run", source, out] + ([] if audit else ["--no-audit"])
    sys0 = time_fields(kernel.GetSystemTimes, 3)
    t0 = perf_counter()
    with subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        stdout, stderr = proc.communicate()
        wall = perf_counter() - t0
        cpu = sum(time_fields(kernel.GetProcessTimes, 4, int(proc._handle))[2:])
        if proc.returncode:
            raise RuntimeError((cmd, proc.returncode, stdout, stderr))
    sys1 = time_fields(kernel.GetSystemTimes, 3)
    busy = (sys1[1] - sys0[1]) + (sys1[2] - sys0[2]) - (sys1[0] - sys0[0])
    report = json.loads(stdout)
    (WORK / f"{tag}.json").write_bytes(stdout)
    (WORK / f"{tag}.jsonl").write_bytes(stderr)
    result = dict(tag=tag, stamp=stamp, cpu=cpu, wall=wall, other_cores=(busy-cpu)/wall,
                  audit=report.get("auditStatus"), sha=hashlib.file_digest(out.open("rb"), "sha256").hexdigest())
    if mode in ("PHASES", "CYCLES"):
        phases = json.loads(stderr)
        t, cycles = phases["phase_s"], phases["phase_cycles"]
        result['phase_cycles'] = cycles
        result['solver_thread_cycles'] = report.get('solverThreadCycles')
        result['work_counters'] = (report.get('audit') or {}).get('workCounters')
        result.update({key: t[key] for key in KEYS})
        result["audit_output"] += wall - sum(t.values())
        result["remaining_wall_with_comparator"] = wall - result["propagation"] - result["roots"]
        removed = sum(result[key] for key in ("propagation", "comparator", "roots"))
        result["remaining_wall"] = wall - removed
        # One simulation thread. Its removed CPU cannot exceed its removed wall.
        result["remaining_cpu_floor"] = cpu - removed
    print(json.dumps(result), flush=True)
    with (WORK / f'{tag}.sample.json').open('w', encoding='utf-8') as f:
        json.dump(result, f)
    return result


def phases():
    cases = [(circuit, method) for circuit in ("buck", "pfc") for method in ("be", "trap")]
    for audit in (False, True):
        for circuit, method in cases:
            run(f"warm-{circuit}-{method}-{audit}", circuit, method, audit, mode="PHASES")
        for i in range(3):
            for circuit, method in (cases if i % 2 == 0 else cases[::-1]):
                run(f"phase-{circuit}-{method}-{audit}-{i}", circuit, method, audit, mode="PHASES")


def compare_dump_rows(first, second):
    def without_times(tag):
        for line in (WORK / f"{tag}.jsonl").read_bytes().splitlines():
            row = json.loads(line)
            del row["seconds"]
            yield row
    assert list(without_times(first)) == list(without_times(second))
    assert (WORK / f"{first}.litzwave").read_bytes() == (WORK / f"{second}.litzwave").read_bytes()


def verify():
    for circuit, methods in (("bridge", ("trap",)), ("buck", ("be", "trap")), ("pfc", ("be", "trap"))):
        for method in methods:
            for audit in (False, True):
                tag = f"{circuit}-{method}-{audit}"
                clean = run(f"main-{tag}", circuit, method, audit, binary="main")
                off = run(f"off-{tag}", circuit, method, audit)
                assert (WORK / f"main-{tag}.litzwave").read_bytes() == (WORK / f"off-{tag}.litzwave").read_bytes(), tag
                if circuit != "bridge":
                    sample = json.loads((WORK / f"phase-{tag}-0.json").read_bytes())
                    assert sample.get("auditStatus") == clean["audit"], tag
                    assert (WORK / f"main-{tag}.litzwave").read_bytes() == (WORK / f"phase-{tag}-0.litzwave").read_bytes(), tag
                elif not audit:
                    assert (WORK / "dump.litzwave").read_bytes() == (WORK / f"main-{tag}.litzwave").read_bytes(), tag


if __name__ == "__main__":
    prepare()
    if sys.argv[1] == "dump":
        run("dump", "bridge", "trap", False, mode="ROWS")
        run("bridge-audit", "bridge", "trap", True)
    elif sys.argv[1] == "repeat-dump":
        for i in range(1, 3):
            tag = f"dump-{i}"
            run(tag, "bridge", "trap", False, mode="ROWS")
            compare_dump_rows("dump", tag)
    elif sys.argv[1] == "phases":
        phases()
    elif sys.argv[1] == "cycles":
        for circuit in ("buck", "pfc"):
            for method in ("be", "trap"):
                run(f"cycles-{circuit}-{method}", circuit, method, False, mode="CYCLES")
    elif sys.argv[1] == "verify":
        verify()
