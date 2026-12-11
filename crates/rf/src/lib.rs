//! Circuit-side math between the transmitter and the antenna. No solver, no I/O.

mod budget;
mod coax;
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

/// SWR of an impedance against a resistive reference.
pub fn swr(z: Complex64, z0_ohm: f64) -> f64 {
    let gamma = ((z - z0_ohm) / (z + z0_ohm)).norm();
    (1.0 + gamma) / (1.0 - gamma)
}
