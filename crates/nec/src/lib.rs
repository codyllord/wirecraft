//! Drive a NEC-2 engine as a subprocess: build a deck, run it, parse the listing.
//!
//! Units are SI (metres, siemens per metre) except frequency, which is MHz as NEC wants it.

mod deck;
mod parse;
mod run;

pub use deck::{deck, Feed, Ground, Model, Request, Sweep, Wire};
pub use parse::{parse, FreqResult, Impedance, PatternPoint, PowerBudget};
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
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Model(m) => write!(f, "bad model: {m}"),
            Error::Engine(m) => write!(f, "engine: {m}"),
            Error::Parse(m) => write!(f, "cannot parse listing: {m}"),
        }
    }
}

impl std::error::Error for Error {}
