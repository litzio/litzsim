#[cfg(feature = "reference-comparison")]
#[path = "reference/comparison.rs"]
mod comparison;
mod reference;

#[cfg(feature = "reference-comparison")]
#[path = "reference/acceptance.rs"]
mod acceptance;
#[cfg(feature = "reference-comparison")]
#[path = "reference/cllc_comparison.rs"]
mod cllc_comparison;
#[cfg(feature = "reference-comparison")]
#[path = "reference/coupled_comparison.rs"]
mod coupled_comparison;
#[cfg(feature = "reference-comparison")]
#[path = "reference/pfc_comparison.rs"]
mod pfc_comparison;
#[cfg(feature = "reference-comparison")]
#[path = "reference/stage5.rs"]
mod stage5;

#[test]
fn six_operating_points_resolve_the_same_extinctions_and_metrics_on_refinement() {
    use reference::cases::{Case::*, checked_reference};
    for case in [BuckCcm, BuckDcm, Boost, Half, Bridge, Pfc] {
        checked_reference(case);
    }
}
