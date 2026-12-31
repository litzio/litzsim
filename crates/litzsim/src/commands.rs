mod tuning;
use crate::runs::{self, Runs};
use litzsim_core::circuit::{ac_sweep::measurement::Pair, step::ac_target};
use litzsim_core::{
    circuit::{self, Document, Fragment, Operation, SaveMode, SubcircuitSource},
    layout::{Layout, layout},
    waves,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

#[derive(Deserialize, Serialize)]
struct Example {
    file: String,
    title: String,
    description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    category: Option<String>,
}

struct Selection<'a>(Vec<&'a str>);

impl<'a> Selection<'a> {
    fn from_args(command: &str, args: &'a [OsString]) -> Result<Self, Value> {
        match args {
            [] => Self::new(command, None),
            [flag, fields] if flag == "--only" => Self::new(command, Some(text_arg(fields)?)),
            _ => Err(usage()),
        }
    }

    fn new(command: &str, fields: Option<&'a str>) -> Result<Self, Value> {
        let Some(fields) = fields else {
            return Ok(Self(Vec::new()));
        };
        // CLI contract tests compare these names with the responses, including optional fields.
        let valid = match command {
            "inspect" => &[
                "configuredRecordings",
                "diskRevision",
                "document",
                "flat",
                "instances",
                "labelWarnings",
                "measurements",
                "missingPins",
                "ok",
                "pinNets",
                "pinPositions",
                "recordedMeasurements",
                "resolvedParameters",
                "resolvedPinNets",
                "resolvedSimulation",
                "revision",
                "signalFlow",
                "simulationRevision",
                "stepGuidance",
                "subcircuits",
                "transferFunctions",
                "transformerConventions",
                "upgradedFromVersion",
                "variables",
            ][..],
            "layout" => &[
                "controlKinds",
                "fixedNetIds",
                "inheritedClocks",
                "issues",
                "jumps",
                "junctions",
                "labelCounts",
                "labelGroups",
                "labelWarnings",
                "labels",
                "ok",
                "pins",
                "powerSwitchKinds",
                "quality",
                "resolvedParameters",
                "resolvedSimulation",
                "revision",
                "segments",
                "signalNets",
                "simulationRevision",
                "symbols",
                "transferFunctions",
                "variables",
            ],
            "tuningCandidates" => &[
                "ok",
                "revision",
                "sweepId",
                "candidates",
                "excluded",
                "measuredWarning",
                "advisory",
                "advisoryMessage",
            ],
            "tuningPreview" => &[
                "ok",
                "revision",
                "sweepId",
                "blockId",
                "goal",
                "goalCrossing",
                "predictionMethod",
                "draftRevision",
                "draftTargets",
                "warningMessages",
                "phaseMarginRange_deg",
                "rows",
                "gainCrossings",
                "phaseCrossings",
                "summary",
                "warnings",
                "advisory",
                "advisoryMessage",
                "ops",
                "in",
            ],
            "apply" => &[
                "diskRevision",
                "document",
                "layout",
                "ok",
                "receipt",
                "revision",
                "simulationRevision",
            ],
            _ => {
                return Err(request_error(
                    "only is supported for inspect, layout, apply, tuningCandidates and tuningPreview",
                ));
            }
        };
        let fields: Vec<_> = fields.split(',').map(str::trim).collect();
        if let Some(field) = fields.iter().find(|field| !valid.contains(field)) {
            return Err(json!({
                "code": "invalidRequest",
                "message": format!("Unknown {command} field {field:?}. Valid fields: {}", valid.join(", ")),
                "validFields": valid,
            }));
        }
        Ok(Self(fields))
    }

    fn includes(&self, field: &str) -> bool {
        self.0.contains(&field)
    }

    fn project(&self, mut response: Value) -> Value {
        if !self.0.is_empty() {
            // Unfiltered apply already carries this revision in the receipt.
            if let Some(revision) = response.pointer("/receipt/afterRevision").cloned() {
                response["revision"] = revision;
            }
            response
                .as_object_mut()
                .expect("command response")
                .retain(|field, _| {
                    matches!(
                        field.as_str(),
                        "ok" | "revision" | "simulationRevision" | "diskRevision" | "unchanged"
                    ) || self.includes(field)
                });
        }
        response
    }
}

/// Take `--in NAME` out of the remaining command options.
fn scope_option(options: &[OsString]) -> Result<(Option<&str>, Vec<OsString>), Value> {
    let mut scope = None;
    let mut rest = Vec::new();
    let mut options = options.iter();
    while let Some(option) = options.next() {
        if option == "--in" && scope.is_none() {
            scope = Some(text_arg(options.next().ok_or_else(usage)?)?);
        } else {
            rest.push(option.clone());
        }
    }
    Ok((scope, rest))
}

/// The layout of the top level, or of definition `scope` with the file revision.
fn with_layout(
    document: &Document,
    scope: Option<&str>,
    reply: impl FnOnce(&Layout<'_>) -> Result<Value, Value>,
) -> Result<Value, Value> {
    let body = scope
        .map(|name| document.scoped(name))
        .transpose()
        .map_err(core_error)?;
    let mut drawing = layout(body.as_ref().unwrap_or(document)).map_err(core_error)?;
    if body.is_some() {
        drawing.revision = document.revision();
        drawing.simulation_revision = document.simulation_revision();
    }
    reply(&drawing)
}

fn layout_reply(document: &Document, scope: Option<&str>) -> Result<Value, Value> {
    with_layout(document, scope, |drawing| Ok(json!(drawing)))
}

fn examples(directory: &Path) -> Result<Vec<Example>, Value> {
    let bytes = std::fs::read(directory.join("catalog.json"))
        .map_err(|error| request_error(format!("Could not read the example catalog: {error}")))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| request_error(format!("Invalid example catalog: {error}")))
}

fn example_document(directory: &Path, file: &str) -> Result<Document, Value> {
    if Path::new(file).file_name() != Some(OsStr::new(file))
        || !examples(directory)?.iter().any(|entry| entry.file == file)
    {
        return Err(request_error("Unknown bundled example"));
    }
    let opened = circuit::open(&directory.join(file)).map_err(core_error)?;
    Ok(opened.document)
}

fn create_circuit(file: &Path, document: Document) -> Result<Value, Value> {
    let disk_revision = circuit::save(file, &document, SaveMode::New).map_err(core_error)?;
    let mut response = inspect_reply(&document, &Selection(Vec::new()), None)?;
    response["diskRevision"] = disk_revision.into();
    Ok(response)
}

fn parts_reply() -> Value {
    let parts: Vec<_> = circuit::PART_KINDS
        .iter()
        .map(|kind| circuit::part_info(kind).expect("registered part"))
        .collect();
    json!({ "ok": true, "parts": parts })
}

fn functions_reply() -> Value {
    let mut reply = circuit::expression_catalog();
    reply["ok"] = true.into();
    reply
}

pub fn file_command(args: &[OsString]) -> Result<Value, Value> {
    let (result, disk_revision) = match args {
        [cmd] if cmd == "parts" => return Ok(parts_reply()),
        [cmd] if cmd == "functions" => return Ok(functions_reply()),
        [cmd, kind] if cmd == "parts" => {
            let kind = text_arg(kind)?;
            let part = circuit::part_info(kind)
                .ok_or_else(|| core_error(circuit::Error::unknown_part_type(kind)))?;
            return Ok(json!({ "ok": true, "part": part }));
        }
        [cmd, file, flag, options @ ..] if cmd == "inspect" && flag == "--json" => {
            let (scope, options) = scope_option(options)?;
            let selection = Selection::from_args("inspect", &options)?;
            let response = inspect_file(Path::new(file), None, &selection, scope)?;
            return Ok(selection.project(response));
        }
        [cmd, file, flag, options @ ..] if cmd == "layout" && flag == "--json" => {
            let (scope, options) = scope_option(options)?;
            let selection = Selection::from_args("layout", &options)?;
            let opened = circuit::open(Path::new(file)).map_err(core_error)?;
            return Ok(selection.project(success(layout_reply(&opened.document, scope)?)));
        }
        [cmd, file, out, options @ ..] if cmd == "schematic" => {
            let (scope, options) = scope_option(options)?;
            let issues = match options.as_slice() {
                [] => false,
                [flag] if flag == "--issues" => true,
                _ => return Err(usage()),
            };
            let out = Path::new(out);
            check_extension(out, "svg")?;
            let path = Path::new(file);
            let opened = circuit::open(path).map_err(core_error)?;
            if path == out
                || matches!((out.canonicalize(), path.canonicalize()), (Ok(a), Ok(b)) if a == b)
            {
                return Err(request_error("OUT must differ from the input circuit"));
            }
            return with_layout(&opened.document, scope, |drawing| {
                crate::schematic::export(drawing, out, issues)
            });
        }
        [cmd, file, out] if cmd == "average-buck" => {
            let out = Path::new(out);
            check_extension(out, "litzsim")?;
            circuit::check_new_file(out).map_err(core_error)?;
            let opened = circuit::open(Path::new(file)).map_err(core_error)?;
            let copy = litzsim_core::average_buck::prepare(&opened.document).map_err(core_error)?;
            let disk =
                circuit::save(out, &copy.document, circuit::SaveMode::New).map_err(core_error)?;
            return Ok(
                json!({"ok":true,"diskRevision":disk,"revision":copy.document.revision(),
                "comparison":copy.comparison,"warnings":copy.warnings}),
            );
        }
        [cmd, file, args @ ..] if cmd == "ac-target" => {
            let mut target = ac_target::Request::default();
            let mut copy = false;
            let mut args = args.iter();
            while let Some(flag) = args.next() {
                let slot = match text_arg(flag)? {
                    "--block" => &mut target.block_id,
                    "--pin" => &mut target.pin,
                    "--net" => &mut target.net,
                    "--inject-at" => &mut target.inject_at,
                    "--output" => &mut target.output,
                    "--reference" => &mut target.reference,
                    "--copy" if !copy => {
                        copy = true;
                        continue;
                    }
                    _ => return Err(usage()),
                };
                if slot.is_some() {
                    return Err(usage());
                }
                *slot = Some(text_arg(args.next().ok_or_else(usage)?)?.to_owned());
            }
            let opened = circuit::open(Path::new(file)).map_err(core_error)?;
            return ac_target_reply(&opened.document, &target, copy);
        }
        [cmd, file, flag, id, mode] if cmd == "tuning-map" && flag == "--block" => {
            use circuit::step::tuning_copy;
            let opened = circuit::open(Path::new(file)).map_err(core_error)?;
            let doc = &opened.document;
            let pi = text_arg(id)?;
            if mode == "--check" {
                let selection = tuning_copy::check(doc, pi).map_err(core_error)?;
                return Ok(json!({"ok":true,"revision":opened.revision,"selection":selection}));
            }
            if mode != "--preview" && mode != "--copies" {
                return Err(usage());
            }
            let plan = tuning_copy::prepare(doc, pi, || false).map_err(core_error)?;
            let mut reply = json!({"ok":true,"revision":opened.revision,"selection":plan.selection,
                "operatingPoint":plan.operating_point,"loop":runs::batch::step::loop_info(&plan.control)});
            if mode == "--copies" {
                reply["step"] = json!(plan.step);
                reply["sweep"] = json!(plan.sweep);
            }
            return Ok(reply);
        }
        [cmd, file, flag, id, options @ ..] if cmd == "tuning-map" && flag == "--block" => {
            let file = Path::new(file).canonicalize().map_err(runs::io_error)?;
            let opened = circuit::open(&file).map_err(core_error)?;
            let mut expected = None;
            let mut raw = None;
            for pair in options.chunks(2) {
                let [flag, arg] = pair else {
                    return Err(usage());
                };
                match flag.to_str() {
                    Some("--request") if raw.is_none() => {
                        raw = Some(std::fs::read_to_string(arg).map_err(runs::io_error)?)
                    }
                    Some("--expect") if expected.is_none() => expected = Some(text_arg(arg)?),
                    _ => return Err(usage()),
                }
            }
            return runs::batch::map::execute(
                &file,
                opened.document,
                expected.unwrap_or(&opened.revision),
                text_arg(id)?,
                raw.as_deref().unwrap_or("{}"),
            );
        }
        [cmd, file, options @ ..] if cmd == "step-response" => {
            let file = Path::new(file).canonicalize().map_err(runs::io_error)?;
            let opened = circuit::open(&file).map_err(core_error)?;
            let mut expected = None;
            let mut raw = None;
            let mut preview = false;
            let mut args = options.iter();
            while let Some(flag) = args.next() {
                match flag.to_str() {
                    Some("--preview") if !preview && raw.is_none() => preview = true,
                    Some("--request") if !preview && raw.is_none() => {
                        raw = Some(
                            std::fs::read_to_string(args.next().ok_or_else(usage)?)
                                .map_err(runs::io_error)?,
                        );
                    }
                    Some("--expect") if expected.is_none() => {
                        expected = Some(text_arg(args.next().ok_or_else(usage)?)?);
                    }
                    _ => return Err(usage()),
                }
            }
            return runs::batch::step::execute(
                &file,
                &opened.document,
                expected.unwrap_or(&opened.revision),
                raw.as_deref().unwrap_or("{}"),
                preview,
            );
        }
        [cmd, file, out] if cmd == "run" => {
            return run(Path::new(file), Path::new(out));
        }
        [cmd, file, options @ ..] if cmd == "tuning-candidates" || cmd == "tuning-preview" => {
            return tuning::cli(cmd == "tuning-preview", Path::new(file), options);
        }
        [cmd, file, args @ ..] if cmd == "ac-response" => {
            let mut options = BTreeMap::new();
            for option in args.chunks(2) {
                let [key, value] = option else {
                    return Err(usage());
                };
                if options.insert(text_arg(key)?, text_arg(value)?).is_some() {
                    return Err(usage());
                }
            }
            let id = options.remove("--sweep").ok_or_else(usage)?;
            let pair = Pair {
                output: options.remove("--output").ok_or_else(usage)?.into(),
                reference: options.remove("--reference").ok_or_else(usage)?.into(),
                sign: options
                    .remove("--sign")
                    .map(|s| s.parse().map_err(|_| usage()))
                    .transpose()?,
            };
            if !options.is_empty() {
                return Err(usage());
            }
            return runs::sweeps::response(Path::new(file), id, pair);
        }
        [cmd, file, options @ ..] if cmd == "ac-sweep" => {
            return runs::batch::ac::execute(Path::new(file), options);
        }
        [cmd, file, flag, cases, options @ ..] if cmd == "batch" && flag == "--cases" => {
            let file = Path::new(file).canonicalize().map_err(runs::io_error)?;
            let opened = circuit::open(&file).map_err(core_error)?;
            let mut expected = None;
            let mut jobs = None;
            for option in options.chunks(2) {
                match option {
                    [flag, rev] if flag == "--expect" && expected.is_none() => {
                        expected = Some(text_arg(rev)?)
                    }
                    [flag, n] if flag == "--jobs" && jobs.is_none() => {
                        jobs = Some(
                            text_arg(n)?
                                .parse::<std::num::NonZeroUsize>()
                                .map_err(|_| request_error("--jobs must be a positive integer"))?
                                .get(),
                        );
                    }
                    _ => return Err(usage()),
                }
            }
            let expected = expected.unwrap_or(&opened.revision);
            let batch = serde_json::from_slice(&read_input(cases)?)
                .map_err(|e| request_error(format!("Invalid cases: {e}")))?;
            let response = runs::batch::execute(
                &file,
                &opened.document,
                expected,
                &batch,
                jobs.unwrap_or_else(runs::batch::default_jobs),
            )?;
            print_batch(&batch, &response);
            return Ok(json!(response));
        }
        [cmd, file] if cmd == "start" => {
            return runs::start_file(file);
        }
        [cmd, file, run, options @ ..] if cmd == "apply-end-state" => {
            let commit = match options {
                [] => None,
                [expect, rev, flag, undo] if expect == "--expect" && flag == "--undo-dir" => {
                    Some((text_arg(rev)?, Path::new(undo)))
                }
                _ => return Err(usage()),
            };
            return runs::apply_end_state(Path::new(file), Path::new(run), commit);
        }
        [cmd, path] if cmd == "status" => return runs::status(Path::new(path)),
        [cmd, path] if cmd == "stop" => return runs::stop(Path::new(path)),
        [cmd, path, name] if cmd == "name" => {
            return runs::name(Path::new(path), text_arg(name)?);
        }
        [cmd, path] if cmd == "pin" => return runs::pin(Path::new(path), true),
        [cmd, path] if cmd == "unpin" => return runs::pin(Path::new(path), false),
        [cmd, path] if cmd == "delete" => return runs::delete(Path::new(path)),
        [cmd, path, out, options @ ..] if cmd == "plot" => {
            let out = Path::new(out);
            check_extension(out, "svg")?;
            let path = Path::new(path);
            if path == out
                || matches!((out.canonicalize(), path.canonicalize()), (Ok(a), Ok(b)) if a == b)
            {
                return Err(request_error("OUT must differ from the input waveform"));
            }
            return crate::plot::export(path, out, options);
        }
        [cmd, path, options @ ..] if cmd == "clear" => {
            let (mut keep_last, mut expected) = (true, None);
            let mut options = options.iter();
            while let Some(flag) = options.next() {
                match flag.to_str() {
                    Some("--include-last") if keep_last => keep_last = false,
                    Some("--expect") if expected.is_none() => {
                        expected = Some(text_arg(options.next().ok_or_else(usage)?)?);
                    }
                    _ => return Err(usage()),
                }
            }
            return runs::storage::command(Path::new(path), keep_last, expected);
        }
        [cmd, path, options @ ..] if cmd == "wave" => return wave_file(path.into(), options),
        [cmd, path, options @ ..] if cmd == "measure" => {
            return measure_file(Path::new(path), options);
        }
        [cmd, file, flag] if cmd == "runs" && flag == "--sweeps" => {
            return runs::sweeps::query(Path::new(file), None);
        }
        [cmd, file, flag, id] if cmd == "runs" && flag == "--sweep" => {
            return runs::sweeps::query(Path::new(file), Some(text_arg(id)?));
        }
        [cmd, file, flag] if cmd == "runs" && flag == "--current" => {
            return Runs::default().compare(Path::new(file), None);
        }
        [cmd, path] if cmd == "runs" => {
            let path = Path::new(path);
            return if path.is_file() {
                Runs::default().list_circuit(path)
            } else {
                Runs::default().list(path)
            };
        }
        [cmd, flag] if cmd == "apply" && flag == "--schema" => {
            return Ok(json!({ "ok": true, "schema": circuit::operation_schema() }));
        }
        [cmd, file, out, flag, name, options @ ..] if cmd == "export" && flag == "--name" => {
            let (scope, options) = scope_option(options)?;
            let block = match options.as_slice() {
                [] if scope.is_none() => None,
                [flag, id] if flag == "--block" => Some(text_arg(id)?),
                _ => return Err(usage()),
            };
            let opened = circuit::open(Path::new(file)).map_err(core_error)?;
            return export_subcircuit(
                Path::new(out),
                &opened.document,
                text_arg(name)?,
                block,
                scope,
            );
        }
        [cmd, file, expect, revision, options @ ..] if cmd == "import" && expect == "--expect" => {
            return import_subcircuit(Path::new(file), text_arg(revision)?, options);
        }
        [cmd, file, expect, revision, option, input, options @ ..]
            if cmd == "apply" && expect == "--expect" && option == "--ops" =>
        {
            let (scope, options) = scope_option(options)?;
            let selection = Selection::from_args("apply", &options)?;
            let path = Path::new(file);
            let bytes = read_input(input)?;
            let ops = parse_ops(&bytes)?;
            let opened = circuit::open(path).map_err(core_error)?;
            let result = circuit::apply_in(&opened.document, text_arg(revision)?, &ops, scope)
                .map_err(core_error)?;
            let layout = layout_reply(&result.document, scope)?;
            let disk_revision = circuit::save(
                path,
                &result.document,
                SaveMode::Replace {
                    expected_disk_revision: &opened.disk_revision,
                },
            )
            .map_err(core_error)?;
            return Ok(selection.project(json!({
                "ok": true, "document": result.document, "receipt": result.receipt,
                "diskRevision": disk_revision, "layout": layout,
                "simulationRevision": layout["simulationRevision"],
            })));
        }
        [cmd, file, expect, revision, option, input]
            if cmd == "preview" && expect == "--expect" && option == "--ops" =>
        {
            let ops = parse_ops(&read_input(input)?)?;
            let opened = circuit::open(Path::new(file)).map_err(core_error)?;
            return preview_reply(&opened.document, text_arg(revision)?, &ops, None);
        }
        [
            cmd,
            file,
            expect,
            current,
            first_flag,
            first,
            second_flag,
            second,
        ] if expect == "--expect" && (cmd == "undo" || cmd == "redo") => {
            let (revision_flag, snapshot_flag) = if cmd == "undo" {
                ("--before", "--previous")
            } else {
                ("--after", "--next")
            };
            let (snapshot_revision, input) =
                if first_flag == revision_flag && second_flag == snapshot_flag {
                    (first, second)
                } else if first_flag == snapshot_flag && second_flag == revision_flag {
                    (second, first)
                } else {
                    return Err(usage());
                };
            let path = Path::new(file);
            let bytes = read_input(input)?;
            let snapshot = Document::from_bytes(&bytes).map_err(core_error)?;
            let opened = circuit::open(path).map_err(core_error)?;
            let restore = if cmd == "undo" {
                circuit::undo
            } else {
                circuit::redo
            };
            let result = restore(
                &opened.document,
                text_arg(current)?,
                text_arg(snapshot_revision)?,
                &snapshot,
            )
            .map_err(core_error)?;
            let disk_revision =
                circuit::save_snapshot(path, &bytes, &opened.disk_revision).map_err(core_error)?;
            (result, disk_revision)
        }
        _ => return Err(usage()),
    };
    Ok(json!({
        "ok": true, "document": result.document, "receipt": result.receipt, "diskRevision": disk_revision,
        "simulationRevision": result.document.simulation_revision(),
    }))
}

fn export_subcircuit(
    out: &Path,
    document: &Document,
    name: &str,
    block: Option<&str>,
    scope: Option<&str>,
) -> Result<Value, Value> {
    check_extension(out, "litzsim")?;
    let copy = document
        .export_subcircuit(name, block, scope)
        .map_err(core_error)?;
    let disk_revision = circuit::save(out, &copy.document, SaveMode::New).map_err(core_error)?;
    Ok(json!({
        "ok": true, "diskRevision": disk_revision, "definitionOnly": copy.definition_only,
        "omittedParameters": copy.omitted_parameters,
        "reason": copy.definition_only.then_some("externalPwmRequired"),
    }))
}

fn import_subcircuit(path: &Path, revision: &str, options: &[OsString]) -> Result<Value, Value> {
    let (mut name, mut from, mut replace) = (None, None, false);
    let mut options = options.iter();
    while let Some(flag) = options.next() {
        match flag.to_str() {
            Some("--name") if name.is_none() => {
                name = Some(text_arg(options.next().ok_or_else(usage)?)?);
            }
            Some("--from") if from.is_none() => {
                from = Some(Path::new(options.next().ok_or_else(usage)?));
            }
            Some("--replace") if !replace => replace = true,
            _ => return Err(usage()),
        }
    }
    let name = name.ok_or_else(usage)?;
    if from.is_none() && !replace {
        return Err(usage());
    }
    let opened = circuit::open(path).map_err(core_error)?;
    let operation =
        prepare_subcircuit_import(path, &opened.document, from, name, replace)?.operation;
    let result = circuit::apply(&opened.document, revision, &[operation]).map_err(core_error)?;
    let disk_revision = circuit::save(
        path,
        &result.document,
        SaveMode::Replace {
            expected_disk_revision: &opened.disk_revision,
        },
    )
    .map_err(core_error)?;
    Ok(
        json!({"ok": true, "document": result.document, "receipt": result.receipt, "diskRevision": disk_revision,
            "simulationRevision": result.document.simulation_revision()}),
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreparedImport {
    operation: Operation,
    source_revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_parameters: Option<BTreeMap<String, Value>>,
    replaced: Vec<String>,
}

fn prepare_subcircuit_import(
    path: &Path,
    document: &Document,
    from: Option<&Path>,
    name: &str,
    replace: bool,
) -> Result<PreparedImport, Value> {
    let target = path
        .canonicalize()
        .map_err(|error| request_error(error.to_string()))?;
    let parent = target.parent().expect("circuit file has a parent");
    let recorded;
    let source_path = match from {
        Some(path) => path,
        None => {
            let source = document
                .subcircuit_source(name)
                .map_err(core_error)?
                .ok_or_else(|| {
                    request_error(format!(
                        "Definition {name} has no recorded source; supply --from SOURCE"
                    ))
                })?;
            recorded = parent.join(&source.file);
            &recorded
        }
    };
    let source_path = source_path.canonicalize().map_err(|error| {
        request_error(format!(
            "Could not find source for {name}: {error}. Supply --from SOURCE to update its path."
        ))
    })?;
    let source = circuit::open(&source_path).map_err(core_error)?;
    let bundle = source
        .document
        .subcircuit_bundle(name)
        .map_err(core_error)?;
    let relative = parent
        .ancestors()
        .enumerate()
        .find_map(|(up, ancestor)| {
            // An empty ancestor (on some platforms) cannot anchor an absolute path.
            if !ancestor.has_root() {
                return None;
            }
            let tail = source_path.strip_prefix(ancestor).ok()?;
            Some(
                std::iter::repeat_n(OsStr::new(".."), up)
                    .collect::<PathBuf>()
                    .join(tail),
            )
        })
        .ok_or_else(|| {
            request_error("Source must be on the same filesystem root as the destination")
        })?;
    let file = relative
        .to_str()
        .ok_or_else(|| request_error("Source path must be valid Unicode"))?;
    let replaced = document.replaced_definitions(&bundle).map_err(core_error)?;
    let first_parameters = if replace {
        None
    } else {
        document.first_block_parameters(&source.document, name)
    };
    Ok(PreparedImport {
        source_revision: source.disk_revision,
        first_parameters,
        replaced,
        operation: Operation::ImportSubcircuit {
            bundle,
            source: SubcircuitSource {
                file: file.replace(std::path::MAIN_SEPARATOR, "/"),
                definition: name.into(),
            },
            replace,
        },
    })
}

fn print_batch(batch: &circuit::batch::Batch, table: &runs::batch::Table<'_>) {
    let axes = batch.cases[0].values.keys();
    let slopes: std::collections::BTreeSet<_> =
        batch.slopes.iter().map(|s| (&s.measure, &s.axis)).collect();
    let mut header = vec!["caseId".to_owned()];
    header.extend(axes.cloned());
    header.push("status".into());
    header.extend(batch.measures.iter().map(|m| m.id.clone()));
    header.extend(slopes.iter().map(|(m, a)| format!("d{m}/d{a}")));
    let mut lines = vec![header];
    let display = |v: f64, precision: usize| {
        if v != 0.0 && !(0.01..1e7).contains(&v.abs()) {
            format!("{v:.5e}")
        } else {
            format!("{v:.precision$}")
        }
    };
    for row in &table.rows {
        let mut cells = vec![row.case_id.to_owned()];
        cells.extend(row.requested.values().map(ToString::to_string));
        let mut status = row
            .stage
            .map_or(row.status.into(), |s| format!("failed ({s})"));
        if let Some(reason) = row.run_directory_reason {
            status.push_str(&format!(" ({reason})"));
        }
        cells.push(status);
        cells.extend(batch.measures.iter().map(|m| {
            row.measures
                .get(m.id.as_str())
                .map_or("null".into(), |v| display(*v, 3))
        }));
        for &(m, a) in &slopes {
            let cell = row
                .slopes
                .iter()
                .find(|s| &s.slope.measure == m && &s.slope.axis == a);
            cells.push(match cell {
                None => "-".into(),
                Some(cell) => cell.value.map_or("null".into(), |v| display(v, 2)),
            });
        }
        lines.push(cells);
    }
    let widths: Vec<_> = (0..lines[0].len())
        .map(|i| {
            lines
                .iter()
                .map(|r| r[i].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    for line in lines {
        eprintln!(
            "{}",
            line.iter()
                .zip(&widths)
                .map(|(s, w)| format!("{s:>w$}"))
                .collect::<Vec<_>>()
                .join("  ")
        );
    }
}

fn measure_file(path: &Path, options: &[OsString]) -> Result<Value, Value> {
    let (channels, from, to, pixels, frequency_hz) = wave_options(options)?;
    if pixels.is_some() {
        return Err(usage());
    }
    let from = required(from, "--from")?;
    let to = required(to, "--to")?;
    let mut runs = Runs::default();
    Ok(success(runs.measure(
        path.into(),
        &channels,
        from,
        to,
        frequency_hz,
    )?))
}

type WaveOptions = (
    Vec<String>,
    Option<f64>,
    Option<f64>,
    Option<u32>,
    Option<f64>,
);

fn wave_options(options: &[OsString]) -> Result<WaveOptions, Value> {
    let (mut channels, mut from, mut to, mut pixels) = (Vec::new(), None, None, None);
    let mut frequency_hz = None;
    for option in options.chunks(2) {
        let [flag, value] = option else {
            return Err(usage());
        };
        let value = value.to_str().ok_or_else(usage)?;
        match flag.to_str() {
            Some("--channel") => channels.push(value.into()),
            Some("--from") if from.is_none() => from = Some(value.parse().map_err(|_| usage())?),
            Some("--to") if to.is_none() => to = Some(value.parse().map_err(|_| usage())?),
            Some("--pixels") if pixels.is_none() => {
                pixels = Some(value.parse().map_err(|_| usage())?)
            }
            Some("--frequency-hz") if frequency_hz.is_none() => {
                frequency_hz = Some(value.parse().map_err(|_| usage())?)
            }
            _ => return Err(usage()),
        }
    }
    Ok((channels, from, to, pixels, frequency_hz))
}

fn wave_file(path: PathBuf, options: &[OsString]) -> Result<Value, Value> {
    let (channels, from, to, pixels, frequency_hz) = wave_options(options)?;
    if frequency_hz.is_some() {
        return Err(usage());
    }
    let mut runs = Runs::default();
    let view = runs.wave(
        path,
        &channels,
        required(from, "--from")?,
        required(to, "--to")?,
        required(pixels, "--pixels")?,
    )?;
    Ok(success(view))
}

fn check_extension(out: &Path, extension: &str) -> Result<(), Value> {
    if !out
        .as_os_str()
        .as_encoded_bytes()
        .ends_with(format!(".{extension}").as_bytes())
    {
        let mut suggested = out.to_owned();
        if !suggested.set_extension(extension) {
            suggested.push(format!("out.{extension}"));
        }
        return Err(request_error(format!(
            "OUT must end with .{extension} (lowercase). Try \"{}\".",
            suggested.display()
        )));
    }
    Ok(())
}

fn run(path: &Path, out: &Path) -> Result<Value, Value> {
    check_extension(out, "litzwave")?;
    let opened = circuit::open(path).map_err(core_error)?;
    let start_cycles = litzsim_core::solver::thread_cycles();
    let mut limits = None;
    let ((result, write_cycles), error) = waves::stream_private(out, |stream| {
        let result = litzsim_core::solver::simulate_with_limits(
            &opened.document,
            &[],
            None,
            &mut limits,
            |_| false,
        );
        (result, stream.write_cycles())
    });
    let solver_thread_cycles = start_cycles
        .and_then(|start| litzsim_core::solver::thread_cycles()?.checked_sub(start))
        .map(|cycles| cycles.saturating_sub(write_cycles));
    if let Some(error) = error {
        return Err(runs::io_error(error));
    }
    let (mut wave, warnings, integration_step) = result.map_err(core_error)?;
    waves::finish_staged(out, &mut wave).map_err(runs::io_error)?;
    let mut response = json!({
        "ok": true,
        "waveFile": out.to_str(),
        "rows": wave.row_count(),
        "channels": runs::channels_with_part_paths(wave.channels(), Some(&opened.document)),
        "stopTime_s": wave.last_time().expect("initial sample"),
        "warnings": warnings,
        "integrationStep": integration_step,
        "limits": limits,
        "recording": runs::recording(&wave.kept_channels().expect("a waveform just solved")),
    });
    if let Ok(build) = runs::batch::build_info() {
        response["build"] = build;
    }
    if let Some(cycles) = solver_thread_cycles {
        response["solverThreadCycles"] = cycles.into();
    }
    Ok(response)
}

fn inspect_file(
    path: &Path,
    known_disk_revision: Option<&str>,
    selection: &Selection<'_>,
    scope: Option<&str>,
) -> Result<Value, Value> {
    let Some(opened) = circuit::open_if_changed(path, known_disk_revision).map_err(core_error)?
    else {
        return Ok(json!({ "ok": true, "unchanged": true }));
    };
    let mut response = inspect_reply(&opened.document, selection, scope)?;
    response["diskRevision"] = opened.disk_revision.into();
    if let Some(version) = opened.upgraded_from_version {
        response["upgradedFromVersion"] = version.into();
    }
    Ok(response)
}

/// Inspect the top level, or definition `scope` as a circuit of its own.
fn inspect_reply(
    document: &Document,
    selection: &Selection<'_>,
    scope: Option<&str>,
) -> Result<Value, Value> {
    let body = scope
        .map(|name| document.scoped(name))
        .transpose()
        .map_err(core_error)?;
    let target = body.as_ref().unwrap_or(document);
    let inspection = target.inspect();
    let mut response = success(&inspection);
    if scope.is_some() {
        response["revision"] = document.revision().into();
        response["simulationRevision"] = document.simulation_revision().into();
    }
    if selection.includes("signalFlow") {
        response["signalFlow"] = json!(inspection.signal_flow());
    }
    if scope.is_none()
        && (selection.0.is_empty() || selection.includes("stepGuidance"))
        && let Some(guidance) = litzsim_core::solver::step_guidance(document)
    {
        response["stepGuidance"] = json!(guidance);
    }
    if selection.includes("recordedMeasurements") {
        response["recordedMeasurements"] =
            json!(target.recorded_measurements().map_err(core_error)?);
    }
    if selection.includes("configuredRecordings") {
        response["configuredRecordings"] = json!(target.configured_recordings());
    }
    if selection.includes("flat") {
        response["flat"] = target
            .flat_json()
            .unwrap_or_else(|error| json!({ "error": error }));
    }
    Ok(response)
}

/// A library entry to preview: a part type, or a type with the inputs it is
/// added with, under the entry's own name.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum LibraryTile {
    Kind(String),
    Preset {
        id: String,
        #[serde(rename = "type")]
        kind: String,
        inputs: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request<'a> {
    op: &'a str,
    only: Option<String>,
    part_id: Option<&'a str>,
    part_ids: Option<Vec<String>>,
    name: Option<&'a str>,
    types: Option<Vec<LibraryTile>>,
    text: Option<String>,
    grid: Option<[i32; 2]>,
    /// The caller's label for the file, to tell another file's fragment apart.
    document_id: Option<String>,
    /// PWMs for a pasted fragment by the reference each had where it was copied.
    clocks: Option<BTreeMap<String, String>>,
    file: Option<PathBuf>,
    source_file: Option<PathBuf>,
    replace: Option<bool>,
    example: Option<&'a str>,
    document: Option<&'a RawValue>,
    expected_revision: Option<&'a str>,
    ops: Option<&'a RawValue>,
    expected_after: Option<&'a str>,
    expected_before: Option<&'a str>,
    previous: Option<&'a RawValue>,
    next: Option<&'a RawValue>,
    expected_disk_revision: Option<&'a str>,
    directory: Option<PathBuf>,
    run_id: Option<&'a str>,
    batch_id: Option<u64>,
    step_id: Option<&'a str>,
    map_id: Option<&'a str>,
    sweep_id: Option<&'a str>,
    block_id: Option<&'a str>,
    goal: Option<circuit::ac_sweep::tuning::Goal>,
    target: Option<ac_target::Request>,
    pair: Option<Pair>,
    sweeps: Option<bool>,
    /// The runs the user confirmed for clearing, and whether the last one stays.
    confirmed: Option<Vec<runs::storage::Confirmed>>,
    keep_last: Option<bool>,
    settings: Option<&'a RawValue>,
    batch: Option<&'a RawValue>,
    range: Option<[String; 3]>,
    wave_file: Option<PathBuf>,
    channels: Option<Vec<String>>,
    #[serde(rename = "from_s")]
    from_s: Option<f64>,
    #[serde(rename = "to_s")]
    to_s: Option<f64>,
    #[serde(rename = "fundamentalFrequency_Hz")]
    fundamental_frequency: Option<f64>,
    pixels: Option<u32>,
    /// A subcircuit definition for inspection, editing or the restored layout.
    #[serde(rename = "in")]
    scope: Option<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum Reply<'a> {
    Json(Value),
    Wave {
        ok: bool,
        #[serde(flatten)]
        view: runs::WaveView<'a>,
    },
    Measure {
        ok: bool,
        #[serde(flatten)]
        measured: runs::WaveMeasurement<'a>,
    },
}

pub fn serve_request<'a>(runs: &'a mut Runs, line: &str) -> Reply<'a> {
    let response = match serde_json::from_str::<Request<'_>>(line) {
        Ok(request) if request.op != "measure" && request.fundamental_frequency.is_some() => {
            Err(request_error("fundamentalFrequency_Hz requires measure"))
        }
        Ok(request) if request.only.is_some() && matches!(request.op, "wave" | "measure") => {
            Err(request_error(
                "only is supported for inspect, layout, apply, tuningCandidates and tuningPreview",
            ))
        }
        Ok(request) if request.op == "wave" => {
            return match wave_view(runs, request) {
                Ok(view) => Reply::Wave { ok: true, view },
                Err(error) => Reply::Json(json!({ "ok": false, "error": error })),
            };
        }
        Ok(request) if request.op == "measure" => {
            return match measure_view(runs, request) {
                Ok(measured) => Reply::Measure { ok: true, measured },
                Err(error) => Reply::Json(json!({ "ok": false, "error": error })),
            };
        }
        Ok(request) => handle(runs, request),
        Err(error) if error.is_syntax() || error.is_eof() => {
            Err(json!({ "code": "invalidJson", "message": "Invalid JSON" }))
        }
        Err(error) => Err(request_error(error.to_string())),
    };
    Reply::Json(response.unwrap_or_else(|error| json!({ "ok": false, "error": error })))
}

/// `waveFile` names a waveform file; otherwise `runId` names a running or completed run.
fn wave_source(runs: &Runs, request: &Request<'_>) -> Result<PathBuf, Value> {
    match (&request.wave_file, request.run_id) {
        (Some(_), Some(_)) => Err(request_error("Give either waveFile or runId")),
        (Some(file), None) if file.is_file() => Ok(file.clone()),
        (Some(_), None) => Err(runs::io_error("Waveform file not found")),
        (None, id) => runs.directory(
            required(id, "runId")?,
            request.directory.as_deref(),
            request.file.as_deref(),
        ),
    }
}

fn wave_view<'a>(runs: &'a mut Runs, request: Request<'_>) -> Result<runs::WaveView<'a>, Value> {
    let path = wave_source(runs, &request)?;
    runs.wave(
        path,
        &required(request.channels, "channels")?,
        required(request.from_s, "from_s")?,
        required(request.to_s, "to_s")?,
        required(request.pixels, "pixels")?,
    )
}

fn measure_view<'a>(
    runs: &'a mut Runs,
    request: Request<'_>,
) -> Result<runs::WaveMeasurement<'a>, Value> {
    let path = wave_source(runs, &request)?;
    runs.measure(
        path,
        &required(request.channels, "channels")?,
        required(request.from_s, "from_s")?,
        required(request.to_s, "to_s")?,
        request.fundamental_frequency,
    )
}

fn handle(runs: &mut Runs, request: Request<'_>) -> Result<Value, Value> {
    let selection = Selection::new(request.op, request.only.as_deref())?;
    if request.scope.is_some()
        && !matches!(
            request.op,
            "inspect"
                | "layout"
                | "apply"
                | "undo"
                | "redo"
                | "preview"
                | "tuningPreview"
                | "copy"
                | "exportSubcircuit"
                | "paste"
                | "labelRenameMerges"
                | "sourcePreview"
        )
    {
        return Err(request_error("in is not supported for this operation"));
    }
    let scope = request.scope.as_deref();
    let response = match request.op {
        "ping" => Ok(litzsim_core::ping()),
        "parts" => Ok(parts_reply()),
        "functions" => Ok(functions_reply()),
        "new" => Ok(success(Document::new().inspect())),
        "listExamples" => Ok(json!({
            "ok": true,
            "examples": examples(&required(request.directory, "directory")?)?,
        })),
        "create" => create_circuit(&required(request.file, "file")?, Document::new()),
        "createExample" => {
            let file = required(request.file, "file")?;
            let document = example_document(
                &required(request.directory, "directory")?,
                required(request.example, "example")?,
            )?;
            create_circuit(&file, document)
        }
        "inspect" => match (request.file, request.document) {
            (Some(file), None) => {
                inspect_file(&file, request.expected_disk_revision, &selection, scope)
            }
            (None, Some(raw)) => {
                let (document, version) =
                    Document::from_bytes_with_version(raw.get().as_bytes()).map_err(core_error)?;
                let mut response = inspect_reply(&document, &selection, scope)?;
                if let Some(version) = version {
                    response["upgradedFromVersion"] = version.into();
                }
                Ok(response)
            }
            _ => Err(request_error("inspect requires either file or document")),
        },
        "copy" => {
            let document = document(required(request.document, "document")?)?;
            let ids = required(request.part_ids, "partIds")?;
            let body = scope
                .map(|name| document.scoped(name))
                .transpose()
                .map_err(core_error)?;
            let fragment =
                circuit::copy(body.as_ref().unwrap_or(&document), &ids).map_err(core_error)?;
            let fragment = fragment.from_document(request.document_id);
            Ok(json!({ "ok": true, "text": fragment.to_text() }))
        }
        "subcircuitBundle" => {
            let name = required(request.name, "name")?;
            let document = match (request.file, request.document) {
                (Some(file), None) => circuit::open(&file).map_err(core_error)?.document,
                (None, Some(raw)) => document(raw)?,
                _ => {
                    return Err(request_error(
                        "subcircuitBundle requires either file or document",
                    ));
                }
            };
            let bundle = document.subcircuit_bundle(name).map_err(core_error)?;
            Ok(json!({"ok": true, "bundle": bundle}))
        }
        "exportSubcircuit" => {
            let file = required(request.file, "file")?;
            let doc = document(required(request.document, "document")?)?;
            export_subcircuit(
                &file,
                &doc,
                required(request.name, "name")?,
                request.block_id,
                scope,
            )
        }
        "prepareSubcircuitImport" => {
            let file = required(request.file, "file")?;
            let source = request.source_file.as_deref();
            let document = document(required(request.document, "document")?)?;
            let name = required(request.name, "name")?;
            let replace = request.replace.unwrap_or(false);
            if source.is_none() && !replace {
                return Err(request_error("sourceFile is required for a new import"));
            }
            let prepared = prepare_subcircuit_import(&file, &document, source, name, replace)?;
            Ok(success(prepared))
        }
        "paste" => {
            let text = required(request.text, "text")?;
            let fragment = Fragment::from_text(&text).map_err(core_error)?;
            let document = document(required(request.document, "document")?)?;
            let expected = required(request.expected_revision, "expectedRevision")?;
            apply_reply(
                &document,
                expected,
                &[Operation::Paste {
                    fragment,
                    grid: request.grid,
                    clocks: request.clocks.unwrap_or_default(),
                    document_id: request.document_id,
                }],
                scope,
            )
        }
        "apply" => {
            let document = document(required(request.document, "document")?)?;
            let expected = required(request.expected_revision, "expectedRevision")?;
            let ops = parse_ops(required(request.ops, "ops")?.get().as_bytes())?;
            apply_reply(&document, expected, &ops, scope)
        }
        "labelRenameMerges" => {
            let document = document(required(request.document, "document")?)?;
            let id = required(request.part_id, "partId")?;
            let text = required(request.text, "text")?;
            let body = scope
                .map(|name| document.scoped(name))
                .transpose()
                .map_err(core_error)?;
            let merges = body
                .as_ref()
                .unwrap_or(&document)
                .label_rename_merges(id, &text)
                .map_err(core_error)?;
            Ok(json!({ "ok": true, "merges": merges }))
        }
        "preview" => {
            let source = match (request.file, request.document) {
                (Some(file), None) => circuit::open(&file).map_err(core_error)?.document,
                (None, Some(raw)) => document(raw)?,
                _ => return Err(request_error("preview requires either file or document")),
            };
            let expected = required(request.expected_revision, "expectedRevision")?;
            let ops = parse_ops(required(request.ops, "ops")?.get().as_bytes())?;
            preview_reply(&source, expected, &ops, scope)
        }
        "undo" | "redo" => {
            let current = document(required(request.document, "document")?)?;
            let after = required(request.expected_after, "expectedAfter")?;
            let before = required(request.expected_before, "expectedBefore")?;
            let restored = if request.op == "undo" {
                let previous = document(required(request.previous, "previous")?)?;
                circuit::undo(&current, after, before, &previous)
            } else {
                let next = document(required(request.next, "next")?)?;
                circuit::redo(&current, before, after, &next)
            }
            .map_err(core_error)?;
            with_layout(&restored.document, scope, |layout| {
                Ok(
                    json!({ "ok": true, "document": restored.document, "receipt": restored.receipt, "layout": layout,
                    "simulationRevision": layout.simulation_revision }),
                )
            })
        }
        "layout" => match (request.file, request.document) {
            (Some(file), None) => {
                let opened = circuit::open(&file).map_err(core_error)?;
                Ok(success(layout_reply(&opened.document, scope)?))
            }
            (None, Some(raw)) => Ok(success(layout_reply(&document(raw)?, scope)?)),
            _ => Err(request_error("layout requires either file or document")),
        },
        "librarySymbols" => {
            let blank = Document::new();
            let revision = blank.revision();
            let mut previews = serde_json::Map::new();
            for tile in required(request.types, "types")? {
                let (name, kind, inputs) = match tile {
                    LibraryTile::Kind(kind) => (kind.clone(), kind, None),
                    LibraryTile::Preset { id, kind, inputs } => (id, kind, Some(inputs)),
                };
                let edited = circuit::apply(
                    &blank,
                    &revision,
                    &[Operation::Add {
                        kind,
                        definition: None,
                        clock_inputs: Default::default(),
                        inputs,
                        grid: Some([0, 0]),
                    }],
                )
                .map_err(core_error)?;
                let layout = litzsim_core::layout::layout(&edited.document).map_err(core_error)?;
                let labels: Vec<_> = layout
                    .labels
                    .iter()
                    .filter(|label| {
                        label.terminal_id.is_some()
                            || layout.symbols[0].kind == circuit::PartKind::Label
                    })
                    .collect();
                previews.insert(
                    name,
                    json!({ "symbol": layout.symbols[0], "labels": labels }),
                );
            }
            Ok(json!({ "ok": true, "previews": previews }))
        }
        "sourcePreview" => {
            let document = match (request.file, request.document) {
                (Some(file), None) => circuit::open(&file).map_err(core_error)?.document,
                (None, Some(raw)) => document(raw)?,
                _ => {
                    return Err(request_error(
                        "sourcePreview requires either file or document",
                    ));
                }
            };
            let body = scope
                .map(|name| document.scoped(name))
                .transpose()
                .map_err(core_error)?;
            let preview = litzsim_core::solver::source_preview(
                body.as_ref().unwrap_or(&document).numeric(),
                required(request.part_id, "partId")?,
            )
            .map_err(core_error)?;
            Ok(success(preview))
        }
        "save" => {
            let file = required(request.file, "file")?;
            let document = document(required(request.document, "document")?)?;
            let mode = match request.expected_disk_revision {
                Some(expected_disk_revision) => SaveMode::Replace {
                    expected_disk_revision,
                },
                None => SaveMode::New,
            };
            let disk_revision = circuit::save(&file, &document, mode).map_err(core_error)?;
            Ok(json!({ "ok": true, "diskRevision": disk_revision }))
        }
        "acTarget" | "acTargetCopy" => ac_target_reply(
            &document(required(request.document, "document")?)?,
            &required(request.target, "target")?,
            request.op == "acTargetCopy",
        ),
        "tuningMapCheck" => {
            let doc = document(required(request.document, "document")?)?;
            let selection =
                circuit::step::tuning_copy::check(&doc, required(request.block_id, "blockId")?)
                    .map_err(core_error)?;
            Ok(json!({"ok":true,"revision":doc.revision(),"selection":selection}))
        }
        "tuningMapStart" => runs.maps.start_map(
            required(request.file, "file")?,
            document(required(request.document, "document")?)?,
            required(request.expected_revision, "expectedRevision")?,
            required(request.block_id, "blockId")?,
            request.settings.map_or("{}", RawValue::get),
        ),
        "tuningMapStatus" => runs.maps.status_map(required(request.map_id, "mapId")?),
        "tuningMapStop" => runs.maps.stop_map(required(request.map_id, "mapId")?),
        "stepResponsePreview" => {
            runs::batch::step::preview(&document(required(request.document, "document")?)?)
        }
        "stepTuningPreview" => runs::batch::step::tuning_preview(
            &document(required(request.document, "document")?)?,
            required(request.expected_revision, "expectedRevision")?,
            required(request.settings, "settings")?.get(),
        ),
        "stepResponseStart" => runs.steps.start_step(
            required(request.file, "file")?,
            document(required(request.document, "document")?)?,
            required(request.expected_revision, "expectedRevision")?,
            request.settings.map_or("{}", RawValue::get),
            runs.step_cache.clone(),
        ),
        "stepResponseStatus" => runs.steps.status_step(required(request.step_id, "stepId")?),
        "stepResponseStop" => runs.steps.stop_step(required(request.step_id, "stepId")?),
        "sweepChannels" => {
            let doc = document(required(request.document, "document")?)?;
            Ok(success(
                json!({"channels": doc.recorded_channel_units().map_err(core_error)?}),
            ))
        }
        "sweepValues" => {
            let values = runs::batch::values(request.text, request.range)?;
            Ok(success(json!({"values":values})))
        }
        "tuningCandidates" | "tuningPreview" => tuning::serve(&request, &runs.ac_sweeps),
        "acResponse" => {
            let file = required(request.file, "file")?;
            let id = required(request.sweep_id, "sweepId")?;
            let pair = required(request.pair, "pair")?;
            if let Some(table) = runs.ac_sweeps.live_ac(&file, id)? {
                runs::sweeps::project(table, pair)
            } else {
                runs::sweeps::response(&file, id, pair)
            }
        }
        "acSweepPreview" => runs::batch::ac::preview(
            &document(required(request.document, "document")?)?,
            request.settings.map_or("{}", RawValue::get),
        ),
        "acSweepStart" => runs.ac_sweeps.start_ac(
            required(request.file, "file")?,
            document(required(request.document, "document")?)?,
            required(request.expected_revision, "expectedRevision")?,
            required(request.settings, "settings")?.get(),
        ),
        "acSweepStatus" => runs
            .ac_sweeps
            .status_ac(required(request.sweep_id, "sweepId")?),
        "acSweepStop" => runs
            .ac_sweeps
            .stop_ac(required(request.sweep_id, "sweepId")?),
        "batchStart" => runs.batches.start(
            required(request.file, "file")?,
            document(required(request.document, "document")?)?,
            required(request.expected_revision, "expectedRevision")?,
            serde_json::from_str(required(request.batch, "batch")?.get())
                .map_err(|e| request_error(e.to_string()))?,
        ),
        "batchStatus" => runs.batches.status(required(request.batch_id, "batchId")?),
        "batchStop" => runs.batches.stop(required(request.batch_id, "batchId")?),
        "start" => runs.start(
            required(request.file, "file")?,
            document(required(request.document, "document")?)?,
            required(request.expected_revision, "expectedRevision")?,
        ),
        "runs" if request.sweeps == Some(true) || request.sweep_id.is_some() => {
            if request.directory.is_some()
                || (request.sweeps == Some(true) && request.sweep_id.is_some())
            {
                return Err(request_error("Give file and either sweeps or sweepId"));
            }
            runs.ac_sweeps
                .query_ac(&required(request.file, "file")?, request.sweep_id)
        }
        "runs" => match (request.file, request.directory) {
            (Some(file), None) => runs.list_circuit(&file),
            (None, Some(directory)) => runs.list(&directory),
            _ => Err(request_error("runs requires either file or directory")),
        },
        "runStorage" => match (request.file, request.directory) {
            (Some(path), None) | (None, Some(path)) => runs::storage::list(&path),
            _ => Err(request_error(
                "runStorage requires either file or directory",
            )),
        },
        "clearRuns" => runs.clear(
            &required(request.file, "file")?,
            &required(request.confirmed, "confirmed")?,
            required(request.keep_last, "keepLast")?,
        ),
        "compareRuns" => {
            let document = request.document.map(document).transpose()?;
            runs.compare(&required(request.file, "file")?, document)
        }
        "latestRun" => runs.latest(&required(request.file, "file")?),
        "waveInfo" => runs::wave_info(&required(request.wave_file, "waveFile")?),
        "status" | "stop" | "nameRun" | "pin" | "unpin" | "delete" => {
            let id = required(request.run_id, "runId")?;
            let path = runs.directory(id, request.directory.as_deref(), request.file.as_deref())?;
            match request.op {
                "status" => runs::status(&path),
                "stop" => runs::stop(&path),
                "nameRun" => runs::name(&path, required(request.name, "name")?),
                "pin" | "unpin" => runs::pin(&path, request.op == "pin"),
                _ => runs.delete(path),
            }
        }
        _ => Err(json!({ "code": "unknownOperation", "message": "Unknown operation" })),
    }?;
    Ok(selection.project(response))
}

fn preview_reply(
    document: &Document,
    expected: &str,
    ops: &[Operation],
    scope: Option<&str>,
) -> Result<Value, Value> {
    let edited = circuit::preview_in(document, expected, ops, scope).map_err(core_error)?;
    let body = scope
        .map(|name| edited.scoped(name))
        .transpose()
        .map_err(core_error)?;
    let candidate = body.as_ref().unwrap_or(&edited);
    let mut response = success(candidate.evaluated_parameters());
    response["revision"] = expected.into();
    response["simulationRevision"] = document.simulation_revision().into();
    Ok(response)
}

fn apply_reply(
    document: &Document,
    expected: &str,
    ops: &[Operation],
    scope: Option<&str>,
) -> Result<Value, Value> {
    let edited = circuit::apply_in(document, expected, ops, scope).map_err(core_error)?;
    let layout = layout_reply(&edited.document, scope)?;
    Ok(
        json!({ "ok": true, "document": edited.document, "receipt": edited.receipt, "layout": layout,
            "simulationRevision": layout["simulationRevision"] }),
    )
}

fn document(raw: &RawValue) -> Result<Document, Value> {
    Document::from_bytes(raw.get().as_bytes()).map_err(core_error)
}

fn parse_ops(bytes: &[u8]) -> Result<Vec<Operation>, Value> {
    let ops: Vec<&RawValue> =
        serde_json::from_slice(bytes).map_err(|error| request_error(error.to_string()))?;
    ops.iter()
        .enumerate()
        .map(|(index, raw)| {
            serde_json::from_str(raw.get()).map_err(|error| {
                let mut response = json!({
                    "code": "invalidOperation", "operation": index + 1, "message": error.to_string()
                });
                let value: Value = serde_json::from_str(raw.get()).unwrap_or(Value::Null);
                if matches!(value["op"].as_str(), Some("setNetRoute" | "clearNetRoute")) {
                    response["code"] = "operationFailed".into();
                    response["reason"] = "invalidRoute".into();
                    response["path"] = format!("/ops/{index}").into();
                }
                if let Some(id) = ["netId", "id", "pin", "a", "type"]
                    .iter()
                    .find_map(|key| value[*key].as_str())
                {
                    response["targetId"] = id.into();
                }
                response
            })
        })
        .collect()
}

fn text_arg(arg: &OsStr) -> Result<&str, Value> {
    arg.to_str()
        .ok_or_else(|| request_error("expected UTF-8 revision"))
}

fn read_input(file: &OsStr) -> Result<Vec<u8>, Value> {
    std::fs::read(file).map_err(|error| json!({ "code": "ioError", "message": error.to_string() }))
}

fn required<T>(value: Option<T>, field: &str) -> Result<T, Value> {
    value.ok_or_else(|| request_error(format!("missing field: {field}")))
}

fn success(value: impl serde::Serialize) -> Value {
    let mut response = json!(value);
    response["ok"] = true.into();
    response
}

fn ac_target_reply(
    doc: &Document,
    target: &ac_target::Request,
    copy: bool,
) -> Result<Value, Value> {
    if copy {
        let p = ac_target::prepare(doc, target, || false).map_err(core_error)?;
        Ok(
            json!({"ok":true,"revision":doc.revision(),"selection":p.selection,"sweep":p.sweep,"operatingPoint":p.operating_point}),
        )
    } else {
        let selection = ac_target::check(doc, target).map_err(core_error)?;
        Ok(json!({"ok":true,"revision":doc.revision(),"selection":selection}))
    }
}

fn core_error(error: circuit::Error) -> Value {
    json!(error)
}

pub fn request_error(message: impl Into<String>) -> Value {
    json!({ "code": "invalidRequest", "message": message.into() })
}

fn usage() -> Value {
    request_error("Invalid command or arguments. See litzsim --help or litzsim COMMAND --help.")
}
