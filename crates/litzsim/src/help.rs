use std::ffi::OsStr;

const COMMANDS: &[(&str, &str, &str)] = &[
    (
        "serve",
        "",
        r#"Read newline-delimited JSON requests from stdin and reply on stdout.
Send {"op":"create","file":"circuit.litzsim"} on one line to create a blank circuit file.
The response includes its revision for apply. The destination must be a new file.
For inspect, layout and apply requests, "only" accepts the same comma-separated
field list as --only (example: {"op":"inspect","file":"circuit.litzsim","only":"signalFlow"}).
Projected replies keep ok, revision and diskRevision when available. An unchanged
file still returns {"ok":true,"unchanged":true}.
For measureDefinitions, send definitions as an array and either runId (with
directory for a run from another session) or waveFile. See litzsim measure --help."#,
    ),
    (
        "parts",
        "[TYPE]",
        "List all supported part types in the JSON parts array, or get one entry in part by exact type (example: litzsim parts sine).\nUse type and defaultParameters for a new part's type and parameters in a circuit file, and pins for net terminals. Use type with apply add. See parameters for units and defaults, and recordable and alwaysRecorded for waveform quantities.",
    ),
    (
        "inspect",
        "FILE --json [--only FIELD[,FIELD...]]",
        "Read a circuit's document, revision, pins, variables with direct uses, resolved parameters and transfer function displays.
Compare pinNets (file net IDs) and resolvedPinNets (net IDs after merging labels). See transformerConventions for winding polarity.
Use --only to select top-level fields. ok, revision and diskRevision are always included.
Example: litzsim inspect circuit.litzsim --json --only signalFlow,resolvedParameters
signalFlow lists each output (from), its input terminals (to) and its resolved net.
Unused outputs have an empty to list; an unconnected output has net null.
Inputs without a driver have no incoming edge. Use document.parts for each block's
type, then litzsim parts TYPE for its pins and parameter conventions.",
    ),
    (
        "layout",
        "FILE --json [--only FIELD[,FIELD...]]",
        "Read circuit geometry, including segments with terminals, from and to.
Use --only to select top-level fields (example: --only quality,issues). ok and revision are always included.
After creating or editing a circuit, read quality for crossingCount, bendCount, wireLengthGrid,
netLabelCount, overlapCount and wireThroughSymbolCount. Inspect issues for individual diagnostics.
Review labelCandidates for net IDs ranked by crossings, then grid length. In circuits with
multiple power stages or control loops, use this list to find long signals between blocks.",
    ),
    (
        "apply",
        "FILE --expect REV --ops OPS.json [--only FIELD[,FIELD...]]",
        "Apply a UTF-8 JSON batch to a saved circuit. Get REV from inspect.\nUse litzsim apply --schema for the batch schema and examples.\nUse setParameter with soc on sampler or with sampleClock on pi, integrator, step or ramp.
Use rotateGroup with ids for a clockwise quarter turn. Use mirrorGroup with ids and axis (horizontal or vertical) to reflect the same selection.
Carrier parameters and fixed clocks use phase_deg in [0, 360). PWM-synchronized clocks use position in [0, 1].
Use setVariable and removeVariable for circuit variables. Numeric slots accept numbers or expressions.
For part parameters with a single physical unit (see litzsim parts), a single signed or unsigned literal with a unit must match that unit. For example, capacitance_F accepts 47uF and rejects 47kHz. The check also runs when opening a circuit.
Set transferFunction expression to a ratio in s, or set numerator and denominator together to coefficient arrays in descending powers of s. initialState takes numbers only.
Add sin or cos with a radian input in and output out. Add atan2 with inputs y, x and output out in radians [-pi, pi].
Circuit files must use version 16. Use setShowName with id and show to change a block name caption; network labels keep their text. Sine voltage sources accept phase_deg in degrees (default 0); positive phase advances the waveform. Set thetaOutput to zeroToTwoPi or minusPiToPi to expose theta in radians (default off). Add abcToAlphaBeta or alphaBetaToAbc for amplitude-invariant Clarke transforms. Set zeroSequence to on to expose zero (default off).
Add alphaBetaToDq or dqToAlphaBeta with theta in radians. Set alignment to cos for a=d at theta=0 (default) or sin for a=q at theta=0.
Enable output recording to record each transform terminal as <id>_<pin>.
Add phaseShiftPwm with frequency in Hz and phase in degrees [-180, 180]. Connect gateA through gateD to nmos gates. This block requires the default finite kernel.
A not output drives an nmos g only when its input is a pwm, dutyPwm, comparator, digitalPwm or phaseShiftPwm gate output, or such a not.
The response includes layout.quality for the edited circuit. See litzsim layout --help for placement rules.
Use --only to select top-level fields. A selected response always includes ok, revision
(the new document revision) and diskRevision. Unknown fields are rejected before the file is written.
Example: litzsim apply circuit.litzsim --expect REV --ops ops.json --only receipt",
    ),
    (
        "undo",
        "FILE --expect AFTER --before BEFORE --previous SNAPSHOT",
        "Restore the pre-edit snapshot using the receipt's afterRevision and beforeRevision.",
    ),
    (
        "redo",
        "FILE --expect BEFORE --after AFTER --next SNAPSHOT",
        "Restore the post-edit snapshot using the receipt's beforeRevision and afterRevision.",
    ),
    (
        "preview",
        "FILE --expect REV --ops OPS.json",
        "Evaluate draft setVariable or setParameter operations without writing the circuit. Returns the input revision and the candidate's variables, resolved parameters and transfer functions.",
    ),
    (
        "run",
        "FILE OUT [--kernel finite|exact] [--audit|--no-audit]",
        "Simulate synchronously and write the waveform to a new OUT file.\nThe JSON response includes channels, waveFile (OUT), and integrationStep. Pass waveFile to measure.\nThe default finite kernel reports auditStatus as skipped. Use --kernel exact for the ideal-switch comparison and its audit.",
    ),
    (
        "start",
        "FILE [--kernel finite|exact] [--audit|--no-audit]",
        "Start a background simulation. Pass the returned runDirectory to status.\nThe default finite kernel reports auditStatus as skipped. Use --kernel exact for the ideal-switch comparison and its audit.",
    ),
    (
        "status",
        "RUN_DIR",
        "Read a background run's state. Measure it once the state is completed.\nThe completed response includes audit, or auditStatus when collection was skipped.",
    ),
    (
        "stop",
        "RUN_DIR",
        "Request cancellation of a background run.",
    ),
    (
        "pin",
        "RUN_DIR",
        "Keep a run when old results are automatically removed.",
    ),
    (
        "unpin",
        "RUN_DIR",
        "Make a run eligible for automatic removal again.",
    ),
    (
        "delete",
        "RUN_DIR",
        "Delete a finished run and its results.",
    ),
    (
        "wave",
        "WAVE_FILE|RUN_DIR --channel NAME [--channel NAME ...] --from SECONDS --to SECONDS --pixels WIDTH",
        "Read a waveform view from the waveform file from run or a completed background run directory.",
    ),
    (
        "measure",
        "WAVE_FILE|RUN_DIR --channel NAME [--channel NAME ...] --from SECONDS --to SECONDS",
        r#"Measure the waveform file from run or a completed background run directory.
Read channel names from run or runs. Interval statistics are average, rms,
minimum and maximum in the channel's unit. Peak-to-peak is maximum minus minimum.

Batch usage: litzsim measure WAVE_FILE|RUN_DIR --definitions DEFINITIONS.json
For a completed run of examples/pfc.litzsim, save this UTF-8 JSON array:
[{"channel":"Cdc_V","metric":"ripple","window":{"kind":"lastCycles","referencePart":"Car1","count":20}}]
Pass the completed runDirectory and the JSON file to measure --definitions.
Metrics are average, rms, minimum, maximum and ripple. Windows are lastCycles,
full or time (with from_s and to_s). Optional fields are id, name and
limit (op lte or gte, value in SI units). The reply has a measurements array.
Last-cycle windows use the run's circuit snapshot. A standalone waveform
reports missingReferenceData for those rows. Each row has its own status."#,
    ),
    (
        "runs",
        "DIR|FILE",
        "List background runs in a circuit folder or for a specific circuit file.",
    ),
];

pub fn print(command: Option<&OsStr>) -> bool {
    if let Some(command) = command {
        let Some((name, args, description)) = COMMANDS.iter().find(|(name, _, _)| command == *name)
        else {
            return false;
        };
        println!("Usage: litzsim {}\n\n{description}", syntax(name, args));
        if *name == "layout" {
            let rules = include_str!("../../../docs/design-rules.md")
                .split_once("## 배치 규칙")
                .and_then(|(_, rest)| rest.split_once("<!-- placement-rules:end -->"))
                .expect("design-rules.md has a placement rules section")
                .0;
            println!("\n배치 규칙\n\n{}", rules.trim());
        }
    } else {
        println!("Usage: litzsim [--help | --version | COMMAND]\n\nCommands:");
        for (name, args, _) in COMMANDS {
            println!("  {}", syntax(name, args));
            if *name == "measure" {
                println!("  measure WAVE_FILE|RUN_DIR --definitions DEFINITIONS.json");
            }
        }
        println!("\nCreate a blank circuit file with the create request in litzsim serve --help.");
        println!("\nUse litzsim COMMAND --help for command details.");
    }
    true
}

fn syntax(name: &str, args: &str) -> String {
    if args.is_empty() {
        name.into()
    } else {
        format!("{name} {args}")
    }
}
