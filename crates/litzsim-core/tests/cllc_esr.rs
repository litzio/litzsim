use litzsim_core::{
    circuit::Document,
    solver::{IntegrationMethod, simulate, simulate_for_method},
};

const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
const CIRCUIT: &[u8] = include_bytes!("commutation_circuits/cllc-esr.litzsim");

#[test]
fn cllc_esr_certifies_simultaneous_rail_contact() {
    for method in [
        IntegrationMethod::BackwardEuler,
        IntegrationMethod::Trapezoidal,
    ] {
        let mut input: serde_json::Value = serde_json::from_slice(CIRCUIT).unwrap();
        input["simulation"]["integrationMethod"] = serde_json::json!(method);
        let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let wave = simulate(&doc, || false).unwrap_or_else(|error| panic!("{method:?}: {error}"));
        let channel = |name| wave.channels().iter().position(|c| c.name == name).unwrap();
        let [al, bh, ial, ibh] = ["VdsAl_V", "VdsBh_V", "Dal_A", "Dbh_A"].map(channel);

        // One body diode per leg clamps the rail during the 55 ns window.
        // The tank starts below 18 A and 20 A bounds the leg current.
        let contact_limit = 2. * 20. * SWITCH_ON_OHMS;
        let leakage_limit = 2. * 400. / SWITCH_OFF_OHMS;
        let contact = |voltage: usize, current: usize| {
            wave.rows()
                .find(|r| r[current] > leakage_limit && r[voltage].abs() <= contact_limit)
                .expect("leg at its rail")
        };
        let left = contact(al, ial);
        let right = contact(bh, ibh);
        assert_eq!(
            left[0], right[0],
            "{method:?}: different rail contact times"
        );
        let time = left[0];
        eprintln!(
            "{method:?}: contact {time:e} s, Vds {:e}/{:e} V",
            left[al], right[bh]
        );
        assert!(40e-9 < time && time < 50e-9);
        assert!(
            wave.rows()
                .any(|r| r[0] > time && r[ial] > 0. && r[ibh] > 0.)
        );
        if method == IntegrationMethod::Trapezoidal {
            assert!((time - 46.142729e-9).abs() <= 2.5e-9);
        }
        assert_eq!(wave.rows().last().unwrap()[0], 55e-9);
    }
}

#[test]
fn exact_cllc_esr_simultaneous_rail_contact_audit() {
    // Same warm start and ESR as the PLECS comparison, with a short stop
    // just after the first contact in the opening dead time.
    let doc = Document::from_bytes(CIRCUIT).unwrap();
    for method in [
        IntegrationMethod::BackwardEuler,
        IntegrationMethod::Trapezoidal,
    ] {
        let (_, _, _, audit) = simulate_for_method(&doc, method, true, |_| false)
            .unwrap_or_else(|error| panic!("{method:?}: {error}"));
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

const ASYMMETRIES: [(&str, f64); 3] = [
    ("esr_ohm", 1.00001),
    ("esr_ohm", 1.01),
    ("capacitance_F", 1.01e-9),
];

fn asymmetrical_document(parameter: &str, value: f64) -> (Document, f64) {
    let mut input: serde_json::Value = serde_json::from_slice(CIRCUIT).unwrap();
    input["parts"]["CBh"]["parameters"][parameter] = value.into();
    input["simulation"]["integrationMethod"] = serde_json::json!(IntegrationMethod::Trapezoidal);
    let step = input["simulation"]["timeStep_s"].as_f64().unwrap();
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    (doc, step)
}

#[test]
fn cllc_esr_asymmetries_keep_two_physical_contacts() {
    for ((parameter, value), first_leg) in ASYMMETRIES.into_iter().zip([1, 1, 0]) {
        let (doc, step) = asymmetrical_document(parameter, value);
        let same_time_limit = 2. * step * 1e-3;
        let contact_limit = 2. * 20. * SWITCH_ON_OHMS;
        let leakage_limit = 2. * 400. / SWITCH_OFF_OHMS;
        let wave = simulate(&doc, || false)
            .unwrap_or_else(|error| panic!("CBh {parameter}={value}: {error}"));
        let column = |name| wave.channels().iter().position(|c| c.name == name).unwrap();
        let [left, right] = [("VdsAl_V", "Dal_A"), ("VdsBh_V", "Dbh_A")].map(|(v, i)| {
            let (v, i) = (column(v), column(i));
            let row = wave
                .rows()
                .find(|row| row[i] > leakage_limit && row[v].abs() <= contact_limit)
                .expect("leg at its rail");
            (row[0], row[v], row[i])
        });
        let gap = if first_leg == 0 {
            right.0 - left.0
        } else {
            left.0 - right.0
        };
        eprintln!(
            "CBh {parameter}={value}: gap {gap:e} s, limit {same_time_limit:e} s, contacts {left:?} {right:?}"
        );
        if value == ASYMMETRIES[0].1 {
            assert!(
                gap.abs() <= same_time_limit,
                "nearly symmetric contacts: {gap:e} s"
            );
        } else if parameter == "capacitance_F" {
            assert!(
                gap > same_time_limit,
                "contacts must be separated: {gap:e} s"
            );
        } else {
            assert!(gap > 0., "contact order: {gap:e} s");
        }
    }
}

#[test]
fn exact_cllc_esr_asymmetrical_contacts_audit() {
    for (parameter, value) in ASYMMETRIES {
        let (doc, _) = asymmetrical_document(parameter, value);
        let (_, _, _, audit) =
            simulate_for_method(&doc, IntegrationMethod::Trapezoidal, true, |_| false)
                .unwrap_or_else(|error| panic!("CBh {parameter}={value}: {error}"));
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
