//! Drive a NEC-2 engine as a subprocess: build a deck, run it, parse the listing.
//!
//! Units are SI (metres, siemens per metre) except frequency, which is MHz as NEC wants it.

mod analyze;
mod deck;
mod import;
mod parse;
mod run;

pub use analyze::{
    average_gain_test, converge, impedance_two_meshes, solve, Convergence, MAX_GAIN_CHANGE_DB,
    MAX_IMPEDANCE_CHANGE,
};
pub use deck::{deck, Request, Sweep};
pub use import::{import, Imported};
pub use parse::{parse, FreqResult, Impedance, Losses, PatternPoint, PowerBudget, SegmentCurrent};
pub use run::{default_engine, run};

/// Anything that can go wrong between a model and its results.
#[derive(Debug)]
pub enum Error {
    /// The model was rejected before reaching the engine.
    Model(String),
    /// The engine could not be run, timed out or reported an error.
    Engine(String),
    /// The listing did not look the way we expect.
    Parse(String),
    /// A deck from elsewhere that cannot be imported.
    Deck(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Model(m) => write!(f, "bad model: {m}"),
            Error::Engine(m) => write!(f, "engine: {m}"),
            Error::Parse(m) => write!(f, "cannot parse listing: {m}"),
            Error::Deck(m) => write!(f, "cannot import deck: {m}"),
        }
    }
}

impl std::error::Error for Error {}
