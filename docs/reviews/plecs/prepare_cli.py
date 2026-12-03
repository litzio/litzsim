"""Enable timing and mode traces in an archived copy of LitzSim."""
import argparse
from pathlib import Path
from textwrap import dedent, indent


def block(text, spaces):
    return indent(dedent(text).strip("\n"), " " * spaces)


def replace_once(code, anchor, replacement):
    if code.count(anchor) != 1:
        raise ValueError("comparison patch does not match this source revision")
    return code.replace(anchor, replacement, 1)


def patch_solver(code, method_only=False):
    old = block("""
        IntegrationMethod::BackwardEuler,
        audit_enabled,
        should_stop,""", 8)
    new = block("""
        if std::env::var_os("LITZSIM_COMPARE_TRAPEZOID").is_some() {
            IntegrationMethod::Trapezoidal
        } else {
            IntegrationMethod::BackwardEuler
        },
        audit_enabled,
        should_stop,""", 8)
    code = replace_once(code, old, new)
    if method_only:
        return code

    settings = "    let settings = &document.circuit().simulation;"
    trace_setup = block("""
        let mut compare_trace =
            std::env::var_os("LITZSIM_COMPARE_TRACE").map(|path| {
                let file = std::fs::File::create(path).expect("open comparison trace");
                std::io::BufWriter::new(file)
            });
        let mut compare_states = Vec::new();""", 4)
    code = replace_once(code, settings, trace_setup + "\n" + settings)

    anchor = block("""
        if plan.time < next {
            crossings.clear();
        }""", 8)
    observe = block("""
        if let Some(writer) = &mut compare_trace {
            use std::io::Write;
            let states: Vec<_> = devices
                .iter()
                .filter(|d| matches!(d.kind, Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_)))
                .map(|d| (d.id, d.driven, !d.is_open_switch()))
                .collect();
            if states != compare_states {
                write!(writer, "{time:.17e}").expect("write comparison trace");
                for (id, gate, closed) in &states {
                    write!(writer, ",{id}:{}:{}", u8::from(*gate), u8::from(*closed))
                        .expect("write comparison state");
                }
                writeln!(writer).expect("write comparison trace row");
                compare_states = states;
            }
        }""", 8)
    return replace_once(code, anchor, observe + "\n\n" + anchor)


def patch_commands(code):
    start = "    let (wave, warnings, integration_step, audit) ="
    code = replace_once(code, start, "    let solve_started = std::time::Instant::now();\n" + start)
    end = "    waves::write(out, &wave)"
    code = replace_once(code, end, "    let solve_seconds = solve_started.elapsed().as_secs_f64();\n" + end)
    output = '        "waveFile": out.to_str(),'
    return replace_once(code, output, '        "solveSeconds": solve_seconds,\n' + output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source_copy", type=Path)
    parser.add_argument("--method-only", action="store_true", help="omit timers and mode traces")
    args = parser.parse_args()
    root = args.source_copy.resolve()
    output = Path(__file__).resolve().parents[3] / "target"
    if not root.is_relative_to(output) or root == output:
        parser.error("place a fresh source copy under target/")

    solver = root / "crates/litzsim-core/src/solver.rs"
    commands = root / "crates/litzsim/src/commands.rs"
    new_solver = patch_solver(solver.read_text(encoding="utf-8"), args.method_only)
    if not args.method_only:
        new_commands = patch_commands(commands.read_text(encoding="utf-8"))
        commands.write_text(new_commands, encoding="utf-8")
    solver.write_text(new_solver, encoding="utf-8")


if __name__ == "__main__":
    main()
