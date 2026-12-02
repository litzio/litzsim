#[cfg(feature = "reference-comparison")]
#[path = "reference/comparison.rs"]
mod comparison;
mod reference;

#[test]
fn six_operating_points_resolve_the_same_extinctions_and_metrics_on_refinement() {
    use reference::cases::{Case::*, checked_reference};
    for case in [BuckCcm, BuckDcm, Boost, Half, Bridge, Pfc] {
        checked_reference(case);
    }
}
