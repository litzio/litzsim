use std::collections::BTreeMap;

use num_rational::BigRational as Q;
use num_traits::{ToPrimitive, Zero};

use super::audit::TieCut;
use super::constitutive::{self, Impedance, Scalar};
use super::cutsets::bounds::Bound;
use super::right_limit::{
    Row, insert,
    series::{Form, integer_coordinates},
};
use super::{Device, Kind, Sample, component_root, sine_voltage, switch_sign};

#[derive(Default)]
pub(super) struct Cache {
    modes: BTreeMap<Vec<u64>, Result<Transfer, TieCut>>,
    key: Vec<u64>,
}

struct Transfer {
    inputs: Vec<Input>,
    columns: Vec<Form>,
    output_bounds: Vec<Check>,
    endpoints: Vec<(usize, Form)>,
    margins: Vec<Check>,
    gradients: Vec<Check>,
    cuts: Vec<usize>,
}

#[derive(Clone, Copy)]
enum Input {
    Source(usize),
    State(usize),
    Slope(usize),
}

impl Input {
    fn read(self, devices: &[Device<'_>], sample: Sample) -> f64 {
        match self {
            Self::Source(i) => match devices[i].kind {
                Kind::Dc(v) => v,
                Kind::Sine(a, f) => sine_voltage(a, f, sample.time),
                _ => unreachable!(),
            },
            Self::State(i) => devices[i].storage().unwrap().state,
            Self::Slope(i) => devices[i].storage().unwrap().slope.unwrap(),
        }
    }

    // The same constitutive stamp supplies each independent RHS coefficient.
    fn unit(self, devices: &mut [Device<'_>], value: f64) {
        match self {
            Self::Source(i) => devices[i].kind = Kind::Dc(value),
            Self::State(i) => {
                let mut s = devices[i].storage().unwrap();
                s.state = value;
                devices[i].kind = Kind::Storage(s);
            }
            Self::Slope(i) => {
                let mut s = devices[i].storage().unwrap();
                s.slope = Some(value);
                devices[i].kind = Kind::Storage(s);
            }
        }
    }
}

pub(super) struct Certified<'a> {
    transfer: &'a Transfer,
    inputs: Vec<f64>,
}

impl Cache {
    pub(super) fn certify(
        &mut self,
        devices: &[Device<'_>],
        size: usize,
        sample: Sample,
    ) -> Result<Certified<'_>, TieCut> {
        if sample.h <= 0. || !(1..=16).contains(&size) || devices.iter().any(|d| {
            d.winding_history.is_some()
                || matches!(d.kind, Kind::Sine(_, f) if !(std::f64::consts::TAU * f).is_finite())
        }) {
            return Err(TieCut::Unsupported);
        }
        self.key.clear();
        self.key.push(sample.h.to_bits());
        for d in devices {
            if let Some(bits) = d.mode_coefficient() {
                self.key.push(bits);
            } else if let Some(s) = d.storage() {
                self.key.push(u64::from(s.slope.is_some()));
            }
        }
        if !self.modes.contains_key(&self.key) {
            if self.modes.len() == 32 {
                self.modes.clear();
            }
            self.modes
                .insert(self.key.clone(), Transfer::build(devices, size, sample));
        }
        let transfer = self.modes[&self.key].as_ref().map_err(|&reason| reason)?;
        let inputs: Vec<_> = transfer
            .inputs
            .iter()
            .map(|i| i.read(devices, sample))
            .collect();
        if inputs.iter().any(|v| !v.is_finite()) {
            return Err(TieCut::Unsupported);
        }
        if transfer
            .output_bounds
            .iter()
            .any(|check| !check.finite(&inputs))
        {
            return Err(TieCut::Unsupported);
        }
        if !transfer.margins.iter().all(|check| check.positive(&inputs)) {
            return Err(TieCut::Margin);
        }
        if !transfer
            .gradients
            .iter()
            .all(|check| check.positive(&inputs))
        {
            return Err(TieCut::Representative);
        }
        Ok(Certified { transfer, inputs })
    }
}

impl Certified<'_> {
    pub(super) fn cuts(&self) -> &[usize] {
        &self.transfer.cuts
    }

    pub(super) fn round(self) -> Option<(Vec<f64>, Vec<(usize, f64)>)> {
        let inputs: Row = self.inputs.into_iter().map(Q::raw).collect();
        let (coordinates, denominator) = integer_coordinates(&inputs);
        let round = |form: &Form| {
            form.round(&coordinates, &denominator)
                .filter(|v| v.is_finite())
        };
        let values = self
            .transfer
            .columns
            .iter()
            .map(round)
            .collect::<Option<_>>()?;
        let endpoints = self
            .transfer
            .endpoints
            .iter()
            .map(|(i, form)| Some((*i, round(form)?)))
            .collect::<Option<_>>()?;
        Some((values, endpoints))
    }
}

struct Check(Vec<(usize, Bound)>);

impl Check {
    fn new(row: &Row) -> Option<Self> {
        row.iter()
            .enumerate()
            .filter(|(_, q)| !q.is_zero())
            .map(|(i, q)| {
                let value = q.to_f64().filter(|v| v.is_finite())?;
                let rounded = Q::raw(value);
                let lo = if &rounded > q {
                    value.next_down()
                } else {
                    value
                };
                let hi = if &rounded < q { value.next_up() } else { value };
                Some((i, Bound { value, lo, hi }))
            })
            .collect::<Option<_>>()
            .map(Self)
    }

    fn evaluate(&self, inputs: &[f64]) -> Bound {
        self.0
            .iter()
            .fold(Bound::raw(0.), |sum, &(i, coefficient)| {
                sum + coefficient * Bound::raw(inputs[i])
            })
    }

    fn positive(&self, inputs: &[f64]) -> bool {
        let sum = self.evaluate(inputs);
        sum.value > 0. && sum.lo > 0. && sum.hi.is_finite()
    }

    fn finite(&self, inputs: &[f64]) -> bool {
        let sum = self.evaluate(inputs);
        sum.value.is_finite() && sum.lo.is_finite() && sum.hi.is_finite()
    }
}

impl Transfer {
    fn build(devices: &[Device<'_>], size: usize, sample: Sample) -> Result<Self, TieCut> {
        let ground = devices
            .iter()
            .filter_map(|d| d.branch)
            .min()
            .ok_or(TieCut::NoCut)?;
        let ends = |d: &Device| (d.p.unwrap_or(ground), d.n.unwrap_or(ground));
        let impedance: Vec<_> = devices.iter().map(|d| d.step_impedance(sample)).collect();
        let components = |skip: &dyn Fn(usize) -> bool, ideal: bool| {
            let mut parent: Vec<_> = (0..=ground).collect();
            for (i, d) in devices.iter().enumerate() {
                if skip(i)
                    || impedance[i] == Impedance::Open
                    || (ideal && impedance[i] != Impedance::Ideal)
                {
                    continue;
                }
                let (p, n) = ends(d);
                let (a, b) = (
                    component_root(&mut parent, p),
                    component_root(&mut parent, n),
                );
                if ideal && a == b {
                    return None;
                }
                parent[a] = b;
            }
            Some(
                (0..=ground)
                    .map(|i| component_root(&mut parent, i))
                    .collect::<Vec<_>>(),
            )
        };
        let mut cuts = Vec::new();
        for (i, d) in devices.iter().enumerate() {
            if d.conducting && switch_sign(d).is_some() {
                let (p, n) = ends(d);
                let parts = components(&|j| i == j, false).unwrap();
                if parts[p] != parts[n] {
                    cuts.push((i, parts));
                }
            }
        }
        if cuts.is_empty() {
            return Err(TieCut::NoCut);
        }
        // With the cut branches closed, the positive companions and the ideal
        // forest give an invertible system with no dependent voltage rows.
        let full = components(&|_| false, false).unwrap();
        if components(&|_| false, true).is_none() || full.iter().any(|&r| r != full[ground]) {
            return Err(TieCut::Unsupported);
        }
        let is_cut = |i| cuts.iter().any(|(j, _)| *j == i);
        let open = components(&is_cut, false).unwrap();
        // The existing potential contract requires two-sided bounds against
        // ground even when the minimum would exist without them.
        for reverse in [false, true] {
            let mut reachable = vec![false; ground + 1];
            reachable[open[ground]] = true;
            for _ in 0..cuts.len() {
                for (i, d) in devices
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| switch_sign(d).is_some())
                {
                    if d.conducting && !is_cut(i) {
                        continue;
                    }
                    let (p, n) = ends(d);
                    let (a, k) = if (switch_sign(d) == Some(1.)) != reverse {
                        (p, n)
                    } else {
                        (n, p)
                    };
                    reachable[open[k]] |= reachable[open[a]];
                }
            }
            if open.iter().any(|&r| !reachable[r]) {
                return Err(TieCut::Representative);
            }
        }

        let mut inputs = Vec::new();
        for (i, d) in devices.iter().enumerate() {
            match d.kind {
                Kind::Dc(_) | Kind::Sine(..) => inputs.push(Input::Source(i)),
                Kind::Storage(s) => {
                    inputs.push(Input::State(i));
                    if s.slope.is_some() {
                        inputs.push(Input::Slope(i));
                    }
                }
                _ => {}
            }
        }
        let zero_row = |len| vec![Q::raw(0.); len];
        let mut unit = devices.to_vec();
        for input in &inputs {
            input.unit(&mut unit, 0.);
        }
        let mut stamped = vec![zero_row(size + 1); size];
        constitutive::assemble_exact(&mut stamped, &unit, sample, None);
        let mut equations: Vec<_> = stamped.iter().map(|r| r[..size].to_vec()).collect();
        for input in &inputs {
            input.unit(&mut unit, 1.);
            for row in &mut stamped {
                row.fill(Q::raw(0.));
            }
            constitutive::assemble_exact(&mut stamped, &unit, sample, None);
            for (out, row) in equations.iter_mut().zip(&stamped) {
                out.push(row[size].clone());
            }
            input.unit(&mut unit, 0.);
        }
        let mut basis = vec![None; size + inputs.len()];
        for equation in equations {
            insert(&mut basis, equation);
        }
        let columns: Vec<Row> = basis[..size]
            .iter()
            .map(|r| Some(r.as_ref()?[size..].iter().map(|q| -q).collect()))
            .collect::<Option<_>>()
            .ok_or(TieCut::Unsupported)?;
        let zero = zero_row(inputs.len());
        let at = |n: super::Node| n.map_or(&zero, |i| &columns[i]);
        let voltage =
            |d: &Device| -> Row { at(d.p).iter().zip(at(d.n)).map(|(p, n)| p - n).collect() };
        let mut margins = Vec::new();
        for (i, d) in devices.iter().enumerate() {
            let Some(sign) = switch_sign(d) else {
                continue;
            };
            if is_cut(i) {
                debug_assert!(columns[d.branch()].iter().all(Zero::is_zero));
                continue;
            }
            let mut row = if d.conducting {
                columns[d.branch()].clone()
            } else {
                voltage(d)
            };
            if (sign > 0.) != d.conducting {
                for q in &mut row {
                    *q = -&*q;
                }
            }
            margins.push(Check::new(&row).ok_or(TieCut::Margin)?);
        }
        // Opening a cut admits translation away from the diode inequality.
        // Its directional derivative of the squared norm is the signed sum
        // of the voltages on the detached side. These translations generate
        // the feasible cone because the cut edges form a tree of components.
        let mut gradients = Vec::new();
        for (i, parts) in &cuts {
            let d = &devices[*i];
            let (p, n) = ends(d);
            let (a, k) = if switch_sign(d) == Some(1.) {
                (p, n)
            } else {
                (n, p)
            };
            let (island, up) = if parts[k] == parts[ground] {
                (parts[a], false)
            } else {
                (parts[k], true)
            };
            let mut gradient = zero_row(inputs.len());
            for (j, row) in columns[..ground].iter().enumerate() {
                if parts[j] == island {
                    for (sum, x) in gradient.iter_mut().zip(row) {
                        if up {
                            *sum += x;
                        } else {
                            *sum -= x;
                        }
                    }
                }
            }
            gradients.push(Check::new(&gradient).ok_or(TieCut::Representative)?);
        }
        let endpoints = devices
            .iter()
            .enumerate()
            .filter(|(_, d)| d.has_exact_voltage_endpoint())
            .map(|(i, d)| {
                let mut row = voltage(d);
                if d.series_resistance != 0. {
                    for (v, current) in row.iter_mut().zip(&columns[d.branch()]) {
                        *v -= Q::raw(d.series_resistance) * current;
                    }
                }
                (i, Form::new(&row))
            })
            .collect();
        Ok(Self {
            inputs,
            columns: columns.iter().map(Form::new).collect(),
            output_bounds: columns
                .iter()
                .map(Check::new)
                .collect::<Option<_>>()
                .ok_or(TieCut::Unsupported)?,
            endpoints,
            margins,
            gradients,
            cuts: cuts.into_iter().map(|(i, _)| i).collect(),
        })
    }
}
