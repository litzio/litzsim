"""Build and cache an archived main CLI and its audited regression results."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
import time
import tomllib

from verification import (METHODS, ROOT, collect, digest, execute, file_digest,
                          input_hashes, main_inputs, variants, write_report)


CACHE_SCHEMA = 1
CACHE_ENV = "LITZSIM_BASELINE_CACHE"
CLI_NAME = "litzsim.exe" if os.name == "nt" else "litzsim"
RETENTION_S = 30 * 24 * 60 * 60


def cache_root():
    local = Path(os.environ.get("LOCALAPPDATA") or Path.home() / ".cache")
    root = Path(os.environ.get(CACHE_ENV) or local / "LitzSim" / "main-baseline").resolve()
    worktrees = execute(["git", "worktree", "list", "--porcelain", "-z"], cwd=ROOT)
    for item in worktrees.split("\0"):
        if item.startswith("worktree ") and root.is_relative_to(Path(item[9:]).resolve()):
            raise ValueError(f"{CACHE_ENV} must be outside every LitzSim worktree")
    root.mkdir(parents=True, exist_ok=True)
    return root


@contextmanager
def cache_lock(root, timeout=1800):
    """Keep the lock file; the OS releases the lock when its handle closes."""
    with (root / ".lock").open("a+b") as handle:
        if os.name == "nt":
            import msvcrt

            def try_lock():
                msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl

            def try_lock():
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)

        deadline = time.monotonic() + timeout
        while True:
            try:
                try_lock()
                break
            except OSError as error:
                if time.monotonic() >= deadline:
                    raise TimeoutError("timed out waiting for the main baseline cache") from error
                time.sleep(0.25)
        yield


def prune(root, current):
    cutoff = time.time() - RETENTION_S
    for entry in root.iterdir():
        if (entry != current and re.fullmatch(r"(?:[0-9a-f]{64}|\.stage-[\w-]+)", entry.name)
                and entry.is_dir() and not entry.is_symlink() and not entry.is_junction()
                and entry.resolve().parent == root and entry.stat().st_mtime < cutoff):
            marker = ".litzsim-staging" if entry.name.startswith(".stage-") else "baseline.json"
            if (entry / marker).is_file():
                shutil.rmtree(entry)


def build_settings(root):
    # The archive is staged directly under root. Cargo reads its ancestor
    # configs and CARGO_HOME in addition to the configs already in main's SHA.
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    if not cargo_home.is_absolute():
        raise ValueError("CARGO_HOME must be absolute for an archived baseline build")
    configs = {}
    for folder in dict.fromkeys((cargo_home, *(parent / ".cargo" for parent in (root, *root.parents)))):
        for name in ("config", "config.toml"):
            path = folder / name
            if path.is_file():
                if "include" in tomllib.loads(path.read_text(encoding="utf-8")):
                    raise ValueError(f"Cargo config includes are unsupported by the cache: {path}")
                configs[str(path)] = file_digest(path)
    names = {"PATH", "CC", "CXX", "AR", "CFLAGS", "CXXFLAGS", "LDFLAGS", "LIB", "INCLUDE",
             "LIBRARY_PATH", "SDKROOT", "RUSTFLAGS", "RUSTDOCFLAGS"}
    env = {name: value for name, value in os.environ.items()
           if name.upper() in names or name.upper().startswith(("CARGO_", "RUSTC", "RUSTUP_", "CC_", "AR_"))}
    return digest({"environment": env, "cargoConfigs": configs})


def archive_source(sha, staging):
    archive = staging / "source.tar"
    source = staging / "source"
    subprocess.run(["git", "archive", "--format=tar", f"--output={archive}", sha],
                   cwd=ROOT, check=True)
    source.mkdir()
    with tarfile.open(archive) as tar:
        tar.extractall(source, filter="data")
    archive.unlink()
    return source


def build_cli(args, identity, source, published):
    if args.trace:
        from prepare_cli import patch_solver

        solver = source / "crates/litzsim-core/src/solver.rs"
        solver.write_text(patch_solver(solver.read_text(encoding="utf-8")), encoding="utf-8")
    target_dir = source.parent / "build"
    subprocess.run(["cargo", *args.toolchain_args, "build", "--release", "--locked", "-p",
                    "litzsim", "--bin", "litzsim", "--target", identity["target"],
                    "--target-dir", str(target_dir)], cwd=source, stdout=sys.stderr, check=True)
    shutil.copy2(target_dir / identity["target"] / "release" / CLI_NAME, published / CLI_NAME)


def cache_identity(args, sha, hashes, root, source):
    rustc = execute(["rustc", *args.toolchain_args, "-Vv"], cwd=source).strip()
    cargo = execute(["cargo", *args.toolchain_args, "-V"], cwd=source).strip()
    target = args.target or next(line.removeprefix("host: ") for line in rustc.splitlines()
                                 if line.startswith("host: "))
    if not re.fullmatch(r"[\w-]+", target):
        raise ValueError("--target must be a native Rust target triple")
    return {
        "schema": CACHE_SCHEMA, "mainSha": sha, "rustc": rustc, "cargo": cargo, "target": target,
        "cargoLockSha256": file_digest(source / "Cargo.lock"),
        "inputsSha256": digest(hashes),
        "summaryCodeSha256": file_digest(ROOT / "tools/verify/release-criterion/verification.py"),
        "waveReaderSha256": file_digest(ROOT / "tools/verify/plecs/summarize.py"),
        "tracePatchSha256": file_digest(ROOT / "tools/verify/plecs/prepare_cli.py") if args.trace else None,
        "buildOptions": build_settings(root),
    }


def baseline(args):
    started = time.perf_counter()
    args.toolchain_args = ["+" + args.toolchain] if args.toolchain else []
    sha, documents = main_inputs(args.main, "regression")
    cases = variants(documents, documents, METHODS)
    hashes = input_hashes(cases)
    root = cache_root()
    with cache_lock(root), TemporaryDirectory(prefix=".stage-", dir=root) as directory:
        staging = Path(directory)
        (staging / ".litzsim-staging").touch()
        source = archive_source(sha, staging)
        identity = cache_identity(args, sha, hashes, root, source)
        entry = root / digest(identity)
        prune(root, entry)
        report = entry / "baseline.json"
        if entry.is_symlink() or entry.is_junction():
            raise ValueError("baseline cache entry must not be a link")
        if report.is_file() and (entry / CLI_NAME).is_file():
            os.utime(entry)
            hit = True
        else:
            if args.cache_only:
                raise FileNotFoundError(f"cache miss for main {sha[:12]} and current build settings; --cache-only")
            hit = False
            published = staging / "publish"
            published.mkdir()
            build_cli(args, identity, source, published)
            results = {}
            for name, doc in cases.items():
                print(f"main {name}", file=sys.stderr, flush=True)
                results[name] = collect(published / CLI_NAME, name, doc, staging / "run", args.trace)
            write_report(published / "baseline.json", {
                "identity": identity, "cliSha256": file_digest(published / CLI_NAME),
                "inputHashes": hashes, "results": results, "resultsSha256": digest(results),
            })
            published.rename(entry)
    elapsed = time.perf_counter() - started
    print(f"cache {'hit' if hit else 'miss'} ({elapsed:.3f} s), main {sha[:12]}",
          file=sys.stderr)
    return entry


@contextmanager
def use_baseline(entry, work):
    """Copy the small baseline files under lock so pruning cannot race a reader."""
    entry = entry.resolve()
    with cache_lock(entry.parent):
        report = json.loads((entry / "baseline.json").read_text(encoding="utf-8"))
        if report["identity"]["schema"] != CACHE_SCHEMA:
            raise ValueError("baseline cache schema changed; run main_baseline again")
        if (digest(report["identity"]) != entry.name or
                digest(report["inputHashes"]) != report["identity"]["inputsSha256"] or
                digest(report["results"]) != report["resultsSha256"]):
            raise ValueError("invalid baseline cache manifest")
        cli = work / CLI_NAME
        shutil.copy2(entry / CLI_NAME, cli)
        if file_digest(cli) != report["cliSha256"]:
            raise ValueError("cached CLI hash mismatch")
        os.utime(entry)
    yield cli, report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--main", default="origin/main", help="main branch ref or commit")
    parser.add_argument("--toolchain", help="rustup toolchain name, without +")
    parser.add_argument("--target", help="native Rust target triple; defaults to the rustc host")
    parser.add_argument("--trace", action="store_true", help="instrument the archive with the PLECS trace patch")
    parser.add_argument("--cache-only", action="store_true", help="fail on a cache miss without building")
    print(baseline(parser.parse_args()))


if __name__ == "__main__":
    main()
