//! Builds the integration tests in `crates/litzsim-core/tests` as one executable.
//! They live in their own package so that the `ci` profile can build them without optimization
//! while the solver stays optimized.
