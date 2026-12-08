use litzsim_core::{
    circuit::{Document, Error},
    solver::simulate_exact,
    waves::Waveform,
};

pub fn exact_wave(
    document: &Document,
    mut should_stop: impl FnMut() -> bool,
) -> Result<Waveform, Error> {
    simulate_exact(document, false, |_| should_stop()).map(|(wave, _, _, _)| wave)
}
