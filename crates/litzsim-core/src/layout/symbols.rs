use super::{
    Arrow, GRID_PITCH, Issue, Label, LabelKind, LabelMetrics, MeterMark, Obstacle, Pin, Point,
    Rect, Stroke, Symbol, Target, add, lead_direction, scene,
};
use crate::circuit::{
    Block, InputList, LayoutPart, Measurement, Mirror, PartKind, PinKind, Placement, TURNS_RATIO,
    has_value_label, math_block, pin_unit, theta_output_enabled, zero_pin_enabled,
};
use std::collections::BTreeMap;

type LocalPoint = [i32; 2];

fn line(points: &[LocalPoint]) -> Stroke {
    Stroke::Polyline {
        points: points.to_vec(),
        width: None,
    }
}

/// The ∫ of every integrator, crossed by a thin sawtooth when it wraps. The strokes undo
/// the placement, so they stand upright like the text in other blocks.
fn integral(placement: Placement, wraps: bool, bypassed: bool) -> Vec<Stroke> {
    // A vertical through line would hide the stem of the ∫, so it moves to the left of the line.
    let shift = if bypassed && placement.rotation.unwrap_or_default() % 180 != 0 {
        -7.0
    } else {
        0.0
    };
    let [[a, b], [c, d]] = [[1, 0], [0, 1]].map(|axis| placement.orient(axis));
    let curve = |points: [[f64; 2]; 4]| Stroke::Cubic {
        points: points.map(|[x, y]| {
            [[a, b], [c, d]].map(|[m, n]| f64::from(m) * (x + shift) + f64::from(n) * y)
        }),
        round: true,
    };
    let (top, bottom) = ([0.5, -7.5], [-0.5, 7.5]);
    let mut strokes = vec![
        curve([[5.5, -9.5], [4.5, -12.5], [1.0, -12.0], top]),
        curve([top, top, bottom, bottom]),
        curve([bottom, [-1.0, 12.0], [-4.5, 12.5], [-5.5, 9.5]]),
    ];
    if wraps {
        let teeth = [[-13, -2], [-9, -5], [-9, 5], [9, -5], [9, 5], [13, 2]];
        strokes.push(Stroke::Polyline {
            points: teeth.map(|[x, y]| [a * x + b * y, c * x + d * y]).to_vec(),
            width: Some(1),
        });
    }
    strokes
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

// Editor palette order is part of the layout JSON contract.
const PALETTE: &[PartKind] = &[
    PartKind::DutyPwm,
    PartKind::DigitalPwm,
    PartKind::PhaseShiftPwm,
    PartKind::VoltageSensor,
    PartKind::CurrentSensor,
    PartKind::Constant,
    PartKind::Step,
    PartKind::Ramp,
    PartKind::Sum,
    PartKind::Multiply,
    PartKind::AcInjection,
    PartKind::MathFunction,
    PartKind::Sin,
    PartKind::Cos,
    PartKind::Atan2,
    PartKind::AbcToAlphaBeta,
    PartKind::AlphaBetaToAbc,
    PartKind::AlphaBetaToDq,
    PartKind::DqToAlphaBeta,
    PartKind::Gain,
    PartKind::Sampler,
    PartKind::Limiter,
    PartKind::Integrator,
    PartKind::Pi,
    PartKind::TransferFunction,
    PartKind::Carrier,
    PartKind::Comparator,
    PartKind::Not,
    PartKind::TimedSwitch,
];

pub(super) fn library_kinds() -> (Vec<&'static str>, Vec<&'static str>) {
    let mut controls = Vec::new();
    let mut switches = Vec::new();
    for &kind in PALETTE {
        let definition = kind.definition();
        if definition
            .pins
            .iter()
            .any(|pin| definition.pin_kind(pin).is_signal())
        {
            controls.push(kind.as_str());
        } else {
            switches.push(kind.as_str());
        }
    }
    (controls, switches)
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

fn control_block(
    kind: PartKind,
    zero: bool,
    marks: impl IntoIterator<Item = Stroke>,
) -> Vec<Stroke> {
    let definition = kind.definition();
    let leads = definition
        .pins
        .iter()
        .zip(definition.pin_offsets)
        .filter(|&(&pin, _)| pin != "zero" || zero)
        .map(|(_, &offset)| offset);
    let half_width = if kind == PartKind::Atan2 { 24 } else { 20 };
    let mut body = control_outline(leads, definition.pin_offsets.iter().copied(), half_width);
    body.extend(marks);
    body
}

/// A sum or multiply block. `placement` keeps division signs level on a turned block.
fn input_list_strokes(list: &InputList, placement: Placement) -> Vec<Stroke> {
    let pitch = GRID_PITCH as i32;
    let column = list.output_column();
    let radius = column * pitch - if column == 1 { 10 } else { 24 };
    let mut strokes = if list.round {
        vec![Stroke::Circle {
            center: [0, 0],
            radius,
            filled: false,
        }]
    } else if list.product {
        // The outline of the other operation blocks, including the blank slots.
        let height = (list.rows() / 2 * pitch + 10).max(16);
        vec![line(&[
            [-20, -height],
            [20, -height],
            [20, height],
            [-20, height],
            [-20, -height],
        ])]
    } else {
        let top = -(list.rows() / 2) * pitch - 12;
        let bottom = top + (list.rows() - 1) * pitch + 24;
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
    // One × in the middle reads best while every input multiplies.
    let marked = !list.product || list.operators().any(|operator| operator == b'/');
    // A ÷ is taller than the other signs and needs room beside the outline.
    let inset = match (list.product, list.round) {
        (true, _) => 9,
        (false, true) => 8,
        (false, false) => 7,
    };
    for (operator, offset) in list.ports() {
        let tip = offset.map(|value| value * pitch);
        let (edge, mark) = if list.round {
            let [x, y] = tip.map(f64::from);
            let distance = x.hypot(y);
            let at = |r| tip.map(|n| (f64::from(n) / distance * f64::from(r)).round() as i32);
            (at(radius), at(radius - inset))
        } else {
            ([-20, tip[1]], [inset - 20, tip[1]])
        };
        strokes.push(line(&[edge, tip]));
        if marked {
            strokes.extend(operator_strokes(operator, mark, placement));
        }
    }
    strokes.push(line(&[
        [if list.round { radius } else { 20 }, 0],
        [column * pitch, 0],
    ]));
    if !marked {
        strokes.extend(cross([0, 0], 8));
    }
    strokes
}

fn cross([x, y]: LocalPoint, half: i32) -> [Stroke; 2] {
    [
        line(&[[x - half, y - half], [x + half, y + half]]),
        line(&[[x - half, y + half], [x + half, y - half]]),
    ]
}

fn operator_strokes(operator: u8, [x, y]: LocalPoint, placement: Placement) -> Vec<Stroke> {
    let minus = line(&[[x - 4, y], [x + 4, y]]);
    match operator {
        b'+' => vec![minus, line(&[[x, y - 4], [x, y + 4]])],
        b'-' => vec![minus],
        b'*' => cross([x, y], 3).into(),
        _ => {
            // A quarter turn would stand the sign on its end.
            let [dx, dy] = placement.orient([1, 0]).map(i32::abs);
            let dot = |side: i32| Stroke::Circle {
                center: [x + side * dy * 5, y + side * dx * 5],
                radius: 1,
                filled: true,
            };
            vec![
                line(&[[x - 4 * dx, y - 4 * dy], [x + 4 * dx, y + 4 * dy]]),
                dot(-1),
                dot(1),
            ]
        }
    }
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
    let definition = PartKind::IdealTransformer.definition();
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
            points: [[x, y], [bulge, y], [bulge, y + 12], [x, y + 12]].map(|p| p.map(f64::from)),
            round: false,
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

fn strokes(kind: PartKind, zero: bool) -> Vec<Stroke> {
    use PartKind::*;
    match kind {
        Comparator => vec![
            line(&[[-19, -44], [22, 0], [-19, 44], [-19, -44]]),
            line(&[[-32, -32], [-19, -32]]),
            line(&[[-32, 32], [-19, 32]]),
            line(&[[22, 0], [32, 0]]),
            line(&[[-16, -27], [-8, -27]]),
            line(&[[-12, -31], [-12, -23]]),
            line(&[[-16, 27], [-8, 27]]),
        ],
        Resistor => vec![line(&[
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
        VariableResistor => {
            let mut body = strokes(Resistor, false);
            body.push(line(&[[0, -32], [0, -20], [-14, -20], [12, 12]]));
            body.push(line(&[[3, 8], [12, 12], [10, 2]]));
            body
        }
        Inductor => {
            let mut strokes = vec![line(&[[-32, 0], [-24, 0]])];
            strokes.extend([-18, -6, 6, 18].map(|x| Stroke::UpperArc {
                center: [x, 0],
                radii: [6, 9],
            }));
            strokes.push(line(&[[24, 0], [32, 0]]));
            strokes
        }
        IdealTransformer => transformer_strokes(),
        Capacitor | Dc => {
            let bottom = if kind == Dc { 8 } else { 15 };
            vec![
                line(&[[0, -32], [0, -4]]),
                line(&[[-15, -4], [15, -4]]),
                line(&[[-bottom, 4], [bottom, 4]]),
                line(&[[0, 4], [0, 32]]),
            ]
        }
        Ground => vec![
            line(&[[0, -32], [0, -4]]),
            line(&[[-12, -4], [12, -4]]),
            line(&[[-8, 1], [8, 1]]),
            line(&[[-3, 6], [3, 6]]),
        ],
        Diode => {
            let mut strokes = vec![line(&[[0, 32], [0, 10]]), line(&[[0, -10], [0, -32]])];
            strokes.extend(diode(0, 10));
            strokes
        }
        TimedSwitch => vec![
            line(&[[0, -32], [0, -12]]),
            line(&[[0, 32], [0, 12], [12, -7]]),
        ],
        Nmos => {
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
        VoltageSensor | CurrentSensor => {
            let (meter, lead) = if kind == VoltageSensor {
                (Voltmeter, [[20, 0], [32, 0]])
            } else {
                (Ammeter, [[0, -20], [0, -32]])
            };
            let mut body = strokes(meter, false);
            body.push(line(&lead));
            body
        }
        Constant => control_block(kind, zero, [line(&[[-12, 0], [12, 0]])]),
        Step => control_block(kind, zero, [line(&[[-12, 6], [0, 6], [0, -6], [12, -6]])]),
        // No upper flat, so the ramp does not read as the limiter.
        Ramp => control_block(kind, zero, [line(&[[-12, 8], [-6, 8], [10, -8]])]),
        Pwm | DutyPwm => control_block(
            kind,
            zero,
            [line(&[
                [-13, 6],
                [-7, 6],
                [-7, -6],
                [7, -6],
                [7, 6],
                [13, 6],
            ])],
        ),
        // Gate A's pulse beside its output and gate B's complement below.
        DigitalPwm => control_block(
            kind,
            zero,
            [
                line(&[
                    [-12, -26],
                    [-6, -26],
                    [-6, -38],
                    [4, -38],
                    [4, -26],
                    [12, -26],
                ]),
                line(&[[-12, 26], [-8, 26], [-8, 38], [6, 38], [6, 26], [12, 26]]),
            ],
        ),
        PhaseShiftPwm => control_block(
            kind,
            zero,
            [
                line(&[[-13, -6], [-8, -6], [-8, -16], [4, -16], [4, -6], [13, -6]]),
                line(&[[-13, 16], [-4, 16], [-4, 6], [8, 6], [8, 16], [13, 16]]),
            ],
        ),
        Sampler => control_block(
            kind,
            zero,
            [line(&[
                [-12, 8],
                [-5, 8],
                [-5, 0],
                [3, 0],
                [3, -8],
                [12, -8],
            ])],
        ),
        Gain => vec![
            line(&[[-22, -22], [22, 0], [-22, 22], [-22, -22]]),
            line(&[[-32, 0], [-22, 0]]),
            line(&[[22, 0], [32, 0]]),
        ],
        Limiter => control_block(kind, zero, [line(&[[-12, 7], [-6, 7], [6, -7], [12, -7]])]),
        // A logic buffer with the inversion bubble at its output.
        Not => control_block(
            kind,
            zero,
            [
                line(&[[-11, -9], [4, 0], [-11, 9], [-11, -9]]),
                Stroke::Circle {
                    center: [8, 0],
                    radius: 4,
                    filled: false,
                },
            ],
        ),
        Carrier | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
        | DqToAlphaBeta | Integrator | Pi | MathFunction | TransferFunction | AcInjection | Sin
        | Cos => control_block(kind, zero, []),
        Ammeter => vec![
            Stroke::Circle {
                center: [0, 0],
                radius: 20,
                filled: false,
            },
            line(&[[-32, 0], [-20, 0]]),
            line(&[[20, 0], [32, 0]]),
        ],
        VoltageProbe => vec![
            Stroke::Circle {
                center: [0, 0],
                radius: 12,
                filled: false,
            },
            line(&[[0, 12], [0, 32]]),
            line(&[[-4, 24], [0, 30], [4, 24]]),
        ],
        SignalVoltage | SignalCurrent => {
            let mut strokes = vec![
                line(&[[0, -20], [20, 0], [0, 20], [-20, 0], [0, -20]]),
                line(&[[0, -32], [0, -20]]),
                line(&[[0, 20], [0, 32]]),
                line(&[[-32, 0], [-20, 0]]),
            ];
            if kind == SignalVoltage {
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
        Port => vec![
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
        InputPort => vec![
            line(&[[-14, -8], [4, -8], [12, 0], [4, 8], [-14, 8], [-14, -8]]),
            line(&[[12, 0], [32, 0]]),
        ],
        OutputPort => vec![
            line(&[[-12, -8], [6, -8], [14, 0], [6, 8], [-12, 8], [-12, -8]]),
            line(&[[-32, 0], [-12, 0]]),
        ],
        Voltmeter | Sine => {
            let mut strokes = vec![
                Stroke::Circle {
                    center: [0, 0],
                    radius: 20,
                    filled: false,
                },
                line(&[[0, -32], [0, -20]]),
                line(&[[0, 20], [0, 32]]),
            ];
            if kind == Sine {
                strokes.extend([
                    Stroke::Cubic {
                        points: [[-14.0, 0.0], [-10.0, -15.0], [-5.0, -15.0], [0.0, 0.0]],
                        round: false,
                    },
                    Stroke::Cubic {
                        points: [[0.0, 0.0], [5.0, 15.0], [10.0, 15.0], [14.0, 0.0]],
                        round: false,
                    },
                ]);
            }
            strokes
        }
        Label | Subcircuit => unreachable!("label and block geometry handled separately"),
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
        Stroke::Polyline {
            points: vertices, ..
        } => points(vertices),
        Stroke::FilledTriangle { points: vertices } => points(vertices),
        Stroke::Cubic {
            points: vertices, ..
        } => points(&vertices.map(|p| p.map(|n| n.floor() as i32)))
            .union(points(&vertices.map(|p| p.map(|n| n.ceil() as i32)))),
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
    kind: PartKind,
    placement: Placement,
    input_list: Option<&InputList>,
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
        input_list.map_or_else(
            || strokes(kind, zero),
            |list| input_list_strokes(list, placement),
        )
    };
    strokes
        .into_iter()
        .chain(input_list.map(|list| output_tip([list.output_column(), 0])))
        .chain(math_input_count.map(|_| output_tip([1, 0])))
        .map(move |stroke| transform_bounds(local_bounds(&stroke), placement, center))
}

/// Drops a decimal fraction's trailing zeros, keeping an integer's.
fn trim_fraction(text: String) -> String {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// A value rounded to four significant digits, as the decimal digits of
/// `mantissa × 10^exponent` with `1 ≤ |mantissa| < 10`.
fn significant(value: f64) -> (f64, i32) {
    let scientific = format!("{value:.3e}");
    let (mantissa, exponent) = scientific.split_once('e').expect("scientific notation");
    (
        mantissa.parse().expect("mantissa"),
        exponent.parse().expect("exponent"),
    )
}

/// Every number on a drawing label: four significant digits, decimal from
/// 0.001 to below 10000 and scientific outside it.
pub(super) fn format_number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let (mantissa, exponent) = significant(value);
    // The unrounded size picks the notation, so 9999.9 reads 10000.
    if (0.001..10000.0).contains(&value.abs()) {
        let decimals = usize::try_from(3 - exponent).unwrap_or(0);
        trim_fraction(format!("{value:.decimals$}"))
    } else {
        format!("{}e{exponent}", trim_fraction(format!("{mantissa:.3}")))
    }
}

/// A value with a unit and an SI prefix from p to G, keeping four significant digits.
pub(super) fn format_quantity(value: f64, unit: &str) -> String {
    if value == 0.0 {
        return format!("0 {unit}");
    }
    let (mantissa, exponent) = significant(value);
    let group = exponent.div_euclid(3);
    let Some(prefix) = usize::try_from(group + 4)
        .ok()
        .and_then(|index| ["p", "n", "µ", "m", "", "k", "M", "G"].get(index))
    else {
        return format!("{} {unit}", format_number(value));
    };
    let shift = exponent - 3 * group;
    let number = mantissa * 10f64.powi(shift);
    let decimals = usize::try_from(3 - shift).expect("shift below three");
    format!(
        "{} {prefix}{unit}",
        trim_fraction(format!("{number:.decimals$}"))
    )
}

/// A polynomial in `s` from descending coefficients, without zero terms,
/// parenthesized when it has more than one term.
fn polynomial_text(coefficients: &[f64]) -> String {
    let order = coefficients.len().saturating_sub(1);
    let terms: Vec<String> = coefficients
        .iter()
        .enumerate()
        .filter(|(_, coefficient)| **coefficient != 0.0)
        .map(|(index, &coefficient)| {
            let power = order - index;
            let variable = match power {
                0 => String::new(),
                1 => "s".into(),
                _ => format!("s^{power}"),
            };
            match (coefficient, power) {
                (_, 0) => format_number(coefficient),
                (1.0, _) => variable,
                (-1.0, _) => format!("-{variable}"),
                _ => format!("{}·{variable}", format_number(coefficient)),
            }
        })
        .collect();
    match terms.len() {
        0 => "0".into(),
        1 => terms.join(""),
        _ => format!("({})", terms.join("+").replace("+-", "-")),
    }
}

/// The parameters that tell same-kind parts apart, or None when the part has
/// no such value, shows only a default or would need more than one short line.
fn value_text(part: &LayoutPart<'_>) -> Option<String> {
    use PartKind::*;
    if !has_value_label(part.kind) {
        return None;
    }
    const MAX_FORMULA_CHARS: usize = 24;
    let parameters = part.parameters;
    let number = |key: &str| parameters.get(key).and_then(serde_json::Value::as_f64);
    let quantity = |key: &str, unit: &str| Some(format_quantity(number(key)?, unit));
    let range = || {
        // An unlimited side is already text.
        let limit = |key: &str| {
            let text = parameters.get(key).and_then(serde_json::Value::as_str);
            text.map(str::to_owned)
                .or_else(|| number(key).map(format_number))
        };
        Some(format!("[{}, {}]", limit("min")?, limit("max")?))
    };
    let (key, unit, scale) = match part.kind {
        MathFunction => {
            let source = parameters["expression"].as_str()?.trim();
            return (source.chars().count() <= MAX_FORMULA_CHARS).then(|| source.to_owned());
        }
        Constant => return number("value").map(format_number),
        Gain => return number("gain").map(format_number),
        VoltageSensor | CurrentSensor | SignalVoltage | SignalCurrent => {
            return number("gain")
                .filter(|gain| *gain != 1.0)
                .map(format_number);
        }
        IdealTransformer => {
            return number(TURNS_RATIO).map(|ratio| format!("{}:1", format_number(ratio)));
        }
        Limiter => return range(),
        // The controller as Kp + Ki/s, narrow enough to keep the output lead clear.
        Pi => {
            let text = format!(
                "{}+{}/s",
                format_number(number("kp")?),
                format_number(number("ki")?)
            );
            return Some(text.replace("+-", "-"));
        }
        Step => {
            return Some(format!(
                "{}→{} @{}",
                format_number(number("before")?),
                format_number(number("after")?),
                format_quantity(number("stepTime_s")?, "s")
            ));
        }
        Ramp => return Some(format!("{}/s", format_number(number("slope_per_s")?))),
        Carrier => {
            let frequency = quantity("frequency_Hz", "Hz")?;
            return Some(match number("phase_deg") {
                Some(phase) if phase != 0.0 => format!("{frequency} {}°", format_number(phase)),
                _ => frequency,
            });
        }
        PhaseShiftPwm => {
            return Some(format!(
                "{}–{}",
                quantity("minFrequency_Hz", "Hz")?,
                quantity("maxFrequency_Hz", "Hz")?
            ));
        }
        Sampler => {
            let soc = parameters.get("soc")?;
            let pwm = soc["pwm"].as_str();
            return match soc["mode"].as_str()? {
                "fixed" => {
                    let frequency = format_quantity(soc["frequency_Hz"].as_f64()?, "Hz");
                    Some(match soc["phase_deg"].as_f64() {
                        Some(phase) if phase != 0.0 => {
                            format!("{frequency} {}°", format_number(phase))
                        }
                        _ => frequency,
                    })
                }
                "pwm" => Some(format!(
                    "{} @{}",
                    pwm?,
                    format_number(soc["position"].as_f64()?)
                )),
                "onCenter" => Some(format!("{} on-center", pwm?)),
                "offCenter" => Some(format!("{} off-center", pwm?)),
                "pwmSoc" => Some(format!("{} SOC", pwm?)),
                _ => None,
            };
        }
        TransferFunction => {
            let coefficients = |key: &str| -> Option<Vec<f64>> {
                parameters
                    .get(key)?
                    .as_array()?
                    .iter()
                    .map(serde_json::Value::as_f64)
                    .collect()
            };
            let text = format!(
                "{}/{}",
                polynomial_text(&coefficients("numerator")?),
                polynomial_text(&coefficients("denominator")?)
            );
            return (text.chars().count() <= MAX_FORMULA_CHARS).then_some(text);
        }
        Diode => {
            let texts: Vec<String> = [("forwardVoltage_V", "V"), ("onResistance_ohm", "Ω")]
                .into_iter()
                .filter(|(key, _)| number(key).is_some_and(|value| value != 0.0))
                .filter_map(|(key, unit)| quantity(key, unit))
                .collect();
            return (!texts.is_empty()).then(|| texts.join(" "));
        }
        Nmos => {
            return number("onResistance_ohm")
                .filter(|resistance| *resistance != 0.0)
                .map(|resistance| format_quantity(resistance, "Ω"));
        }
        Resistor => ("resistance_ohm", "Ω", 1.0),
        Inductor => ("inductance_H", "H", 1.0),
        Capacitor => ("capacitance_F", "F", 1.0),
        Dc => ("voltage_V", "V", 1.0),
        Sine => ("amplitude_V", "V RMS", std::f64::consts::FRAC_1_SQRT_2),
        Pwm | DutyPwm | DigitalPwm => ("frequency_Hz", "Hz", 1.0),
        TimedSwitch => ("switchTime_s", "s", 1.0),
        // has_value_label lists the parts without a value label.
        _ => return None,
    };
    Some(format_quantity(number(key)? * scale, unit))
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
    use PartKind::*;
    let LayoutPart {
        id,
        kind,
        placement,
        ..
    } = part;
    let center = scene([placement.x.into(), placement.y.into()]);
    let at = |point| transform(placement, center, point);
    let definition = kind.definition();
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
    } else if kind == Label {
        let text = part.parameters["text"].as_str().expect("validated label");
        let (outline, label) = net_label_tag(id, text, placement, center);
        labels.push(label);
        (vec![outline], Vec::new())
    } else if let Some(list) = &part.input_list {
        (
            input_list_strokes(list, placement),
            vec![("out", output_tip([list.output_column(), 0]))],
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
    if kind == Carrier {
        strokes.push(if part.parameters["waveform"].as_f64() == Some(1.0) {
            line(&[[-14, 7], [0, -7], [0, 7], [14, -7], [14, 7]])
        } else {
            line(&[[-14, 7], [-7, -7], [0, 7], [7, -7], [14, 7]])
        });
    }
    if kind == Integrator {
        strokes.extend(integral(
            placement,
            part.parameters["limitMode"] == "wrap",
            part.bypass_pins.is_some(),
        ));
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

    if kind == Nmos {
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
    if kind == TimedSwitch {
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
        kind == IdealTransformer && placement.rotation.unwrap_or_default() % 180 == 0;
    if kind == IdealTransformer {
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
    if kind == PhaseShiftPwm {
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
    if kind == Atan2 {
        for (pin, y) in [("y", -45), ("x", 45)] {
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
        AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta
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
    if matches!(kind, Sin | Cos) {
        // The angle unit beside the input: below a horizontal lead and left of a
        // vertical one, across from the part name in every orientation.
        let tip = at(offset("in"));
        let [dx, dy] = [0, 1].map(|axis| (tip[axis] - center[axis]).signum());
        let anchor = if dy == 0 {
            [dx * 34, 13]
        } else {
            [-18, dy * 33]
        };
        labels.push(caption(
            id,
            LabelKind::Terminal,
            pin_unit(kind, "in").expect("angle unit").into(),
            Some("in"),
            add(center, anchor),
        ));
    }
    let mut current_arrow = None;
    let mark = match kind {
        InputPort => Some("I"),
        OutputPort => Some("O"),
        Pi => Some("PI"),
        Gain => Some("K"),
        TransferFunction => Some("TF"),
        AcInjection => Some("+∿"),
        MathFunction => Some("f(x)"),
        Sin => Some("sin"),
        Cos => Some("cos"),
        Atan2 => Some("atan2"),
        AbcToAlphaBeta | DqToAlphaBeta => Some("→αβ"),
        AlphaBetaToAbc => Some("→abc"),
        AlphaBetaToDq => Some("→dq"),
        Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor | Inductor
        | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch | Pwm | DutyPwm
        | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | Voltmeter | Ammeter
        | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp
        | Integrator | Multiply | Sum | Sampler | Limiter | Not | Port | Subcircuit => None,
    };
    let mut meter_mark = mark.map(|text| MeterMark {
        at: if kind == Gain { at([-8, 0]) } else { center },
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

    let horizontal_at_zero = match kind {
        Resistor | VariableResistor | Inductor | IdealTransformer | Ammeter | CurrentSensor
        | Subcircuit => true,
        // A disabled voltage sensor loses its measurement and uses the block label position.
        Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | VoltageSensor
        | Constant | Step | Ramp | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc
        | AlphaBetaToDq | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi
        | MathFunction | TransferFunction | AcInjection | Not | Sin | Cos => measurement.is_none(),
        Dc | Sine | SignalVoltage | SignalCurrent | Capacitor | Ground | Diode | Nmos
        | TimedSwitch | Voltmeter | VoltageProbe | Label | Port | InputPort | OutputPort => false,
    };
    let horizontal = horizontal_at_zero ^ (placement.rotation.unwrap_or_default() % 180 != 0);
    let id_text = if kind == Ground { "GND" } else { id };
    let width = 10 * id_text.len() as i64 + 4;
    // A hidden value frees its place, as if the part had no value.
    let value = part.show_value.then(|| value_text(&part)).flatten();
    let (id_pos, value_pos) = if kind == Nmos {
        let [x, y] = placement.orient([1, 0]);
        let (x, y) = (i64::from(x), i64::from(y));
        let value_width = value
            .as_ref()
            .map_or(0, |value| 8 * value.chars().count() as i64 + 4);
        if x == 0 {
            // The value stacks beyond the name on the side away from the gate.
            (add(center, [0, y * 48]), add(center, [0, y * 68]))
        } else if value.is_some() {
            (
                add(center, [x * (40 + width / 2), -11]),
                add(center, [x * (40 + value_width / 2), 12]),
            )
        } else {
            (add(center, [x * (40 + width / 2), 0]), center)
        }
    } else if horizontal {
        let terminal_gap = if transformer_side_leads { 18 } else { 0 };
        let above = [center[0], bounds.min[1] - 14 - terminal_gap];
        let below = [center[0], bounds.max[1] + 13 + terminal_gap];
        // A signal terminal occupies the top of these two series parts.
        if matches!(kind, VariableResistor | CurrentSensor) {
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
    if kind != Label && part.show_name {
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
        value_label: has_value_label(kind),
        always_recorded: definition.always_recorded(),
        duty_update_timing: definition.duty_update_timing,
        choices: definition.choices,
        parameter_units: part
            .parameters
            .keys()
            .filter(|_| kind != Subcircuit)
            .filter_map(|key| {
                crate::circuit::parameter_unit(kind, key).map(|unit| (key.as_str(), unit))
            })
            .collect(),
        arrays: definition.arrays.iter().map(|&(key, _)| key).collect(),
        clock: None,
        clock_inputs: Vec::new(),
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
            if owner.kind == PartKind::Label {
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
