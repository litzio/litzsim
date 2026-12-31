use super::{
    Arrow, GRID_PITCH, Issue, Label, LabelAlign, LabelKind, LabelMetrics, MeterMark, Obstacle, Pin,
    Point, Rect, Stroke, Symbol, Target, add, lead_direction, scene, text,
};
use crate::circuit::{
    Block, InputList, LayoutPart, Measurement, Mirror, PartKind, PinKind, Placement, TURNS_RATIO,
    has_value_label, math_block, phase_shift, pin_unit, theta_output_enabled, zero_pin_enabled,
};
use std::collections::BTreeMap;

type LocalPoint = [i32; 2];

fn line(points: &[LocalPoint]) -> Stroke {
    Stroke::Polyline {
        points: points.to_vec(),
        width: None,
        tint: false,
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
            tint: false,
        });
    }
    strokes
}

/// Local points of a glyph that stays upright on the sheet: `points` are sheet offsets
/// from the local point `center`, and the result undoes the placement.
fn upright(placement: Placement, center: LocalPoint, points: &[LocalPoint]) -> Vec<LocalPoint> {
    let [[a, b], [c, d]] = [[1, 0], [0, 1]].map(|axis| placement.orient(axis));
    points
        .iter()
        .map(|[x, y]| [center[0] + a * x + b * y, center[1] + c * x + d * y])
        .collect()
}

/// A filled arrowhead on a lead, flying from `from` and drawn up to `target`.
/// The outline is two units wide, so the drawn head is 7 long and 7 wide. It ends
/// short of the circle that marks an open terminal at the tip of a 12-unit lead.
fn arrowhead(target: LocalPoint, from: LocalPoint) -> Stroke {
    let [dx, dy] = [target[0] - from[0], target[1] - from[1]].map(f64::from);
    let length = dx.hypot(dy);
    let (ux, uy) = (dx / length, dy / length);
    let at = |along: f64, across: f64| {
        [
            (f64::from(target[0]) - ux * along - uy * across).round() as i32,
            (f64::from(target[1]) - uy * along + ux * across).round() as i32,
        ]
    };
    Stroke::FilledTriangle {
        points: [at(6.0, 2.0), at(2.0, 0.0), at(6.0, -2.0)],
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
    PartKind::LowPassFilter,
    PartKind::NotchFilter,
    PartKind::PrController,
    PartKind::Type2,
    PartKind::LeadLag,
    PartKind::Carrier,
    PartKind::Comparator,
    PartKind::Not,
    PartKind::And,
    PartKind::Or,
    PartKind::Xor,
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
    let half_text = (label_width(LabelKind::Terminal, name) / 2) as i32;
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

/// Half the width of a phase-shift PWM. The two letters of a further phase need
/// the width that atan2 has for its name.
fn phase_shift_half_width(legs: usize) -> i32 {
    if legs > 2 { 22 } else { 20 }
}

/// The body of a phase-shift PWM. It keeps the top it has with two legs and
/// reaches down to the last gate row.
fn phase_shift_strokes(legs: usize) -> Vec<Stroke> {
    let pitch = GRID_PITCH as i32;
    let half = phase_shift_half_width(legs);
    let [top, bottom] = [-2 * pitch - 10, phase_shift::last_row(legs) * pitch + 10];
    let mut body = vec![line(&[
        [-half, top],
        [half, top],
        [half, bottom],
        [-half, bottom],
        [-half, top],
    ])];
    body.extend(
        phase_shift::pins(legs)
            .map(|(_, [x, y], _)| line(&[[x * half, y * pitch], [x * pitch, y * pitch]])),
    );
    body
}

/// A block whose `inputCount` sets the number of its inputs.
fn counted_strokes(kind: PartKind, count: usize) -> Vec<Stroke> {
    match kind {
        PartKind::MathFunction => math_strokes(count),
        PartKind::And | PartKind::Or | PartKind::Xor => logic_strokes(kind, count),
        _ => unreachable!("only counted blocks have an input count"),
    }
}

/// The distinctive shape of an AND, OR or XOR gate in the place and size of a
/// comparator. The gate keeps its size; inputs beyond its back meet a line that
/// extends it.
fn logic_strokes(kind: PartKind, count: usize) -> Vec<Stroke> {
    const BACK: i32 = -20;
    const TIP: i32 = 52;
    const HALF: i32 = 40;
    // How deep the back of an OR or XOR gate curves in.
    const DEPTH: f64 = 12.0;
    let [left, tip, half] = [BACK, TIP, HALF].map(f64::from);
    let curve = |points| Stroke::Cubic {
        points,
        round: false,
    };
    let back = |x: f64| {
        let bend = x + DEPTH / 0.75;
        curve([
            [x, -half],
            [bend, -half / 3.0],
            [bend, half / 3.0],
            [x, half],
        ])
    };
    let mut strokes = Vec::new();
    if kind == PartKind::And {
        // The front is a half circle around `center`.
        let center = TIP - HALF;
        strokes.push(line(&[
            [center, -HALF],
            [BACK, -HALF],
            [BACK, HALF],
            [center, HALF],
        ]));
        let reach = half * 4.0 / 3.0 * (std::f64::consts::SQRT_2 - 1.0);
        let center = f64::from(center);
        strokes.extend([-1.0, 1.0].map(|side| {
            curve([
                [center, side * half],
                [center + reach, side * half],
                [tip, side * reach],
                [tip, 0.0],
            ])
        }));
    } else {
        // The second back of an XOR gate stands before the gate, on the leads.
        let start = if kind == PartKind::Xor {
            strokes.push(back(left));
            left + 9.0
        } else {
            left
        };
        strokes.push(back(start));
        strokes.extend(
            [-half, half].map(|y| curve([[start, y], [14.0, y], [37.0, y * 0.6], [tip, 0.0]])),
        );
    }
    let pitch = GRID_PITCH as i32;
    let reach = math_block::input_offsets(count)
        .map(|[_, y]| y.abs() * pitch)
        .max()
        .unwrap_or_default();
    if reach > HALF {
        // The outer inputs keep the margin that the upper and lower ones have on the gate.
        let end = reach + HALF - pitch;
        strokes.extend([-1, 1].map(|side| line(&[[BACK, side * HALF], [BACK, side * end]])));
    }
    strokes.extend(math_block::input_offsets(count).map(|[x, y]| {
        let tip = [x * pitch, y * pitch];
        let inset = if kind == PartKind::And || tip[1].abs() > HALF {
            0.0
        } else {
            DEPTH * (1.0 - (f64::from(tip[1]) / half).powi(2))
        };
        line(&[[BACK + inset.round() as i32, tip[1]], tip])
    }));
    let [column, _] = kind.definition().output_offset();
    strokes.push(line(&[[TIP, 0], [column * pitch, 0]]));
    strokes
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
    let half_width = if kind == PartKind::Atan2 { 22 } else { 20 };
    let mut body = control_outline(leads, definition.pin_offsets.iter().copied(), half_width);
    body.extend(marks);
    body
}

/// A sum or multiply block. `placement` keeps minus and division signs level.
fn input_list_strokes(list: &InputList, placement: Placement) -> Vec<Stroke> {
    let pitch = GRID_PITCH as i32;
    let column = list.output_column();
    // The circle of the sources and meters, on the 12-unit lead of every block.
    let radius = column * pitch - if column == 1 { 12 } else { 24 };
    let mut strokes = if list.round {
        vec![Stroke::Circle {
            center: [0, 0],
            radius,
            filled: false,
        }]
    } else {
        // The outline of the other operation blocks, including the blank slots.
        let height = (list.rows() / 2 * pitch + 10).max(16);
        let mut body = vec![line(&[
            [-20, -height],
            [20, -height],
            [20, height],
            [-20, height],
            [-20, -height],
        ])];
        if !list.product {
            // The Σ stands upright in the middle of the body, clear of the signs.
            let sigma = [[6, -8], [-6, -8], [1, 0], [-6, 8], [6, 8]];
            body.push(line(&upright(placement, [6, 0], &sigma)));
        }
        body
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
    // A quarter turn would stand a − or a ÷ on its end.
    let [dx, dy] = placement.orient([1, 0]).map(i32::abs);
    let minus = line(&[[x - 4 * dx, y - 4 * dy], [x + 4 * dx, y + 4 * dy]]);
    match operator {
        b'+' => vec![
            minus,
            line(&[[x - 4 * dy, y - 4 * dx], [x + 4 * dy, y + 4 * dx]]),
        ],
        b'-' => vec![minus],
        b'*' => cross([x, y], 3).into(),
        _ => {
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
            line(&[[-20, -40], [52, 0], [-20, 40], [-20, -40]]),
            line(&[[-32, -32], [-20, -32]]),
            line(&[[-32, 32], [-20, 32]]),
            line(&[[52, 0], [64, 0]]),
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
            // The control input ends in the arrowhead of every signal input,
            // stopping short of the zigzag like a wiper.
            body.push(line(&[[0, -32], [0, -21]]));
            body.push(arrowhead([0, -13], [0, -32]));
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
            // Keep the old 40 by 40 envelope. The open head on the output
            // lead turns with the body, unlike the upright measurement letter.
            let mut body = vec![line(&[
                [-20, -20],
                [20, -20],
                [20, 20],
                [-20, 20],
                [-20, -20],
            ])];
            if kind == VoltageSensor {
                body.extend([
                    line(&[[0, -32], [0, -20]]),
                    line(&[[0, 20], [0, 32]]),
                    line(&[[20, 0], [32, 0]]),
                    line(&[[23, -4], [28, 0], [23, 4]]),
                ]);
            } else {
                body.extend([
                    line(&[[-32, 0], [-20, 0]]),
                    line(&[[20, 0], [32, 0]]),
                    line(&[[0, -20], [0, -32]]),
                    line(&[[-4, -23], [0, -28], [4, -23]]),
                ]);
            }
            body
        }
        Constant => control_block(kind, zero, [line(&[[-12, 0], [12, 0]])]),
        Step => control_block(kind, zero, [line(&[[-12, 6], [0, 6], [0, -6], [12, -6]])]),
        // No upper flat, so the ramp does not read as the limiter.
        Ramp => control_block(kind, zero, [line(&[[-12, 8], [-6, 8], [10, -8]])]),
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
        // As wide as every block, on the same 12-unit leads.
        Gain => vec![
            line(&[[-20, -22], [20, 0], [-20, 22], [-20, -22]]),
            line(&[[-32, 0], [-20, 0]]),
            line(&[[20, 0], [32, 0]]),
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
        Carrier | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Multiply | Atan2 | Sum
        | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta | Integrator | Pi
        | MathFunction | TransferFunction | LowPassFilter | NotchFilter | PrController | Type2
        | LeadLag | AcInjection | Sin | Cos => control_block(kind, zero, []),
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
            if kind == SignalCurrent {
                strokes.extend([
                    line(&[[0, -10], [0, 10]]),
                    Stroke::FilledTriangle {
                        points: [[-5, 3], [5, 3], [0, 11]],
                    },
                ]);
            }
            strokes
        }
        DcCurrent | Voltmeter | Sine => {
            let mut strokes = vec![
                Stroke::Circle {
                    center: [0, 0],
                    radius: 20,
                    filled: false,
                },
                line(&[[0, -32], [0, -20]]),
                line(&[[0, 20], [0, 32]]),
            ];
            if kind == DcCurrent {
                strokes.extend([
                    line(&[[0, -10], [0, 10]]),
                    Stroke::FilledTriangle {
                        points: [[-5, 3], [5, 3], [0, 11]],
                    },
                ]);
            }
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
        And | Or | Xor => counted_strokes(kind, 2),
        Label | Port | InputPort | OutputPort | Subcircuit => {
            unreachable!("tag and block geometry handled separately")
        }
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

/// `rows` is the input count of a math or logic block, or the legs of a phase-shift PWM.
pub(super) fn ink_bounds(
    kind: PartKind,
    placement: Placement,
    input_list: Option<&InputList>,
    rows: Option<usize>,
    tag_text: Option<&str>,
    zero: bool,
    block: Option<&Block>,
) -> impl Iterator<Item = Rect> {
    let center = scene([placement.x.into(), placement.y.into()]);
    let strokes = if let Some(block) = block {
        block_strokes(block)
    } else if let Some(text) = tag_text {
        if kind == PartKind::Label {
            vec![net_label_tag("", text, placement, center).0]
        } else {
            port_tag(text, kind, placement, center).0
        }
    } else if let Some(rows) = rows {
        if kind == PartKind::PhaseShiftPwm {
            phase_shift_strokes(rows)
        } else {
            counted_strokes(kind, rows)
        }
    } else {
        input_list.map_or_else(
            || strokes(kind, zero),
            |list| input_list_strokes(list, placement),
        )
    };
    strokes
        .into_iter()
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
        LowPassFilter | NotchFilter | PrController => {
            let hz = quantity("frequency_Hz", "Hz")?;
            return Some(if part.kind == LowPassFilter && number("order")? == 2. {
                format!("2nd · {hz}")
            } else {
                hz
            });
        }
        Type2 | LeadLag => {
            return Some(format!(
                "{} / {}",
                quantity("zeroFrequency_Hz", "Hz")?,
                quantity("poleFrequency_Hz", "Hz")?
            ));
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
        DcCurrent => ("current_A", "A", 1.0),
        Dc => ("voltage_V", "V", 1.0),
        Sine => ("amplitude_V", "V RMS", std::f64::consts::FRAC_1_SQRT_2),
        Pwm | DutyPwm | DigitalPwm => ("frequency_Hz", "Hz", 1.0),
        TimedSwitch => ("switchTime_s", "s", 1.0),
        // has_value_label lists the parts without a value label.
        _ => return None,
    };
    Some(format_quantity(number(key)? * scale, unit))
}

/// The letters of each kind of label (docs/layout.md).
fn label_metrics(kind: LabelKind) -> LabelMetrics {
    let (line_height, font_size, font_weight) = match kind {
        LabelKind::Id => (18, 16, 600),
        LabelKind::Value | LabelKind::Terminal => (15, 14, 400),
        LabelKind::Polarity => (22, 20, 700),
    };
    LabelMetrics {
        line_height,
        font_size,
        font_weight,
        padding: 2,
    }
}

/// The box width of a label: the width of its glyphs and the padding on both sides. The glyphs
/// round up to an even number of units, so a box centered on a whole coordinate keeps whole edges.
fn label_width(kind: LabelKind, text: &str) -> i64 {
    let metrics = label_metrics(kind);
    let glyphs = text::width(text, metrics.font_size, metrics.font_weight);
    2 * (glyphs / 2.0).ceil() as i64 + 2 * metrics.padding
}

/// The room a subcircuit block keeps beside a terminal for its name.
pub(crate) fn terminal_name_room(name: &str) -> i64 {
    label_width(LabelKind::Terminal, name) + 8
}

fn caption<'a>(
    part_id: &'a str,
    kind: LabelKind,
    text: String,
    pin: Option<&str>,
    anchor: Point,
) -> Label<'a> {
    let role = match kind {
        LabelKind::Id => "id",
        LabelKind::Value => "value",
        LabelKind::Terminal => "terminal",
        LabelKind::Polarity => "polarity",
    };
    let metrics = label_metrics(kind);
    let width = label_width(kind, &text);
    let height = metrics.line_height + 2 * metrics.padding;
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
        align: None,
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

/// A subcircuit connector with its name inside, in the letters of a net label. The body
/// grows away from the terminal and is tinted, which tells it from a net label: a pentagon
/// pointing along the signal for an input or output and a hexagon for an electrical port.
fn port_tag<'a>(
    id: &'a str,
    kind: PartKind,
    placement: Placement,
    center: Point,
) -> (Vec<Stroke>, Label<'a>) {
    let mut label = caption(id, LabelKind::Id, id.into(), None, [0, 0]);
    let width = (label.bounds.max[0] - label.bounds.min[0]) as i32;
    let height = (label.bounds.max[1] - label.bounds.min[1]) as i32;
    let margin = 4;
    // Lower than a net label, so ports on neighboring grid rows stay apart.
    let half = 13;
    let pitch = GRID_PITCH as i32;
    // Along the body from the end nearest the terminal, 12 units from it like a block.
    let toward = if kind == PartKind::OutputPort { -1 } else { 1 };
    let x = |along: i32| toward * (pitch - 12 - along);
    let pointed_near = kind != PartKind::OutputPort;
    let pointed_far = kind != PartKind::InputPort;
    let near = if pointed_near { 8 } else { 0 };
    let text_start = near + margin;
    let text_end = text_start + width;
    let far = text_end + margin;
    let mut outline = Vec::new();
    if pointed_near {
        outline.push([x(0), 0]);
    }
    outline.extend([[x(near), -half], [x(far), -half]]);
    if pointed_far {
        outline.push([x(far + 8), 0]);
    }
    outline.extend([[x(far), half], [x(near), half]]);
    outline.push(outline[0]);
    label.bounds = transform_bounds(
        Rect::between(
            [i64::from(x(text_start)), i64::from(-height / 2)],
            [i64::from(x(text_end)), i64::from(height / 2)],
        ),
        placement,
        center,
    );
    if placement.orient([1, 0])[0] == 0 {
        label.rotation = Some(-90);
    }
    let body = Stroke::Polyline {
        points: outline,
        width: None,
        tint: true,
    };
    (vec![body, line(&[[x(0), 0], [toward * pitch, 0]])], label)
}

pub(super) fn geometry<'a>(
    part: LayoutPart<'a>,
    measurement: Option<&Measurement>,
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
    let quarter = placement.rotation.unwrap_or_default() % 180 != 0;
    let named_port = matches!(kind, Port | InputPort | OutputPort);
    let mut labels = Vec::new();
    // Every terminal as its grid offset, kind and the side its lead leaves on.
    let pins: Vec<(LocalPoint, PinKind, LocalPoint)> = if let Some(block) = part.block {
        block
            .pins
            .iter()
            .map(|pin| {
                let [x, y] = pin.offset;
                let side = if x.abs() > block.half[0] {
                    [x.signum(), 0]
                } else {
                    [0, y.signum()]
                };
                (pin.offset, pin.kind, side)
            })
            .collect()
    } else {
        let listed: Vec<(LocalPoint, PinKind)> = if let Some(list) = &part.input_list {
            list.ports()
                .map(|(_, offset)| (offset, PinKind::SignalInput))
                .chain([([list.output_column(), 0], PinKind::SignalOutput)])
                .collect()
        } else if let Some(count) = part.input_count {
            math_block::input_offsets(count)
                .map(|offset| (offset, PinKind::SignalInput))
                .chain([(definition.output_offset(), PinKind::SignalOutput)])
                .collect()
        } else if let Some(legs) = part.phase_shift_legs {
            phase_shift::pins(legs)
                .map(|(_, offset, pin_kind)| (offset, pin_kind))
                .collect()
        } else {
            definition
                .pins
                .iter()
                .zip(definition.pin_offsets)
                .filter(|&(&pin, _)| {
                    (pin != "zero" || zero) && (pin != "theta" || kind != Sine || theta)
                })
                .map(|(&pin, &offset)| (offset, definition.pin_kind(pin)))
                .collect()
        };
        listed
            .into_iter()
            .map(|([x, y], pin_kind)| {
                let side = if x != 0 {
                    [x.signum(), 0]
                } else {
                    [0, y.signum()]
                };
                ([x, y], pin_kind, side)
            })
            .collect()
    };
    let mut strokes = if let Some(block) = part.block {
        for pin in &block.pins {
            let anchor = at(block_terminal_anchor(block, pin.offset, &pin.name));
            let mut label = caption(
                id,
                LabelKind::Terminal,
                pin.name.clone(),
                Some(&pin.name),
                anchor,
            );
            // A name that runs away from its terminal keeps the end beside the terminal.
            let tip = at(pin.offset.map(|n| n * GRID_PITCH as i32));
            let run = anchor[0] - tip[0];
            let half = (label.bounds.max[0] - label.bounds.min[0]) / 2;
            if run.abs() == 4 + half {
                label.align = Some(if run > 0 {
                    LabelAlign::Start
                } else {
                    LabelAlign::End
                });
            }
            labels.push(label);
        }
        block_strokes(block)
    } else if kind == Label {
        let text = part.parameters["text"].as_str().expect("validated label");
        let (outline, label) = net_label_tag(id, text, placement, center);
        labels.push(label);
        vec![outline]
    } else if named_port {
        let (outline, label) = port_tag(id, kind, placement, center);
        labels.push(label);
        outline
    } else if let Some(list) = &part.input_list {
        input_list_strokes(list, placement)
    } else if let Some(count) = part.input_count {
        counted_strokes(kind, count)
    } else if let Some(legs) = part.phase_shift_legs {
        phase_shift_strokes(legs)
    } else {
        strokes(kind, zero)
    };
    if theta {
        let [x, y] = offset("theta");
        strokes.push(line(&[[20, 0], [x, y]]));
        // Past the tip of its own lead: above a level lead and right of an upright one.
        let beside = if placement.orient([1, 0])[1] == 0 {
            [0, -14]
        } else {
            [10, 0]
        };
        labels.push(caption(
            id,
            LabelKind::Terminal,
            "θ".into(),
            Some("theta"),
            add(at([x + 10, y]), beside),
        ));
    }
    if kind.is_filter() {
        let curve: &[LocalPoint] = match kind {
            LowPassFilter => &[[-14, -6], [0, -6], [13, 8]],
            NotchFilter => &[[-14, -7], [-5, -7], [0, 9], [5, -7], [14, -7]],
            PrController => &[[-14, 7], [-5, 7], [0, -9], [5, 7], [14, 7]],
            Type2 => &[[-14, -10], [-6, -1], [5, -1], [14, 9]],
            LeadLag
                if part
                    .parameters
                    .get("zeroFrequency_Hz")
                    .and_then(|v| v.as_f64())
                    > part
                        .parameters
                        .get("poleFrequency_Hz")
                        .and_then(|v| v.as_f64()) =>
            {
                &[[-14, -7], [-5, -7], [5, 7], [14, 7]]
            }
            _ => &[[-14, 7], [-5, 7], [5, -7], [14, -7]],
        };
        strokes.push(line(curve));
    }
    if kind == Carrier {
        strokes.push(if part.parameters["waveform"].as_f64() == Some(1.0) {
            line(&[[-14, 7], [0, -7], [0, 7], [14, -7], [14, 7]])
        } else {
            line(&[[-14, 7], [-7, -7], [0, 7], [7, -7], [14, 7]])
        });
    }
    // Signs and waveforms stand upright like text: a turned block keeps a level − and
    // a pulse that still rises. Each sign stays beside its own terminal.
    match kind {
        Comparator => {
            strokes.extend(operator_strokes(b'+', [-11, -26], placement));
            strokes.extend(operator_strokes(b'-', [-11, 26], placement));
        }
        SignalVoltage => {
            strokes.extend(operator_strokes(b'+', [0, -7], placement));
            strokes.extend(operator_strokes(b'-', [0, 7], placement));
        }
        Pwm | DutyPwm => {
            // The body is narrower across a quarter turn, so the flats shorten there.
            let end = if quarter { 11 } else { 13 };
            let pulse = [[-end, 6], [-7, 6], [-7, -6], [7, -6], [7, 6], [end, 6]];
            strokes.push(line(&upright(placement, [0, 0], &pulse)));
        }
        PhaseShiftPwm => {
            let first = [[-13, -6], [-8, -6], [-8, -16], [4, -16], [4, -6], [13, -6]];
            let second = [[-13, 16], [-4, 16], [-4, 6], [8, 6], [8, 16], [13, 16]];
            strokes.push(line(&upright(placement, [0, 0], &first)));
            strokes.push(line(&upright(placement, [0, 0], &second)));
        }
        _ => {}
    }
    if kind == DigitalPwm {
        // Each gate row reads pulse, name, lead. Gate A's pulse and gate B's wider
        // complement stay upright, so a turned block does not swap their look.
        let pulse = [[-6, 6], [-3, 6], [-3, -6], [3, -6], [3, 6], [6, 6]];
        let complement = [[-6, -6], [-4, -6], [-4, 6], [4, 6], [4, -6], [6, -6]];
        strokes.push(line(&upright(placement, [-6, -31], &pulse)));
        strokes.push(line(&upright(placement, [-6, 31], &complement)));
    }
    if kind == Integrator {
        strokes.extend(integral(
            placement,
            part.parameters["limitMode"] == "wrap",
            part.bypass_pins.is_some(),
        ));
    }
    // One arrowhead where the lead of each signal input meets the body. The gate
    // keeps the standard transistor symbol, and the variable resistor draws its own.
    if !matches!(kind, Nmos | VariableResistor) {
        let pitch = GRID_PITCH as i32;
        let heads: Vec<Stroke> = pins
            .iter()
            .filter(|&&(_, pin_kind, _)| pin_kind == PinKind::SignalInput)
            .filter_map(|&([x, y], _, _)| {
                let tip = [x * pitch, y * pitch];
                let edge = strokes.iter().find_map(|stroke| match stroke {
                    Stroke::Polyline { points, .. } if points.len() == 2 => {
                        if points[1] == tip {
                            Some(points[0])
                        } else if points[0] == tip {
                            Some(points[1])
                        } else {
                            None
                        }
                    }
                    _ => None,
                })?;
                Some(arrowhead(edge, tip))
            })
            .collect();
        strokes.extend(heads);
    }
    // Keep the full symbol footprint for routing and label placement.
    let local = strokes
        .iter()
        .map(local_bounds)
        .reduce(Rect::union)
        .unwrap();
    let bounds = transform_bounds(local, placement, center);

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
            let half = (label_width(LabelKind::Terminal, pin) / 2) as i32;
            // Leave the outward path of each lead clear in both orientations: the name ends
            // 3 units short of its terminal's column, or starts 4 units past it.
            let anchor = if transformer_side_leads {
                [x.signum() * (29 - half), y.signum() * 43]
            } else {
                [x.signum() * (36 + half), y.signum() * 18]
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
    // Terminal names of a rectangular block stand inside the body, on the row of
    // their own lead. The θ under a Park block has no row and stands beside its lead.
    let marks: &[&str] = match kind {
        DigitalPwm => &["", "A", "B"],
        Atan2 => &["y", "x", ""],
        AbcToAlphaBeta => &["a", "b", "c", "α", "β", "0"],
        AlphaBetaToAbc => &["α", "β", "0", "a", "b", "c"],
        AlphaBetaToDq => &["α", "β", "θ", "d", "q"],
        DqToAlphaBeta => &["d", "q", "θ", "α", "β"],
        _ => &[],
    };
    let marked: Vec<(&str, LocalPoint, &str)> = if let Some(legs) = part.phase_shift_legs {
        // f, then φ for the second leg and φ3… for the further ones, and each gate's letter.
        const PHASES: [&str; phase_shift::PHASES.len()] = ["φ", "φ3", "φ4", "φ5", "φ6"];
        phase_shift::pins(legs)
            .map(|(pin, offset, _)| {
                let phase = phase_shift::PHASES.iter().position(|&name| name == pin);
                let mark = match pin.strip_prefix("gate") {
                    Some(letter) => letter,
                    None => phase.map_or("f", |index| PHASES[index]),
                };
                (pin, offset, mark)
            })
            .collect()
    } else {
        definition
            .pins
            .iter()
            .zip(definition.pin_offsets)
            .zip(marks)
            .filter(|((pin, _), mark)| !mark.is_empty() && (**pin != "zero" || zero))
            .map(|((&pin, &offset), &mark)| (pin, offset, mark))
            .collect()
    };
    let half_width = match part.phase_shift_legs {
        Some(legs) => phase_shift_half_width(legs),
        None if kind == Atan2 => 22,
        None => 20,
    };
    for (pin, [x, y], mark) in marked {
        let pitch = GRID_PITCH as i32;
        let anchor = if x == 0 {
            // Right of an upright lead and above a level one.
            let beside = if placement.orient([0, 1])[0] == 0 {
                [10, 0]
            } else {
                [0, -11]
            };
            add(at([0, y * pitch - 11]), beside)
        } else {
            // The two letters of a further phase start as far inside the body as one letter does.
            let wide = part.phase_shift_legs.is_some() && mark.chars().count() > 1;
            let inset = if wide {
                4 + (label_width(LabelKind::Terminal, mark) / 2) as i32
            } else {
                9
            };
            // Lowercase letters sit low in their box, so the box rises to center them on the row.
            add(at([x.signum() * (half_width - inset), y * pitch]), [0, -2])
        };
        labels.push(caption(
            id,
            LabelKind::Terminal,
            mark.into(),
            Some(pin),
            anchor,
        ));
    }
    if matches!(kind, Sin | Cos) {
        // The angle unit beside the input: below a horizontal lead and left of a
        // vertical one, across from the part name in every orientation.
        let tip = at(offset("in"));
        let [dx, dy] = [0, 1].map(|axis| (tip[axis] - center[axis]).signum());
        // Clear of the symbol's own box, so the unit stands here whatever its width.
        let anchor = if dy == 0 {
            [dx * 32, 29]
        } else {
            [-34, dy * 32]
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
        Pi => Some("PI"),
        Gain => Some("K"),
        TransferFunction => Some("TF"),
        LowPassFilter | NotchFilter | PrController | Type2 | LeadLag => None,
        AcInjection => Some("+∿"),
        MathFunction => Some("f(x)"),
        Sin => Some("sin"),
        Cos => Some("cos"),
        Atan2 => Some("atan2"),
        DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor
        | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch | Pwm
        | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | Voltmeter | Ammeter
        | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp
        | Integrator | Multiply | Sum | Sampler | Limiter | Not | And | Or | Xor | Port
        | InputPort | OutputPort | Subcircuit | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
        | DqToAlphaBeta => None,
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
                text: if kind == CurrentSensor { "I" } else { "A" }.into(),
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

    // The sides of the symbol, on the sheet, that a terminal or a polarity mark uses.
    let mut used = [false; 4];
    let polarity = measurement
        .filter(|measurement| measurement.quantity != "current" && measurement.to_pin.is_some())
        .map(|_| [-1, 0]);
    for side in pins.iter().map(|&(_, _, side)| side).chain(polarity) {
        let index = match placement.orient(side) {
            [-1, 0] => 0,
            [1, 0] => 1,
            [0, -1] => 2,
            _ => 3,
        };
        used[index] = true;
    }
    let [left, right, top, bottom] = used;
    let id_text = if kind == Ground { "GND" } else { id };
    let width = label_width(LabelKind::Id, id_text);
    // A hidden value frees its place, as if the part had no value.
    let value = part.show_value.then(|| value_text(&part)).flatten();
    let value_width = value
        .as_ref()
        .map_or(0, |value| label_width(LabelKind::Value, value));
    // The name and the value read as one block. With the top and the bottom free the
    // symbol sits between them; otherwise they stack on the first free side, and when
    // every side is taken they stand in a corner beside a lead. Stacked beside the part,
    // both start from the edge that faces it.
    let stacked = |x: i64, toward: i64, name_y: i64, value_y: i64| {
        (
            [x + toward * width / 2, name_y],
            [x + toward * value_width / 2, value_y],
            Some(if toward > 0 {
                LabelAlign::Start
            } else {
                LabelAlign::End
            }),
        )
    };
    let (id_pos, value_pos, align) = if kind == Nmos {
        let [x, y] = placement.orient([1, 0]);
        let (x, y) = (i64::from(x), i64::from(y));
        if x == 0 {
            // The value stacks beyond the name on the side away from the gate.
            (add(center, [0, y * 48]), add(center, [0, y * 68]), None)
        } else if value.is_some() {
            stacked(center[0] + x * 40, x, center[1] - 11, center[1] + 12)
        } else {
            stacked(center[0] + x * 40, x, center[1], center[1])
        }
    } else if !top && !bottom {
        let terminal_gap = if kind == IdealTransformer { 18 } else { 0 };
        (
            [center[0], bounds.min[1] - 14 - terminal_gap],
            [center[0], bounds.max[1] + 13 + terminal_gap],
            None,
        )
    } else if !right {
        stacked(bounds.max[0] + 5, 1, center[1] - 11, center[1] + 12)
    } else if !left {
        stacked(bounds.min[0] - 5, -1, center[1] - 11, center[1] + 12)
    } else if !bottom {
        let y = bounds.max[1] + 13;
        ([center[0], y], [center[0], y + 22], None)
    } else if !top {
        let y = bounds.min[1] - 14;
        if value.is_some() {
            ([center[0], y - 22], [center[0], y], None)
        } else {
            ([center[0], y], center, None)
        }
    } else {
        // In a corner past the upper lead, on the side away from the polarity marks.
        // Under polarity marks the corner past the lower lead takes it.
        let marks = polarity.map(|side| placement.orient(side));
        let toward = if marks == Some([1, 0]) { -1 } else { 1 };
        let x = center[0] + toward * 8;
        if marks == Some([0, -1]) {
            let y = bounds.max[1] + 15;
            stacked(x, toward, y, y + 23)
        } else if value.is_some() {
            let y = bounds.min[1] - 14;
            stacked(x, toward, y - 23, y)
        } else {
            stacked(x, toward, bounds.min[1] - 14, center[1])
        }
    };
    if kind != Label && !named_port && part.show_name {
        let mut label = caption(id, LabelKind::Id, id_text.into(), None, id_pos);
        label.align = align;
        labels.push(label);
    }
    if let Some(value) = value {
        let mut label = caption(id, LabelKind::Value, value, None, value_pos);
        label.align = align;
        labels.push(label);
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
    let mut placed: Vec<Label<'a>> = Vec::with_capacity(captions.len());
    let mut captions = captions.into_iter().peekable();
    while let Some(mut label) = captions.next() {
        let owner = owners[label.part_id];
        if owner.kind == PartKind::Label {
            // The enclosing tag is already an obstacle, and its text is fixed.
            placed.push(label);
            continue;
        }
        let middle = [0, 1].map(|axis| (label.bounds.min[axis] + label.bounds.max[axis]) / 2);
        if owner.bounds.intersection(Rect::point(middle)).is_some() {
            // A terminal name inside its own symbol is part of the drawing.
            placed.push(label);
            continue;
        }
        // A value stacked with its name moves with it, so the two stay one block.
        let mut partner = captions.next_if(|next| {
            matches!(label.kind, LabelKind::Id)
                && matches!(next.kind, LabelKind::Value)
                && next.part_id == label.part_id
                && owner
                    .bounds
                    .intersection(label.bounds.union(next.bounds))
                    .is_none()
        });
        let own = label.bounds;
        let whole = partner
            .as_ref()
            .map_or(own, |partner| own.union(partner.bounds));
        let terminal = label.terminal_id.as_ref().map(|id| &pins[id]);
        let clear_of_obstacles = |bounds: Rect| {
            obstacles
                .iter()
                .all(|obstacle| bounds.intersection(obstacle.bounds).is_none())
        };
        let chosen = label_candidates(whole, owner.bounds).find(|&bounds| {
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
                let distance = |at: Point| (at[0] - center[0]).abs() + (at[1] - center[1]).abs();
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
            let shift = [bounds.min[0] - whole.min[0], bounds.min[1] - whole.min[1]];
            for moved in std::iter::once(&mut label).chain(partner.as_mut()) {
                moved.bounds =
                    Rect::between(add(moved.bounds.min, shift), add(moved.bounds.max, shift));
            }
        } else if clear_of_obstacles(whole) {
            // Box overlaps are reported by layout(); a blocked lead can
            // also be the only reason no candidate fits.
            for &(id, clearance) in &pin_clearance {
                if let Some(area) = whole.intersection(clearance) {
                    issues.push(Issue {
                        code: "overlap",
                        targets: [Target::new("label", &label.id), Target::new("pin", id)],
                        area,
                    });
                }
            }
        }
        for label in std::iter::once(label).chain(partner) {
            obstacles.push(Obstacle {
                target: Target::new("label", &label.id),
                bounds: label.bounds,
                symbol: None,
                terminal_face_is_clear: false,
                split_input_face: false,
            });
            placed.push(label);
        }
    }
    placed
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
