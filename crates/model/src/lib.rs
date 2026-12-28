//! What an antenna is, independent of any solver. Lengths are metres unless named otherwise.

mod check;
mod mesh;
mod site;
mod template;

use serde::{Deserialize, Serialize};

pub use check::{check, Issue, Severity};
pub use mesh::{wavelength_m, Mesh, MAX_SEGMENTS};
pub use site::{Hang, Site};
pub use template::{Field, Kind, Template};

/// Conductivity of copper wire, S/m.
pub const COPPER_S_M: f64 = 5.8e7;

/// A named ground: label, relative permittivity, conductivity in S/m. Typical textbook
/// figures, not measurements of any particular site.
pub struct Soil {
    pub label: &'static str,
    pub permittivity: f64,
    pub conductivity_s_m: f64,
}

pub const SOILS: [Soil; 4] = [
    Soil {
        label: "Poor ground",
        permittivity: 5.0,
        conductivity_s_m: 0.001,
    },
    Soil {
        label: "Average ground",
        permittivity: 13.0,
        conductivity_s_m: 0.005,
    },
    Soil {
        label: "Good ground",
        permittivity: 20.0,
        conductivity_s_m: 0.03,
    },
    Soil {
        label: "Salt water",
        permittivity: 81.0,
        conductivity_s_m: 5.0,
    },
];

impl Soil {
    pub fn ground(&self) -> Ground {
        Ground::Real {
            permittivity: self.permittivity,
            conductivity_s_m: self.conductivity_s_m,
        }
    }

    /// The named soil a ground is, if it is one.
    pub fn of(ground: Ground) -> Option<&'static Soil> {
        SOILS.iter().find(|s| s.ground() == ground)
    }
}

/// An antenna as written in a project file.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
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
    /// A matching network at the radio end of the coax.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tuner: Option<TunerSettings>,
    /// A real-world impedance reading to use instead of the simulated one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<Measured>,
    /// Parts from manufacturer sheets that `feedline` and `feed` name, copied in whole so the
    /// file opens anywhere, without the library they came from.
    #[serde(default, skip_serializing_if = "Components::is_empty")]
    pub components: Components,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Components {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coax: Vec<CoaxSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transformer: Vec<TransformerSpec>,
}

impl Components {
    pub fn is_empty(&self) -> bool {
        self.coax.is_empty() && self.transformer.is_empty()
    }

    pub fn coax(&self, name: &str) -> Option<&CoaxSpec> {
        self.coax.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn transformer(&self, name: &str) -> Option<&TransformerSpec> {
        self.transformer
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }
}

/// Where a component's numbers came from.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// The sheet's title as given when it was imported.
    pub title: String,
    pub sheet_sha256: String,
    /// Every number was found, verbatim, on the page of the maker's PDF it was said to be on.
    /// False for scanned pages and for text a client supplied instead of a PDF.
    pub verified: bool,
    /// Pages the numbers came from.
    pub pages: Vec<u32>,
}

impl Source {
    /// A short citation for notes on results.
    pub fn cite(&self) -> String {
        let pages: Vec<String> = self.pages.iter().map(u32::to_string).collect();
        format!(
            "{}, sheet {}, p. {}{}",
            self.title,
            &self.sheet_sha256[..self.sheet_sha256.len().min(12)],
            pages.join(", "),
            if self.verified {
                ""
            } else {
                "; UNVERIFIED: numbers not checked against the maker's PDF"
            }
        )
    }
}

/// Coax from a manufacturer's sheet.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CoaxSpec {
    /// Name with its library version, e.g. "Belden 9913F7@1".
    pub name: String,
    pub z0_ohm: f64,
    pub velocity_factor: f64,
    /// Matched-line loss: (MHz, dB per 100 m), rising frequency.
    pub loss_db_per_100m: Vec<[f64; 2]>,
    pub source: Source,
}

/// A transformer, unun or balun from a manufacturer's sheet.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TransformerSpec {
    /// Name with its library version, e.g. "Palomar 49:1@1".
    pub name: String,
    /// Impedance ratio, e.g. 49 for a 49:1.
    pub ratio: f64,
    /// Insertion loss: (MHz, dB), rising frequency.
    pub loss_db: Vec<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_power_w: Option<f64>,
    pub source: Source,
}

impl TransformerSpec {
    /// Straight lines between the sheet's points, flat beyond them. The bool is true when
    /// `freq_mhz` is outside what the sheet covers.
    pub fn loss_at(&self, freq_mhz: f64) -> (f64, bool) {
        let t = &self.loss_db;
        let (first, last) = (t[0], t[t.len() - 1]);
        if freq_mhz <= first[0] {
            return (first[1], freq_mhz < first[0]);
        }
        if freq_mhz >= last[0] {
            return (last[1], freq_mhz > last[0]);
        }
        let i = t.partition_point(|p| p[0] < freq_mhz).max(1);
        let ([f0, l0], [f1, l1]) = (t[i - 1], t[i]);
        (l0 + (l1 - l0) * (freq_mhz - f0) / (f1 - f0), false)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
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
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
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
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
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
    /// A transformer from `components`, by name: its sheet's loss replaces
    /// `transformer_loss_db`, and its ratio must be `impedance_ratio`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transformer: Option<String>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TunerKind {
    L,
    Pi,
    T,
}

/// The Q defaults are typical guesses, not figures for any particular tuner.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TunerSettings {
    pub kind: TunerKind,
    #[serde(default = "inductor_q")]
    pub inductor_q: f64,
    #[serde(default = "capacitor_q")]
    pub capacitor_q: f64,
    /// Working Q of a pi or T network.
    #[serde(default = "network_q")]
    pub network_q: f64,
}

impl TunerSettings {
    pub fn new(kind: TunerKind) -> Self {
        TunerSettings {
            kind,
            inductor_q: inductor_q(),
            capacitor_q: capacitor_q(),
            network_q: network_q(),
        }
    }
}

fn inductor_q() -> f64 {
    100.0
}

fn capacitor_q() -> f64 {
    1000.0
}

fn network_q() -> f64 {
    3.0
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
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
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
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

/// Lumped parts inserted in a wire: loading coil, resistor, capacitor or trap. R, L and C are in
/// series with each other unless `parallel`. Zero means absent.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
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
    /// R, L and C side by side, as in a trap.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parallel: bool,
    /// Quality factor of the coil. Its loss is worked out at the frequency being solved and
    /// replaces `r_ohm`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub q: Option<f64>,
}

impl Load {
    /// The resistance to give the solver at `freq_mhz`.
    pub fn resistance_ohm(&self, freq_mhz: f64) -> f64 {
        let reactance = std::f64::consts::TAU * freq_mhz * self.l_uh;
        match self.q {
            // in series with the coil it is X/Q; across a parallel circuit it is X*Q
            Some(q) if self.l_uh > 0.0 && self.parallel => reactance * q,
            Some(q) if self.l_uh > 0.0 => reactance / q,
            _ => self.r_ohm,
        }
    }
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
    fn coil_q_becomes_a_resistance() {
        let mut load = Load {
            wire: "flat".into(),
            at: 0.5,
            r_ohm: 7.0,
            l_uh: 10.0,
            c_pf: 0.0,
            parallel: false,
            q: None,
        };
        assert_eq!(load.resistance_ohm(14.0), 7.0);
        load.q = Some(200.0);
        let x = std::f64::consts::TAU * 14.0 * 10.0;
        assert!((load.resistance_ohm(14.0) - x / 200.0).abs() < 1e-9);
        load.parallel = true;
        assert!((load.resistance_ohm(14.0) - x * 200.0).abs() < 1e-6);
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
