//! Check a candidate averaged buck against the full switching run before publication.
use crate::circuit::{
    Document, Error,
    average_buck::{Buck, build},
};
use crate::{
    solver,
    waves::{self, Channel, Waveform},
};
use serde_json::{Value, json};

const END_WINDOW_S: f64 = 1e-3;
const MAX_END_VOLTAGE_PERCENT: f64 = 1.;
const ZERO_CURRENT_A: f64 = 1e-4;
const WARN_PERCENT: f64 = 2.;
const NEIGHBOR_CYCLES: usize = 50;
const MIN_SCALE_FRACTION: f64 = 0.05;

pub struct Copy {
    pub document: Document,
    pub comparison: Value,
    pub warnings: Vec<Value>,
}

pub fn prepare(source: &Document) -> Result<Copy, Error> {
    let (document, buck) = build(source)?;
    let (comparison, warnings) = check(source, &document, &buck)?;
    Ok(Copy {
        document,
        comparison,
        warnings,
    })
}

fn incomplete(b: &Buck) -> Error {
    Error::invalid(b.c, "Could not compare both complete waveforms.").with_reason("buckComparison")
}

fn simulate(doc: &Document, b: &Buck, names: &[String]) -> Result<Waveform, Error> {
    let probe = b.probe(doc);
    let wave = waves::record_only(names, || solver::simulate(&probe, || false))?;
    if wave.rows().next().is_none_or(|r| r[0] != 0.)
        || wave
            .rows()
            .last()
            .is_none_or(|r| r[0] < doc.circuit().simulation.stop_time_s)
    {
        return Err(incomplete(b));
    }
    Ok(wave)
}

fn require_ccm(wave: &Waveform, b: &Buck, current: &str) -> Result<(), Error> {
    let col = wave
        .channels()
        .iter()
        .position(|c| c.name == current)
        .ok_or_else(|| incomplete(b))?;
    let mut conducting = false;
    for row in wave.rows() {
        if row[col] > ZERO_CURRENT_A {
            conducting = true
        } else if conducting || row[col] < 0. {
            let mut err = Error::invalid(b.l, "Inductor current interrupted or reversed.")
                .with_reason("buckDiscontinuous");
            err.actual = Some(json!({"time_s":row[0],"current_A":row[col]}));
            return Err(err);
        }
    }
    if !conducting {
        return Err(Error::invalid(b.l, "No positive conduction detected.")
            .with_reason("buckDiscontinuous"));
    }
    Ok(())
}

#[derive(Default, Clone, Copy)]
struct Peak {
    delta: f64,
    start: f64,
    end: f64,
}

struct Cycle {
    start: f64,
    end: f64,
    original: [f64; 2],
    difference: [f64; 2],
}

// In a traced buck the only steps drive the load or a reference. Sampled
// steps take effect at a period start. Isolate a cycle containing an
// asynchronous edge so neither neighbor averages across the transition.
fn step_boundaries(doc: &Document, period: f64) -> Vec<usize> {
    let mut cuts = Vec::new();
    for part in doc.numeric().circuit().parts.values() {
        if part.kind.as_str() != "step" {
            continue;
        }
        let p = &part.parameters;
        if p["before"].as_f64() == p["after"].as_f64() {
            continue;
        }
        let position = p["stepTime_s"].as_f64().unwrap() / period;
        let first = (position * (1. - 8. * f64::EPSILON)).ceil() as usize;
        cuts.push(first);
        if !p.contains_key("sampleClock") {
            cuts.push((position * (1. + 8. * f64::EPSILON)).floor() as usize);
        }
    }
    cuts
}

// The largest relative discrepancy need not occur at the largest absolute one.
fn relative_peak(cycles: &[Cycle], i: usize, end_mean: f64, cuts: &[usize]) -> Option<(Peak, f64)> {
    let floor = MIN_SCALE_FRACTION
        * cycles
            .iter()
            .map(|c| c.original[i].abs())
            .fold(0., f64::max);
    let mut peak = Peak::default();
    let mut scale = 0.;
    for (k, cycle) in cycles.iter().enumerate() {
        let mut lo = k.saturating_sub(NEIGHBOR_CYCLES);
        let mut hi = (k + NEIGHBOR_CYCLES).min(cycles.len() - 1);
        for &cut in cuts {
            if cut <= k {
                lo = lo.max(cut);
            } else {
                hi = hi.min(cut - 1);
            }
        }
        let duration = cycles[hi].end - cycles[lo].start;
        let local = cycles[lo..=hi]
            .iter()
            .map(|c| c.original[i] * ((c.end - c.start) / duration))
            .sum::<f64>();
        let denominator = end_mean.abs().min(local.abs()).max(floor);
        let percent = cycle.difference[i] / denominator * 100.;
        if !local.is_finite() || !percent.is_finite() {
            return None;
        }
        if k == 0 || percent > peak.delta {
            peak = Peak {
                delta: percent,
                start: cycle.start,
                end: cycle.end,
            };
            scale = denominator;
        }
    }
    Some((peak, scale))
}

fn check(original: &Document, copy: &Document, b: &Buck) -> Result<(Value, Vec<Value>), Error> {
    let names = [Channel::part_name(b.c, "V"), Channel::part_name(b.l, "A")];
    let a = simulate(original, b, &names)?;
    require_ccm(&a, b, &names[1])?;
    let z = simulate(copy, b, &names)?;
    let stop = original.circuit().simulation.stop_time_s;
    // Round down to full periods within 1 ms, or use one period at low frequency.
    let available = stop.min(END_WINDOW_S) / b.period;
    let count = (available * (1. + 8. * f64::EPSILON)).floor().max(1.);
    let from = (stop - count * b.period).max(0.);
    let means = |wave: &Waveform, start, end| -> Result<[f64; 2], Error> {
        let m = wave
            .measure(&names, start, end)
            .map_err(|_| incomplete(b))?;
        let read = |i: usize| {
            m.channels[i]
                .average
                .filter(|x| x.is_finite())
                .ok_or_else(|| incomplete(b))
        };
        Ok([read(0)?, read(1)?])
    };
    let baseline = means(&a, from, stop)?;
    let averaged = means(&z, from, stop)?;
    let percent = |delta: f64, i: usize| {
        let p = delta / baseline[i].abs() * 100.;
        if p.is_finite() {
            Ok(p)
        } else {
            Err(incomplete(b))
        }
    };
    let error = percent((baseline[0] - averaged[0]).abs(), 0)?;
    if error > MAX_END_VOLTAGE_PERCENT {
        return Err(
            Error::invalid(b.c, "Final mean output voltage differs too much.")
                .with_reason("buckEndVoltage")
                .with_range(error, json!({"maximum":MAX_END_VOLTAGE_PERCENT})),
        );
    }
    let mut peaks = [Peak::default(); 2];
    let mut cycles = Vec::new();
    let mut start = 0.;
    for k in 1u64.. {
        // Keep the absolute diagnostic over the entire run. A fraction of a
        // switching period is not a ripple average and cannot inform a warning.
        let boundary = k as f64 * b.period;
        let end = if boundary >= stop * (1. - 8. * f64::EPSILON) {
            stop
        } else {
            boundary
        };
        if end <= start {
            return Err(incomplete(b));
        }
        let x = means(&a, start, end)?;
        let y = means(&z, start, end)?;
        let difference = [(x[0] - y[0]).abs(), (x[1] - y[1]).abs()];
        if boundary <= stop * (1. + 8. * f64::EPSILON) {
            cycles.push(Cycle {
                start,
                end,
                original: x,
                difference,
            });
        }
        for (i, peak) in peaks.iter_mut().enumerate() {
            let delta = difference[i];
            if k == 1 || delta > peak.delta {
                *peak = Peak { delta, start, end }
            }
        }
        if end == stop {
            break;
        }
        start = end;
    }
    let cuts = step_boundaries(original, b.period);
    let relative =
        |i: usize| relative_peak(&cycles, i, baseline[i], &cuts).ok_or_else(|| incomplete(b));
    let ratios = [relative(0)?, relative(1)?];
    let describe = |i: usize| -> Result<Value, Error> {
        let (ratio, denominator) = ratios[i];
        Ok(json!({
            "channel": names[i], "originalEndMean": baseline[i], "copyEndMean": averaged[i],
            "maxDifference": peaks[i].delta, "from_s": peaks[i].start, "to_s": peaks[i].end,
            "percentOfOriginalEndMean": percent(peaks[i].delta,i)?,
            "maxPercent": ratio.delta, "denominator": denominator,
            "percentFrom_s": ratio.start, "percentTo_s": ratio.end
        }))
    };
    let comparison = json!({"period_s":b.period,"endWindowStart_s":from,"stopTime_s":stop,"endVoltageErrorPercent":error,
        "neighborCycles":NEIGHBOR_CYCLES,"minScaleFraction":MIN_SCALE_FRACTION,
        "voltage":describe(0)?,"current":describe(1)?});
    let mut warnings = vec![];
    let i = usize::from(ratios[1].0.delta > ratios[0].0.delta);
    let (ratio, denominator) = ratios[i];
    if ratio.delta > WARN_PERCENT {
        let message = format!(
            "Cycle mean {} differs by up to {:.3}% at {:.6e}–{:.6e} s (reference {:.6e} {}). Final mean output voltage error is {:.3}%. Check transients on the switching circuit.",
            names[i],
            ratio.delta,
            ratio.start,
            ratio.end,
            denominator,
            ["V", "A"][i],
            error
        );
        warnings.push(json!({"code":"buckTransientDifference","message":message,"targetId":if i==0 {b.c}else{b.l}}));
    }
    Ok((comparison, warnings))
}
