use serde_json::{Value, json};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

fn copy_examples(source: &Path, output: &Path) -> Result<(), Box<dyn Error>> {
    let catalog = fs::read(source.join("catalog.json"))?;
    let entries: Vec<Value> = serde_json::from_slice(&catalog)?;
    fs::create_dir_all(output)?;
    for entry in entries {
        let file = entry["file"].as_str().ok_or("Example entry has no file.")?;
        fs::copy(source.join(file), output.join(file))?;
    }
    fs::write(output.join("catalog.json"), catalog)?;
    Ok(())
}

fn package_plugin() -> Result<(), Box<dyn Error>> {
    if !cfg!(windows) {
        return Err("The Litzio plugin package currently targets Windows.".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask is inside the workspace");
    let target = root.join("target");
    let build = Command::new(env!("CARGO"))
        .args([
            "build",
            "--release",
            "--locked",
            "--package",
            "litzsim",
            "--target",
            "host-tuple",
            "--message-format=json-render-diagnostics",
        ])
        .arg("--target-dir")
        .arg(&target)
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()?;
    if !build.status.success() {
        return Err(format!("LitzSim release build failed ({})", build.status).into());
    }
    let executable = String::from_utf8(build.stdout)?
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|message| {
            message["reason"] == "compiler-artifact"
                && message["target"]["name"] == "litzsim"
                && message["executable"].is_string()
        })
        .and_then(|mut message| message["executable"].take().as_str().map(str::to_owned))
        .ok_or("Cargo did not report a LitzSim executable.")?;

    let source = root.join("plugin");
    let output = target.join("plugin/litzsim");
    let bin = output.join("bin");
    fs::create_dir_all(&bin)?;
    fs::create_dir_all(output.join("vendor/katex"))?;
    for file in [
        "host.mjs",
        "recent-circuits.mjs",
        "recent-runs.js",
        "screen.jsx",
        "editor.jsx",
        "start-screen.jsx",
        "start-screen.css",
        "run-progress.js",
        "run-progress.jsx",
        "properties.jsx",
        "field-commit.jsx",
        "field-edits.js",
        "value-fields.js",
        "extract-variable.js",
        "extract-variable.jsx",
        "measurement-view.jsx",
        "variable-table.jsx",
        "part-tile.jsx",
        "source-preview.jsx",
        "transfer-function-panel.jsx",
        "transfer-function.js",
        "vendor/katex/katex.min.cjs",
        "vendor/katex/katex.css",
        "vendor/katex/LICENSE",
        "schematic.jsx",
        "subcircuits.js",
        "subcircuit-view.jsx",
        "rules.js",
        "parts.js",
        "waveform.jsx",
        "waveform-screen.jsx",
        "plot.js",
    ] {
        fs::copy(source.join(file), output.join(file))?;
    }
    fs::copy(source.join("bin/SKILL.md"), bin.join("SKILL.md"))?;
    let manifest = "litzio-plugin.json";
    let mut config: Value = serde_json::from_slice(&fs::read(source.join(manifest))?)?;
    config["version"] = json!(env!("CARGO_PKG_VERSION"));
    fs::copy(executable, bin.join("litzsim.exe"))?;
    copy_examples(&root.join("examples"), &output.join("examples"))?;
    fs::write(output.join(manifest), serde_json::to_vec_pretty(&config)?)?;
    eprintln!("When publishing this folder with litzio plugins publish, use --min-sdk 0.48.0.");
    println!("{}", output.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_copies_default_and_analog_examples_with_catalog() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples");
        let output =
            std::env::temp_dir().join(format!("litzsim-example-package-{}", std::process::id()));
        fs::create_dir(&output).unwrap();
        let result = (|| {
            copy_examples(&source, &output)?;
            let catalog: Vec<Value> =
                serde_json::from_slice(&fs::read(output.join("catalog.json"))?)?;
            for file in [
                "buck.litzsim",
                "buck-dual-loop.litzsim",
                "buck-analog-open-loop.litzsim",
                "buck-analog-pi.litzsim",
                "pfc.litzsim",
            ] {
                assert!(catalog.iter().any(|entry| entry["file"] == file));
                assert_eq!(fs::read(output.join(file))?, fs::read(source.join(file))?);
            }
            Ok::<_, Box<dyn Error>>(())
        })();
        fs::remove_dir_all(output).unwrap();
        result.unwrap();
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [command] if command == "plugin" => package_plugin(),
        _ => Err("Usage: cargo xtask plugin".into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
