//! Circuit-side math between the transmitter and the antenna. No solver, no I/O.

mod budget;
mod coax;
pub mod hop;
mod line;
mod matching;
mod station;
pub mod vna;

pub use budget::{budget, Budget, End, Inputs, Shares, Stage};
pub use coax::{cable, Cable, CABLES};
pub use line::Line;
pub use matching::{design, Element, Network, Part, Topology, Tuner};
pub use num_complex::Complex64;
pub use station::{
    check_station, impedance_at_radio, predict, reading_applies, simulated_at, Prediction,
};

/// SWR of an impedance against a resistive reference. Infinite for a reflection of 1 or
/// more (a negative resistance, as a badly calibrated analyser can report near an open).
pub fn swr(z: Complex64, z0_ohm: f64) -> f64 {
    let gamma = ((z - z0_ohm) / (z + z0_ohm)).norm();
    if gamma.is_nan() || gamma >= 1.0 {
        return f64::INFINITY;
    }
    (1.0 + gamma) / (1.0 - gamma)
}
