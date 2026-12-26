// These are direct inputs to the observation copy. They have no product
// waveform or verified single-mode reduction. Exercise the same admission
// path as a transition, including whether a pulse could reach the next edge.
use super::*;

fn part(id: &'static str, kind: Kind, p: Node, n: Node, branch: Node) -> Device<'static> {
    Device {
        id,
        kind,
        p,
        n,
        branch,
        record: Record::default(),
        series_resistance: 0.,
        driven: false,
        conducting: false,
    }
}

fn source(k: usize, p: Node, n: Node) -> Device<'static> {
    part(
        "I",
        Kind::SignalSource {
            voltage: false,
            input: 0,
            gain: 1.,
            ramp: CommandRamp::default(),
        },
        p,
        n,
        Some(k),
    )
}

fn rejected(
    devices: &[Device],
    size: usize,
    commands: &[(usize, consistent::Command)],
    expected: Unsupported,
) -> Result<consistent::Solution, consistent::Failure> {
    let left = side(devices, &vec![0.; size], 0.);
    let parallel = consistent::solve(devices, size, &[], commands);
    let pulse = Fixture::Other.project(devices, 0., &left, &parallel);
    assert_eq!(pulse.unwrap_err(), expected);
    parallel
}

#[test]
fn simultaneous_diode_updates_can_cycle_despite_a_valid_mode() {
    let a = Some(0);
    let b = Some(1);
    let resistor = |p, ohms| part("R", Kind::Resistance { ohms, input: None }, p, None, None);
    let diode = |p, n, vf, k| part("D", Kind::Diode(vf), p, n, Some(k));
    let mut devices = [
        resistor(a, 1.),
        source(2, None, a),
        resistor(b, 30.),
        source(3, None, b),
        diode(None, b, 0.7, 4),
        diode(None, a, 0.7, 5),
        diode(b, a, 0.2, 6),
        diode(a, b, 1., 7),
    ];
    let commands = [
        (
            2,
            consistent::Command {
                value: -5.,
                slope: 0.,
            },
        ),
        (
            3,
            consistent::Command {
                value: -0.1,
                slope: 0.,
            },
        ),
    ];
    let reason = consistent::Failure::ModeCycle;
    assert_eq!(
        rejected(&devices, 8, &commands, Unsupported::Initialization(reason)).unwrap_err(),
        reason
    );

    // Same circuit, seed only the two grounded diodes on. Validate both
    // forward currents and reverse voltage margins independently.
    devices[4].conducting = true;
    devices[5].conducting = true;
    let s = rejected(&devices, 8, &commands, Unsupported::UnverifiedNetwork).unwrap();
    assert!(s.x[4] > 0. && s.x[5] > 0.);
    assert!(s.x[1] - s.x[0] < 0.2 && s.x[0] - s.x[1] < 1.);
}

#[test]
fn a_floating_inductor_loop_cannot_supply_interval_data() {
    let a = Some(0);
    let b = Some(1);
    let c = Some(2);
    let l = |p, n, h, k| {
        part(
            "L",
            Kind::Storage(Storage::new(Variable::Current, h, 0.)),
            p,
            n,
            Some(k),
        )
    };
    let devices = [
        source(3, None, a),
        source(4, c, None),
        l(a, b, 1., 5),
        l(b, c, 3., 6),
        l(c, a, 0.003, 7),
    ];
    // Equal slopes leave the common potential undetermined. Unequal
    // slopes violate differentiated KCL for the whole island. Neither
    // case permits treating a numerically returned voltage as evidence.
    for out in [100., 200.] {
        let commands = [
            (
                3,
                consistent::Command {
                    value: 0.,
                    slope: 100.,
                },
            ),
            (
                4,
                consistent::Command {
                    value: 0.,
                    slope: out,
                },
            ),
        ];
        let left = side(&devices, &[0.; 8], 0.);
        let parallel = consistent::solve(&devices, 8, &[], &commands);
        let expected = match &parallel {
            Ok(s) => {
                eprintln!("floating out={out} nodes={:?}", &s.x[..3]);
                Unsupported::UnverifiedNetwork
            }
            Err(reason) => Unsupported::Initialization(*reason),
        };
        let pulse = Fixture::Other.project(&devices, 0., &left, &parallel);
        assert_eq!(pulse.unwrap_err(), expected);
    }
}

#[test]
fn dc_current_injection_propagates_the_initialization_limit() {
    let node = Some(0);
    let devices = [
        part("I", Kind::DcCurrent(2.), None, node, None),
        part(
            "R",
            Kind::Resistance {
                ohms: 10.,
                input: None,
            },
            node,
            None,
            None,
        ),
    ];
    let reason = consistent::Failure::UnsupportedCommand;
    assert_eq!(
        rejected(&devices, 1, &[], Unsupported::Initialization(reason)).unwrap_err(),
        reason
    );
}
