use litzsim_core::{
    circuit::Document,
    solver::{IntegrationMethod, simulate_for_method},
};

#[test]
fn cllc_esr_certifies_simultaneous_rail_contact() {
    // Same warm start and ESR as the PLECS comparison, with a short stop
    // just after the first contact in the opening dead time.
    let doc =
        Document::from_bytes(include_bytes!("commutation_circuits/cllc-esr.litzsim")).unwrap();
    for method in [
        IntegrationMethod::BackwardEuler,
        IntegrationMethod::Trapezoidal,
    ] {
        let (wave, _, _, audit) = simulate_for_method(&doc, method, true, |_| false)
            .unwrap_or_else(|error| panic!("{method:?}: {error}"));
        let channel = |name| {
            wave.channels()
                .iter()
                .position(|channel| channel.name == name)
                .unwrap()
        };
        let [al, bh, ial, ibh] = ["VdsAl_V", "VdsBh_V", "Dal_A", "Dbh_A"].map(channel);
        let contact = wave
            .rows()
            .find(|r| r[al] == 0. && r[bh] == 0.)
            .expect("both legs at their rails")[0];
        assert!(40e-9 < contact && contact < 50e-9);
        // With ESR the body-diode current starts at zero and then rises.
        assert!(
            wave.rows()
                .any(|r| r[0] > contact && r[ial] > 0. && r[ibh] > 0.)
        );
        if method == IntegrationMethod::Trapezoidal {
            assert!((contact - 46.142729e-9).abs() <= 2.5e-9);
        }
        assert_eq!(wave.rows().last().unwrap()[0], 55e-9);

        let audit = audit.unwrap();
        let check = |residual: &litzsim_core::solver::LinearResidual| {
            assert_eq!(residual.unmeasured_rows, 0);
            assert!(residual.maximum.as_ref().unwrap().eta <= 1e-12);
        };
        check(&audit.linear_residual);
        let events = audit.event_step_residual.unwrap();
        check(&events.natural.rows);
        assert_eq!(events.natural.violations, 0);
        let commutation = audit.commutation;
        assert_eq!(commutation.natural_events, 1);
        assert_eq!(commutation.changed_branches, 2);
        assert!(commutation.unresolved_intervals.is_empty());
        assert_eq!(commutation.unverified_endpoints, 0);
        assert!(commutation.conducting_current.minimum.unwrap().value >= 0.);
        assert!(commutation.blocking_voltage.minimum.unwrap().value >= 0.);
        assert!(
            audit
                .max_inductor_current_jump
                .is_none_or(|jump| jump.value == 0.)
        );
        assert!(
            audit
                .max_capacitor_voltage_jump
                .is_none_or(|jump| jump.value == 0.)
        );
    }
}

#[test]
fn cllc_esr_asymmetries_keep_two_physical_contacts() {
    let original = include_bytes!("commutation_circuits/cllc-esr.litzsim");
    for (parameter, value, first, clusters) in [
        ("esr_ohm", 1.00001, "VdsBh_V", 1),
        ("esr_ohm", 1.01, "VdsBh_V", 2),
        ("capacitance_F", 1.01e-9, "VdsAl_V", 2),
    ] {
        let mut input: serde_json::Value = serde_json::from_slice(original).unwrap();
        input["parts"]["CBh"]["parameters"][parameter] = value.into();
        let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let (wave, _, _, audit) =
            simulate_for_method(&doc, IntegrationMethod::Trapezoidal, true, |_| false)
                .unwrap_or_else(|error| panic!("CBh {parameter}={value}: {error}"));
        let time = |channel| {
            let column = wave
                .channels()
                .iter()
                .position(|c| c.name == channel)
                .unwrap();
            wave.rows().find(|r| r[column] == 0.).unwrap()[0]
        };
        let other = if first == "VdsAl_V" {
            "VdsBh_V"
        } else {
            "VdsAl_V"
        };
        let gap = time(other) - time(first);
        assert!(gap > 0., "CBh {parameter}={value}");
        assert_eq!(1 + usize::from(gap > 0.25e-12), clusters, "gap {gap} s");
        let audit = audit.unwrap();
        assert_eq!(audit.commutation.natural_events, 2);
        assert_eq!(audit.commutation.changed_branches, 2);
        assert!(audit.commutation.unresolved_intervals.is_empty());
        assert_eq!(audit.commutation.unverified_endpoints, 0);
        assert!(audit.commutation.conducting_current.minimum.unwrap().value >= 0.);
        assert!(audit.commutation.blocking_voltage.minimum.unwrap().value >= 0.);
        assert!(
            audit
                .max_capacitor_voltage_jump
                .is_none_or(|jump| jump.value == 0.)
        );
        assert!(
            audit
                .max_inductor_current_jump
                .is_none_or(|jump| jump.value == 0.)
        );
        assert_eq!(audit.linear_residual.unmeasured_rows, 0);
        assert!(audit.linear_residual.maximum.unwrap().eta <= 1e-12);
        let natural = audit.event_step_residual.unwrap().natural;
        assert_eq!(natural.violations, 0);
        assert_eq!(natural.rows.unmeasured_rows, 0);
        assert!(natural.rows.maximum.unwrap().eta <= 1e-12);
    }
}
