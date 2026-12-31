use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use zip::{ZipWriter, write::SimpleFileOptions};

fn copy_examples(source: &Path, output: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    let catalog = fs::read(source.join("catalog.json"))?;
    let entries: Vec<Value> = serde_json::from_slice(&catalog)?;
    fs::create_dir_all(output)?;
    let mut files = vec!["examples/catalog.json".to_owned()];
    for entry in entries {
        let file = entry["file"].as_str().ok_or("Example entry has no file.")?;
        fs::copy(source.join(file), output.join(file))?;
        files.push(format!("examples/{file}"));
    }
    fs::write(output.join("catalog.json"), catalog)?;
    Ok(files)
}

fn write_zip(output: &Path, version: &Version, files: &[String]) -> Result<(), Box<dyn Error>> {
    let name = format!("litzsim-{version}-win32-x64.zip");
    let path = output.with_file_name(&name);
    let mut zip = ZipWriter::new(fs::File::create(&path)?);
    // Only include files copied this time, even when updating a local install folder.
    for file in files {
        zip.start_file(file, SimpleFileOptions::default())?;
        std::io::copy(&mut fs::File::open(output.join(file))?, &mut zip)?;
    }
    zip.finish()?.sync_all()?;
    let hash = Sha256::digest(fs::read(&path)?);
    fs::write(
        path.with_extension("zip.sha256"),
        format!("{hash:x}  {name}\n"),
    )?;
    println!("{hash:x}  {}", path.display());
    Ok(())
}

/// The CHANGELOG.md section for `version`, from its `## <version>` heading
/// up to the next `## ` heading, without the heading itself.
fn release_notes(changelog: &str, version: &Version) -> Result<String, Box<dyn Error>> {
    let version = version.to_string();
    let mut lines = changelog.lines().skip_while(|line| {
        line.strip_prefix("## ")
            .and_then(|heading| heading.split_whitespace().next())
            != Some(version.as_str())
    });
    if lines.next().is_none() {
        return Err(format!("CHANGELOG.md has no section for {version}.").into());
    }
    let notes = lines
        .take_while(|line| !line.starts_with("## "))
        .collect::<Vec<_>>()
        .join("\n");
    let notes = notes.trim();
    if notes.is_empty() {
        return Err(format!("The CHANGELOG.md section for {version} is empty.").into());
    }
    Ok(format!("{notes}\n"))
}

mod pgo;

fn build_cli(root: &Path, profile: &str, flags: &[String]) -> Result<String, Box<dyn Error>> {
    let mut cargo = Command::new(env!("CARGO"));
    if !flags.is_empty() {
        cargo
            .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
            .env_remove("RUSTC_BOOTSTRAP");
    }
    let build = cargo
        .args([
            "build",
            "--profile",
            profile,
            "--locked",
            "--package",
            "litzsim",
            "--target",
            "host-tuple",
            "--message-format=json-render-diagnostics",
        ])
        .arg("--target-dir")
        .arg(root.join("target"))
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()?;
    if !build.status.success() {
        return Err(format!("LitzSim {profile} build failed ({})", build.status).into());
    }
    Ok(String::from_utf8(build.stdout)?
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|message| {
            message["reason"] == "compiler-artifact"
                && message["target"]["name"] == "litzsim"
                && message["executable"].is_string()
        })
        .and_then(|mut message| message["executable"].take().as_str().map(str::to_owned))
        .ok_or("Cargo did not report a LitzSim executable.")?)
}

const PLUGIN_SKILL: &[&str] = &["skills/cli/SKILL.md", "skills/cli/ac-sweep.md"];

fn package_plugin(zip: bool, tag: Option<&str>) -> Result<(), Box<dyn Error>> {
    if !cfg!(windows) {
        return Err("The Litzio plugin package currently targets Windows.".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask is inside the workspace");
    let target = root.join("target");
    let source = root.join("plugin");
    let manifest = "litzio-plugin.json";
    let config: Value = serde_json::from_slice(&fs::read(source.join(manifest))?)?;
    let version = Version::parse(
        config["version"]
            .as_str()
            .ok_or("Missing plugin version.")?,
    )?;
    if let Some(tag) = tag
        && tag != format!("v{version}")
    {
        return Err(format!("Tag {tag} does not match plugin version {version}.").into());
    }
    if zip && !cfg!(target_arch = "x86_64") {
        return Err("The release zip requires Windows x64.".into());
    }
    // A tagged release needs its CHANGELOG section before anything is built.
    let notes = tag
        .map(|_| release_notes(&fs::read_to_string(root.join("CHANGELOG.md"))?, &version))
        .transpose()?;
    let executable = if zip {
        pgo::build(root)?
    } else {
        build_cli(root, "release", &[])?
    };

    let output = target.join("plugin/litzsim");
    let bin = output.join("bin");
    fs::create_dir_all(&bin)?;
    fs::create_dir_all(output.join("skills/cli"))?;
    fs::create_dir_all(output.join("intro"))?;
    fs::create_dir_all(output.join("vendor/katex"))?;
    fs::create_dir_all(output.join("vendor/litzsim-schematic-sans"))?;
    let mut files = copy_examples(&root.join("examples"), &output.join("examples"))?;
    for file in [
        manifest,
        "litzio-intro.json",
        "OVERVIEW.md",
        "intro/circuit.webp",
        "intro/voltage.webp",
        "intro/sweep.webp",
        "intro/editor.webp",
        "intro/waveform.webp",
        "host.mjs",
        "circuit-state.js",
        "recent-circuits.mjs",
        "recent-runs.js",
        "screen.jsx",
        "editor.jsx",
        "editor-commands.js",
        "edit-preview.js",
        "start-screen.jsx",
        "start-screen.css",
        "run-progress.js",
        "run-progress.jsx",
        "run-changes.js",
        "run-clear.jsx",
        "run-storage.jsx",
        "run-storage.mjs",
        "run-table.jsx",
        "limit-report.js",
        "limit-report.jsx",
        "properties.jsx",
        "frequency-response.js",
        "frequency-response.jsx",
        "guidance.jsx",
        "field-commit.jsx",
        "field-edits.js",
        "value-fields.js",
        "extract-variable.js",
        "extract-variable.jsx",
        "measurement-view.jsx",
        "formula.js",
        "formula-editor.jsx",
        "variable-panel.jsx",
        "sweep.jsx",
        "ac-markers.jsx",
        "ac-drawing.js",
        "ac-sweep.js",
        "ac-editor.jsx",
        "response.js",
        "response-screen.jsx",
        "response-session.jsx",
        "response-bode.jsx",
        "response-conditions.jsx",
        "response-chart.jsx",
        "response-zoom.jsx",
        "response-compensator.jsx",
        "response-parts.jsx",
        "response-records.jsx",
        "response-step.jsx",
        "response-step-chart.jsx",
        "response-map.jsx",
        "map-session.mjs",
        "tuning-map.js",
        "step-response.js",
        "clock-inputs.js",
        "compensator.js",
        "compensator.jsx",
        "part-tile.jsx",
        "part-help.js",
        "part-help.jsx",
        "source-preview.jsx",
        "transfer-function-panel.jsx",
        "transfer-function.js",
        "vendor/katex/katex.min.cjs",
        "vendor/katex/katex.css",
        "vendor/katex/LICENSE",
        "vendor/litzsim-schematic-sans/font.js",
        "schematic.jsx",
        "subcircuits.js",
        "subcircuit-view.jsx",
        "rules.js",
        "parts.js",
        "waveform.jsx",
        "wave-image.js",
        "waveform-screen.jsx",
        "plot.js",
    ]
    .into_iter()
    .chain(PLUGIN_SKILL.iter().copied())
    {
        fs::copy(source.join(file), output.join(file))?;
        files.push(file.to_owned());
    }
    fs::copy(executable, bin.join("litzsim.exe"))?;
    // The executable writes this font into the schematics it exports and the editor draws the
    // sheet with it. Its license travels with it.
    let notice = "vendor/litzsim-schematic-sans/NOTICE.txt";
    fs::copy(
        root.join("crates/litzsim-core/src/layout/text/NOTICE.txt"),
        output.join(notice),
    )?;
    files.push(notice.to_owned());
    if zip {
        files.push("bin/litzsim.exe".to_owned());
        write_zip(&output, &version, &files)?;
    }
    if let Some(notes) = notes {
        let path = output.with_file_name(format!("litzsim-{version}-notes.md"));
        fs::write(&path, notes)?;
        println!("{}", path.display());
    }
    eprintln!("When publishing this folder with litzio plugins publish, use --min-sdk 0.65.0.");
    println!("{}", output.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_notes_take_one_changelog_section() {
        let changelog =
            "# 변경 내역\n\n## 0.2.0 — 2026-12-13\n\n- 둘\n\n## 0.1.0 — 2026-12-12\n\n- 하나\n";
        let notes = |version| release_notes(changelog, &Version::parse(version).unwrap());
        assert_eq!(notes("0.2.0").unwrap(), "- 둘\n");
        assert_eq!(notes("0.1.0").unwrap(), "- 하나\n");
        assert!(notes("0.1.1").is_err());
        assert!(
            release_notes("## 0.3.0\n\n## 0.2.0\n", &Version::parse("0.3.0").unwrap()).is_err()
        );
    }

    #[test]
    fn repository_changelog_covers_the_plugin_version() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let config: Value =
            serde_json::from_slice(&fs::read(root.join("plugin/litzio-plugin.json")).unwrap())
                .unwrap();
        let version = Version::parse(config["version"].as_str().unwrap()).unwrap();
        let changelog = fs::read_to_string(root.join("CHANGELOG.md")).unwrap();
        release_notes(&changelog, &version).unwrap();
    }

    #[test]
    fn packaged_skill_is_readable() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../plugin");
        let config: Value =
            serde_json::from_slice(&fs::read(source.join("litzio-plugin.json")).unwrap()).unwrap();
        let cli = config["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|skill| skill["id"] == "cli")
            .unwrap();
        let directory = cli["directory"].as_str().unwrap();
        assert_eq!(directory, "skills/cli");
        let entry = format!("{directory}/SKILL.md");
        let reference = format!("{directory}/ac-sweep.md");
        assert!(PLUGIN_SKILL.contains(&entry.as_str()));
        assert!(PLUGIN_SKILL.contains(&reference.as_str()));
        let skill = fs::read_to_string(source.join(entry)).unwrap();
        assert!(skill.contains("](ac-sweep.md)"));
        let guide = fs::read_to_string(source.join(reference)).unwrap();
        assert!(guide.contains("## AC 스윕"));
        assert!(guide.contains("## 루프 보상기 조정"));
        assert!(!guide.contains("{{pluginDirectory}}"));
        assert!(skill.contains("{{pluginDirectory}}/bin/litzsim.exe"));
        assert!(skill.contains("{{pluginDirectory}}/examples/"));
    }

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
                "obc-fast.litzsim",
                "pfc-stage.litzsim",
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
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [command] if command == "plugin" => package_plugin(false, None),
        [command, zip] if command == "plugin" && zip == "--zip" => package_plugin(true, None),
        [command, zip, flag, tag] if command == "plugin" && zip == "--zip" && flag == "--tag" => {
            package_plugin(true, Some(tag))
        }
        _ => Err("Usage: cargo xtask plugin [--zip [--tag v<version>]]".into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
