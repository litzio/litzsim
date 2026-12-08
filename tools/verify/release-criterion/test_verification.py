"""Fast regression checks for the verification scripts (no solver runs)."""
from copy import deepcopy
import json
from pathlib import Path
import os
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from byte_diff import compare, first_wave_difference
from event_clusters import compare_clusters, trace_clusters
from main_baseline import CLI_NAME, baseline, build_settings, cache_lock, use_baseline
from verification import METHODS, ROOT, check_l1, collect, deterministic_audit, fixtures, inputs, variants


class VerificationTests(unittest.TestCase):
    def test_contact_clusters_keep_final_directions_and_first_time(self):
        with TemporaryDirectory() as directory:
            trace = Path(directory) / "switch-gate.trace"
            first = 46e-9
            simultaneous = [(first, {("QBh", "mode"): 1, ("QAl", "mode"): 1})]
            for gap_ps, count, first_branch in [(0.005, 1, "QBh"), (5, 2, "QBh"), (243, 2, "QAl")]:
                with self.subTest(gap_ps=gap_ps):
                    intermediate = {"QAl": 0, "QBh": 0}
                    intermediate[first_branch] = 1
                    trace.write_text(
                        "0,QAl:0:0,QBh:0:0\n"
                        f"{first},QAl:0:{intermediate['QAl']},QBh:0:{intermediate['QBh']}\n"
                        f"{first + gap_ps * 1e-12},QAl:0:1,QBh:0:1\n",
                        encoding="utf-8",
                    )
                    groups = trace_clusters(trace)
                    self.assertEqual(len(groups), count)
                    self.assertEqual(compare_clusters(groups, simultaneous),
                                     (True, 0.) if count == 1 else (False, None))

    def test_suites_keep_registered_conditions_and_inject_both_methods(self):
        regression = inputs("regression")
        examples = list((ROOT / "examples").glob("*.litzsim"))
        example_names = {f"ex-{path.stem}" for path in examples}
        self.assertEqual({name for name in regression if name.startswith("ex-")}, example_names)
        self.assertEqual(len(regression), 12 + len(examples))
        runs = variants(regression, regression, METHODS)
        self.assertEqual(len(runs), 2 * len(regression))
        for path in examples:
            original = fixtures.read(path)
            for method in METHODS:
                self.assertEqual(runs[f"ex-{path.stem}/{method}"], {
                    **original,
                    "simulation": {**original["simulation"], "integrationMethod": method},
                })
        versions = {item["version"] for item in runs.values()}
        self.assertEqual(versions, {fixtures.example("rc")["version"]})
        all_cases = inputs("all")
        self.assertEqual(len(all_cases), 14 + len(examples))
        self.assertTrue(example_names <= all_cases.keys())
        representative = inputs("representative")
        self.assertEqual(list(representative), ["capbridge", "pi", "pfc", "sync"])
        self.assertEqual(representative["pfc"]["simulation"]["stopTime_s"], 0.14)
        self.assertEqual(representative["capbridge"]["simulation"]["timeStep_s"], 10e-6)
        self.assertEqual(all_cases["capbridge40"]["simulation"]["timeStep_s"], 40e-6)

    def test_audit_excludes_execution_time_but_retains_event_time(self):
        audit = {"linearResidual": {}, "modeSearch": {"trial": {"exactTimeS": 12, "solves": 1}},
                 "commutation": {"work": {"rootSearch": {"timeS": 2, "threadCycles": 4, "calls": 1}},
                                 "conductingCurrent": {"minimum": {"timeS": 0.1}}}}
        result = deterministic_audit(audit)
        self.assertEqual(result["modeSearch"]["trial"], {"solves": 1})
        self.assertEqual(result["commutation"]["work"]["rootSearch"], {"calls": 1})
        self.assertEqual(result["commutation"]["conductingCurrent"]["minimum"]["timeS"], 0.1)

    def test_only_control_examples_allow_unmeasured_accepted_rows(self):
        residual = {"status": "unmeasured", "evaluatedRows": 0, "unmeasuredRows": 1, "maximum": None}
        audit = {"linearResidual": residual,
                 "eventStepResidual": {"natural": {**residual, "unmeasuredRows": 0, "violations": 0}},
                 "commutation": {"unverifiedEndpoints": 0, "unresolvedIntervals": [],
                                 "conductingCurrent": {"minimum": None}, "blockingVoltage": {"minimum": None}},
                 "maxCapacitorVoltageJump": None, "maxInductorCurrentJump": None}
        self.assertFalse(check_l1("ex-rc", audit)["passed"])
        self.assertTrue(check_l1("ex-control-signals", audit)["passed"])
        audit["eventStepResidual"]["natural"]["unmeasuredRows"] = 1
        self.assertFalse(check_l1("ex-control-signals", audit)["passed"])

    def test_wave_difference_uses_first_row_and_binary64_bits(self):
        header = b'[{"name":"time"},{"name":"I"},{"name":"V"}]'
        prefix = struct.pack("<8sQI", b"LITZWV02", 2, len(header)) + header
        with TemporaryDirectory() as directory:
            left, right = (Path(directory) / name for name in ("left", "right"))
            left.write_bytes(prefix + struct.pack("<6d", 0, 2, 0.0, 1, 2, 3))
            right.write_bytes(prefix + struct.pack("<6d", 0, 2, -0.0, 1, 9, 3))
            difference = first_wave_difference(left, right)
            self.assertEqual((difference["row"], difference["channel"]), (1, "V"))
            self.assertEqual(difference["headTime_s"], 0.0)
            self.assertEqual(difference["headBits"], "8000000000000000")

    def test_cache_lock_released_after_exception(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaises(RuntimeError), cache_lock(root):
                raise RuntimeError("build failed")
            with cache_lock(root, timeout=0):
                pass

    def test_baseline_publishes_once_and_readers_verify_the_manifest(self):
        args = SimpleNamespace(toolchain=None, main="origin/main", target=None, trace=False,
                               cache_only=False)
        documents = {"sample": {"simulation": {}}}
        probes = []

        def fake_archive(sha, staging):
            source = staging / "source"
            source.mkdir()
            (source / "Cargo.lock").write_bytes(b"Cargo.lock")
            return source

        def fake_probe(command, *, cwd):
            self.assertEqual(cwd.name, "source")
            probes.append((command, cwd))
            return "host: test-target" if command[0] == "rustc" else "cargo 1.100.0"

        def fake_build(args, identity, source, published):
            self.assertFalse((source.parent / "baseline.json").exists())
            self.assertEqual(probes[-2:], [(["rustc", "-Vv"], source), (["cargo", "-V"], source)])
            self.assertEqual(identity["cargo"], "cargo 1.100.0")
            (published / CLI_NAME).write_bytes(b"fake CLI")

        with (TemporaryDirectory() as directory,
              patch("main_baseline.cache_root", return_value=Path(directory)),
              patch("main_baseline.main_inputs", return_value=("a" * 40, documents)),
              patch("main_baseline.archive_source", side_effect=fake_archive),
              patch("main_baseline.execute", side_effect=fake_probe),
              patch("main_baseline.build_cli", side_effect=fake_build) as build,
              patch("main_baseline.collect", return_value={"rows": 1}) as collect,
              patch("builtins.print")):
            entry = baseline(args)
            self.assertEqual(baseline(args), entry)
            args.cache_only = True
            with (patch.dict(os.environ, {"CARGO_BUILD_RUSTFLAGS": "--invalid-litzsim-review-cache-flag"}),
                  self.assertRaisesRegex(FileNotFoundError, "cache miss")):
                baseline(args)
            self.assertEqual(build.call_count, 1)
            self.assertEqual(collect.call_count, 2)
            with TemporaryDirectory() as work, use_baseline(entry, Path(work)) as (cli, report):
                self.assertEqual(cli.read_bytes(), b"fake CLI")
                self.assertEqual(len(report["results"]), 2)

    def test_ancestor_cargo_configuration_changes_cache_key(self):
        with TemporaryDirectory() as directory:
            parent = Path(directory)
            folder = parent / ".cargo"
            folder.mkdir()
            config = folder / "config.toml"
            config.write_text('[build]\nrustflags = ["-Copt-level=2"]\n', encoding="utf-8")
            original = build_settings(parent / "cache")
            config.write_text('[build]\nrustflags = ["-Copt-level=3"]\n', encoding="utf-8")
            self.assertNotEqual(build_settings(parent / "cache"), original)

    def test_default_compare_rejects_removed_rc_and_shortened_pi(self):
        expected = inputs("regression")
        candidate = deepcopy(expected)
        del candidate["ex-rc"]
        candidate["pi"]["simulation"]["stopTime_s"] = 0.001
        args = SimpleNamespace(cases=None, head_input=[], main="main", trace=True)
        with (patch("byte_diff.main_inputs", return_value=("a" * 40, expected)),
              patch("byte_diff.inputs", return_value=candidate),
              self.assertRaisesRegex(ValueError, "missing=\\['ex-rc'\\], changed=\\['pi'\\]")):
            compare(args, None, None, None)

    def test_default_compare_rejects_cache_without_traces(self):
        expected = inputs("regression")
        args = SimpleNamespace(cases=["ex-rc"], head_input=[], main=None, trace=True)
        cache = {"identity": {"mainSha": "a" * 40, "tracePatchSha256": None}}
        with (patch("byte_diff.main_inputs", return_value=("a" * 40, expected)),
              self.assertRaisesRegex(ValueError, "requires a baseline generated")):
            compare(args, None, cache, None)

    def test_collect_rejects_shortened_rc_regardless_of_cli_response(self):
        doc = inputs("regression")["ex-rc"]
        header = b'[{"name":"time"}]'
        truncated = struct.pack("<8sQI", b"LITZWV02", 2, len(header)) + header + struct.pack("<2d", 0, .0025)
        with TemporaryDirectory() as directory:
            work = Path(directory)
            for reported in (.0025, .005):
                def short_run(cli, source, wave, trace=None):
                    wave.write_bytes(truncated)
                    return {"stopTime_s": reported}

                with (patch("verification.run_cli", side_effect=short_run),
                      self.assertRaisesRegex(ValueError, "waveform stopTime_s")):
                    collect(None, "ex-rc", doc, work)

    @unittest.skipUnless(os.name == "nt", "requires Windows kernel APIs")
    def test_machine_mutex_excludes_another_process(self):
        from windows_bench import WindowsBench

        child = """from windows_bench import WindowsBench
try:
    with WindowsBench().lock(.05):
        raise SystemExit(1)
except TimeoutError:
    raise SystemExit(0)
"""
        with WindowsBench().lock(1):
            subprocess.run([sys.executable, "-B", "-c", child], cwd=Path(__file__).parent,
                           check=True, timeout=10)


class BenchmarkTests(unittest.TestCase):
    def test_repeated_cli_runs_remove_previous_wave_before_launch(self):
        from bench_4pt import time_cli

        with TemporaryDirectory() as directory:
            wave = Path(directory) / "output.wave"
            source = Path(directory) / "input.litzsim"
            source.write_text('{"simulation":{"stopTime_s":0.14}}', encoding="utf-8")
            wave.touch()
            def check_then_stop(*args, **kwargs):
                self.assertFalse(wave.exists())
                raise RuntimeError("stop before launching CLI")

            with (patch("verification.exact_kernel_options", return_value=("--kernel", "exact")),
                  patch("bench_4pt.subprocess.Popen", side_effect=check_then_stop) as start):
                with self.assertRaisesRegex(RuntimeError, "stop before launching CLI"):
                    time_cli(SimpleNamespace(job=True), "cli", source, wave)
                start.assert_called_once()

    def test_timed_pfc_validates_waveform_instead_of_cli_response(self):
        from bench_4pt import time_cli

        platform = SimpleNamespace(job=True, cpu_seconds=lambda _: 0.1)
        with TemporaryDirectory() as directory:
            work = Path(directory)
            source = work / "pfc.litzsim"
            fixtures.write(source, inputs("representative")["pfc"])
            wave = work / "pfc.wave"
            header = b'[{"name":"VC_V"},{"name":"time"}]'
            prefix = struct.pack("<8sQI", b"LITZWV02", 2, len(header)) + header
            with (patch("verification.exact_kernel_options", return_value=("--kernel", "exact")),
                  patch("bench_4pt.subprocess.Popen") as popen):
                process = popen.return_value.__enter__.return_value
                process.returncode = 0
                process.communicate.return_value = (
                    '{"ok":true,"auditStatus":"skipped","stopTime_s":0.14}', "")
                def write_wave(stop):
                    wave.write_bytes(prefix + struct.pack("<4d", 0, 0, 400, stop))
                    return process.communicate.return_value

                process.communicate.side_effect = lambda **kwargs: write_wave(.07)
                with self.assertRaisesRegex(ValueError, "timed waveform stopTime_s: requested 0.14, got 0.07"):
                    time_cli(platform, "head.exe", source, wave)
                process.communicate.side_effect = lambda **kwargs: write_wave(.14)
                process.communicate.return_value = (
                    '{"ok":true,"auditStatus":"skipped","stopTime_s":0.07}', "")
                self.assertEqual(time_cli(platform, "head.exe", source, wave)[0], .1)

    @unittest.skipUnless(os.name == "nt", "requires Windows Job Objects")
    def test_force_killing_benchmark_owner_terminates_child_tree(self):
        # Sleeping child and grandchild prove teardown without running any benchmark.
        import ctypes as ct
        from ctypes import wintypes as win
        from windows_bench import WindowsBench

        kernel = ct.WinDLL("kernel32", use_last_error=True)
        kernel.OpenProcess.argtypes = (win.DWORD, win.BOOL, win.DWORD)
        kernel.OpenProcess.restype = win.HANDLE
        kernel.WaitForSingleObject.argtypes = (win.HANDLE, win.DWORD)
        kernel.TerminateProcess.argtypes = (win.HANDLE, win.UINT)
        kernel.CloseHandle.argtypes = (win.HANDLE,)
        child = ("import json, os, subprocess, sys, time; "
                 "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)']); "
                 "from pathlib import Path; ready = Path(sys.argv[1]); "
                 "tmp = ready.with_suffix('.tmp'); tmp.write_text(json.dumps([os.getpid(), child.pid])); "
                 "tmp.rename(ready); time.sleep(60)")
        owner = """from pathlib import Path
import sys
from unittest.mock import patch
from bench_4pt import time_cli
from windows_bench import WindowsBench
platform = WindowsBench()
source = Path(sys.argv[1])
with platform.lock(1):
    platform.protect_children()
    command = [sys.executable, '-c', sys.argv[2], str(source.with_suffix('.ready'))]
    with patch('bench_4pt.cli_command', return_value=command):
        time_cli(platform, sys.executable, source, source.with_suffix('.wave'))
"""
        with TemporaryDirectory() as directory:
            source = Path(directory) / "input.litzsim"
            source.write_text('{"simulation":{"stopTime_s":0.14}}', encoding="utf-8")
            ready = source.with_suffix(".ready")
            with subprocess.Popen([sys.executable, "-B", "-c", owner, str(source), child],
                                  cwd=Path(__file__).parent) as process:
                handles = []
                try:
                    deadline = time.monotonic() + 5
                    while not ready.exists() and process.poll() is None and time.monotonic() < deadline:
                        time.sleep(.02)
                    for pid in json.loads(ready.read_text()):
                        handle = kernel.OpenProcess(0x100001, False, pid)
                        self.assertTrue(handle)
                        handles.append(handle)
                    with self.assertRaises(TimeoutError), WindowsBench().lock(.05):
                        pass
                    process.kill()
                    process.wait(timeout=5)
                    with WindowsBench().lock(1):
                        for handle in handles:
                            self.assertEqual(kernel.WaitForSingleObject(handle, 3000), 0)
                finally:
                    if process.poll() is None:
                        process.kill()
                    for handle in handles:
                        if kernel.WaitForSingleObject(handle, 0) != 0:
                            kernel.TerminateProcess(handle, 1)
                        kernel.CloseHandle(handle)

    def test_classifies_cpu_limits_and_overlap(self):
        from bench_4pt import classify

        self.assertEqual(classify([1, 1, 1], [1.05, 1.05, 1.05])[0], "+5% 이내")
        self.assertEqual(classify([0.95, 1, 1.1], [1.07, 1.08, 1.09])[0], "범위 겹침")
        self.assertEqual(classify([0.95, 1, 1.02], [1.07, 1.08, 1.09])[0], "초과")

    def test_pair_accumulates_equal_runs_and_subtracts_solver_load(self):
        from bench_4pt import measure_pair

        platform = SimpleNamespace(busy_times=iter([[0, 0], [1.5, .25]]).__next__)
        clis = {"baseline": "base", "head": "head"}
        with (patch("bench_4pt.time_cli", side_effect=[(.25, .3), (.30, .4)] * 2) as timed,
              patch("bench_4pt.time.perf_counter", side_effect=[10, 11.5])):
            pair = measure_pair(platform, 0, list(clis), clis, "input", "wave")
        self.assertEqual([call.args[1] for call in timed.call_args_list], ["base", "head"] * 2)
        self.assertTrue(all(call.args[2:] == ("input", "wave") for call in timed.call_args_list))
        self.assertEqual(pair["runsPerSide"], 2)
        self.assertAlmostEqual(pair["load"]["pinnedCpus"], 0.4 / 1.5)
        self.assertEqual(pair["rejected"], ["pinned CPU load above limit"])

    def test_retry_limit_keeps_rejected_load_and_reports_inconclusive(self):
        from bench_4pt import MAX_RETRIES, bench_case

        rejected = {"load": {"pinnedCpus": .5}, "rejected": ["busy"]}
        with (TemporaryDirectory() as directory,
              patch("bench_4pt.time_cli"),
              patch("bench_4pt.measure_pair", return_value=rejected),
              patch("bench_4pt.time.sleep"), patch("builtins.print")):
            row = bench_case(None, 0, {"baseline": "base", "head": "head"}, "case", {}, Path(directory))
        self.assertEqual(row["verdict"], "inconclusive")
        self.assertEqual(row["attempts"], [rejected] * (MAX_RETRIES + 1))
