//! Local projections of the hand circuits and the OBC A leg only.
//! Freeze the rail and inductor current and neglect off-state leakage.
//! This is not an inferred equivalent for arbitrary networks.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) enum Fixture {
    #[default]
    Other,
    Contact,
    Obc,
    Boost,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) enum Unsupported {
    Initialization(consistent::Failure),
    UnverifiedNetwork,
    UntrackedSourceBoundary,
    ChannelAndDiode,
    MultipleModes,
    NoClosure,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Pulse {
    pub initial: f64,
    pub feed: f64,
    pub capacitance: f64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Integral {
    pub charge: f64,
    pub heat: f64,
}

impl Pulse {
    pub fn tau(self) -> f64 {
        self.capacitance * SWITCH_ON_OHMS
    }

    // The reduced mode has one coordinate, U = R*i. Its derivative
    // follows from C*U' = J-i, without a full-network tangent matrix.
    pub fn voltage_slope(self) -> f64 {
        (self.feed - self.initial) / self.capacitance
    }

    // Offsets are relative to the transition. Carry the remaining amplitude
    // into a clipped window, without subtracting two nearly equal primitives.
    pub fn integrate(self, start: f64, end: f64) -> Integral {
        assert!(0. <= start && start <= end && end.is_finite());
        let remaining = (self.initial - self.feed) * (-start / self.tau()).exp();
        Integral::exponential(
            self.feed,
            remaining,
            self.tau(),
            SWITCH_ON_OHMS,
            end - start,
        )
    }
}

impl Integral {
    // i(t) = j + a exp(-t/tau) in a known single mode.
    pub fn exponential(j: f64, a: f64, tau: f64, resistance: f64, w: f64) -> Self {
        assert!(w >= 0. && tau > 0. && tau.is_finite());
        let excess = -a * tau * (-w / tau).exp_m1();
        let square = -0.5 * a * a * tau * (-2. * w / tau).exp_m1();
        let charge = j * w + excess;
        let heat = resistance * (j * j * w + 2. * j * excess + square);
        assert!(charge.is_finite() && heat.is_finite() && heat >= 0.);
        Integral { charge, heat }
    }

    // Only for a directly driven resistor on a known affine source segment.
    pub fn affine(initial: f64, slope: f64, resistance: f64, w: f64) -> Self {
        let mid = initial + slope * w / 2.;
        Self {
            charge: w * mid,
            heat: resistance * w * (mid * mid + (slope * w).powi(2) / 12.),
        }
    }
}

impl Fixture {
    pub fn project(
        self,
        devices: &[Device],
        time: f64,
        left: &Side,
        parallel: &Result<consistent::Solution, consistent::Failure>,
    ) -> Result<Pulse, Unsupported> {
        use Unsupported::*;
        let s = parallel
            .as_ref()
            .map_err(|&reason| Initialization(reason))?;
        // The contact fixture includes its sources. The OBC projection
        // ends at the held link and L1, upstream grid AC is outside it.
        // A ramp corner need not be a switched boundary. Even a zero
        // instantaneous command slope cannot certify a constant input.
        if matches!(self, Self::Contact)
            && devices
                .iter()
                .any(|d| matches!(d.kind, Kind::SignalSource { .. } | Kind::Sine(..)))
        {
            return Err(UntrackedSourceBoundary);
        }
        let device = |id: &str| devices.iter().find(|d| d.id == id).unwrap();
        let current = |id| s.x[device(id).branch()];
        let cap = |id| device(id).storage().unwrap().scale;
        let has = |id: &str| devices.iter().any(|d| d.id == id);
        match self {
            Self::Other => Err(UnverifiedNetwork),
            Self::Contact => {
                let k = left.switches.iter().position(|id| id == "S").unwrap();
                if device("S").is_open_switch() || time > 0. && left.modes[k] == s.modes[k] {
                    return Err(NoClosure);
                }
                let c = cap("C");
                let capacitance = if !has("T") {
                    c
                } else if has("V") {
                    c + cap("T")
                } else {
                    c * cap("T") / (c + cap("T"))
                };
                Ok(Pulse {
                    initial: current("S"),
                    feed: if has("L") { current("L") } else { 0. },
                    capacitance,
                })
            }
            Self::Boost => {
                // Q1 closes before D1 extinguishes (#1134). The output
                // capacitor is a second state until that junction opens.
                let active = |id: &str| {
                    left.switches
                        .iter()
                        .zip(&s.modes)
                        .any(|(name, &(drive, on))| name == id && (drive || on))
                };
                if active("Q1") && active("D1") {
                    Err(MultipleModes)
                } else {
                    Err(UnverifiedNetwork)
                }
            }
            Self::Obc => {
                let leg = |id: &str| {
                    left.switches
                        .iter()
                        .zip(&s.modes)
                        .filter(|(name, _)| *name == id)
                        .filter(|(_, (drive, on))| *drive || *on)
                        .count()
                };
                let k = left.switches.iter().position(|id| id == "X2/QAh").unwrap();
                let (drive, on) = s.modes[k];
                if leg("X2/QAh") > 1 {
                    return Err(ChannelAndDiode);
                }
                if (!drive && !on) || left.modes[k] == (drive, on) {
                    return Err(NoClosure);
                }
                let initial = current("X2/Dah");
                let feed = -current("X2/I1");
                // U = -VdsAh is monotone between R*i0 and R*J.
                // The lower switch must stay reverse biased and an undriven
                // upper diode must never extinguish. A driven channel can
                // reverse current without a junction event.
                let rail = device("X2/CAh").storage().unwrap().state
                    + device("X2/CAl").storage().unwrap().state;
                if leg("X2/QAl") != 0
                    || left.switches.iter().filter(|id| *id == "X2/QAh").count() != 1
                    || rail + SWITCH_ON_OHMS * initial.min(feed) <= 0.
                    || (!drive && initial.min(feed) <= 0.)
                {
                    return Err(MultipleModes);
                }
                Ok(Pulse {
                    initial,
                    feed,
                    capacitance: cap("X2/CAh") + cap("X2/CAl"),
                })
            }
        }
    }
}
