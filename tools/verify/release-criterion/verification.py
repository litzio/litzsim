"""Shared inputs, CLI invocation and result summaries for solver verification."""
import argparse
from copy import deepcopy
from functools import cache
import hashlib
import json
import math
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

import fixtures


ROOT = fixtures.ROOT
sys.path.insert(0, str(ROOT / "tools/verify/plecs"))
METHODS = ("backwardEuler", "trapezoidal")
REPRESENTATIVE = ("capbridge", "pi", "pfc", "sync")
CONTROL_ONLY = {"ex-clarke-park", "ex-control-signals", "ex-control-signals-labels"}
ETA_LIMIT = 1e-12
TRACE_ENV = "LITZSIM_COMPARE_TRACE"


def inputs(suite, root=ROOT, registered=None):
    if registered is None:
        registered = fixtures.cases()
    if suite == "representative":
        registered = {name: registered[name] for name in REPRESENTATIVE}
    elif suite == "all":
        document, step, stop = registered["capbridge"]
        registered["capbridge40"] = (deepcopy(document), 4 * step, stop)
    else:
        registered.pop("pfc")  # Already present as an original example.
    documents = {}
    for name, (document, step, stop) in registered.items():
        document["simulation"].update(timeStep_s=step, stopTime_s=stop)
        documents[name] = document
    if suite != "representative":
        # Match the ordinary example audit; reference/ has its own registered tests.
        documents.update(
            (f"ex-{path.stem}", fixtures.read(path))
            for path in sorted((root / "examples").glob("*.litzsim"))
        )
    return documents


def main_inputs(revision, suite):
    sha = execute(["git", "rev-parse", "--verify", "--end-of-options", revision + "^{commit}"],
                  cwd=ROOT).strip()
    definitions = "tools/verify/release-criterion/fixtures.py"
    legacy_definitions = "docs/reviews/release-criterion/fixtures.py"
    archived_paths = execute(
        ["git", "ls-tree", "-r", "--name-only", sha, "--", definitions, legacy_definitions],
        cwd=ROOT,
    ).splitlines()
    if legacy_definitions in archived_paths and definitions not in archived_paths:
        definitions = legacy_definitions
    with TemporaryDirectory(prefix="litzsim-inputs-") as directory:
        root = Path(directory)
        archive = root / "inputs.tar"
        subprocess.run(
            ["git", "archive", "--format=tar", f"--output={archive}", sha, definitions, "examples",
             "crates/litzsim-core/tests/engine_benchmarks.rs",
             "crates/litzsim-core/tests/dependent-clamp.litzsim"],
            cwd=ROOT, check=True,
        )
        with tarfile.open(archive) as source:
            source.extractall(root, filter="data")
        registered = runpy.run_path(str(root / definitions))["cases"]()
        return sha, inputs(suite, root, registered)


def require_inputs(reference, candidate, selected, explicit=()):
    approved = {item.partition("=")[0] for item in explicit}
    missing = sorted(set(selected) - candidate.keys())
    changed = sorted(name for name in selected if name in reference and name in candidate
                     and name not in approved and digest(reference[name]) != digest(candidate[name]))
    if missing or changed:
        raise ValueError(f"input inventory differs from main: missing={missing}, changed={changed}; "
                         "restore the inventory or pass explicit input overrides for intentional comparisons")


def variants(documents, names, methods, overrides=()):
    documents = documents.copy()
    for override in overrides:
        name, separator, path = override.partition("=")
        if not separator or name not in names or not path:
            raise ValueError(f"expected selected CASE=PATH, got {override!r}")
        documents[name] = fixtures.read(Path(path))
    return {
        f"{name}/{method}": {
            **documents[name],
            "simulation": {**documents[name]["simulation"], "integrationMethod": method},
        }
        for name in names for method in methods
    }


def json_bytes(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False, allow_nan=False,
                      separators=(",", ":")).encode("utf-8")


def digest(value):
    return hashlib.sha256(json_bytes(value)).hexdigest()


def file_digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def input_hashes(documents):
    return {name: digest(doc) for name, doc in documents.items()}


def write_report(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(json.dumps(value, ensure_ascii=False, allow_nan=False, indent=2).encode("utf-8") + b"\n")


def execute(command, **kwargs):
    return subprocess.check_output(command, encoding="utf-8", **kwargs)


def cli_path(text):
    path = Path(text).resolve()
    if not path.is_file():
        raise argparse.ArgumentTypeError(f"CLI not found: {path}")
    return path


@cache
def exact_kernel_options(cli):
    # Historical comparison binaries predate kernel selection and already run
    # the exact kernel by default.
    help_text = execute([str(cli), "run", "--help"])
    return ("--kernel", "exact") if "--kernel" in help_text else ()


def cli_command(cli, source, wave, audit):
    return [str(cli), "run", str(source), str(wave), *exact_kernel_options(cli),
            "--audit" if audit else "--no-audit"]


def cli_env(trace=None):
    env = os.environ.copy()
    env.pop(TRACE_ENV, None)
    if trace is not None:
        env[TRACE_ENV] = str(trace)
    return env


def cli_reply(stdout, stderr, returncode):
    if returncode:
        raise ValueError(f"CLI exited {returncode}: {stderr.strip()} {stdout.strip()}")
    reply = json.loads(stdout)
    if reply.get("ok") is not True:
        raise ValueError(f"CLI run failed: {reply}")
    return reply


def require_stop(expected, wave, where):
    from summarize import read_wave_stop

    actual = read_wave_stop(wave)
    # The solver's time grid uses a relative binary64 clock tolerance.
    if not math.isclose(actual, expected, rel_tol=0.0, abs_tol=8 * math.ulp(expected)):
        raise ValueError(f"{where} stopTime_s: requested {expected}, got {actual}")


def run_cli(cli, source, wave, audit=True, trace=None):
    process = subprocess.run(cli_command(cli, source, wave, audit), env=cli_env(trace),
                             capture_output=True, encoding="utf-8", timeout=600, check=False)
    return cli_reply(process.stdout, process.stderr, process.returncode)


def deterministic_audit(audit):
    result = dict(audit)
    result["modeSearch"] = {
        stage: {k: v for k, v in totals.items() if k != "exactTimeS"}
        for stage, totals in audit["modeSearch"].items()
    }
    commutation = audit["commutation"]
    result["commutation"] = {**commutation, "work": {
        stage: {k: v for k, v in totals.items() if k not in {"timeS", "threadCycles"}}
        for stage, totals in commutation["work"].items()
    }}
    return result


def check_l1(name, audit):
    counts = dict.fromkeys(("violations", "unmeasured", "unverified", "unresolved",
                            "negativeMargins", "storageJumps", "controlOnlyExemptions"), 0)
    eta = 0.0
    accepted = audit["linearResidual"]
    events = audit.get("eventStepResidual") or {}
    for stage, residual in [("accepted", accepted), *events.items()]:
        measured = residual["evaluatedRows"]
        missing = residual["unmeasuredRows"]
        maximum = residual["maximum"]
        if maximum is not None:
            value = maximum["eta"]
            if not math.isfinite(value) or value < 0:
                raise ValueError(f"invalid eta for {name}/{stage}")
            eta = max(eta, value)
        # Empty event buckets are expected when that event kind never occurred.
        if stage == "accepted" and name in CONTROL_ONLY and not measured and maximum is None:
            counts["controlOnlyExemptions"] += 1
        else:
            counts["unmeasured"] += missing
            if not missing and ((stage == "accepted" and not measured) or
                                (measured and (residual["status"] != "measured" or maximum is None))):
                counts["unmeasured"] += 1
        counts["violations"] += (int(maximum is not None and maximum["eta"] > ETA_LIMIT)
                                 if stage == "accepted" else residual["violations"])
    commutation = audit["commutation"]
    counts["unverified"] = commutation["unverifiedEndpoints"]
    counts["unresolved"] = len(commutation["unresolvedIntervals"])
    for field in ("conductingCurrent", "blockingVoltage"):
        minimum = commutation[field]["minimum"]
        counts["negativeMargins"] += int(minimum is not None and minimum["value"] < 0)
    for field in ("maxCapacitorVoltageJump", "maxInductorCurrentJump"):
        maximum = audit[field]
        counts["storageJumps"] += int(maximum is not None and maximum["value"] != 0)
    return {**counts, "maxEta": eta, "passed": eta <= ETA_LIMIT and all(
        value == 0 for key, value in counts.items() if key != "controlOnlyExemptions"
    )}


def collect(cli, case, document, work, trace=False):
    from summarize import read_wave

    work.mkdir(parents=True, exist_ok=True)
    source, wave = work / "input.litzsim", work / "output.wave"
    source.write_bytes(json_bytes(document))
    wave.unlink(missing_ok=True)
    trace_path = work / "switch-gate.trace" if trace else None
    if trace_path is not None:
        trace_path.unlink(missing_ok=True)
    reply = run_cli(cli, source, wave, trace=trace_path)
    require_stop(document["simulation"]["stopTime_s"], wave, f"{case} waveform")
    if trace_path is not None and not trace_path.is_file():
        raise ValueError("--trace requires a trace-enabled CLI built with prepare_cli.py")
    data = read_wave(wave)
    audit = deterministic_audit(reply["audit"])
    return {
        "waveSha256": file_digest(wave),
        "traceSha256": file_digest(trace_path) if trace else None,
        "rows": len(data["time"]),
        "channels": list(data),
        "l1": check_l1(case.split("/")[0], audit),
        "workCounters": audit.pop("workCounters"),
        "audit": audit,
    }
