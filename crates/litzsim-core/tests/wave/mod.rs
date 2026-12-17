use litzsim_core::waves::Waveform;

#[track_caller]
pub fn column(wave: &Waveform, name: &str) -> usize {
    wave.channels()
        .iter()
        .position(|channel| channel.name == name)
        .unwrap_or_else(|| panic!("missing channel {name}"))
}
