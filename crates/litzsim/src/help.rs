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
Projected replies keep ok, revision, simulationRevision and diskRevision when available. An unchanged
file still returns {"ok":true,"unchanged":true}.
For inspect, layout and apply requests, "in" names a subcircuit definition, as --in does.
Request {"op":"subcircuitBundle","file":"stage.litzsim","name":"Stage"} to get a definition
and its dependencies. Pass the bundle to apply importSubcircuit with its source and replace flag.
Copy includes referenced variables and nested definitions. Paste keeps local variable values, imports
missing dependencies and renames conflicting definitions from another file. See receipt.notices.
Give copy and paste the same "documentId" (any label for the file) to paste a sampler or PI beside the PWM
it follows. On another sheet, copy the PWM too or name one: "clocks":{"PWM1":"PWM2"}."#,
    ),
    (
        "parts",
        "[TYPE]",
        "List all supported part types in the JSON parts array, or get one entry in part by exact type (example: litzsim parts sine).\nUse type and defaultParameters for a new part's type and parameters in a circuit file, and pins for net terminals. Use type with apply add. See parameters for units and defaults (auxiliary marks the values an editor resets to their default when cleared), and recordable and alwaysRecorded for waveform quantities.
bypass reports short, signalThrough or null (unsupported).
port, inputPort and outputPort exist only inside a subcircuit definition and become its block's terminals. subcircuit is a block whose terminals come from its definition (litzsim parts subcircuit). Use apply createSubcircuit for a selection or import to bring a definition from another file.",
    ),
    (
        "functions",
        "",
        "List the functions and constants expressions accept, in the JSON functions and constants arrays.
Each entry has name, contexts and description; functions add aliases, signature, minArguments and
maxArguments (null when unlimited). contexts holds numeric (numeric parameters and variables, math
function blocks), sExpression (variables and transfer function expressions) or limit (inf alone as max
or -inf alone as min of a pi, a type2 (Type II), a limiter or a clamping integrator). Function names ignore
case. In an s-expression, function arguments cannot contain s.
Expression errors carry expression: {reason, start, end}, a UTF-16 range in the text at path.",
    ),
    (
        "inspect",
        "FILE --json [--in NAME] [--only FIELD[,FIELD...]]",
        "Read a circuit's document, revision, pins, variables with direct uses, resolved parameters and transfer function displays.
Compare pinNets (file net IDs) and resolvedPinNets (net IDs after merging labels). See transformerConventions for winding polarity.
Use --only to select top-level fields. ok, revision, simulationRevision and diskRevision are always included.
Use revision for edits. simulationRevision compares run inputs and ignores drawing changes.
Top-level stepGuidance reports the switching or resonance basis, recommendedStep_s and applied
timeStep_s. When coarse is true, applyStep_s preserves the recording grid if possible.
Example: litzsim inspect circuit.litzsim --json --only signalFlow,resolvedParameters
signalFlow lists each output (from), its input terminals (to) and its resolved net.
Unused outputs have an empty to list; an unconnected output has net null.
Inputs without a driver have no incoming edge. Use document.parts for each block's
type, then litzsim parts TYPE for its pins and parameter conventions.
document.parts shows state for disabled or bypassed parts. Omitted state means active.
upgradedFromVersion appears when an older circuit was read and upgraded in memory.
Subcircuits: document.subcircuits holds each definition (parts, nets, layout, variables, source).
A part {\"type\":\"subcircuit\",\"definition\":NAME,\"parameters\":{...}} is a block of that definition.
subcircuits lists each definition's ports (block terminals: name, type, side), variables
(source and default value), usedBy (block path IDs), source and clockInputs (type, consumers).
instances lists each block by path ID (X1, X1/CTRL1) with its definition, numeric variables, transferVariables
and clockInputs (the PWM each input follows, by path ID).
flat, only with --only flat, gives the parts and nets the solver runs: X1's parts become
X1/L1, inner nets X1/net, and nets joined through a port keep the outer net ID.
flat applies part states, including disabled blocks and bypassed connections.
--in NAME reads definition NAME's body as one circuit (pinNets, missingPins, measurements,
signalFlow); revision stays the file revision.
Example: litzsim inspect system.litzsim --json --in CurrentLoop --only signalFlow",
    ),
    (
        "layout",
        "FILE --json [--in NAME] [--only FIELD[,FIELD...]]",
        "Read circuit geometry, including segments with terminals, from and to.
--in NAME reads the drawing of subcircuit definition NAME. A subcircuit block is a rectangle
with the definition name inside and each port's terminal on the port's side.
Use --only to select top-level fields (example: --only quality,issues). ok, revision and simulationRevision are always included.
Use --only labelGroups to list arrays of part IDs for labels sharing a name on this sheet.
Each group contains at least two labels. The field is omitted when no groups exist.
After creating or editing a circuit, read quality for crossingCount, bendCount, wireLengthGrid,
netLabelCount, overlapCount and wireThroughSymbolCount. Inspect issues for individual diagnostics.
Review labelCandidates for net IDs ranked by crossings, then grid length. In circuits with
multiple power stages or control loops, use this list to find long signals between blocks.
Fix each entry in findings by moving, rotating or mirroring parts, then read it again. Stop when it is
empty or when every entry left has a reason to stay, and tell the user those reasons:
farApart (lengthGrid) is a straight signal longer than it needs to be, labelDetour (bendCount) a wire
that bends around to its label, jog (offsetGrid) a signal bent by a 1-2 grid offset (align the rows of a
horizontal signal, the columns of a vertical one) and railStep
(offsetGrid) a power rail that changes rows by 1-2 grid. pins names the terminals at both ends.",
    ),
    (
        "schematic",
        "FILE OUT.svg [--in NAME] [--issues]",
        "Export the saved drawing on white paper. OUT must end with .svg (lowercase).
A complete SVG atomically replaces any previous OUT. Use --in NAME for a subcircuit definition.
--issues adds diagnostic boxes. Check warnings even when boxes are hidden.
The response includes file, width and height in pixels, bytes, revision and warnings.",
    ),
    (
        "apply-end-state",
        "FILE RUN_DIR [--expect REV --undo-dir NEW_DIR]",
        "Preview the initial currents and internal capacitor voltages from a completed start run.
Use the returned revision as REV to apply all changes and save previous.litzsim and receipt.json
in a new folder. Use undo with receipt.afterRevision, receipt.beforeRevision and previous.litzsim.
This starts a new simulation at zero. It does not resume the solver. Only simple top-level
circuits with numeric initial values and aligned integration and fixed PWM clocks are supported.",
    ),
    (
        "apply",
        "FILE --expect REV --ops OPS.json [--in NAME] [--only FIELD[,FIELD...]]",
        "Apply a UTF-8 JSON batch to a saved circuit. Get REV from inspect.\nUse litzsim apply --schema for the batch schema and examples.\nUse setParameter with soc on sampler or with sampleClock on pi, integrator, step or ramp.
Use rotateGroup with ids for a clockwise quarter turn. Use mirrorGroup with ids and axis (horizontal or vertical) to reflect the same selection.
Carrier parameters and fixed clocks use phase_deg in [0, 360). A sampler's fixed soc takes expressions in frequency_Hz and phase_deg; sampleClock takes numbers. PWM-synchronized clocks use position in [0, 1].
Use setVariable, renameVariable (name, newName) and removeVariable for circuit variables. Numeric slots accept numbers or expressions.
For part parameters with a single physical unit (see litzsim parts), a single signed or unsigned literal with a unit must match that unit. For example, capacitance_F accepts 47uF and rejects 47kHz. The check also runs when opening a circuit.
Use lowPassFilter, notchFilter, prController, type2 or leadLag for continuous filters. Inspect transferFunctions for their computed coefficients.
Set transferFunction expression to an s-expression (such as Gc*Gf with Gc=Kp+Ki/s and Gf=wc/(s+wc) in variables), or set numerator and denominator together to coefficient arrays in descending powers of s. Use tf([Kp,Ki],[1,0]) for coefficient expressions. The denominator order must be 1 to 8. initialState takes numbers only.
Add sin or cos with a radian input in and output out. Add atan2 with inputs y, x and output out in radians [-pi, pi].
Circuit files are saved as version 37. Versions 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35 and 36 are also readable. New pi, type2 and integrator parts have no limits: min is \"-inf\" and max is \"inf\". Set either limit of a pi, type2, integrator or limiter to a number, or to -inf (min) or inf (max) alone for no limit. inf is not a value in expressions, and limitMode wrap needs finite limits. Use setShowName with id and show to change a block name caption; network labels keep their text. Use setShowValue with id and show to hide or restore a part value caption; parts without a value label reject it. Sine voltage sources accept phase_deg in degrees (default 0); positive phase advances the waveform. Set thetaOutput to zeroToTwoPi or minusPiToPi to expose theta in radians (default off). Add abcToAlphaBeta or alphaBetaToAbc for amplitude-invariant Clarke transforms. Set zeroSequence to on to expose zero (default off).
Use setState with id and state (disabled, bypassed or null to restore). See litzsim parts TYPE for bypass support. --in NAME sets state in a shared definition.
Add alphaBetaToDq or dqToAlphaBeta with theta in radians. Set alignment to cos for a=d at theta=0 (default) or sin for a=q at theta=0.
Enable output recording to record each transform terminal as <id>_<pin>.
Add phaseShiftPwm with frequency in Hz and phase in degrees [-180, 180]. Connect gateA through gateD to nmos gates. Set legs (2 to 6, default 2) for more legs: leg 3 adds phase3 and gateE, gateF, up to phase6 and gateK, gateL. phase3 to phase6 are limited to [-360, 360] degrees and then placed modulo 360, so 270 equals -90. Disconnect the terminals of a leg before removing it.
A not output drives an nmos g only when its input is a pwm, dutyPwm, comparator, digitalPwm or phaseShiftPwm gate output, or such a not. and, or and xor blocks combine the same signals and constants for a gate; set inputCount from 2 to 8. They add no dead time.
An nmos body diode conducts from zero volts unless bodyDiodeForwardVoltage_V is set. Set it (such as 0.7) to see the drop during dead time.
Use createSubcircuit with ids and name to replace a selection with one block.
Electrical nets across the boundary become ports, and signal ports follow the driver.
A soc or sampleClock can follow a PWM across the boundary. Its pwm is NAME on the same sheet, X2/DPWM1 for a PWM
inside block X2, or @sync for a clock input, only inside a definition. createSubcircuit sets these for you.
Each block names a PWM for every clock input: clockInputs {\"sync\":\"DPWM1\"} on add, or
{\"op\":\"setClockInput\",\"id\":\"X1\",\"input\":\"sync\",\"pwm\":\"X2/DPWM1\"} later. inspect lists clockInputs per definition and block.
To add an input inside a definition, set pwm to @NAME and name the PWM of all its blocks in the same --in batch:
{\"op\":\"assignClockInput\",\"input\":\"NAME\",\"blocks\":{\"/parts/X1\":\"PWM1\"}}. Rename an input with renameClockInput (name, newName) and --in.
A refused edit gives reason (such as missingClockInput or clockInUse), uses and validClockTargets.
Numeric variables the selection uses become definition defaults linked from the block. s-expression variables move into the definition as written, with the variables they use.
Use detachSubcircuit with id and name to copy a block's definition without its import source.
Use expandSubcircuit with id to inline one level of a top-level block.
Use removeSubcircuit with name at the file level to delete an unused definition.
Use litzsim import for definitions from another file, or importSubcircuit with a bundle.
Add a block with {\"op\":\"add\",\"type\":\"subcircuit\",\"definition\":\"NAME\",\"grid\":[x,y]}.
setParameter on a block takes a numeric definition variable as key and a number or expression in the
variables where the block is placed; null restores the definition's value.
inspect and layout report numeric requested intervals in resolvedSimulation.
timeStep_s and outputStep_s accept seconds or numeric formulas using top-level variables.
Use setSimulation with key and value. null removes outputStart_s (record from 0) or outputStep_s (record every step).
--in NAME applies the batch to definition NAME: its parts, nets and layout, and with setVariable,
renameVariable and removeVariable its variables. Renaming updates block override keys. Expressions inside a definition use only its own variables.
Before removing a definition variable, clear any block overrides for it with setParameter null.
Add port, inputPort or outputPort there for block terminals. Renaming a port renames the
terminal where blocks use it; deleting a port that a block connects is rejected.
The response includes layout.quality for the edited circuit. See litzsim layout --help for placement rules.
Use --only to select top-level fields. A selected response always includes ok, revision
(the new document revision), simulationRevision and diskRevision. Unknown fields are rejected before the file is written.
Example: litzsim apply circuit.litzsim --expect REV --ops ops.json --only receipt",
    ),
    (
        "export",
        "FILE OUT.litzsim --name NAME [--block ID [--in DEFINITION]]",
        "Save NAME and its dependencies as a new circuit with one block. Use --block for that
instance's overrides, otherwise use the definition defaults. When an external PWM is required,
only definitions are saved (definitionOnly). omittedParameters reports lost block overrides.",
    ),
    (
        "import",
        "FILE --expect REV [--from SOURCE] --name NAME [--replace]",
        "Import NAME and all its dependencies into FILE. Get REV from inspect.
Equal definitions are shared. Conflicting definitions require --replace.
Replacing preserves block overrides and refuses to remove a connected port, a clock input or a PWM that a block here follows.
With --replace and no --from, read the recorded source. Give --from to update the path.
The destination keeps its simulation settings.",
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
        "Evaluate draft setVariable, setParameter or setSimulation (timeStep_s and outputStep_s) operations without writing the circuit. Returns the input revision and the candidate's variables, resolved parameters, resolvedSimulation and transfer functions.",
    ),
    (
        "step-response",
        "FILE [--preview | --request STEP.json] [--expect REV]",
        "Use --preview for DC loops, stimuli, feedback channels and editable compensators.
Default: raise a DC reference by 10%. One fixed PWM is required.
Example request: {\"stimulus\":{\"kind\":\"resistance\",\"id\":\"R1\",\"after\":5},\"averages\":true}.
Optional: sum, channel, start_s, duration_s, tolerance (fraction), blockId, in, compareOps (array of edits).
Only completed runs have metrics. Peak and settling times are relative to the actual step.",
    ),
    (
        "run",
        "FILE OUT",
        "Simulate synchronously and write the waveform to a new OUT file. OUT must end with .litzwave (lowercase).\nThe JSON response includes channels, waveFile (OUT), and integrationStep. Pass waveFile to measure.
limits.blocks lists control blocks cut at a limit: PI and integrator outputs, PWM duty commands and phase-shift PWM frequency commands. An empty list means none.
Each block has partId, quantity (output, duty or frequency), min, max, count, first_s, last_s, above_s and below_s (total time above max and below min). untilEnd is present when it lasted to the end of the run.",
    ),
    (
        "average-buck",
        "FILE OUT",
        "Create a new .litzsim averaged CCM buck after comparing both runs. Check comparison and warnings for transient errors. No switching ripple. Initial current denotes the mean.",
    ),
    (
        "ac-target",
        "FILE (--block PI | --pin PART.PIN | --net NET) [--inject-at PART.PIN] [--output CHANNEL] [--reference CHANNEL] [--copy]",
        "Preview selection.site and selection.responses (sign * output / reference) without simulation.
Use the actual PI path (e.g. X1/PI), a signal net or a terminal. An output selects all branches. An input selects one.
No injection block is required. --inject-at overrides the site. Choose channel names from selection.signals.
With --copy, return a runnable sweep document. For an inner loop this runs startup to measure the outer command to hold.",
    ),
    (
        "tuning-map",
        "FILE --block PI [--check | --preview | --copies | [--request FILE] [--expect REV]]",
        "Select an active PI by instance path. Run a switching step map with a single sweep. Optional JSON settings: frequencies_Hz, phaseMargins_deg, sweep or sweepId, step, jobs. --check verifies loop isolation without simulation. --preview lists step choices and measures the inner command over the final 40 PWM cycles. Extend the stop time if a change overlaps this window or has not settled. --copies also returns both circuits with later load and supply steps held at their measured levels for inner tuning.",
    ),
    (
        "tuning-candidates",
        "FILE --sweep ID --expect REV [--only FIELDS]",
        "List series compensators, neighbors and editable targets from a loop sweep. Use the current revision from inspect.",
    ),
    (
        "tuning-preview",
        "FILE --sweep ID --expect REV --block ID (--ops OPS.json [--in NAME] | --frequency-hz F [--phase-margin-deg M]) [--only FIELDS]",
        "Estimate changes from the saved loop sweep. Give only frequency for the PI margin range.
For a gain or independent transfer scale give only frequency. Use --only summary,warnings,advisory,ops,in for a short reply.
Apply returned ops with the same revision and scope, then repeat the sweep to verify.",
    ),
    (
        "ac-response",
        "FILE --sweep ID --output CHANNEL --reference CHANNEL [--sign 1|-1]",
        "Read another response from a saved --block, --net or --pin sweep without rerunning it.
Use its sweepId and an output/reference pair from selection.responses or choose channels from selection.signals.
The sign defaults to the listed sign or +1 for a custom pair. Only loop gain (-before/after) has stability margins.
Read sweep.rows and sweep.summary in the JSON reply.",
    ),
    (
        "ac-sweep",
        "FILE (--inject ID (--loop | --output CHANNEL [--input CHANNEL]) | (--block PI | --pin PART.PIN | --net NET) [--inject-at PART.PIN] [--output CHANNEL] [--reference CHANNEL]) [--from-hz F] [--to-hz F] [--points N] [--peak A] [--jobs N] [--measure-periodic | --fix-load PIN=VALUE]",
        "Check ac-target FILE --block PI first. The original circuit stays unchanged.
Measure 21 points including both endpoints from 100 Hz to 1/10 of the path clock by default.
For an upper bound of 100 Hz or less the default lower bound is 1/10 of that bound.
Use equal bounds for one point. Omit --peak for automatic excitation.
Read state, reasons, operating and summary. A periodic operating point blocks the sweep by default.
Repeat with --measure-periodic or --fix-load RLOAD.r=5 for an offered load.
Use runs FILE --sweeps for recent measurements and ac-response for another pair.",
    ),
    (
        "batch",
        "FILE --cases CASES.json [--expect REV] [--jobs N]",
        "Run independent operating points without saving changes. Use the revision from inspect.
Run up to N cases at once (default: logical CPUs minus one, minimum 1). Use --jobs 1 for serial execution. Rows stay in input order.
Provide a version 1 JSON object with targets (setParameter or setVariable, optional in),
cases (caseId and numeric values), measures (id, channel, stat, from_s, to_s),
optional simulation times and slopes (measure, axis, center, minus, plus).
Read JSON rows on stdout and a comparison table on stderr. Any failure exits nonzero.
Example: litzsim batch examples/cllc-switch.litzsim --cases gain.json",
    ),
    (
        "start",
        "FILE",
        "Start a background simulation in runs/<circuit stem>/<runId>/ beside FILE. Pass the returned runDirectory to status.
Automatic cleanup keeps up to 10 runs and 2 GB per circuit. Pinned or named runs and runs containing a runs entry are kept outside both limits.",
    ),
    (
        "status",
        "RUN_DIR",
        "Read a background run's state, including simulatedTime, outputStart (configured recording start in seconds, default 0), and the published writtenTime when available. A canceled run keeps writtenTime if it retained a waveform.\nA completed or canceled run includes limits, described in litzsim run --help. A run without limits has no record. It does not mean that no block was limited.",
    ),
    (
        "stop",
        "RUN_DIR",
        "Request cancellation of a background run and return its current state and writtenTime, if published. When the run becomes canceled, result.litzwave retains the rows through that writtenTime.",
    ),
    (
        "pin",
        "RUN_DIR",
        "Keep a run when old results are automatically removed.",
    ),
    (
        "unpin",
        "RUN_DIR",
        "Remove the pin. The run can be removed automatically again unless it has a name or contains a runs entry.",
    ),
    (
        "name",
        "RUN_DIR NAME",
        "Name a run in the runs list, or remove its name with \"\". A named run is kept like a pinned one when old results are automatically removed.",
    ),
    (
        "delete",
        "RUN_DIR",
        "Delete a finished run and its results. A runs entry inside it (even empty, linked or unreadable) blocks deletion with runHoldsRuns. Do not delete the inner runs folder yourself. Ask the user to check that all nested runs have stopped and that no results or sweep tables are needed. Only the user should remove the folder or, for a link, the link itself.",
    ),
    (
        "clear",
        "FILE|DIR [--include-last] [--expect REV]",
        "Remove the finished runs of a circuit, or of every circuit in a folder. Without --expect nothing is removed: read circuits (runs, sizeBytes, remove, removeBytes), removeRuns, removeBytes and revision.
Show the user the circuits, run count and size, and ask before removing them. Removal cannot be undone. Then pass the same options with --expect REV. REV stands for exactly the listed runs. If they changed, runsChanged is returned and nothing is removed.
Pinned, named and running runs always stay. So do runs of batches while the circuit is busy or its lock cannot be checked (batchRuns), and runs containing a runs entry, even empty, linked or unreadable (nestedRuns, runHoldsRuns in problems). The last run started (lastRuns) stays too, along with the last run that has a waveform if it has none. --include-last removes these as well.
A circuit whose file is gone (fileState missing) keeps no last run. FILE may name such a circuit. fileState unknown means the file could not be checked, so its last run stays.
Circuit files and AC sweep tables are never removed. left lists runs that stayed with a reason: inUse (open in another program), kept, running, batch, nested, last, changed or missing. Any left run or error exits nonzero.
problems lists folders and runs that cannot be cleared, such as a linked runs/<circuit> folder. Do not delete them yourself.",
    ),
    (
        "wave",
        "WAVE_FILE|RUN_DIR --channel NAME [--channel NAME ...] --from SECONDS --to SECONDS --pixels WIDTH",
        "Read a waveform view from a waveform file or a background run with recorded rows.\nThe response includes writtenTime and complete. A canceled run with recorded rows returns complete: false.",
    ),
    (
        "plot",
        "WAVE_FILE|RUN_DIR OUT.svg --panel a,b [--panel c ...] [--from SECONDS] [--to SECONDS]",
        "Export stacked waveform graphs to a white SVG, atomically replacing OUT.svg. Use --channels a,b instead of a single --panel. Choose signal names from run or runs. Each Y axis fits the recorded rows in the selected interval (default: all recorded rows). Check panels, timeRange, writtenTime, complete, width, height, bytes and warnings.",
    ),
    (
        "measure",
        "WAVE_FILE|RUN_DIR --channel NAME [--channel NAME ...] --from SECONDS --to SECONDS [--frequency-hz HZ]",
        "Measure a waveform file or a background run with recorded rows.\nRead channel names from run or runs. The response includes writtenTime and complete. A canceled run with recorded rows returns complete: false.\nInterval statistics are average, rms, minimum and maximum in the channel's unit. Peak-to-peak is maximum minus minimum.\nUse --frequency-hz with a positive frequency and whole cycles for each channel's complex fundamental. With two channels, ratio gives gain_dB and phase_deg of the second divided by the first.",
    ),
    (
        "runs",
        "DIR|FILE [--current | --sweeps | --sweep ID]",
        "List background runs in a circuit folder or for a specific circuit file. Each circuit has its own runs/<circuit stem>/ folder and run IDs. AC sweep tables are in its sweeps/ subfolder. Runs with recorded rows include writtenTime, rows, timeRange and channels, including canceled runs with retained rows. Named runs include name.
For FILE, previous has the changes since the run before it. relation is first, immediate, remaining (runs between them may have been removed) or unknown. unavailable replaces changes when a run or its circuit snapshot cannot be read. case has the values a sweep applied.
For FILE, --current gives the changes from each run to the saved circuit, by run ID.
For FILE, --sweeps lists saved AC sweep IDs newest first and --sweep ID reads a table.",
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
        }
        println!("\nCreate a blank circuit file with the create request in litzsim serve --help.");
        println!(
            "\nSubcircuits: a file's subcircuits hold definitions, and a subcircuit part is a block of one.\n\
             inspect, layout, schematic and apply take --in NAME to work inside definition NAME.\n\
             apply createSubcircuit folds a selection, and import brings a definition from another file."
        );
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
