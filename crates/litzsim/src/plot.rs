//! Report plots use the screen's axes and palette (plugin/plot.js), but fit
//! each Y axis to the selected rows of the common waveform view.
use crate::{
    commands::request_error,
    runs::{Runs, wave_request_error},
    svg::{self, FONT, escape},
};
use litzsim_core::waves::Series;
use serde_json::{Value, json};
use std::{ffi::OsString, fmt::Write, path::Path};

const COLORS: [&str; 8] = [
    "#2f6fdb", "#d4512b", "#1f8f4e", "#8b4fd6", "#c08410", "#12909e", "#c63d86", "#647488",
];
const WIDTH: u32 = 1100;
const HEIGHT: u32 = 240;
const PANEL: u32 = HEIGHT + 44;
const PREFIXES: [(f64, &str); 10] = [
    (1e12, "T"),
    (1e9, "G"),
    (1e6, "M"),
    (1e3, "k"),
    (1., ""),
    (1e-3, "m"),
    (1e-6, "µ"),
    (1e-9, "n"),
    (1e-12, "p"),
    (1e-15, "f"),
];

fn nice_step(span: f64, count: f64) -> f64 {
    if span <= 0. || count < 1. {
        return 1.;
    }
    let raw = span / count;
    let power = 10_f64.powf(raw.log10().floor());
    [1., 2., 5., 10.]
        .into_iter()
        .map(|m| m * power)
        .find(|&step| step >= raw * (1. - 1e-9))
        .unwrap_or(raw)
}

// JS toPrecision/toExponential round exact decimal ties away from zero.
// Rust rounds to even. A finite f64 has at most 1074 decimal places, so
// inspect the exact next digit without rounding twice (1.0625 -> 1.063).
fn scientific(value: f64, digits: usize) -> String {
    let exact = format!("{:.1074e}", value.abs());
    let (mantissa, exponent) = exact.split_once('e').unwrap();
    let (head, tail) = mantissa.split_at(digits + 1);
    let mut n = head.replace('.', "").parse::<u64>().unwrap();
    n += u64::from(tail.as_bytes()[0] >= b'5');
    let mut exp = exponent.parse::<i32>().unwrap();
    if n == 10_u64.pow(digits as u32) {
        n /= 10;
        exp += 1;
    }
    let sign = if value < 0. { "-" } else { "" };
    let mut number = n.to_string();
    number.insert(1, '.');
    format!("{sign}{number}e{exp:+}")
}

fn precision(value: f64, digits: usize) -> f64 {
    if value == 0. {
        return 0.;
    }
    scientific(value, digits).parse().unwrap()
}

fn ticks(low: f64, high: f64, step: f64) -> Option<Vec<f64>> {
    if step <= 0. || !step.is_finite() || high < low {
        return Some(vec![]);
    }
    let first = (low / step - 1e-9).ceil();
    let last = (high / step + 1e-9).floor();
    if last - first + 1. > 400. || first.abs().max(last.abs()) > 9007199254740991. {
        return None;
    }
    let values: Vec<_> = (first as i64..=last as i64)
        .map(|i| i as f64 * step)
        .collect();
    if values.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let rounded: Vec<_> = values.iter().map(|&v| precision(v, 12)).collect();
    if rounded.iter().any(|v| !v.is_finite()) {
        return Some(values);
    }
    Some(if rounded.windows(2).any(|p| p[0] == p[1]) {
        values
    } else {
        rounded
    })
}

fn format_si(value: f64, unit: &str, digits: usize) -> String {
    let space = if unit.is_empty() { "" } else { " " };
    if value == 0. {
        return format!("0{space}{unit}");
    }
    if let Some(mut i) = PREFIXES
        .iter()
        .position(|&(scale, _)| value.abs() >= scale * (1. - 1e-9))
    {
        let mut n = precision(value / PREFIXES[i].0, digits);
        if n.abs() >= 1000. && i > 0 {
            i -= 1;
            n = precision(value / PREFIXES[i].0, digits);
        }
        if n.abs() < 1000. {
            return format!("{n}{space}{}{unit}", PREFIXES[i].1);
        }
    }
    let text = scientific(value, digits);
    let (number, exponent) = text.split_once('e').unwrap();
    format!(
        "{}e{:+}{space}{unit}",
        number.parse::<f64>().unwrap(),
        exponent.parse::<i32>().unwrap()
    )
}

fn tick_labels(values: &[f64], step: f64, unit: &str) -> Vec<String> {
    let max = values.iter().fold(0_f64, |a, b| a.max(b.abs()));
    let mut digits = (max.log10().floor() - step.log10().floor() + 1.).clamp(4., 17.) as usize;
    loop {
        let labels: Vec<_> = values.iter().map(|&v| format_si(v, unit, digits)).collect();
        if digits >= 17 || labels.windows(2).all(|p| p[0] != p[1]) {
            return labels;
        }
        digits += 1;
    }
}

struct Axis {
    low: f64,
    span: f64,
    marks: Vec<(f64, String)>,
}

impl Axis {
    fn new(low: f64, high: f64, pixels: u32, spacing: f64, unit: &str) -> Result<Self, Value> {
        let span = high - low;
        if !span.is_finite() || span <= 0. {
            return Err(request_error("Invalid plot axis range"));
        }
        let step = nice_step(span, (pixels as f64 / spacing).max(2.));
        let values = ticks(low, high, step).unwrap_or_default();
        let labels = tick_labels(&values, step, unit);
        Ok(Self {
            low,
            span,
            marks: values.into_iter().zip(labels).collect(),
        })
    }

    fn level(signals: &[&Series<'_>]) -> Result<Self, Value> {
        let low = signals
            .iter()
            .filter_map(|s| s.minimum)
            .fold(f64::INFINITY, f64::min);
        let high = signals
            .iter()
            .filter_map(|s| s.maximum)
            .fold(f64::NEG_INFINITY, f64::max);
        let pad = if low != high {
            (high - low) * 0.05
        } else if low == 0. {
            1.
        } else {
            low.abs() * 0.1
        };
        Self::new(low - pad, high + pad, HEIGHT, 28., "")
    }

    fn fraction(&self, value: f64) -> f64 {
        (value - self.low) / self.span
    }
}

#[derive(Default)]
struct Options {
    panels: Vec<Vec<String>>,
    from: Option<f64>,
    to: Option<f64>,
}

fn options(args: &[OsString]) -> Result<Options, Value> {
    let mut opts = Options::default();
    let mut alias = false;
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(request_error("Missing plot option value"));
        };
        let value = value
            .to_str()
            .ok_or_else(|| request_error("Expected Unicode plot option"))?;
        match flag.to_str() {
            Some("--panel" | "--channels") => {
                if alias || (flag == "--channels" && !opts.panels.is_empty()) {
                    return Err(request_error(
                        "Use --channels only once and without --panel",
                    ));
                }
                alias = flag == "--channels";
                let mut names = Vec::new();
                for name in value.split(',').map(str::trim) {
                    if name.is_empty() || name == "time" || names.iter().any(|n| n == name) {
                        return Err(request_error(format!(
                            "Expected distinct signal names in panel: {value}"
                        )));
                    }
                    names.push(name.to_owned());
                }
                opts.panels.push(names);
            }
            Some("--from") if opts.from.is_none() => {
                opts.from = Some(
                    value
                        .parse()
                        .map_err(|_| request_error("Expected --from in seconds"))?,
                )
            }
            Some("--to") if opts.to.is_none() => {
                opts.to = Some(
                    value
                        .parse()
                        .map_err(|_| request_error("Expected --to in seconds"))?,
                )
            }
            _ => {
                return Err(request_error(format!(
                    "Invalid or repeated plot option: {}",
                    flag.to_string_lossy()
                )));
            }
        }
    }
    if opts.panels.is_empty() {
        return Err(request_error("Specify --panel or --channels"));
    }
    Ok(opts)
}

pub fn export(path: &Path, out: &Path, args: &[OsString]) -> Result<Value, Value> {
    let opts = options(args)?;
    let mut runs = Runs::default();
    let source = runs.waveform(path.into())?;
    let wave = source.wave;
    let start = wave.first_time();
    let end = wave.last_time();
    let from = opts.from.unwrap_or(start);
    let to = opts.to.unwrap_or(end);
    if !(wave.covers_interval(from, to) && (from < to || start == end && from == to)) {
        return Err(request_error(format!(
            "Expected {start} <= from < to <= {end} seconds"
        )));
    }
    let mut names = Vec::new();
    for name in opts.panels.iter().flatten() {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    let view = wave
        .view(&names, from, to, WIDTH * 2)
        .map_err(|e| wave_request_error(wave.channels(), e))?;
    drop(wave);
    if view.channels[0].points.is_empty() {
        return Err(request_error("No recorded rows in the selected interval"));
    }
    let panels: Vec<Vec<_>> = opts
        .panels
        .iter()
        .map(|panel| {
            panel
                .iter()
                .map(|name| view.channels.iter().find(|s| s.name == name).unwrap())
                .collect()
        })
        .collect();
    let file = source.circuit.as_deref().map(Path::new).unwrap_or(path);
    let mut title = file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if let Some(id) = &source.run_id {
        if source.circuit.is_none() {
            title = "result.litzwave".into();
        }
        write!(title, " · {id}").unwrap();
    }
    if from == to {
        write!(title, " · {}", format_si(from, "s", 6)).unwrap();
    } else {
        let interval = tick_labels(&[from, to], to - from, "s");
        write!(title, " · {} – {}", interval[0], interval[1]).unwrap();
    }
    let mut warnings = source.warnings.iter().map(|w| json!(w)).collect::<Vec<_>>();
    if !source.complete {
        write!(title, " · 기록 {}까지", format_si(end, "s", 6)).unwrap();
        warnings.push(
            json!({"code":"partialWaveform","message":"Only the published rows are available."}),
        );
    }
    let (svg, width, height) = draw(
        &title,
        &panels,
        from,
        to,
        source.run_id.is_some() && source.complete && from == 0. && to == end,
    )?;
    svg::write(out, &svg)?;
    Ok(json!({
        "ok":true, "file":out.to_string_lossy(), "width":width, "height":height, "bytes":svg.len(),
        "panels":opts.panels, "channels":names, "timeRange":view.time_range, "writtenTime":end,
        "complete":source.complete, "runId":source.run_id, "warnings":warnings
    }))
}

fn legend(signal: &Series<'_>) -> String {
    match signal.unit {
        "" | "1" => signal.name.to_owned(),
        unit => format!("{} ({unit})", signal.name),
    }
}

// Reserve room for one line without requiring the report viewer's fonts.
fn text_width(label: &str) -> u32 {
    label
        .chars()
        .map(|c| if c.is_ascii() { 10 } else { 15 })
        .sum()
}

fn draw(
    title: &str,
    panels: &[Vec<&Series<'_>>],
    from: f64,
    to: f64,
    show_end: bool,
) -> Result<(String, u32, u32), Value> {
    let axes = panels
        .iter()
        .map(|signals| Axis::level(signals))
        .collect::<Result<Vec<_>, _>>()?;
    let left = axes
        .iter()
        .flat_map(|a| &a.marks)
        .map(|(_, label)| text_width(label) + 20)
        .max()
        .unwrap_or(0)
        .max(64);
    let legends = panels
        .iter()
        .map(|signals| {
            signals
                .iter()
                .map(|s| 44 + text_width(&legend(s)))
                .sum::<u32>()
        })
        .max()
        .unwrap_or(0);
    let width = (left + WIDTH.max(legends) + 48).max(40 + text_width(title));
    let height = PANEL * panels.len() as u32 + 72;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="{FONT}" font-size="12" dominant-baseline="central" fill="rgb(84,92,104)">
<rect width="{width}" height="{height}" fill="white"/>
<text x="20" y="23" font-size="14" font-weight="600">{}</text>
<clipPath id="plot"><rect width="{WIDTH}" height="{HEIGHT}"/></clipPath>
"#,
        escape(title)
    );
    // A single recorded instant has no time span. Centre its point or pair.
    let mut time = if from == to {
        Axis {
            low: from,
            span: 0.,
            marks: vec![(from, format_si(from, "s", 6))],
        }
    } else {
        Axis::new(from, to, WIDTH, 110., "s")?
    };
    let x = |t| {
        if from == to {
            WIDTH as f64 / 2.
        } else {
            (t - from) / (to - from) * WIDTH as f64
        }
    };
    for (i, (signals, axis)) in panels.iter().zip(&axes).enumerate() {
        let top = 76 + i as u32 * PANEL;
        let y = |v| (1. - axis.fraction(v)) * HEIGHT as f64;
        writeln!(svg, r#"<g transform="translate({left} {top})">"#).unwrap();
        let mut pos = 0;
        for (j, signal) in signals.iter().enumerate() {
            let label = legend(signal);
            let color = COLORS[j % COLORS.len()];
            writeln!(svg,r#"<rect x="{pos}" y="-20" width="16" height="4" rx="2" fill="{color}"/><text x="{}" y="-18" font-weight="600">{}</text>"#,pos+21,escape(&label)).unwrap();
            pos += 44 + text_width(&label);
        }
        for (t, _) in &time.marks {
            writeln!(
                svg,
                r##"<path stroke="#e7eaf0" d="M{:.2} 0v{HEIGHT}"/>"##,
                x(*t)
            )
            .unwrap();
        }
        for (v, label) in &axis.marks {
            let at = y(*v);
            writeln!(svg,r##"<path stroke="#e7eaf0" d="M0 {at:.2}h{WIDTH}"/><text text-anchor="end" x="-6" y="{at:.2}">{label}</text>"##).unwrap();
        }
        svg.push_str(
            r#"<g fill="none" stroke-width="1.25" stroke-linejoin="round" clip-path="url(#plot)">"#,
        );
        for (j, signal) in signals.iter().enumerate() {
            let color = COLORS[j % COLORS.len()];
            if let [p, rest @ ..] = signal.points.as_slice()
                && rest.iter().all(|q| q.t_s == p.t_s && q.value == p.value)
            {
                writeln!(
                    svg,
                    r#"<circle cx="{:.2}" cy="{:.2}" r="2" fill="{color}"/>"#,
                    x(p.t_s),
                    y(p.value)
                )
                .unwrap();
            } else {
                write!(svg, r#"<polyline stroke="{color}" points=""#).unwrap();
                for p in &signal.points {
                    write!(svg, "{:.2},{:.2} ", x(p.t_s), y(p.value)).unwrap();
                }
                svg.push_str("\"/>\n");
            }
        }
        writeln!(
            svg,
            r##"</g><rect width="{WIDTH}" height="{HEIGHT}" fill="none" stroke="#d9dde4"/></g>"##
        )
        .unwrap();
    }
    if show_end && from != to {
        let label = format_si(to, "s", 4);
        time.marks.retain(|(t, s)| {
            x(*t) + (text_width(s) + text_width(&label)) as f64 / 2. + 8. < WIDTH as f64
        });
        time.marks.push((to, label));
    }
    for (t, label) in &time.marks {
        let half = text_width(label) as f64 / 2.;
        let at = (left as f64 + x(*t)).clamp(half, width as f64 - half);
        writeln!(
            svg,
            r#"<text text-anchor="middle" x="{at:.2}" y="{}">{label}</text>"#,
            height - 23
        )
        .unwrap();
    }
    svg.push_str("</svg>\n");
    Ok((svg, width, height))
}

#[test]
fn screen_plot_vectors() {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vectors {
        colors: Vec<String>,
        nice_step: Vec<(f64, f64, f64)>,
        ticks: Vec<(f64, f64, f64, Option<Vec<f64>>)>,
        tick_labels: Vec<(Vec<f64>, f64, String, Vec<String>)>,
        #[serde(rename = "formatSI")]
        format_si: Vec<(f64, String, usize, String)>,
    }
    let vectors: Vectors =
        serde_json::from_str(include_str!("../../../tests/fixtures/plot.json")).unwrap();
    assert_eq!(vectors.colors, COLORS);
    for (span, count, expected) in vectors.nice_step {
        assert_eq!(nice_step(span, count), expected);
    }
    for (low, high, step, expected) in vectors.ticks {
        assert_eq!(ticks(low, high, step), expected);
    }
    for (values, step, unit, expected) in vectors.tick_labels {
        assert_eq!(tick_labels(&values, step, &unit), expected);
    }
    for (value, unit, digits, expected) in vectors.format_si {
        assert_eq!(format_si(value, &unit, digits), expected);
    }
}
