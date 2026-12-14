use super::{
    Arrow, GRID_PITCH, Issue, Label, LabelKind, LabelMetrics, MeterMark, Obstacle, Pin, Point,
    Rect, Stroke, Symbol, Target, add, lead_direction, scene,
};
use crate::circuit::{
    Block, DIGITAL_PWM_KIND, LayoutPart, Measurement, Mirror, NOT_KIND, PHASE_SHIFT_PWM_KIND,
    PinKind, Placement, SUBCIRCUIT_KIND, Sum, TRANSFER_FUNCTION_KIND, TRANSFORMER_KIND,
    TURNS_RATIO, math_block, part_definition, theta_output_enabled, zero_pin_enabled,
};
use std::collections::BTreeMap;

type LocalPoint = [i32; 2];

fn line(points: &[LocalPoint]) -> Stroke {
    Stroke::Polyline {
        points: points.to_vec(),
    }
}

/// A diode pointing up, centered on `[x, 0]`, `2 * half` tall.
fn diode(x: i32, half: i32) -> [Stroke; 2] {
    [
        line(&[[x - half - 1, -half], [x + half + 1, -half]]),
        Stroke::FilledTriangle {
            points: [[x - half, half], [x, -half], [x + half, half]],
        },
    ]
}

// Signal blocks that share the rectangular symbol and label placement.
const CONTROL_SYMBOLS: &[&str] = &[
    "pwm",
    "dutyPwm",
    DIGITAL_PWM_KIND,
    PHASE_SHIFT_PWM_KIND,
    "voltageSensor",
    "currentSensor",
    "constant",
    "step",
    "ramp",
    "sum",
    "multiply",
    "divide",
    crate::circuit::AC_INJECTION_KIND,
    math_block::KIND,
    "sin",
    "cos",
    "atan2",
    "abcToAlphaBeta",
    "alphaBetaToAbc",
    "alphaBetaToDq",
    "dqToAlphaBeta",
    "gain",
    "sampler",
    "limiter",
    "integrator",
    "pi",
    TRANSFER_FUNCTION_KIND,
    "carrier",
    "comparator",
    NOT_KIND,
];

pub(super) fn library_kinds() -> (Vec<&'static str>, Vec<&'static str>) {
    CONTROL_SYMBOLS
        .iter()
        .copied()
        // The editor lists the fixed-duty PWM itself, with its shortcut.
        .filter(|&kind| kind != "pwm")
        // The timed switch has its own circuit symbol.
        .chain(["timedSwitch"])
        .partition(|kind| {
            let definition = part_definition(kind).expect("defined library part");
            definition
                .pins
                .iter()
                .any(|pin| definition.pin_kind(pin).is_signal())
        })
}

fn control_outline(
    leads: impl Iterator<Item = LocalPoint>,
    offsets: impl Iterator<Item = LocalPoint>,
    half_width: i32,
) -> Vec<Stroke> {
    let height = offsets
        .filter(|[x, _]| *x != 0)
        .map(|[_, y]| y.abs() * GRID_PITCH as i32 + 10)
        .max()
        .unwrap_or_default()
        .max(16);
    let mut body = vec![line(&[
        [-half_width, -height],
        [half_width, -height],
        [half_width, height],
        [-half_width, height],
        [-half_width, -height],
    ])];
    body.extend(leads.map(|[x, y]| {
        let tip = [x * GRID_PITCH as i32, y * GRID_PITCH as i32];
        let edge = if x == 0 {
            [0, y.signum() * height]
        } else {
            [x.signum() * half_width, tip[1]]
        };
        line(&[edge, tip])
    }));
    body
}

/// A subcircuit block: a rectangle with a lead to each terminal on its side.
fn block_strokes(block: &Block) -> Vec<Stroke> {
    let pitch = GRID_PITCH as i32;
    let [width, height] = block.half;
    let [half_width, half_height] = [width * pitch + 12, height * pitch + 12];
    let mut body = vec![line(&[
        [-half_width, -half_height],
        [half_width, -half_height],
        [half_width, half_height],
        [-half_width, half_height],
        [-half_width, -half_height],
    ])];
    body.extend(block.pins.iter().map(|pin| {
        let [x, y] = pin.offset;
        let tip = [x * pitch, y * pitch];
        let edge = if x.abs() > width {
            [x.signum() * half_width, tip[1]]
        } else {
            [tip[0], y.signum() * half_height]
        };
        line(&[edge, tip])
    }));
    body
}

/// Each block terminal's name beyond its tip, clear of the outgoing wire and of
/// the lead clearance that `place_labels` keeps free.
fn block_terminal_anchor(block: &Block, [x, y]: LocalPoint, name: &str) -> LocalPoint {
    let pitch = GRID_PITCH as i32;
    let half_text = (8 * name.chars().count() as i32 + 4) / 2;
    let tip = [x * pitch, y * pitch];
    if x.abs() > block.half[0] {
        [tip[0] + x.signum() * (4 + half_text), tip[1] - 14]
    } else {
        [tip[0] + 4 + half_text, tip[1] + y.signum() * 14]
    }
}

fn math_strokes(count: usize) -> Vec<Stroke> {
    let leads = math_block::input_offsets(count).chain([[1, 0]]);
    control_outline(leads.clone(), leads, 20)
}

fn control_block(kind: &str, zero: bool) -> Vec<Stroke> {
    let definition = part_definition(kind).expect("validated control block");
    let leads = definition
        .pins
        .iter()
        .zip(definition.pin_offsets)
        .filter(|&(&pin, _)| pin != "zero" || zero)
        .map(|(_, &offset)| offset);
    let half_width = if kind == "atan2" { 24 } else { 20 };
    let mut body = control_outline(leads, definition.pin_offsets.iter().copied(), half_width);
    match kind {
        "constant" => body.push(line(&[[-12, 0], [12, 0]])),
        "step" => body.push(line(&[[-12, 6], [0, 6], [0, -6], [12, -6]])),
        // No upper flat, so the ramp does not read as the limiter.
        "ramp" => body.push(line(&[[-12, 8], [-6, 8], [10, -8]])),
        "pwm" | "dutyPwm" => body.push(line(&[
            [-13, 6],
            [-7, 6],
            [-7, -6],
            [7, -6],
            [7, 6],
            [13, 6],
        ])),
        // Gate A's pulse beside its output and gate B's complement below.
        DIGITAL_PWM_KIND => body.extend([
            line(&[
                [-12, -26],
                [-6, -26],
                [-6, -38],
                [4, -38],
                [4, -26],
                [12, -26],
            ]),
            line(&[[-12, 26], [-8, 26], [-8, 38], [6, 38], [6, 26], [12, 26]]),
        ]),
        PHASE_SHIFT_PWM_KIND => body.extend([
            line(&[[-13, -6], [-8, -6], [-8, -16], [4, -16], [4, -6], [13, -6]]),
            line(&[[-13, 16], [-4, 16], [-4, 6], [8, 6], [8, 16], [13, 16]]),
        ]),
        "sampler" => body.push(line(&[
            [-12, 8],
            [-5, 8],
            [-5, 0],
            [3, 0],
            [3, -8],
            [12, -8],
        ])),
        "multiply" => body.extend([line(&[[-8, -8], [8, 8]]), line(&[[-8, 8], [8, -8]])]),
        "gain" => body.extend([
            line(&[[-6, -9], [-6, 9]]),
            line(&[[6, -9], [-6, 0], [6, 9]]),
        ]),
        "limiter" => body.push(line(&[[-12, 7], [-6, 7], [6, -7], [12, -7]])),
        // A logic buffer with the inversion bubble at its output.
        NOT_KIND => body.extend([
            line(&[[-11, -9], [4, 0], [-11, 9], [-11, -9]]),
            Stroke::Circle {
                center: [8, 0],
                radius: 4,
                filled: false,
            },
        ]),
        _ => {}
    }
    body
}

fn sum_strokes(sum: &Sum) -> Vec<Stroke> {
    let pitch = GRID_PITCH as i32;
    let column = sum.output_column();
    let radius = column * pitch - if column == 1 { 10 } else { 24 };
    let mut strokes = if sum.round {
        vec![Stroke::Circle {
            center: [0, 0],
            radius,
            filled: false,
        }]
    } else {
        let top = -(sum.rows() / 2) * pitch - 12;
        let bottom = top + (sum.rows() - 1) * pitch + 24;
        vec![
            line(&[
                [-20, top],
                [20, top],
                [20, bottom],
                [-20, bottom],
                [-20, top],
            ]),
            line(&[[9, -9], [-5, -9], [3, 0], [-5, 9], [9, 9]]),
        ]
    };
    for (plus, offset) in sum.ports() {
        let tip = offset.map(|value| value * pitch);
        let (edge, mark) = if sum.round {
            let [x, y] = tip.map(f64::from);
            let distance = x.hypot(y);
            let at = |r| tip.map(|n| (f64::from(n) / distance * f64::from(r)).round() as i32);
            (at(radius), at(radius - 8))
        } else {
            ([-20, tip[1]], [-13, tip[1]])
        };
        let [x, y] = mark;
        strokes.extend([line(&[edge, tip]), line(&[[x - 4, y], [x + 4, y]])]);
        if plus {
            strokes.push(line(&[[x, y - 4], [x, y + 4]]));
        }
    }
    strokes.push(line(&[
        [if sum.round { radius } else { 20 }, 0],
        [column * pitch, 0],
    ]));
    strokes
}

fn output_tip([column, row]: LocalPoint) -> Stroke {
    let x = column.signum();
    let y = if x == 0 { row.signum() } else { 0 };
    let at = [
        column * GRID_PITCH as i32 - x * 3,
        row * GRID_PITCH as i32 - y * 3,
    ];
    let back = [at[0] - x * 6, at[1] - y * 6];
    line(&[
        [back[0] - y * 4, back[1] + x * 4],
        at,
        [back[0] + y * 4, back[1] - x * 4],
    ])
}

fn transformer_strokes() -> Vec<Stroke> {
    let definition = part_definition(TRANSFORMER_KIND).expect("defined transformer");
    let pitch = GRID_PITCH as i32;
    let mut strokes = Vec::new();
    // Each winding starts at its dotted terminal, with the lobes facing inward.
    for winding in definition.pin_offsets.chunks_exact(2) {
        let p = winding[0].map(|n| n * pitch);
        let n = winding[1].map(|n| n * pitch);
        let side = p[0].signum();
        let x = side * 15;
        let bulge = x - side * 12;
        strokes.push(line(&[p, [x, p[1]], [x, -24]]));
        strokes.extend([-24, -12, 0, 12].map(|y| Stroke::Cubic {
            points: [[x, y], [bulge, y], [bulge, y + 12], [x, y + 12]],
        }));
        strokes.push(line(&[[x, 24], [x, n[1]], n]));
        strokes.push(Stroke::Circle {
            center: [side * 22, p[1] + 9],
            radius: 3,
            filled: true,
        });
    }
    strokes
}

fn strokes(kind: &str, zero: bool) -> Vec<Stroke> {
    match kind {
        "comparator" => vec![
            line(&[[-19, -44], [22, 0], [-19, 44], [-19, -44]]),
            line(&[[-32, -32], [-19, -32]]),
            line(&[[-32, 32], [-19, 32]]),
            line(&[[22, 0], [32, 0]]),
            line(&[[-16, -27], [-8, -27]]),
            line(&[[-12, -31], [-12, -23]]),
            line(&[[-16, 27], [-8, 27]]),
        ],
        "resistor" => vec![line(&[
            [-32, 0],
            [-24, 0],
            [-20, -8],
            [-12, 8],
            [-4, -8],
            [4, 8],
            [12, -8],
            [20, 8],
            [24, 0],
            [32, 0],
        ])],
        "variableResistor" => {
            let mut body = strokes("resistor", false);
            body.push(line(&[[0, -32], [0, -20], [-14, -20], [12, 12]]));
            body.push(line(&[[3, 8], [12, 12], [10, 2]]));
            body
        }
        "inductor" => {
            let mut strokes = vec![line(&[[-32, 0], [-24, 0]])];
            strokes.extend([-18, -6, 6, 18].map(|x| Stroke::UpperArc {
                center: [x, 0],
                radii: [6, 9],
            }));
            strokes.push(line(&[[24, 0], [32, 0]]));
            strokes
        }
        TRANSFORMER_KIND => transformer_strokes(),
        "capacitor" | "dc" => {
            let bottom = if kind == "dc" { 8 } else { 15 };
            vec![
                line(&[[0, -32], [0, -4]]),
                line(&[[-15, -4], [15, -4]]),
                line(&[[-bottom, 4], [bottom, 4]]),
                line(&[[0, 4], [0, 32]]),
            ]
        }
        "ground" => vec![
            line(&[[0, -32], [0, -4]]),
            line(&[[-12, -4], [12, -4]]),
            line(&[[-8, 1], [8, 1]]),
            line(&[[-3, 6], [3, 6]]),
        ],
        "diode" => {
            let mut strokes = vec![line(&[[0, 32], [0, 10]]), line(&[[0, -10], [0, -32]])];
            strokes.extend(diode(0, 10));
            strokes
        }
        "timedSwitch" => vec![
            line(&[[0, -32], [0, -12]]),
            line(&[[0, 32], [0, 12], [12, -7]]),
        ],
        "nmos" => {
            let mut strokes = vec![
                line(&[[-32, 0], [-22, 0]]),
                line(&[[-22, -24], [-22, 24]]),
                line(&[[-16, -24], [-16, -13]]),
                line(&[[-16, -6], [-16, 6]]),
                line(&[[-16, 13], [-16, 24]]),
                line(&[[0, -32], [0, -20]]),
                line(&[[0, 20], [0, 32]]),
                line(&[[-16, -20], [13, -20], [13, -7]]),
                line(&[[-16, 20], [13, 20], [13, 7]]),
                line(&[[-16, 0], [4, 0], [4, 20]]),
                Stroke::FilledTriangle {
                    points: [[-16, 0], [-8, -4], [-8, 4]],
                },
            ];
            strokes.extend(diode(13, 7));
            strokes.extend([[0, -20], [0, 20], [4, 20]].map(|center| Stroke::Circle {
                center,
                radius: 1,
                filled: true,
            }));
            strokes
        }
        "voltageSensor" | "currentSensor" => {
            let (meter, lead) = if kind == "voltageSensor" {
                ("voltmeter", [[20, 0], [32, 0]])
            } else {
                ("ammeter", [[0, -20], [0, -32]])
            };
            let mut body = strokes(meter, false);
            body.push(line(&lead));
            body
        }
        _ if CONTROL_SYMBOLS.contains(&kind) => control_block(kind, zero),
        "ammeter" => vec![
            Stroke::Circle {
                center: [0, 0],
                radius: 20,
                filled: false,
            },
            line(&[[-32, 0], [-20, 0]]),
            line(&[[20, 0], [32, 0]]),
        ],
        "voltageProbe" => vec![
            Stroke::Circle {
                center: [0, 0],
                radius: 12,
                filled: false,
            },
            line(&[[0, 12], [0, 32]]),
            line(&[[-4, 24], [0, 30], [4, 24]]),
        ],
        "signalVoltage" | "signalCurrent" => {
            let mut strokes = vec![
                line(&[[0, -20], [20, 0], [0, 20], [-20, 0], [0, -20]]),
                line(&[[0, -32], [0, -20]]),
                line(&[[0, 20], [0, 32]]),
                line(&[[-32, 0], [-20, 0]]),
            ];
            if kind == "signalVoltage" {
                strokes.extend([
                    line(&[[-4, -7], [4, -7]]),
                    line(&[[0, -11], [0, -3]]),
                    line(&[[-4, 7], [4, 7]]),
                ]);
            } else {
                strokes.extend([
                    line(&[[0, -10], [0, 10]]),
                    Stroke::FilledTriangle {
                        points: [[-5, 3], [5, 3], [0, 11]],
                    },
                ]);
            }
            strokes
        }
        // A connector inside a subcircuit definition; its lead points inward.
        "port" => vec![
            line(&[
                [-14, 0],
                [-8, -8],
                [8, -8],
                [14, 0],
                [8, 8],
                [-8, 8],
                [-14, 0],
            ]),
            line(&[[14, 0], [32, 0]]),
        ],
        "inputPort" => vec![
            line(&[[-14, -8], [4, -8], [12, 0], [4, 8], [-14, 8], [-14, -8]]),
            line(&[[12, 0], [32, 0]]),
        ],
        "outputPort" => vec![
            line(&[[-12, -8], [6, -8], [14, 0], [6, 8], [-12, 8], [-12, -8]]),
            line(&[[-32, 0], [-12, 0]]),
        ],
        "voltmeter" | "sine" => {
            let mut strokes = vec![
                Stroke::Circle {
                    center: [0, 0],
                    radius: 20,
                    filled: false,
                },
                line(&[[0, -32], [0, -20]]),
                line(&[[0, 20], [0, 32]]),
            ];
            if kind == "sine" {
                strokes.extend([
                    Stroke::Cubic {
                        points: [[-14, 0], [-10, -15], [-5, -15], [0, 0]],
                    },
                    Stroke::Cubic {
                        points: [[0, 0], [5, 15], [10, 15], [14, 0]],
                    },
                ]);
            }
            strokes
        }
        _ => unreachable!("validated part type"),
    }
}

fn transform(placement: Placement, center: Point, local: LocalPoint) -> Point {
    add(center, placement.orient(local).map(i64::from))
}

fn local_bounds(stroke: &Stroke) -> Rect {
    fn points(points: &[LocalPoint]) -> Rect {
        points
            .iter()
            .map(|p| Rect::point(p.map(i64::from)))
            .reduce(Rect::union)
            .unwrap()
    }
    match stroke {
        Stroke::Polyline { points: vertices } => points(vertices),
        Stroke::FilledTriangle { points: vertices } => points(vertices),
        Stroke::Cubic { points: vertices } => points(vertices),
        Stroke::Circle {
            center: [x, y],
            radius: r,
            ..
        } => points(&[[x - r, y - r], [x + r, y + r]]),
        Stroke::UpperArc {
            center: [x, y],
            radii: [rx, ry],
        } => points(&[[x - rx, y - ry], [x + rx, *y]]),
    }
}

fn transform_bounds(local: Rect, placement: Placement, center: Point) -> Rect {
    Rect::between(
        transform(placement, center, local.min.map(|n| n as i32)),
        transform(placement, center, local.max.map(|n| n as i32)),
    )
}

pub(super) fn ink_bounds(
    kind: &str,
    placement: Placement,
    sum: Option<&Sum>,
    math_input_count: Option<usize>,
    label_text: Option<&str>,
    zero: bool,
    block: Option<&Block>,
) -> impl Iterator<Item = Rect> {
    let center = scene([placement.x.into(), placement.y.into()]);
    let strokes = if let Some(block) = block {
        block_strokes(block)
    } else if let Some(text) = label_text {
        vec![net_label_tag("", text, placement, center).0]
    } else if let Some(count) = math_input_count {
        math_strokes(count)
    } else {
        sum.map_or_else(|| strokes(kind, zero), sum_strokes)
    };
    strokes
        .into_iter()
        .chain(sum.map(|sum| output_tip([sum.output_column(), 0])))
        .chain(math_input_count.map(|_| output_tip([1, 0])))
        .map(move |stroke| transform_bounds(local_bounds(&stroke), placement, center))
}

fn value_text(part: &LayoutPart<'_>) -> Option<String> {
    if part.kind == math_block::KIND {
        let source = part.parameters["expression"].as_str()?.trim();
        return (source.len() <= 24).then(|| source.to_owned());
    }
    if part.kind == "constant" {
        let value = part.parameters["value"].as_f64().expect("validated value");
        return Some(if value == 0.0 {
            "0".into()
        } else if (0.001..10000.0).contains(&value.abs()) {
            format!("{value:.3}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        } else {
            let scientific = format!("{value:.3e}");
            let (mantissa, exponent) = scientific.split_once('e').expect("scientific notation");
            format!(
                "{}e{exponent}",
                mantissa.trim_end_matches('0').trim_end_matches('.')
            )
        });
    }
    if part.kind == TRANSFORMER_KIND {
        let ratio = part.parameters[TURNS_RATIO]
            .as_f64()
            .expect("validated ratio");
        return Some(if (0.001..10000.0).contains(&ratio) {
            let rounded = format!("{ratio:.3}");
            format!("{}:1", rounded.trim_end_matches('0').trim_end_matches('.'))
        } else {
            format!("{ratio:.3e}:1")
        });
    }
    let (key, unit, scale) = match part.kind {
        "resistor" => ("resistance_ohm", "Ω", 1.0),
        "inductor" => ("inductance_H", "H", 1.0),
        "capacitor" => ("capacitance_F", "F", 1.0),
        "dc" => ("voltage_V", "V", 1.0),
        "sine" => ("amplitude_V", "V RMS", std::f64::consts::FRAC_1_SQRT_2),
        "pwm" | "dutyPwm" | DIGITAL_PWM_KIND => ("frequency_Hz", "Hz", 1.0),
        "timedSwitch" => ("switchTime_s", "s", 1.0),
        _ => return None,
    };
    let value = part.parameters[key].as_f64().expect("validated parameter") * scale;
    let (number, prefix) = match value.abs() {
        magnitude if magnitude >= 1000.0 => (value / 1000.0, "k"),
        magnitude if (0.001..1.0).contains(&magnitude) => (value * 1000.0, "m"),
        magnitude if magnitude > 0.0 && magnitude < 0.001 => (value * 1e6, "µ"),
        _ => (value, ""),
    };
    let rendered = if number == 0.0 {
        "0".into()
    } else if (0.001..10000.0).contains(&number.abs()) {
        format!("{number:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        format!("{number:.3e}")
    };
    Some(format!("{rendered} {prefix}{unit}"))
}

fn caption<'a>(
    part_id: &'a str,
    kind: LabelKind,
    text: String,
    pin: Option<&str>,
    anchor: Point,
) -> Label<'a> {
    let (role, advance, line_height, font_size, bold) = match kind {
        LabelKind::Id => ("id", 10, 18, 16, true),
        LabelKind::Value => ("value", 8, 15, 13, false),
        LabelKind::Terminal => ("terminal", 8, 15, 13, false),
        LabelKind::Polarity => ("polarity", 14, 22, 20, true),
    };
    let padding = 2;
    let metrics = LabelMetrics {
        advance,
        line_height,
        font_size,
        padding,
        bold,
    };
    let width = advance * text.chars().count() as i64 + 2 * padding;
    let height = line_height + 2 * padding;
    let min = add(anchor, [-width / 2, -height / 2]);
    Label {
        id: match pin {
            Some(pin) => format!("{part_id}.{pin}:{role}"),
            None => format!("{part_id}:{role}"),
        },
        part_id,
        terminal_id: pin.map(|pin| format!("{part_id}.{pin}")),
        kind,
        text,
        bounds: Rect::between(min, add(min, [width, height])),
        metrics,
        rotation: None,
    }
}

fn net_label_tag<'a>(
    id: &'a str,
    text: &str,
    placement: Placement,
    center: Point,
) -> (Stroke, Label<'a>) {
    let mut label = caption(id, LabelKind::Id, text.into(), None, [0, 0]);
    let width = (label.bounds.max[0] - label.bounds.min[0]) as i32;
    let height = (label.bounds.max[1] - label.bounds.min[1]) as i32;
    let margin = 4;
    let half = height / 2 + margin;
    // The terminal sits mid-way along the flat end, so the tag is symmetric about its wire.
    let row = GRID_PITCH as i32;
    let text_end = margin + width;
    let shoulder = text_end + margin;
    let outline = line(&[
        [0, row - half],
        [shoulder, row - half],
        [shoulder + 8, row],
        [shoulder, row + half],
        [0, row + half],
        [0, row - half],
    ]);
    label.bounds = transform_bounds(
        Rect::between(
            [i64::from(margin), i64::from(row - height / 2)],
            [i64::from(text_end), i64::from(row + height / 2)],
        ),
        placement,
        center,
    );
    if placement.orient([1, 0])[0] == 0 {
        label.rotation = Some(-90);
    }
    (outline, label)
}

/// The chevron sits eight units inside the nearest edge, even for a mirrored block.
/// Keep the left, right, top, bottom tie order at corners.
pub(super) fn block_arrow(bounds: Rect, [x, y]: Point, direction: &str) -> [Point; 3] {
    let (_, [dx, dy]) = [
        (x - bounds.min[0], [1, 0]),
        (bounds.max[0] - x, [-1, 0]),
        (y - bounds.min[1], [0, 1]),
        (bounds.max[1] - y, [0, -1]),
    ]
    .into_iter()
    .min_by_key(|&(distance, _)| distance)
    .unwrap();
    let center = [x + 8 * dx, y + 8 * dy];
    let sign = if direction == "output" { -1 } else { 1 };
    [[-3, -4], [3, 0], [-3, 4]]
        .map(|[u, v]| add(center, [sign * (u * dx - v * dy), sign * (u * dy + v * dx)]))
}

pub(super) fn geometry<'a>(
    part: LayoutPart<'a>,
    measurement: Option<&Measurement>,
    connected: impl Fn(&str) -> bool,
) -> (Symbol<'a>, Vec<Label<'a>>) {
    let LayoutPart {
        id,
        kind,
        placement,
        ..
    } = part;
    let center = scene([placement.x.into(), placement.y.into()]);
    let at = |point| transform(placement, center, point);
    let definition = part_definition(kind).expect("validated part");
    let offset = |pin| {
        let index = definition
            .pins
            .iter()
            .position(|name| *name == pin)
            .expect("defined terminal");
        definition.pin_offsets[index].map(|n| n * GRID_PITCH as i32)
    };
    let zero = zero_pin_enabled(part.parameters);
    let theta = theta_output_enabled(part.parameters);
    let mut labels = Vec::new();
    let (mut strokes, output_tips): (_, Vec<(&str, Stroke)>) = if let Some(block) = part.block {
        for pin in &block.pins {
            labels.push(caption(
                id,
                LabelKind::Terminal,
                pin.name.clone(),
                Some(&pin.name),
                at(block_terminal_anchor(block, pin.offset, &pin.name)),
            ));
        }
        let tips = block
            .pins
            .iter()
            .filter(|pin| pin.kind == PinKind::SignalOutput)
            .map(|pin| (pin.name.as_str(), output_tip(pin.offset)))
            .collect();
        (block_strokes(block), tips)
    } else if kind == "label" {
        let text = part.parameters["text"].as_str().expect("validated label");
        let (outline, label) = net_label_tag(id, text, placement, center);
        labels.push(label);
        (vec![outline], Vec::new())
    } else if let Some(sum) = &part.sum {
        (
            sum_strokes(sum),
            vec![("out", output_tip([sum.output_column(), 0]))],
        )
    } else if let Some(count) = part.math_input_count {
        (math_strokes(count), vec![("out", output_tip([1, 0]))])
    } else {
        let output_tips = definition
            .pins
            .iter()
            .zip(definition.pin_offsets)
            .filter(|&(&pin, _)| {
                definition.pin_kind(pin) == PinKind::SignalOutput
                    && (pin != "zero" || zero)
                    && (pin != "theta" || theta)
            })
            .map(|(&pin, &offset)| (pin, output_tip(offset)))
            .collect();
        (strokes(kind, zero), output_tips)
    };
    if theta {
        let [x, y] = offset("theta");
        strokes.push(line(&[[20, 0], [x, y]]));
        labels.push(caption(
            id,
            LabelKind::Terminal,
            "θ".into(),
            Some("theta"),
            at([x, y - 14]),
        ));
    }
    if kind == "carrier" {
        strokes.push(if part.parameters["waveform"].as_f64() == Some(1.0) {
            line(&[[-14, 7], [0, -7], [0, 7], [14, -7], [14, 7]])
        } else {
            line(&[[-14, 7], [-7, -7], [0, 7], [7, -7], [14, 7]])
        });
    }
    // Keep the full symbol footprint for routing and label placement.
    let local = strokes
        .iter()
        .chain(output_tips.iter().map(|(_, tip)| tip))
        .map(local_bounds)
        .reduce(Rect::union)
        .unwrap();
    let bounds = transform_bounds(local, placement, center);
    strokes.extend(
        output_tips
            .into_iter()
            .filter_map(|(pin, tip)| (!connected(pin)).then_some(tip)),
    );

    if kind == "nmos" {
        for (pin, mark, delta) in [
            ("d", "D", [15, -13]),
            ("g", "G", [-2, 17]),
            ("s", "S", [15, 13]),
        ] {
            let [x, y] = offset(pin);
            labels.push(caption(
                id,
                LabelKind::Terminal,
                mark.into(),
                Some(pin),
                at([x + delta[0], y + delta[1]]),
            ));
        }
    }
    if kind == "timedSwitch" {
        for (pin, y) in [("p", -22), ("n", 22)] {
            labels.push(caption(
                id,
                LabelKind::Terminal,
                pin.into(),
                Some(pin),
                at([-11, y]),
            ));
        }
    }
    let transformer_side_leads =
        kind == TRANSFORMER_KIND && placement.rotation.unwrap_or_default() % 180 == 0;
    if kind == TRANSFORMER_KIND {
        for &pin in definition.pins {
            let [x, y] = offset(pin);
            // Leave the outward path of each lead clear in both orientations.
            let anchor = if transformer_side_leads {
                [x.signum() * 19, y.signum() * 43]
            } else {
                [x.signum() * 46, y.signum() * 18]
            };
            labels.push(caption(
                id,
                LabelKind::Terminal,
                pin.into(),
                Some(pin),
                at(anchor),
            ));
        }
    }
    if kind == PHASE_SHIFT_PWM_KIND {
        for (&pin, mark) in definition.pins.iter().zip(["f", "φ", "A", "B", "C", "D"]) {
            let [x, y] = offset(pin);
            labels.push(caption(
                id,
                LabelKind::Terminal,
                mark.into(),
                Some(pin),
                at([x.signum() * 44, y + y.signum() * 13]),
            ));
        }
    }
    if matches!(kind, "atan2" | "divide") {
        let [top, bottom] = if kind == "divide" {
            ["num", "den"]
        } else {
            ["y", "x"]
        };
        for (pin, y) in [(top, -45), (bottom, 45)] {
            labels.push(caption(
                id,
                LabelKind::Terminal,
                pin.into(),
                Some(pin),
                at([-32, y]),
            ));
        }
    }
    if matches!(
        kind,
        "abcToAlphaBeta" | "alphaBetaToAbc" | "alphaBetaToDq" | "dqToAlphaBeta"
    ) {
        for &pin in definition.pins.iter().filter(|&&pin| pin != "zero" || zero) {
            let [x, y] = offset(pin);
            let mark = match pin {
                "alpha" => "α",
                "beta" => "β",
                "theta" => "θ",
                "zero" => "0",
                _ => pin,
            };
            // Keep the upright label clear of the lead axis in every orientation.
            let anchor = if x == 0 {
                [14, y + 12]
            } else {
                [x.signum() * 44, y + if y < 0 { -13 } else { 13 }]
            };
            labels.push(caption(
                id,
                LabelKind::Terminal,
                mark.into(),
                Some(pin),
                at(anchor),
            ));
        }
    }
    let mut current_arrow = None;
    let mark = match kind {
        "inputPort" => Some("I"),
        "outputPort" => Some("O"),
        "pi" => Some("PI"),
        "integrator" => Some("∫"),
        TRANSFER_FUNCTION_KIND => Some("TF"),
        crate::circuit::AC_INJECTION_KIND => Some("+∿"),
        math_block::KIND => Some("f(x)"),
        "sin" => Some("sin"),
        "cos" => Some("cos"),
        "divide" => Some("÷"),
        "atan2" => Some("atan2"),
        "abcToAlphaBeta" | "dqToAlphaBeta" => Some("→αβ"),
        "alphaBetaToAbc" => Some("→abc"),
        "alphaBetaToDq" => Some("→dq"),
        _ => None,
    };
    let mut meter_mark = mark.map(|text| MeterMark {
        at: center,
        text: text.into(),
    });
    if let Some(definition) = part.definition {
        meter_mark = Some(MeterMark {
            at: center,
            text: definition.into(),
        });
    }
    if let Some(measurement) = measurement {
        if measurement.quantity == "current" {
            let from = offset(measurement.from_pin);
            let to = offset(measurement.to_pin.expect("current meter return pin"));
            let tip = to[0] / 3;
            let back = tip - 5 * (to[0] - from[0]).signum();
            current_arrow = Some(Arrow {
                from: at([from[0] / 3, 9]),
                to: at([tip, 9]),
                head: [at([back, 5]), at([back, 13])],
            });
            meter_mark = Some(MeterMark {
                at: at([0, -7]),
                text: "A".into(),
            });
        } else {
            meter_mark = Some(MeterMark {
                at: center,
                text: "V".into(),
            });
            if let Some(to_pin) = measurement.to_pin {
                for (pin, mark) in [(measurement.from_pin, "+"), (to_pin, "−")] {
                    labels.push(caption(
                        id,
                        LabelKind::Polarity,
                        mark.into(),
                        Some(pin),
                        at([-35, offset(pin)[1] / 2]),
                    ));
                }
            }
        }
    }

    let horizontal = (matches!(
        kind,
        "resistor"
            | "variableResistor"
            | "ammeter"
            | "inductor"
            | "currentSensor"
            | TRANSFORMER_KIND
    ) || (measurement.is_none() && CONTROL_SYMBOLS.contains(&kind))
        || kind == SUBCIRCUIT_KIND)
        ^ (placement.rotation.unwrap_or_default() % 180 != 0);
    let id_text = if kind == "ground" { "GND" } else { id };
    let width = 10 * id_text.len() as i64 + 4;
    let value = value_text(&part);
    let (id_pos, value_pos) = if kind == "nmos" {
        let [x, y] = placement.orient([1, 0]);
        let away = if x == 0 { 48 } else { 40 + width / 2 };
        (
            add(center, [i64::from(x) * away, i64::from(y) * away]),
            center,
        )
    } else if horizontal {
        let terminal_gap = if transformer_side_leads { 18 } else { 0 };
        let above = [center[0], bounds.min[1] - 14 - terminal_gap];
        let below = [center[0], bounds.max[1] + 13 + terminal_gap];
        // A signal terminal occupies the top of these two series parts.
        if matches!(kind, "variableResistor" | "currentSensor") {
            (below, above)
        } else {
            (above, below)
        }
    } else {
        let value_width = value
            .as_ref()
            .map_or(0, |value| 8 * value.chars().count() as i64 + 4);
        (
            [bounds.max[0] + 5 + width / 2, center[1] - 11],
            [bounds.max[0] + 5 + value_width / 2, center[1] + 12],
        )
    };
    if kind != "label" && part.show_name {
        labels.push(caption(id, LabelKind::Id, id_text.into(), None, id_pos));
    }
    if let Some(value) = value {
        labels.push(caption(id, LabelKind::Value, value, None, value_pos));
    }

    let bypass_line = part.bypass_pins.map(|pins| pins.map(|pin| at(offset(pin))));
    if let (Some([from, to]), Some(mark)) = (bypass_line, &mut meter_mark) {
        // Keep the upright mark clear of the through line after rotation.
        mark.at = add(mark.at, if from[0] == to[0] { [-9, 0] } else { [0, -8] });
    }
    let symbol = Symbol {
        state: part.state,
        bypass_line,
        id,
        kind,
        center,
        rotation: placement.rotation.unwrap_or_default(),
        mirror: match placement.mirror {
            Some(Mirror::Horizontal) => Some("horizontal"),
            Some(Mirror::Vertical) => Some("vertical"),
            _ => None,
        },
        bounds,
        strokes,
        recordable: definition.recordable(theta),
        always_recorded: definition.always_recorded(),
        duty_update_timing: definition.duty_update_timing,
        choices: definition.choices,
        parameter_units: part
            .parameters
            .keys()
            .filter(|_| kind != SUBCIRCUIT_KIND)
            .filter_map(|key| {
                crate::circuit::parameter_unit(kind, key).map(|unit| (key.as_str(), unit))
            })
            .collect(),
        arrays: definition.arrays.iter().map(|&(key, _)| key).collect(),
        clock: None,
        current_arrow,
        meter_mark,
    };
    (symbol, labels)
}

pub(super) fn place_labels<'a>(
    captions: Vec<Label<'a>>,
    symbols: &[Symbol<'_>],
    pins: &BTreeMap<String, Pin<'_>>,
    reserved: &[Rect],
    obstacles: &mut Vec<Obstacle<'a>>,
    issues: &mut Vec<Issue>,
) -> Vec<Label<'a>> {
    let owners: BTreeMap<_, _> = symbols.iter().map(|symbol| (symbol.id, symbol)).collect();
    let pin_clearance: Vec<_> = pins
        .iter()
        .map(|(id, pin)| {
            let direction = lead_direction(owners[pin.part_id], pin.at);
            // Leave room for a wire to leave a terminal along its lead.
            let end = add(pin.at, direction.map(|n| n / 2));
            let bounds = Rect::between(pin.at, end);
            (
                id,
                Rect::between(add(bounds.min, [-2; 2]), add(bounds.max, [2; 2])),
            )
        })
        .collect();
    captions
        .into_iter()
        .map(|mut label| {
            let owner = owners[label.part_id];
            if owner.kind == "label" {
                // The enclosing tag is already an obstacle, and its text is fixed.
                return label;
            }
            let terminal = label.terminal_id.as_ref().map(|id| &pins[id]);
            let clear_of_obstacles = |bounds: Rect| {
                obstacles
                    .iter()
                    .all(|obstacle| bounds.intersection(obstacle.bounds).is_none())
            };
            let chosen = label_candidates(label.bounds, owner.bounds).find(|&bounds| {
                let near_terminal = terminal.is_none_or(|pin| {
                    if matches!(label.kind, LabelKind::Polarity) {
                        let origin = owner.center;
                        let axis = usize::from(pin.at[1] != origin[1]);
                        let clear_rail = if pin.at[axis] < origin[axis] {
                            bounds.min[axis] > pin.at[axis]
                        } else {
                            bounds.max[axis] < pin.at[axis]
                        };
                        if !clear_rail {
                            return false;
                        }
                    }
                    let center = [0, 1].map(|axis| (bounds.min[axis] + bounds.max[axis]) / 2);
                    let distance =
                        |at: Point| (at[0] - center[0]).abs() + (at[1] - center[1]).abs();
                    pins.values()
                        .filter(|other| other.part_id == pin.part_id)
                        .all(|other| distance(pin.at) <= distance(other.at))
                });
                near_terminal
                    && clear_of_obstacles(bounds)
                    && reserved
                        .iter()
                        .all(|wire| bounds.intersection(*wire).is_none())
                    && pin_clearance
                        .iter()
                        .all(|&(_, pin)| bounds.intersection(pin).is_none())
            });
            if let Some(bounds) = chosen {
                label.bounds = bounds;
            } else if clear_of_obstacles(label.bounds) {
                // Box overlaps are reported by layout(); a blocked lead can
                // also be the only reason no candidate fits.
                for &(id, clearance) in &pin_clearance {
                    if let Some(area) = label.bounds.intersection(clearance) {
                        issues.push(Issue {
                            code: "overlap",
                            targets: [Target::new("label", &label.id), Target::new("pin", id)],
                            area,
                        });
                    }
                }
            }
            obstacles.push(Obstacle {
                target: Target::new("label", &label.id),
                bounds: label.bounds,
                symbol: None,
                terminal_face_is_clear: false,
            });
            label
        })
        .collect()
}

fn label_candidates(preferred: Rect, owner: Rect) -> impl Iterator<Item = Rect> {
    let size = [0, 1].map(|axis| preferred.max[axis] - preferred.min[axis]);
    let edge = move |axis: usize, positive| {
        if positive {
            owner.max[axis]
        } else {
            owner.min[axis] - size[axis]
        }
    };
    let mut sides = [(1, false), (1, true), (0, false), (0, true)];
    sides.sort_by_key(|&(axis, positive)| edge(axis, positive).abs_diff(preferred.min[axis]));
    std::iter::once(preferred).chain([4, 16].into_iter().flat_map(move |gap| {
        sides.into_iter().flat_map(move |(axis, positive)| {
            let tangent = 1 - axis;
            let center = preferred.min[tangent] + size[tangent] / 2;
            [
                center.clamp(owner.min[tangent], owner.max[tangent]),
                owner.min[tangent],
                owner.max[tangent],
            ]
            .into_iter()
            .map(move |along| {
                let mut min = [0; 2];
                min[tangent] = along - size[tangent] / 2;
                min[axis] = edge(axis, positive) + if positive { gap } else { -gap };
                Rect::between(min, add(min, size))
            })
        })
    }))
}
