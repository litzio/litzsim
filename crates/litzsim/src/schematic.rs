//! Standalone light-paper rendering of the same scene as plugin/schematic.jsx.
use crate::svg::{self, FONT, base64, escape};
use litzsim_core::{
    circuit::PartState,
    layout::{
        Label, LabelAlign, LabelKind, Layout, Rect, Segment, Stroke, Symbol,
        text::{FONT_FAMILY, FONT_WOFF2},
    },
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display, Write};
use std::path::Path;

const INK: &str = "#000";
const SIGNAL: &str = "#315fd4";
const WARNING: &str = "#875717";
const INACTIVE: &str = "#707882";
/// The light fill of a port's body, which sets it apart from a net label.
const TINT: &str = "#e7eaf0";
/// Values and terminal names, quieter than the black of part names.
const QUIET: &str = "#333a44";

pub fn export(layout: &Layout<'_>, out: &Path, issues: bool) -> Result<Value, Value> {
    let Some(bounds) = bounds(layout, issues) else {
        return Err(json!({"code":"emptyCircuit", "message":"Cannot export an empty schematic"}));
    };
    // One scene unit per pixel. Leave room for line caps, pin circles and jump arcs.
    let [x, y] = bounds.min.map(|n| n - 32);
    let width = bounds.max[0] + 32 - x;
    let height = bounds.max[1] + 32 - y;
    // The picture carries its own letters: the font the core measured the label boxes with.
    // A viewer that ignores it falls back to the installed fonts, where `cv08` asks Pretendard
    // for the same capital I. No contextual forms, as on the screen: a name reads as typed.
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{x} {y} {width} {height}" font-family="'{FONT_FAMILY}', {FONT}" text-anchor="middle" dominant-baseline="central">
<style>@font-face{{font-family:"{FONT_FAMILY}";font-weight:400 700;src:url("data:font/woff2;base64,{}") format("woff2")}}text{{font-feature-settings:"cv08";font-variant-ligatures:no-contextual}}</style>
<rect x="{x}" y="{y}" width="{width}" height="{height}" fill="white"/>
"#,
        base64(FONT_WOFF2)
    );
    draw(&mut svg, layout, issues).expect("writing to a String");
    svg.push_str("</svg>\n");
    svg::write(out, &svg)?;
    let mut warnings = layout
        .label_warnings
        .iter()
        .map(|w| json!(w))
        .collect::<Vec<_>>();
    warnings.extend(layout.issues.iter().map(|issue| json!(issue)));
    Ok(json!({
        "ok": true, "file": out.to_string_lossy(), "width": width, "height": height,
        "bytes": svg.len(), "revision": layout.revision, "warnings": warnings,
    }))
}

fn bounds(layout: &Layout<'_>, issues: bool) -> Option<Rect> {
    let mut bounds = layout.symbols.first()?.bounds;
    let mut extend = |point: [i64; 2]| {
        for (i, n) in point.into_iter().enumerate() {
            bounds.min[i] = bounds.min[i].min(n);
            bounds.max[i] = bounds.max[i].max(n);
        }
    };
    for rect in layout
        .symbols
        .iter()
        .map(|s| s.bounds)
        .chain(layout.labels.iter().map(|l| l.bounds))
        .chain(layout.issues.iter().filter(|_| issues).map(|i| i.area))
    {
        extend(rect.min);
        extend(rect.max);
    }
    for segment in &layout.segments {
        extend(segment.from);
        extend(segment.to);
    }
    for pin in layout.pins.values() {
        extend(pin.at);
    }
    Some(bounds)
}

fn points<T: Display>(points: &[[T; 2]]) -> String {
    points
        .iter()
        .map(|[x, y]| format!("{x},{y}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn stroke(svg: &mut String, stroke: &Stroke) -> fmt::Result {
    match stroke {
        Stroke::Polyline {
            points: p,
            width,
            tint,
        } => {
            write!(svg, r#"<polyline points="{}""#, points(p))?;
            if *tint {
                write!(svg, r#" fill="{TINT}""#)?;
            }
            if let Some(width) = width {
                write!(svg, r#" stroke-width="{width}""#)?;
            }
            svg.push_str("/>\n");
            Ok(())
        }
        Stroke::FilledTriangle { points: p } => {
            writeln!(svg, r#"<polygon points="{}" fill="{INK}"/>"#, points(p))
        }
        Stroke::Circle {
            center: [x, y],
            radius,
            filled,
        } => {
            let fill = if *filled { INK } else { "none" };
            writeln!(
                svg,
                r#"<circle cx="{x}" cy="{y}" r="{radius}" fill="{fill}"/>"#
            )
        }
        Stroke::UpperArc {
            center: [x, y],
            radii: [rx, ry],
        } => writeln!(
            svg,
            r#"<path d="M{} {y}A{rx} {ry} 0 0 1 {} {y}"/>"#,
            x - rx,
            x + rx
        ),
        Stroke::Cubic {
            points: [a, b, c, d],
            round,
        } => {
            let cap = if *round {
                r#" stroke-linecap="round""#
            } else {
                ""
            };
            writeln!(
                svg,
                r#"<path d="M{},{}C{}"{cap}/>"#,
                a[0],
                a[1],
                points(&[*b, *c, *d])
            )
        }
    }
}

// Like wireShape in plugin/rules.js, visit horizontal crossings from left to right.
fn wire(svg: &mut String, layout: &Layout<'_>, segment: &Segment<'_>) -> fmt::Result {
    let [x1, y] = segment.from;
    let [x2, y2] = segment.to;
    if layout.signal_nets.contains(segment.net_id) {
        write!(svg, r#"<path stroke="{SIGNAL}" stroke-width="1.5" "#)?;
    } else {
        svg.push_str("<path ");
    }
    if y != y2 {
        return writeln!(svg, r#"d="M{x1} {y}L{x2} {y2}"/>"#);
    }
    let (left, right) = (x1.min(x2), x1.max(x2));
    let mut jumps = layout
        .jumps
        .iter()
        .filter(|jump| {
            let [x, row] = jump.at;
            jump.horizontal_net_id == segment.net_id && row == y && left < x && x < right
        })
        .collect::<Vec<_>>();
    jumps.sort_by_key(|jump| jump.at[0]);
    write!(svg, r#"d="M{left} {y}"#)?;
    for jump in jumps {
        let x = jump.at[0];
        let r = jump.radius;
        write!(svg, "L{} {y}A{r} {r} 0 0 1 {} {y}", x - r, x + r)?;
    }
    writeln!(svg, r#"L{right} {y}"/>"#)
}

fn symbol(svg: &mut String, symbol: &Symbol<'_>, ink: &str) -> fmt::Result {
    let [x, y] = symbol.center;
    let (sx, sy) = match symbol.mirror {
        Some("horizontal") => (-1, 1),
        Some("vertical") => (1, -1),
        _ => (1, 1),
    };
    let opacity = if symbol.state.is_some() { "0.47" } else { "1" };
    writeln!(
        svg,
        r#"<g opacity="{opacity}"><g stroke="{ink}" transform="translate({x} {y}) scale({sx} {sy}) rotate({})">"#,
        symbol.rotation
    )?;
    for item in &symbol.strokes {
        stroke(svg, item)?;
    }
    svg.push_str("</g>\n");
    if let Some(arrow) = &symbol.current_arrow {
        writeln!(
            svg,
            r#"<polyline points="{}"/><polyline points="{}"/>"#,
            points(&[arrow.from, arrow.to]),
            points(&[arrow.head[0], arrow.to, arrow.head[1]])
        )?;
    }
    if let Some(mark) = &symbol.meter_mark {
        let [x, y] = mark.at;
        // A block's mark is as large as a terminal name, below the part's own name.
        let size = if symbol.bypass_line.is_some() { 10 } else { 14 };
        writeln!(
            svg,
            r#"<text x="{x}" y="{y}" font-size="{size}" fill="{INK}" stroke="none">{}</text>"#,
            escape(&mark.text)
        )?;
    }
    writeln!(svg, "</g>")
}

fn label(svg: &mut String, label: &Label<'_>, ink: &str) -> fmt::Result {
    let Rect { min, max } = label.bounds;
    let [center, y] = [0, 1].map(|i| (min[i] + max[i]) as f64 / 2.0);
    let metrics = label.metrics;
    // The glyphs keep their own widths. Text beside a part starts from the edge that faces
    // it, so a name and its value line up even where another font draws them.
    let (x, anchor) = match label.align {
        Some(LabelAlign::Start) => ((min[0] + metrics.padding) as f64, r#" text-anchor="start""#),
        Some(LabelAlign::End) => ((max[0] - metrics.padding) as f64, r#" text-anchor="end""#),
        None => (center, ""),
    };
    write!(
        svg,
        r#"<text x="{x}" y="{y}" font-size="{}" font-weight="{}" fill="{ink}"{anchor}"#,
        metrics.font_size, metrics.font_weight
    )?;
    if let Some(angle) = label.rotation {
        write!(svg, r#" transform="rotate({angle} {x} {y})""#)?;
    }
    writeln!(svg, ">{}</text>", escape(&label.text))
}

fn draw(svg: &mut String, layout: &Layout<'_>, issues: bool) -> fmt::Result {
    let unpaired: BTreeSet<_> = layout.label_warnings.iter().map(|w| w.part_id).collect();
    let mut label_inks = BTreeMap::new();
    let mut disabled = BTreeSet::new();
    writeln!(
        svg,
        r#"<g stroke="{INK}" stroke-width="2" stroke-linecap="square" stroke-linejoin="miter" fill="none">"#
    )?;
    for segment in &layout.segments {
        wire(svg, layout, segment)?;
    }
    for part in &layout.symbols {
        let ink = if unpaired.contains(part.id) {
            WARNING
        } else if part.kind == litzsim_core::circuit::PartKind::Label
            && layout.pins[&format!("{}.p", part.id)]
                .signal_direction
                .is_some()
        {
            SIGNAL
        } else {
            INK
        };
        symbol(svg, part, ink)?;
        label_inks.insert(part.id, if part.state.is_some() { INACTIVE } else { ink });
        if part.state == Some(PartState::Disabled) {
            disabled.insert(part.id);
        }
    }
    svg.push_str("</g>\n");
    for junction in &layout.junctions {
        let [x, y] = junction.at;
        let ink = if layout.signal_nets.contains(junction.net_id) {
            SIGNAL
        } else {
            INK
        };
        writeln!(svg, r#"<circle cx="{x}" cy="{y}" r="3.5" fill="{ink}"/>"#)?;
    }
    for item in &layout.labels {
        let ink = label_inks[item.part_id];
        let secondary = matches!(item.kind, LabelKind::Value | LabelKind::Terminal);
        label(svg, item, if secondary && ink == INK { QUIET } else { ink })?;
    }
    for pin in layout.pins.values() {
        let [x, y] = pin.at;
        if disabled.contains(pin.part_id) {
            writeln!(
                svg,
                r#"<circle cx="{x}" cy="{y}" r="4.5" fill="white" stroke="{INACTIVE}" stroke-width="1.5" vector-effect="non-scaling-stroke"/>"#
            )?;
        } else if pin.net_id.is_none() {
            let ink = if pin.signal_direction.is_some() {
                SIGNAL
            } else {
                INK
            };
            writeln!(
                svg,
                r#"<circle cx="{x}" cy="{y}" r="3" fill="white" stroke="{ink}" stroke-width="1.5"/>"#
            )?;
        }
    }
    for line in layout.symbols.iter().filter_map(|s| s.bypass_line) {
        let p = points(&line);
        writeln!(
            svg,
            r#"<polyline points="{p}" stroke="white" stroke-width="3.5" vector-effect="non-scaling-stroke"/>
<polyline points="{p}" stroke="{INACTIVE}" stroke-width="1.7" stroke-dasharray="4 3" vector-effect="non-scaling-stroke"/>"#
        )?;
    }
    if issues {
        for issue in &layout.issues {
            let Rect { min, max } = issue.area;
            writeln!(
                svg,
                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="none" stroke="{WARNING}" stroke-width="1.5" stroke-dasharray="3 3"/>"#,
                min[0] - 4,
                min[1] - 4,
                max[0] - min[0] + 8,
                max[1] - min[1] + 8
            )?;
        }
    }
    Ok(())
}
