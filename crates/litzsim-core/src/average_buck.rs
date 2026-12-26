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

fn check(original: &Document, copy: &Document, b: &Buck) -> Result<(Value, Vec<Value>), Error> {
    let names = [Channel::part_name(b.c, "V"), Channel::part_name(b.l, "A")];
    let a = simulate(original, b, &names)?;
    require_ccm(&a, b, &names[1])?;
    let z = simulate(copy, b, &names)?;
    let stop = original.circuit().simulation.stop_time_s;
    let from = (stop - END_WINDOW_S).max(0.);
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
    let mut start = 0.;
    for k in 1u64.. {
        // Include a trailing partial cycle, folding roundoff at an exact boundary.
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
        for (i, peak) in peaks.iter_mut().enumerate() {
            let delta = (x[i] - y[i]).abs();
            if k == 1 || delta > peak.delta {
                *peak = Peak { delta, start, end }
            }
        }
        if end == stop {
            break;
        }
        start = end;
    }
    let ratios = [percent(peaks[0].delta, 0)?, percent(peaks[1].delta, 1)?];
    let describe = |i: usize| {
        json!({"channel":names[i],"originalEndMean":baseline[i],"copyEndMean":averaged[i],
        "maxDifference":peaks[i].delta,"from_s":peaks[i].start,"to_s":peaks[i].end,"percentOfOriginalEndMean":ratios[i]})
    };
    let comparison = json!({"period_s":b.period,"endWindowStart_s":from,"stopTime_s":stop,"endVoltageErrorPercent":error,
        "voltage":describe(0),"current":describe(1)});
    let mut warnings = vec![];
    let i = usize::from(ratios[1] > ratios[0]);
    if ratios[i] > WARN_PERCENT {
        let message = format!(
            "Cycle mean {} differs by up to {:.3}% at {:.6e}–{:.6e} s relative to the original final mean. Final mean output voltage error is {:.3}%. Check transients on the switching circuit.",
            names[i], ratios[i], peaks[i].start, peaks[i].end, error
        );
        warnings.push(json!({"code":"buckTransientDifference","message":message,"targetId":if i==0 {b.c}else{b.l}}));
    }
    Ok((comparison, warnings))
}
