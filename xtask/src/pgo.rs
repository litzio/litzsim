//! Only the Windows GNU distribution ZIP needs the LLVM profile runtime.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const TRAINING: [&str; 3] = ["pfc", "obc-switch", "digital-pwm-buck"];

fn verify(file: &Path, expected: &str) -> Result<(), Box<dyn Error>> {
    let mut digest = Sha256::new();
    std::io::copy(&mut fs::File::open(file)?, &mut digest)?;
    if format!("{:x}", digest.finalize()) != expected {
        return Err(format!("SHA-256 mismatch: {}", file.display()).into());
    }
    Ok(())
}

fn run(cmd: &mut Command) -> Result<Vec<u8>, Box<dyn Error>> {
    let output = cmd.stderr(Stdio::inherit()).output()?;
    if !output.status.success() {
        return Err(format!("{cmd:?} failed ({})", output.status).into());
    }
    Ok(output.stdout)
}

fn download(url: &str, path: &Path, hash: &str) -> Result<(), Box<dyn Error>> {
    run(Command::new("curl.exe")
        .args(["-q", "--proto", "=https", "-fsSL", url, "-o"])
        .arg(path))?;
    verify(path, hash)
}

fn runtime(dir: &Path) -> Result<(), Box<dyn Error>> {
    let source = dir.join("lib.rs");
    download(
        "https://raw.githubusercontent.com/rust-lang/rust/1.100.1/library/profiler_builtins/src/lib.rs",
        &source,
        "3c56d8de7dd16a51de3c875e9281e9a614bf0afbb186b815703b8d9ce02dbbda",
    )?;
    let archive = dir.join("llvm.zip");
    download(
        "https://github.com/mstorsjo/llvm-mingw/releases/download/20261215/llvm-mingw-20261215-msvcrt-x86_64.zip",
        &archive,
        "e390be04258b2d8b18d9c62b4cbdca0e91cc590201f4a3ecf0572a14d5c14278",
    )?;
    let mut zip = zip::ZipArchive::new(fs::File::open(archive)?)?;
    let library = "libclang_rt.profile-x86_64.a";
    let entry = format!("llvm-mingw-20261215-msvcrt-x86_64/lib/clang/23/lib/windows/{library}");
    let path = dir.join(library);
    std::io::copy(&mut zip.by_name(&entry)?, &mut fs::File::create(&path)?)?;
    verify(
        &path,
        "59504daa5a7d198ad26b6883235137ac0d1c906bf0c33e8754b3d3343e86b7f6",
    )?;

    // The GNU sysroot omits this internal crate. Never bootstrap Cargo or LitzSim.
    run(Command::new("rustc")
        .env("RUSTC_BOOTSTRAP", "profiler_builtins")
        .args(["--crate-name", "profiler_builtins", "--crate-type=rlib"])
        .arg(source)
        .arg(format!("-Lnative={}", dir.display()))
        .args(["-lstatic=clang_rt.profile-x86_64", "--out-dir"])
        .arg(dir))?;
    Ok(())
}

fn train(root: &Path, dir: &Path) -> Result<String, Box<dyn Error>> {
    let sysroot = String::from_utf8(run(Command::new("rustc").args(["--print", "sysroot"]))?)?;
    let tool =
        Path::new(sysroot.trim()).join("lib/rustlib/x86_64-pc-windows-gnu/bin/llvm-profdata.exe");
    if !tool.is_file() {
        return Err("Missing llvm-profdata.exe. Run `rustup component add llvm-tools`.".into());
    }
    verify(
        &tool,
        "c84431b44d1346bf764665c99c907167d0e8f7a62e71fb6f634c9101f7a3f357",
    )?;
    runtime(dir)?;
    let instrumented = super::build_cli(
        root,
        "dist",
        &[
            format!("-Cprofile-generate={}", dir.display()),
            format!("-L{}", dir.display()),
        ],
    )?;

    let profile = dir.join("training.profdata");
    let mut merge = Command::new(&tool);
    merge
        .args(["merge", "--failure-mode=any", "-o"])
        .arg(&profile);
    for name in TRAINING {
        eprintln!("Training on {name}");
        let raw = dir.join(format!("{name}.profraw"));
        let result: Value = serde_json::from_slice(&run(Command::new(&instrumented)
            .current_dir(root)
            .env("LLVM_PROFILE_FILE", &raw)
            .args(["run", &format!("examples/{name}.litzsim")])
            .arg(dir.join(format!("{name}.litzwave"))))?)?;
        if result["ok"] != true || fs::metadata(&raw)?.len() == 0 {
            return Err(format!("PGO training failed for {name}").into());
        }
        merge.arg(raw);
    }
    run(&mut merge)?;
    let summary = String::from_utf8(run(Command::new(tool).arg("show").arg(&profile))?)?;
    eprintln!("{summary}");
    if !summary.lines().any(|line| {
        line.strip_prefix("Total count: ")
            .and_then(|count| count.parse::<u64>().ok())
            .is_some_and(|count| count > 0)
    }) {
        return Err("Empty training profile".into());
    }
    super::build_cli(
        root,
        "dist",
        &[format!("-Cprofile-use={}", profile.display())],
    )
}

pub(super) fn build(root: &Path) -> Result<String, Box<dyn Error>> {
    let version = String::from_utf8(run(Command::new("rustc").arg("-vV"))?)?;
    if !version
        .lines()
        .any(|line| line == "host: x86_64-pc-windows-gnu")
        || !version.lines().any(|line| line == "release: 1.100.1")
    {
        return Err("The ZIP requires Rust 1.100.1-x86_64-pc-windows-gnu with llvm-tools.".into());
    }
    // A new path also invalidates Cargo's cached -Cprofile-use build on every invocation.
    let id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    fs::create_dir_all(root.join("target"))?;
    let dir = root.join(format!("target/pgo-{id}"));
    fs::create_dir(&dir)?;
    let result = train(root, &dir);
    fs::remove_dir_all(dir)?;
    result
}
