//! Engine-facing fixture boundary. The reference modules use signed physical
//! inductances directly and never serialize a device or import the solver.
use crate::acceptance::assert_window;
use litzsim_core::{
    circuit::{Document, Error},
    solver::simulate_with_warnings,
    waves::Waveform,
};

#[derive(Clone, Copy, Debug)]
pub enum Fixture {
    Lc(f64),
    LcBe(f64),
    Open,
    ForcedOpen,
    Clamped,
    Series(f64),
    Forward,
    Floating(f64),
    Cllc,
    MissedZvs,
    MissedZvsTurnOn,
}

// Implement this one factory when #186 chooses a winding/terminal schema.
// Parsing a bad fixture must never count as the expected solver diagnostic.
fn document(fixture: Fixture, _h: f64, _stop: f64) -> Document {
    match fixture {
        Fixture::Lc(m) | Fixture::LcBe(m) => assert!(m.abs() < 1e-3),
        Fixture::Series(sign) | Fixture::Floating(sign) => assert!(sign.abs() == 1.),
        _ => {}
    }
    unimplemented!("stage 5 circuit encoding pending #186: {fixture:?}")
}

pub fn run(fixture: Fixture, h: f64, stop: f64) -> Result<Waveform, Error> {
    let (wave, warnings) = simulate_with_warnings(&document(fixture, h, stop), |_| false)?;
    assert!(warnings.is_empty(), "{fixture:?}: {warnings:?}");
    Ok(wave)
}

pub fn observe<const N: usize>(
    fixture: Fixture,
    h: f64,
    stop: f64,
    names: [&str; N],
) -> Vec<(f64, [f64; N])> {
    let wave = run(fixture, h, stop).unwrap();
    assert_window(wave.rows().map(|r| r[0]), stop);
    let cols = names.map(|name| {
        wave.channels()
            .iter()
            .position(|c| c.name == name)
            .unwrap_or_else(|| panic!("{fixture:?}: missing {name}"))
    });
    wave.rows()
        .map(|r| {
            let values = cols.map(|j| r[j]);
            assert!(
                values.iter().all(|v| v.is_finite()),
                "{fixture:?} at {}",
                r[0]
            );
            (r[0], values)
        })
        .collect()
}
