use super::*;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    #[serde(rename = "gain_dB")]
    pub gain: Option<f64>,
    pub reference_amplitude: Option<f64>,
    pub response_amplitude: Option<f64>,
    pub sample_at: Option<String>,
    #[serde(rename = "commandSnr_dB", skip_serializing_if = "Option::is_none")]
    pub snr: Option<Value>,
    #[serde(rename = "phase_deg")]
    pub phase: Option<f64>,
    pub size_delta: Option<[f64; 2]>,
    pub window_delta: Option<[[f64; 2]; 2]>,
    pub reasons: Vec<&'static str>,
    pub warnings: Vec<&'static str>,
    pub error: Option<Value>,
    pub status: &'static str,
}

fn diff(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [
        (a[0] - b[0]).abs(),
        ((a[1] - b[1] + 180.).rem_euclid(360.) - 180.).abs(),
    ]
}

impl Reading {
    pub fn values(&self) -> Option<[f64; 2]> {
        Some([self.gain?, self.phase?])
    }
    pub fn trustworthy(&self) -> bool {
        // A diagnostic such as weakCommand stays on the point, but does
        // not create a gap in an otherwise verified crossing bracket.
        self.error.is_none() && self.reasons.iter().all(|x| *x == "periodic")
    }
    pub(super) fn reason(&mut self, code: &'static str) {
        if !self.reasons.contains(&code) {
            self.reasons.push(code)
        }
    }
}

fn norm(z: [f64; 2]) -> f64 {
    z[0].hypot(z[1])
}

impl Spectrum {
    pub fn read(&self, s: &Selection, p: &Response, peak: f64, hann: bool) -> Reading {
        let mut r = Reading {
            status: "completed",
            ..Default::default()
        };
        let get = |key: &str| {
            let held = s.signals.get(key)?.sample_at.is_some();
            if held {
                self.held_spectrum.get(key)
            } else {
                self.spectrum.get(key)
            }
        };
        r.reference_amplitude = get(&p.reference).map(|x| norm(x[0]));
        r.response_amplitude = get(&p.output).map(|x| norm(x[0]));
        r.sample_at = s
            .signals
            .get(&p.reference)
            .and_then(|x| x.sample_at.clone())
            .or_else(|| s.signals.get(&p.output).and_then(|x| x.sample_at.clone()));
        let compute = || {
            let x = get(&p.reference).ok_or("responseUnavailable")?;
            let y = get(&p.output).ok_or("responseUnavailable")?;
            let mut v = [[0.; 2]; 4];
            for i in 0..4 {
                let a = if i < 2 { peak } else { peak * 0.5 };
                let u = norm(x[i]);
                let o = norm(y[i]);
                if !u.is_finite()
                    || u <= a * (if hann { 2e-6 } else { 1e-6 })
                    || (!hann && i % 2 == 0 && u < a * 1e-5)
                {
                    return Err("weakReference");
                }
                if !o.is_finite() || o / u < 1e-13 || (!hann && i % 2 == 0 && o < a * 1e-5) {
                    return Err("noResponse");
                }
                let sign = p.sign as f64;
                let phase =
                    ((sign * y[i][1]).atan2(sign * y[i][0]) - x[i][1].atan2(x[i][0])).to_degrees();
                v[i] = [
                    20. * (o.log10() - u.log10()),
                    180. - (180. - phase).rem_euclid(360.),
                ];
            }
            Ok(v)
        };
        match compute() {
            Err(code) => {
                r.status = "failed";
                r.error = Some(
                    json!({"code":code,"path":if code=="weakReference"{"/settings/input"}else{"/settings/output"}}),
                );
            }
            Ok([a, b, c, d]) => {
                r.gain = Some(a[0]);
                r.phase = Some(a[1]);
                let size = diff(a, c);
                let windows = [diff(a, b), diff(c, d)];
                r.size_delta = Some(size);
                r.window_delta = Some(windows);
                if windows.iter().any(|e| e[0] > 0.08 || e[1] > 0.8) {
                    r.reason("unsettled")
                }
                if size[0] > 0.12 || size[1] > 1.2 {
                    r.reason("amplitude")
                }
                for key in [&p.reference, &p.output] {
                    let info = &s.signals[key];
                    if (matches!(info.kind, "frequency" | "phase")
                        || info
                            .sample_at
                            .as_deref()
                            .and_then(|x| x.rsplit_once('.'))
                            .is_some_and(|(_, pin)| crate::circuit::phase_shift::is_input(pin)))
                        && let Some(&rms) = self.residual_rms.get(key)
                        && rms > 0.
                    {
                        let snr = 20.
                            * ((norm(get(key).unwrap()[0]) / std::f64::consts::SQRT_2).log10()
                                - rms.log10());
                        r.snr.get_or_insert_with(|| json!({}))[key] = json!(snr);
                        if snr < 13. && !r.warnings.contains(&"weakCommand") {
                            r.warnings.push("weakCommand");
                        }
                    }
                }
            }
        }
        r
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(Default))]
pub struct Sample {
    pub id: String,
    pub source: &'static str,
    pub band: Option<&'static str>,
    #[serde(rename = "frequency_Hz")]
    pub hz: f64,
    #[serde(rename = "window_s")]
    pub width: f64,
    pub peak: f64,
    #[serde(flatten)]
    pub reading: Reading,
    pub limits: Vec<Value>,
    pub solver_warnings: Vec<Warning>,
    pub sampled_feedback: Option<Value>,
    #[serde(flatten)]
    pub components: Spectrum,
}

impl Sample {
    pub fn project(&self, s: &Selection, p: &Response) -> Reading {
        let periodic = self.reading.reasons.contains(&"periodic");
        let cycles = self.hz * self.width;
        let tapered = periodic && (self.band.is_none() || (cycles - cycles.round()).abs() > 1e-8);
        let mut r = self.components.read(s, p, self.peak, tapered);
        for &reason in &self.reading.reasons {
            if matches!(reason, "periodic" | "limit") {
                r.reason(reason)
            }
        }
        if self.hz > s.recommended_max_hz {
            r.warnings.push("aboveRecommendedBand")
        }
        for warning in ["conductionChanged", "gridSensitivity"] {
            if self.reading.warnings.contains(&warning) {
                r.reason("amplitude");
                r.warnings.push(warning)
            }
        }
        r
    }
}
