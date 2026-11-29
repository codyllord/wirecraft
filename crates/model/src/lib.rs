//! What an antenna is, independent of any solver. Lengths are metres unless named otherwise.

mod check;
mod mesh;
mod template;

use serde::{Deserialize, Serialize};

pub use check::{check, Issue, Severity};
pub use mesh::{wavelength_m, Mesh};
pub use template::{Field, Kind, Template};

/// An antenna as written in a project file.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Antenna {
    pub name: String,
    #[serde(default)]
    pub ground: Ground,
    /// Conductivity of every wire in S/m; leave out for lossless wire.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wire_conductivity_s_m: Option<f64>,
    #[serde(rename = "wire")]
    pub wires: Vec<Wire>,
    pub feed: Feed,
    #[serde(rename = "load", default, skip_serializing_if = "Vec::is_empty")]
    pub loads: Vec<Load>,
    /// Coax from the transmitter. The solver ignores it; the power budget does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedline: Option<Feedline>,
    /// A real-world impedance reading to use instead of the simulated one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<Measured>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum Ground {
    // empty braces, not unit variants: serde would accept stray keys on those
    Free {},
    Perfect {},
    Real {
        permittivity: f64,
        conductivity_s_m: f64,
    },
}

impl Default for Ground {
    fn default() -> Self {
        Ground::Free {}
    }
}

/// A straight wire. The z axis is height above ground.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Wire {
    pub name: String,
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub diameter_mm: f64,
    /// Fix the segment count (rounded up to odd); by default it follows the frequency.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
}

impl Wire {
    pub fn length_m(&self) -> f64 {
        let d = |i: usize| self.end[i] - self.start[i];
        (d(0).powi(2) + d(1).powi(2) + d(2).powi(2)).sqrt()
    }

    pub fn radius_m(&self) -> f64 {
        self.diameter_mm / 2000.0
    }
}

/// The source, `at` a fraction of the way along a wire (0 = start, 0.5 = middle).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Feed {
    pub wire: String,
    pub at: f64,
    /// Feedline impedance that SWR is quoted against.
    #[serde(default = "fifty")]
    pub z0_ohm: f64,
    /// Ideal transformer between line and antenna, e.g. 49 for a 49:1.
    #[serde(default = "one")]
    pub impedance_ratio: f64,
    /// Loss in that transformer. Left out, a guess is used when the ratio is not 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transformer_loss_db: Option<f64>,
}

impl Feed {
    /// The antenna-side impedance that would give 1:1 on the feedline.
    pub fn reference_ohm(&self) -> f64 {
        self.z0_ohm * self.impedance_ratio
    }
}

/// Assumed for a transformer whose loss is not given. A guess, not a measurement.
pub const GUESSED_TRANSFORMER_LOSS_DB: f64 = 1.0;

impl Feed {
    pub fn has_transformer(&self) -> bool {
        (self.impedance_ratio - 1.0).abs() > 1e-9
    }

    pub fn effective_transformer_loss_db(&self) -> f64 {
        let guess = if self.has_transformer() {
            GUESSED_TRANSFORMER_LOSS_DB
        } else {
            0.0
        };
        self.transformer_loss_db.unwrap_or(guess)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Feedline {
    /// A name known to the `rf` crate, e.g. "RG-8X".
    pub cable: String,
    pub length_m: f64,
}

/// Which end of the coax a reading was taken at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MeasuredAt {
    Radio,
    /// The far end of the coax, where it meets the transformer or antenna.
    Antenna,
}

/// An impedance from an analyser, e.g. a NanoVNA. Only used at its own frequency.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Measured {
    pub r_ohm: f64,
    pub x_ohm: f64,
    pub freq_mhz: f64,
    pub at: MeasuredAt,
}

fn fifty() -> f64 {
    50.0
}

fn one() -> f64 {
    1.0
}

/// A series R-L-C inserted in a wire: loading coil, resistor or capacitor. Zero means absent.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Load {
    pub wire: String,
    pub at: f64,
    #[serde(default)]
    pub r_ohm: f64,
    #[serde(default)]
    pub l_uh: f64,
    #[serde(default)]
    pub c_pf: f64,
}

impl Antenna {
    /// Parse a project file.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Render as a project file.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    pub fn wire_index(&self, name: &str) -> Option<usize> {
        self.wires.iter().position(|w| w.name == name)
    }

    pub fn is_grounded(&self) -> bool {
        !matches!(self.ground, Ground::Free {})
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const DIPOLE: &str = r#"
        name = "dipole"
        [[wire]]
        name = "flat"
        start = [0.0, -5.0, 10.0]
        end = [0.0, 5.0, 10.0]
        diameter_mm = 2.0
        [feed]
        wire = "flat"
        at = 0.5
    "#;

    #[test]
    fn defaults_are_free_space_and_fifty_ohm() {
        let a = Antenna::from_toml(DIPOLE).unwrap();
        assert!(!a.is_grounded());
        assert_eq!(a.feed.reference_ohm(), 50.0);
        assert_eq!(a.wires[0].radius_m(), 0.001);
        assert_eq!(a.feed.effective_transformer_loss_db(), 0.0);
    }

    #[test]
    fn project_files_round_trip() {
        let station = format!(
            "{DIPOLE}\n[feedline]\ncable = \"RG-8X\"\nlength_m = 20.0\n\
             [measured]\nr_ohm = 40.0\nx_ohm = -5.0\nfreq_mhz = 14.1\nat = \"radio\"\n"
        );
        let a = Antenna::from_toml(&station).unwrap();
        let again = Antenna::from_toml(&a.to_toml().unwrap()).unwrap();
        assert_eq!(format!("{a:?}"), format!("{again:?}"));
    }

    #[test]
    fn misspelt_keys_are_rejected() {
        for kind in ["free", "perfect"] {
            let stray = format!("{DIPOLE}\n[ground]\ntype = \"{kind}\"\npermittivity = 13.0\n");
            assert!(Antenna::from_toml(&stray).is_err(), "{kind}");
        }
        let typo = DIPOLE.replace("diameter_mm", "diamter_mm");
        assert!(Antenna::from_toml(&typo).is_err());
    }
}
