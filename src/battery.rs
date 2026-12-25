//! Charge of the battery. The gauge belongs to the audio processor's firmware (pmic_glink),
//! which Dot does not run yet, so for now nothing is known and nothing is shown.

/// Percent, or -1 when unknown.
pub fn level() -> i32 {
    -1
}
