"""Fast regression checks for the verification scripts (no solver runs)."""
from pathlib import Path
import os
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from byte_diff import first_wave_difference
from main_baseline import CLI_NAME, baseline, cache_lock, use_baseline
from verification import METHODS, ROOT, check_l1, deterministic_audit, fixtures, inputs, variants


class VerificationTests(unittest.TestCase):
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
        args = SimpleNamespace(toolchain=None, main="origin/main", target=None, trace=False)
        documents = {"sample": {"simulation": {}}}

        def fake_build(args, identity, staging, published):
            self.assertFalse((staging.parent / "baseline.json").exists())
            (published / CLI_NAME).write_bytes(b"fake CLI")

        with (TemporaryDirectory() as directory,
              patch("main_baseline.cache_root", return_value=Path(directory)),
              patch("main_baseline.git", return_value="a" * 40),
              patch("main_baseline.execute", return_value="host: test-target"),
              patch("main_baseline.subprocess.check_output", return_value=b"Cargo.lock"),
              patch("main_baseline.inputs", return_value=documents),
              patch("main_baseline.build_cli", side_effect=fake_build) as build,
              patch("main_baseline.collect", return_value={"rows": 1}) as collect,
              patch("builtins.print")):
            entry = baseline(args)
            self.assertEqual(baseline(args), entry)
            self.assertEqual(build.call_count, 1)
            self.assertEqual(collect.call_count, 2)
            with TemporaryDirectory() as work, use_baseline(entry, Path(work)) as (cli, report):
                self.assertEqual(cli.read_bytes(), b"fake CLI")
                self.assertEqual(len(report["results"]), 2)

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
            wave.touch()
            def check_then_stop(*args, **kwargs):
                self.assertFalse(wave.exists())
                raise RuntimeError("stop before launching CLI")

            with patch("bench_4pt.subprocess.Popen", side_effect=check_then_stop) as start:
                with self.assertRaisesRegex(RuntimeError, "stop before launching CLI"):
                    time_cli(None, "cli", "input", wave)
                start.assert_called_once()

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
