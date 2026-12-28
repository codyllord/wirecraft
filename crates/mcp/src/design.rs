//! What the tools do, without any MCP in the way. Every number handed back comes from the
//! engine, the `rf` models or the template rules, and says which, and how far to trust it.

use model::{Antenna, Field, Ground, Kind, Mesh, Severity, Soil, Template, SOILS};
use nec::{Convergence, Request, Sweep};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

/// One `analyze` call solves each frequency twice; more than this belongs in a planned job.
pub const MAX_ANALYZE_FREQS: usize = 8;
const DEFAULT_POWER_W: f64 = 100.0;
const SOURCE_TEMPLATE: &str = "template rule of thumb (a starting point, not a tuned design)";

pub fn kind_id(kind: Kind) -> &'static str {
    match kind {
        Kind::Dipole => "dipole",
        Kind::Vertical => "vertical",
        Kind::Efhw => "efhw",
        Kind::Yagi => "yagi",
    }
}

pub fn kind_of(id: &str) -> Result<Kind, String> {
    Kind::ALL
        .into_iter()
        .find(|&k| kind_id(k).eq_ignore_ascii_case(id))
        .ok_or_else(|| {
            let ids: Vec<_> = Kind::ALL.into_iter().map(kind_id).collect();
            format!("unknown kind {id:?}; one of {}", ids.join(", "))
        })
}

fn purpose(kind: Kind) -> &'static str {
    match kind {
        Kind::Dipole => "horizontal half-wave dipole fed in the middle, straight, along y",
        Kind::Vertical => "quarter-wave vertical with elevated radials",
        Kind::Efhw => {
            "end-fed half wave: one straight (possibly sloping) wire fed at one end through a \
             49:1 transformer, with a short vertical counterpoise hanging below the feed"
        }
        Kind::Yagi => "3-element Yagi, elements horizontal, beam towards azimuth 0 (+x)",
    }
}

fn soil_id(s: &Soil) -> String {
    s.label
        .trim_end_matches(" ground")
        .to_lowercase()
        .replace(' ', "_")
}

/// A key for a template dimension: its label in snake case with its unit.
pub fn key(label: &str, unit: &str) -> String {
    let base = label.to_lowercase().replace(' ', "_");
    if unit.is_empty() {
        base
    } else {
        format!("{base}_{unit}")
    }
}

/// Heights are where the antenna goes, not what it is: the site decides them.
fn site_dependent(label: &str) -> bool {
    label.to_lowercase().contains("height")
}

#[derive(Serialize, JsonSchema)]
pub struct Dimension {
    pub key: String,
    pub label: &'static str,
    pub value: f64,
    pub unit: &'static str,
    /// Set by where the antenna is put up, so ask the user rather than take the default.
    pub site_dependent: bool,
}

pub fn dimensions(t: &Template) -> Vec<Dimension> {
    let mut t = t.clone();
    t.fields()
        .into_iter()
        .map(|f| {
            let (label, value, unit) = match f {
                Field::Metres(l, v) => (l, *v, "m"),
                Field::Millimetres(l, v) => (l, *v, "mm"),
                Field::Count(l, n) => (l, f64::from(*n), ""),
            };
            Dimension {
                key: key(label, unit),
                label,
                value,
                unit,
                site_dependent: site_dependent(label),
            }
        })
        .collect()
}

pub fn set_dimensions(t: &mut Template, values: &BTreeMap<String, f64>) -> Result<(), String> {
    let known: Vec<String> = dimensions(t).into_iter().map(|d| d.key).collect();
    if let Some(bad) = values.keys().find(|k| !known.contains(k)) {
        return Err(format!(
            "unknown dimension {bad:?}; this template has {}",
            known.join(", ")
        ));
    }
    for field in t.fields() {
        let (k, ok) = match field {
            Field::Metres(l, v) => {
                let k = key(l, "m");
                let new = values.get(&k).copied();
                if let Some(n) = new {
                    *v = n;
                }
                (k, new.is_none_or(|n| n.is_finite() && n >= 0.0))
            }
            Field::Millimetres(l, v) => {
                let k = key(l, "mm");
                let new = values.get(&k).copied();
                if let Some(n) = new {
                    *v = n;
                }
                (k, new.is_none_or(|n| n.is_finite() && n > 0.0))
            }
            Field::Count(l, n) => {
                let k = key(l, "");
                let new = values.get(&k).copied();
                let whole = new.is_none_or(|c| c.fract() == 0.0 && (1.0..=64.0).contains(&c));
                if let (Some(c), true) = (new, whole) {
                    *n = c as u32;
                }
                (k, whole)
            }
        };
        if !ok {
            return Err(format!("{k}: out of range"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- catalogue

#[derive(Serialize, JsonSchema)]
pub struct TemplateInfo {
    pub kind: &'static str,
    pub label: &'static str,
    pub purpose: &'static str,
    pub dimension_keys: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct TemplateList {
    pub templates: Vec<TemplateInfo>,
}

pub fn list_templates() -> TemplateList {
    TemplateList {
        templates: Kind::ALL
            .into_iter()
            .map(|k| TemplateInfo {
                kind: kind_id(k),
                label: k.label(),
                purpose: purpose(k),
                dimension_keys: dimensions(&Template::sized(k, 14.0))
                    .into_iter()
                    .map(|d| d.key)
                    .collect(),
            })
            .collect(),
    }
}

#[derive(Serialize, JsonSchema)]
pub struct TemplateDetail {
    pub kind: &'static str,
    pub freq_mhz: f64,
    pub wavelength_m: f64,
    pub purpose: &'static str,
    /// Starting values for this frequency. Rules of thumb near resonance, not optimised.
    pub dimensions: Vec<Dimension>,
    /// Inputs the answer depends on that only the user can give.
    pub ask_user: Vec<&'static str>,
    pub source: &'static str,
}

pub fn describe_template(kind: &str, freq_mhz: f64) -> Result<TemplateDetail, String> {
    check_freq(freq_mhz)?;
    let kind = kind_of(kind)?;
    let mut ask = vec![
        "mounting heights (or support heights and the distance between them)",
        "ground: poor, average, good or salt water (or measured values)",
        "feedline: cable type and length",
        "which bands or frequencies matter, and what 'best' means (low takeoff angle for DX, \
         high for NVIS, lowest SWR, least loss)",
    ];
    if kind == Kind::Efhw {
        ask.push("which end is fed, and how the coax comes down from the feed");
    }
    if kind == Kind::Yagi {
        ask.push("boom length limit and element material/diameter");
    }
    Ok(TemplateDetail {
        kind: kind_id(kind),
        freq_mhz,
        wavelength_m: round(model::wavelength_m(freq_mhz), 3),
        purpose: purpose(kind),
        dimensions: dimensions(&Template::sized(kind, freq_mhz)),
        ask_user: ask,
        source: SOURCE_TEMPLATE,
    })
}

#[derive(Serialize, JsonSchema)]
pub struct SoilPreset {
    pub id: String,
    pub label: &'static str,
    pub permittivity: f64,
    pub conductivity_s_m: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct CablePreset {
    pub name: String,
    pub velocity_factor: f64,
    pub matched_loss_db_per_30m_at_7mhz: f64,
    pub matched_loss_db_per_30m_at_28mhz: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct Presets {
    /// Besides these: "free" (free space) and "perfect" (perfect ground).
    pub soils: Vec<SoilPreset>,
    pub cables: Vec<CablePreset>,
    pub tuners: Vec<&'static str>,
    pub wire: Vec<&'static str>,
    pub note: &'static str,
}

pub fn list_presets() -> Presets {
    Presets {
        soils: SOILS
            .iter()
            .map(|s| SoilPreset {
                id: soil_id(s),
                label: s.label,
                permittivity: s.permittivity,
                conductivity_s_m: s.conductivity_s_m,
            })
            .collect(),
        cables: rf::CABLES
            .iter()
            .map(|c| CablePreset {
                name: c.name.to_string(),
                velocity_factor: c.velocity_factor,
                matched_loss_db_per_30m_at_7mhz: round(c.matched_loss_db(30.0, 7.0), 2),
                matched_loss_db_per_30m_at_28mhz: round(c.matched_loss_db(30.0, 28.0), 2),
            })
            .collect(),
        tuners: vec!["l", "pi", "t"],
        wire: vec!["copper", "lossless"],
        note: "soil figures are typical textbook values; cable figures are manufacturer \
               datasheet matched-line loss",
    }
}

// ---------------------------------------------------------------- designs

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy)]
#[serde(untagged)]
pub enum GroundSpec {
    /// "free", "perfect", or a soil id from list_presets.
    Named(GroundName),
    Custom {
        permittivity: f64,
        conductivity_s_m: f64,
    },
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum GroundName {
    Free,
    Perfect,
    Poor,
    Average,
    Good,
    SaltWater,
}

fn ground_of(spec: GroundSpec) -> Result<Ground, String> {
    Ok(match spec {
        GroundSpec::Named(GroundName::Free) => Ground::Free {},
        GroundSpec::Named(GroundName::Perfect) => Ground::Perfect {},
        GroundSpec::Named(GroundName::Poor) => SOILS[0].ground(),
        GroundSpec::Named(GroundName::Average) => SOILS[1].ground(),
        GroundSpec::Named(GroundName::Good) => SOILS[2].ground(),
        GroundSpec::Named(GroundName::SaltWater) => SOILS[3].ground(),
        GroundSpec::Custom {
            permittivity,
            conductivity_s_m,
        } => {
            if !(permittivity >= 1.0 && conductivity_s_m >= 0.0) {
                return Err("ground needs permittivity >= 1 and conductivity >= 0".into());
            }
            Ground::Real {
                permittivity,
                conductivity_s_m,
            }
        }
    })
}

#[derive(Serialize, Deserialize, JsonSchema, Clone)]
pub struct FeedlineSpec {
    /// A cable name from list_presets.
    pub cable: String,
    pub length_m: f64,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum WireSpec {
    Copper,
    Lossless,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum TunerSpec {
    L,
    Pi,
    T,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone)]
pub struct BuildDesign {
    /// Template kind from list_templates.
    pub kind: String,
    /// Frequency the template is sized for, MHz.
    pub freq_mhz: f64,
    /// Dimensions to set, by key from describe_template. Others keep the template's
    /// starting values, which are reported as assumptions.
    #[serde(default)]
    pub dimensions: BTreeMap<String, f64>,
    /// Defaults to average ground (reported as an assumption).
    pub ground: Option<GroundSpec>,
    /// Defaults to copper.
    pub wire: Option<WireSpec>,
    pub feedline: Option<FeedlineSpec>,
    /// Loss in the feed transformer (e.g. an EFHW's 49:1), dB. Left out, a guess is used.
    pub transformer_loss_db: Option<f64>,
    /// A transformer, unun or balun from the component library (list_components), by name;
    /// "name@n" for a version, else the latest. Its sheet's loss against frequency replaces
    /// the guess, and its ratio sets the feed's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transformer: Option<String>,
    /// A matching network at the radio.
    pub tuner: Option<TunerSpec>,
    pub name: Option<String>,
}

/// A design kept by the server between calls. Serialised whole into provenance receipts,
/// so a result can be replayed from the receipt alone.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Design {
    pub antenna: Antenna,
    pub assumptions: Vec<String>,
    /// For a template design, the frequency it was sized for.
    pub sized_for_mhz: Option<f64>,
    /// The template it was built from, which the optimiser varies. None for loaded designs.
    pub template: Option<Template>,
}

impl Design {
    /// The antenna for another set of template dimensions, keeping everything that is not
    /// the wires (ground, wire loss, name, station) as this design has it.
    pub fn rebuild(&self, t: &Template) -> Antenna {
        let a = &self.antenna;
        let mut built = t.build(a.ground, a.wire_conductivity_s_m);
        built.name = a.name.clone();
        built.feed.transformer_loss_db = a.feed.transformer_loss_db;
        built.feedline = a.feedline.clone();
        built.tuner = a.tuner;
        built.measured = a.measured;
        built.loads = a.loads.clone();
        // parts from spec sheets, and the ratio and transformer they set
        built.components = a.components.clone();
        built.feed.transformer = a.feed.transformer.clone();
        built.feed.impedance_ratio = a.feed.impedance_ratio;
        built
    }
}

pub fn check_freq(freq_mhz: f64) -> Result<(), String> {
    if freq_mhz.is_finite() && (0.1..=3000.0).contains(&freq_mhz) {
        Ok(())
    } else {
        Err(format!("frequency {freq_mhz} MHz is outside 0.1..3000 MHz"))
    }
}

#[cfg(test)]
pub fn build_design(b: &BuildDesign) -> Result<Design, String> {
    build_design_with(b, None)
}

/// `build_design`, taking coax and transformers from a component library as well.
pub fn build_design_with(
    b: &BuildDesign,
    parts: Option<&crate::components::Parts>,
) -> Result<Design, String> {
    check_freq(b.freq_mhz)?;
    let kind = kind_of(&b.kind)?;
    let mut t = Template::sized(kind, b.freq_mhz);
    set_dimensions(&mut t, &b.dimensions)?;
    let before = dimensions(&t);
    t.constrain();
    let mut assumptions = Vec::new();
    for (was, now) in before.iter().zip(dimensions(&t)) {
        if (was.value - now.value).abs() > 1e-9 {
            assumptions.push(format!(
                "{} changed from {} to {} {}: the wire cannot reach that far",
                was.key, was.value, now.value, now.unit
            ));
        }
    }
    for d in dimensions(&t) {
        if !b.dimensions.contains_key(&d.key) {
            let why = if d.site_dependent {
                "NOT given, a site choice the user should confirm"
            } else {
                "template starting value"
            };
            assumptions.push(format!("{} = {} {} ({why})", d.key, d.value, d.unit));
        }
    }
    let ground = match b.ground {
        Some(g) => ground_of(g)?,
        None => {
            assumptions.push("ground = average soil (NOT given)".into());
            SOILS[1].ground()
        }
    };
    let copper = match b.wire {
        Some(WireSpec::Lossless) => false,
        Some(WireSpec::Copper) => true,
        None => {
            assumptions.push("wire = copper (NOT given)".into());
            true
        }
    };
    let mut a = t.build(ground, copper.then_some(model::COPPER_S_M));
    a.name = b
        .name
        .clone()
        .unwrap_or_else(|| format!("{} for {} MHz", kind.label(), b.freq_mhz));
    a.feed.transformer_loss_db = b.transformer_loss_db;
    match &b.feedline {
        Some(f) => {
            let mut cable = f.cable.clone();
            if rf::cable(&cable).is_none() {
                let spec = match parts {
                    Some(parts) => parts.coax(&cable)?,
                    None => None,
                };
                if let Some(spec) = spec {
                    assumptions.push(format!(
                        "coax {} from its manufacturer's sheet ({})",
                        spec.name,
                        spec.source.cite()
                    ));
                    cable = spec.name.clone();
                    a.components.coax.push(spec);
                }
            }
            a.feedline = Some(model::Feedline {
                cable,
                length_m: f.length_m,
            })
        }
        None => assumptions
            .push("no feedline: the power budget starts at the antenna feed (NOT given)".into()),
    }
    if let Some(name) = &b.transformer {
        if b.transformer_loss_db.is_some() {
            return Err("give transformer or transformer_loss_db, not both".into());
        }
        let parts = parts.ok_or("this server has no component library")?;
        let spec = parts.transformer(name)?;
        if (spec.ratio - a.feed.impedance_ratio).abs() > 1e-9 {
            assumptions.push(format!(
                "feed ratio {}:1 from {} (the template's is {}:1)",
                spec.ratio, spec.name, a.feed.impedance_ratio
            ));
        }
        assumptions.push(format!(
            "transformer {} from its manufacturer's sheet ({})",
            spec.name,
            spec.source.cite()
        ));
        a.feed.impedance_ratio = spec.ratio;
        a.feed.transformer = Some(spec.name.clone());
        a.components.transformer.push(spec);
    }
    a.tuner = b.tuner.map(|k| {
        model::TunerSettings::new(match k {
            TunerSpec::L => model::TunerKind::L,
            TunerSpec::Pi => model::TunerKind::Pi,
            TunerSpec::T => model::TunerKind::T,
        })
    });
    rf::check_station(&a)?;
    Ok(Design {
        antenna: a,
        assumptions,
        sized_for_mhz: Some(b.freq_mhz),
        template: Some(t),
    })
}

/// The machine this server runs on, for messages about its file paths.
pub fn host() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "the machine wirecraft-mcp runs on".into())
}

/// A path on this server's machine: say whose disk it was looked for on, since the agent's
/// own files may be on another computer.
pub fn path_error(path: &Path, e: impl std::fmt::Display) -> String {
    format!(
        "{} on {}: {e}. Paths are on the server's machine; to bring in a file from \
         elsewhere, pass its contents as `text`",
        path.display(),
        host()
    )
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TextFormat {
    /// wirecraft project file, as export_design writes it.
    Toml,
    /// NEC-2 deck.
    Nec,
}

/// A design from a project file's or NEC deck's text.
pub fn design_from_text(text: &str, format: TextFormat, from: &str) -> Result<Design, String> {
    let mut assumptions = Vec::new();
    let antenna = match format {
        TextFormat::Nec => {
            let got = nec::import(text).map_err(|e| format!("{from}: {e}"))?;
            assumptions.extend(got.warnings.iter().map(|w| format!("import: {w}")));
            got.antenna
        }
        TextFormat::Toml => Antenna::from_toml(text).map_err(|e| format!("{from}: {e}"))?,
    };
    if antenna.wires.is_empty() {
        return Err(format!("{from}: no wires"));
    }
    rf::check_station(&antenna)?;
    assumptions.push(format!("loaded from {from}"));
    Ok(Design {
        antenna,
        assumptions,
        sized_for_mhz: None,
        template: None,
    })
}

/// A project file (.toml) or NEC deck (.nec) on this server's disk.
/// A design file's text, its format, and a label saying where it came from.
pub fn read_design_file(path: &Path) -> Result<(String, TextFormat, String), String> {
    let bytes = std::fs::read(path).map_err(|e| path_error(path, e))?;
    let is_deck = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nec"));
    let from = format!("{} on {}", path.display(), host());
    if is_deck {
        // decks from old tools may carry Latin-1 comments
        Ok((
            String::from_utf8_lossy(&bytes).into_owned(),
            TextFormat::Nec,
            from,
        ))
    } else {
        let text = String::from_utf8(bytes).map_err(|e| path_error(path, e))?;
        Ok((text, TextFormat::Toml, from))
    }
}

#[derive(Serialize, JsonSchema)]
pub struct WireOut {
    pub name: String,
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub length_m: f64,
    pub diameter_mm: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct DesignSummary {
    pub design_id: String,
    pub name: String,
    /// Metres; z is height above ground, x and y are horizontal.
    pub wires: Vec<WireOut>,
    pub ground: String,
    /// Horizontal distance between the furthest-apart wire ends, metres.
    pub horizontal_span_m: f64,
    pub highest_point_m: f64,
    pub lowest_point_m: f64,
    pub feed: String,
    pub feedline: Option<String>,
    /// Everything not given by the user and defaulted by the server. Tell the user.
    pub assumptions: Vec<String>,
}

pub fn ground_text(g: Ground) -> String {
    match g {
        Ground::Free {} => "free space".into(),
        Ground::Perfect {} => "perfect ground".into(),
        real @ Ground::Real {
            permittivity,
            conductivity_s_m,
        } => {
            let name = Soil::of(real).map_or("custom ground", |s| s.label);
            format!("{name} (relative permittivity {permittivity}, {conductivity_s_m} S/m)")
        }
    }
}

pub fn summary(id: &str, d: &Design) -> DesignSummary {
    let a = &d.antenna;
    let points: Vec<[f64; 3]> = a.wires.iter().flat_map(|w| [w.start, w.end]).collect();
    let mut span: f64 = 0.0;
    for p in &points {
        for q in &points {
            span = span.max((p[0] - q[0]).hypot(p[1] - q[1]));
        }
    }
    let heights = points.iter().map(|p| p[2]);
    let feed = &a.feed;
    DesignSummary {
        design_id: id.into(),
        name: a.name.clone(),
        wires: a
            .wires
            .iter()
            .map(|w| WireOut {
                name: w.name.clone(),
                start: w.start.map(|v| round(v, 3)),
                end: w.end.map(|v| round(v, 3)),
                length_m: round(w.length_m(), 3),
                diameter_mm: w.diameter_mm,
            })
            .collect(),
        ground: ground_text(a.ground),
        horizontal_span_m: round(span, 3),
        highest_point_m: round(heights.clone().fold(f64::MIN, f64::max), 3),
        lowest_point_m: round(heights.fold(f64::MAX, f64::min), 3),
        feed: format!(
            "wire {:?} at {:.2} of its length, {}:1 transformer to {} ohm line",
            feed.wire, feed.at, feed.impedance_ratio, feed.z0_ohm
        ),
        feedline: a
            .feedline
            .as_ref()
            .map(|f| format!("{} m of {}", f.length_m, f.cable)),
        assumptions: d.assumptions.clone(),
    }
}

// ---------------------------------------------------------------- analysis

#[derive(Serialize, JsonSchema)]
pub struct Impedance {
    pub r_ohm: f64,
    pub x_ohm: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct Swr {
    pub value: f64,
    pub reference_ohm: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct LossShares {
    pub wire_and_loads_pct: f64,
    /// Absent in free space.
    pub ground_pct: Option<f64>,
    pub far_field_pct: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct Peak {
    pub gain_dbi: f64,
    /// Degrees above the horizon: the takeoff angle of the main lobe.
    pub elevation_deg: f64,
    /// Degrees from +x towards +y.
    pub azimuth_deg: f64,
}

/// Gain at one elevation, read off the engine's 5 degree samples (nothing interpolated).
#[derive(Serialize, JsonSchema)]
pub struct AtElevation {
    /// Degrees above the horizon.
    pub elevation_deg: f64,
    /// The strongest direction at this elevation.
    pub best_dbi: f64,
    /// Degrees from +x towards +y. Of equal maxima, the smallest azimuth.
    pub best_azimuth_deg: f64,
    /// Towards the azimuth asked for, if one was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub towards_dbi: Option<f64>,
    /// Ground distance of one sky-wave hop at this angle via a layer at layer_km, if asked:
    /// geometry only, not a prediction that the band is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub one_hop_km: Option<f64>,
    /// Both figures moved at most 0.2 dB when the mesh was made twice as fine.
    pub reliable: bool,
}

/// Which elevations analyze reports gain at, and towards which azimuth.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Default)]
pub struct Elevations {
    /// Degrees above the horizon, multiples of 5 from 0 to 90, at most 19: e.g. [5, 10, 15,
    /// 20] for DX, [60, 75, 90] for NVIS.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elevations_deg: Vec<f64>,
    /// Also report gain towards this azimuth (degrees from +x towards +y, a multiple of 5),
    /// e.g. the direction of a target region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub azimuth_deg: Option<f64>,
    /// Also give each elevation's one-hop ground distance via a reflecting layer this high,
    /// km: about 300 for F2 (most HF DX), 110 for E. One hop covers at most about 3800 km
    /// via F2; beyond that signals take several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_km: Option<f64>,
}

const ANGLE_STEP_DEG: f64 = 5.0;

fn on_grid(v: f64) -> bool {
    v.is_finite() && (v / ANGLE_STEP_DEG - (v / ANGLE_STEP_DEG).round()).abs() < 1e-9
}

impl Elevations {
    fn check(&self, grounded: bool) -> Result<(), String> {
        if grounded && self.elevations_deg.iter().any(|&e| e < 2.5) {
            return Err(
                "elevation 0: over ground the horizon is a null (the engine gives -999 dBi); \
                 the lowest useful sample is 5 degrees"
                    .into(),
            );
        }
        if self.elevations_deg.len() > 19 {
            return Err("at most 19 elevations".into());
        }
        if let Some(e) = self
            .elevations_deg
            .iter()
            .find(|&&e| !(on_grid(e) && (0.0..=90.0).contains(&e)))
        {
            return Err(format!(
                "elevation {e}: the engine samples every 5 degrees from 0 to 90, so give \
                 multiples of 5 (nothing is interpolated)"
            ));
        }
        if let Some(h) = self.layer_km {
            if self.elevations_deg.is_empty() {
                return Err("layer_km needs elevations_deg".into());
            }
            if !(50.0..=1000.0).contains(&h) {
                return Err(format!(
                    "layer_km {h}: reflecting layers sit between about 90 and 500 km \
                     (give 50 to 1000)"
                ));
            }
        }
        if let Some(az) = self.azimuth_deg {
            if self.elevations_deg.is_empty() {
                return Err("azimuth_deg needs elevations_deg".into());
            }
            if !on_grid(az) {
                return Err(format!("azimuth {az}: give a multiple of 5 degrees"));
            }
        }
        Ok(())
    }

    fn read(&self, c: &nec::Convergence) -> Option<Vec<AtElevation>> {
        if self.elevations_deg.is_empty() {
            return None;
        }
        let close = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => (a - b).abs() <= nec::MAX_GAIN_CHANGE_DB,
            _ => false,
        };
        Some(
            self.elevations_deg
                .iter()
                .filter_map(|&e| {
                    let (az, best) = c.fine.best_at_elevation(e)?;
                    let coarse_best = c.coarse.best_at_elevation(e).map(|b| b.1);
                    let towards = self.azimuth_deg.map(|a| c.fine.gain_at(e, a));
                    let towards_ok = self
                        .azimuth_deg
                        .is_none_or(|a| close(c.fine.gain_at(e, a), c.coarse.gain_at(e, a)));
                    Some(AtElevation {
                        elevation_deg: e,
                        best_dbi: round(best, 2),
                        best_azimuth_deg: az,
                        towards_dbi: towards.flatten().map(|g| round(g, 2)),
                        one_hop_km: self.layer_km.map(|h| round(rf::hop::one_hop_km(e, h), -1)),
                        reliable: close(Some(best), coarse_best) && towards_ok,
                    })
                })
                .collect(),
        )
    }
}

#[derive(Serialize, JsonSchema)]
pub struct MeshChange {
    pub impedance_pct: f64,
    pub gain_db: f64,
    pub efficiency_points: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct Stage {
    pub name: &'static str,
    pub watts_lost: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct BudgetOut {
    pub power_w: f64,
    pub losses: Vec<Stage>,
    pub far_field_w: f64,
    /// At the radio end of the coax, before any tuner. Absent without a feedline.
    pub at_radio: Option<AtRadio>,
    pub tuner: Option<String>,
    pub reliable: bool,
    pub notes: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct AtRadio {
    pub r_ohm: f64,
    pub x_ohm: f64,
    pub swr: f64,
}

/// A value with the server's verdict on it. Never present an unreliable value as an answer.
#[derive(Serialize, JsonSchema)]
pub struct Checked<T> {
    pub value: T,
    pub reliable: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct FreqOut {
    pub freq_mhz: f64,
    pub feed_impedance: Checked<Impedance>,
    pub swr_at_feed: Checked<Swr>,
    pub losses: Checked<LossShares>,
    pub peak: Option<Checked<Peak>>,
    /// Gain at the elevations asked for (elevations_deg). Below about 5 degrees, real
    /// ground's ground wave and terrain matter and NEC-2 does not model them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_elevations: Option<Vec<AtElevation>>,
    /// How much the results moved when the mesh was made twice as fine. Reliable means
    /// impedance within 5%, gain within 0.2 dB, efficiency within 2 points.
    pub mesh_change: MeshChange,
    /// Segment count of the finer of the two meshes.
    #[schemars(schema_with = "count_schema")]
    pub segments: u32,
    /// Where the transmitter's power goes. Absent when it cannot be worked out.
    pub budget: Option<BudgetOut>,
    pub budget_error: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct Analysis {
    pub design_id: String,
    pub results: Vec<FreqOut>,
    pub assumptions: Vec<String>,
    pub source: String,
    pub engine_seconds: f64,
}

pub fn pct(v: f64) -> f64 {
    round(100.0 * v, 1)
}

/// A plain non-negative integer: clients warn on schemars' "uint32" format.
pub fn count_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "integer", "minimum": 0})
}

/// `count_schema`, or null.
pub fn maybe_count_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["integer", "null"], "minimum": 0})
}

/// Results carry no more digits than they are worth.
pub fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

fn check_freqs(freqs: &[f64]) -> Result<(), String> {
    if freqs.is_empty() {
        return Err("give at least one frequency".into());
    }
    if freqs.len() > MAX_ANALYZE_FREQS {
        return Err(format!(
            "at most {MAX_ANALYZE_FREQS} frequencies per analyze call; split it up"
        ));
    }
    freqs.iter().try_for_each(|&f| check_freq(f))
}

/// Geometry errors stop the analysis; warnings come back with the results.
pub fn geometry(a: &Antenna, freq_mhz: f64) -> Result<(Mesh, Vec<String>), String> {
    let mesh = Mesh::new(a, freq_mhz);
    let issues = model::check(a, &mesh, freq_mhz);
    let errors: Vec<String> = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .map(ToString::to_string)
        .collect();
    if !errors.is_empty() {
        return Err(format!("{freq_mhz} MHz: {}", errors.join("; ")));
    }
    Ok((mesh, issues.iter().map(ToString::to_string).collect()))
}

fn budget_of(a: &Antenna, c: &Convergence, power_w: f64) -> Result<BudgetOut, String> {
    let r = &c.fine;
    let losses = r.losses().ok_or("no average gain in the engine listing")?;
    let shares = rf::Shares {
        conductors: losses.conductors,
        ground: losses.ground,
        far_field: losses.far_field,
    };
    let simulated = rf::Complex64::new(r.feed.r_ohm, r.feed.x_ohm);
    let p = rf::predict(a, r.freq_mhz, simulated, shares, power_w)?;
    let b = &p.budget;
    let shaky = a.feedline.is_some() && !p.used_measurement && !c.impedance_ok();
    let mut notes = p.notes.clone();
    if shaky {
        notes.push("coax loss rests on an unconverged feed impedance".into());
    }
    Ok(BudgetOut {
        power_w,
        losses: b
            .losses
            .iter()
            .map(|s| Stage {
                name: s.name,
                watts_lost: round(s.watts, 2),
            })
            .collect(),
        far_field_w: round(b.far_field_w, 2),
        at_radio: a.feedline.as_ref().map(|_| AtRadio {
            r_ohm: round(b.at_radio.re, 1),
            x_ohm: round(b.at_radio.im, 1),
            swr: round(b.swr_at_radio, 2),
        }),
        tuner: b.network.as_ref().map(|n| {
            let parts: Vec<String> = n
                .elements
                .iter()
                .map(|e| {
                    let place = if e.series { "series" } else { "shunt" };
                    match e.part {
                        rf::Part::InductorUh(v) => format!("{place} {v:.2} uH"),
                        rf::Part::CapacitorPf(v) => format!("{place} {v:.0} pF"),
                    }
                })
                .collect();
            format!(
                "{} (load side first), {:.0}% efficient",
                parts.join(", "),
                100.0 * n.efficiency
            )
        }),
        reliable: c.pattern_ok() && !shaky,
        notes,
    })
}

pub fn engine_name(engine: &Path) -> String {
    format!(
        "NEC-2 method of moments ({}), solved on two meshes; losses beyond the antenna from \
         wirecraft's rf models",
        engine.file_name().map_or_else(
            || engine.display().to_string(),
            |n| n.to_string_lossy().into()
        )
    )
}

pub fn analyze(
    engine: &Path,
    id: &str,
    d: &Design,
    freqs: &[f64],
    power_w: Option<f64>,
    angles: &Elevations,
) -> Result<Analysis, String> {
    check_freqs(freqs)?;
    angles.check(d.antenna.is_grounded())?;
    let power_w = power_w.unwrap_or(DEFAULT_POWER_W);
    if !(power_w.is_finite() && power_w > 0.0) {
        return Err("power must be a positive number of watts".into());
    }
    let a = &d.antenna;
    let started = Instant::now();
    let mut results = Vec::new();
    for &freq in freqs {
        let (mesh, mut warnings) = geometry(a, freq)?;
        let c = nec::converge(engine, a, freq).map_err(|e| format!("{freq} MHz: {e}"))?;
        let r = &c.fine;
        let (z_ok, p_ok) = (c.impedance_ok(), c.pattern_ok());
        let losses = r.losses().ok_or("no average gain in the engine listing")?;
        if !z_ok {
            warnings.push(format!(
                "feed impedance moved {:.0}% between meshes: impedance and SWR are not \
                 reliable here (end-fed wires are a known case)",
                100.0 * c.impedance_change()
            ));
        }
        if d.sized_for_mhz.is_some_and(|f| (f - freq).abs() > 0.02 * f) {
            warnings.push("this frequency is not the one the template was sized for".into());
        }
        let (budget, budget_error) = match budget_of(a, &c, power_w) {
            Ok(b) => (Some(b), None),
            Err(e) => (None, Some(e)),
        };
        results.push(FreqOut {
            freq_mhz: freq,
            feed_impedance: Checked {
                value: Impedance {
                    r_ohm: round(r.feed.r_ohm, 1),
                    x_ohm: round(r.feed.x_ohm, 1),
                },
                reliable: z_ok,
            },
            swr_at_feed: Checked {
                value: Swr {
                    value: round(r.feed.swr(a.feed.reference_ohm()), 2),
                    reference_ohm: a.feed.reference_ohm(),
                },
                reliable: z_ok,
            },
            losses: Checked {
                value: LossShares {
                    wire_and_loads_pct: pct(losses.conductors),
                    ground_pct: a.is_grounded().then(|| pct(losses.ground)),
                    far_field_pct: pct(losses.far_field),
                },
                reliable: p_ok,
            },
            peak: r.peak().map(|p| Checked {
                value: Peak {
                    gain_dbi: round(p.gain_dbi, 2),
                    elevation_deg: 90.0 - p.theta_deg,
                    azimuth_deg: p.phi_deg % 360.0,
                },
                reliable: p_ok,
            }),
            at_elevations: angles.read(&c),
            mesh_change: MeshChange {
                impedance_pct: pct(c.impedance_change()),
                gain_db: round(c.gain_change_db(), 2),
                efficiency_points: pct(c.efficiency_change()),
            },
            segments: mesh.refined().segments.iter().sum(),
            budget,
            budget_error,
            warnings,
        });
    }
    Ok(Analysis {
        design_id: id.into(),
        results,
        assumptions: d.assumptions.clone(),
        source: engine_name(engine),
        engine_seconds: started.elapsed().as_secs_f64(),
    })
}

/// Where an analyser was connected.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Plane {
    /// At the antenna: the 50 ohm side of any transformer, or the feed if there is none.
    Antenna,
    /// At the radio end of the design's coax.
    Radio,
}

impl From<Plane> for model::MeasuredAt {
    fn from(p: Plane) -> Self {
        match p {
            Plane::Antenna => model::MeasuredAt::Antenna,
            Plane::Radio => model::MeasuredAt::Radio,
        }
    }
}

#[derive(Serialize, JsonSchema)]
pub struct ZSwr {
    pub r_ohm: f64,
    pub x_ohm: f64,
    /// Against 50 ohm. Null where the reflection is 1 or more (negative resistance: an
    /// analyser reading near an open, or a calibration error).
    pub swr: Option<f64>,
}

/// An SWR for JSON, which has no infinity.
fn finite(swr: f64) -> Option<f64> {
    swr.is_finite().then(|| round(swr, 2))
}

fn z_swr(z: rf::Complex64) -> ZSwr {
    ZSwr {
        r_ohm: round(z.re, 1),
        x_ohm: round(z.im, 1),
        swr: finite(rf::swr(z, rf::vna::REFERENCE_OHM)),
    }
}

#[derive(Serialize, JsonSchema)]
pub struct CompareRow {
    pub freq_mhz: f64,
    /// From the sweep, interpolated to this frequency.
    pub measured: ZSwr,
    /// Finer mesh, carried to where the analyser was.
    pub simulated: ZSwr,
    /// The simulated impedance moved at most 5% between meshes.
    pub converged: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct LowestSwr {
    pub freq_mhz: f64,
    /// Null if no point has a reflection below 1.
    pub swr: Option<f64>,
}

#[derive(Serialize, JsonSchema)]
pub struct Comparison {
    pub design_id: String,
    pub at: Plane,
    pub rows: Vec<CompareRow>,
    pub measured_lowest: LowestSwr,
    /// Finer mesh; only as precise as step_mhz.
    pub simulated_lowest: LowestSwr,
    pub coarse_mesh_lowest: LowestSwr,
    /// Simulated lowest-SWR frequency minus the measured one, percent of the measured.
    pub shift_pct: f64,
    pub step_mhz: f64,
    /// Share of rows whose simulated impedance converged.
    pub converged_share: f64,
    pub source: String,
}

/// Lay an analyser's sweep (Touchstone .s1p text) over the simulation of the same range.
pub fn compare_measurement(
    engine: &Path,
    id: &str,
    d: &Design,
    touchstone: &str,
    at: Plane,
    points: Option<u32>,
) -> Result<Comparison, String> {
    use rf::vna;
    let m = vna::Sweep::from_touchstone(touchstone)?;
    let a = &d.antenna;
    let (lo, hi) = m.range_mhz();
    check_freq(lo)?;
    check_freq(hi)?;
    // time one solve, and simulate as many points as fit in about CONFIRM_SECONDS: a
    // design whose loads need one engine run per frequency gets fewer, never a long wait
    // (a replay passes the count the receipt used, so timing cannot change the result)
    let mesh = crate::jobs::sweep_mesh(
        a,
        nec::Sweep {
            start_mhz: lo,
            step_mhz: hi - lo,
            count: 2,
        },
    )?;
    let count = match points {
        Some(n) => n,
        None => {
            let started = std::time::Instant::now();
            nec::solve(
                engine,
                a,
                &mesh.refined(),
                nec::Sweep::single(hi),
                nec::Request::Impedance,
            )
            .map_err(|e| e.to_string())?;
            let per_run = started.elapsed().as_secs_f64().max(1e-3);
            ((crate::jobs::CONFIRM_SECONDS / (2.0 * per_run)).floor() as u32).max(5)
        }
    };
    let points = vna::simulation_points(&m, count);
    let sweep = nec::Sweep {
        start_mhz: points.0,
        step_mhz: points.1,
        count: points.2,
    };
    let (coarse, fine) = nec::impedance_two_meshes(engine, a, sweep).map_err(|e| e.to_string())?;
    let z = |r: &[nec::FreqResult]| -> Vec<rf::Complex64> {
        r.iter()
            .map(|r| rf::Complex64::new(r.feed.r_ohm, r.feed.x_ohm))
            .collect()
    };
    let freqs = vna::frequencies(points);
    let c = vna::compare(a, &m, at.into(), &freqs, &z(&coarse), &z(&fine))?;
    let lowest = |(f, s): (f64, f64)| LowestSwr {
        freq_mhz: round(f, 4),
        swr: finite(s),
    };
    Ok(Comparison {
        design_id: id.into(),
        at,
        rows: c
            .rows
            .iter()
            .map(|r| CompareRow {
                freq_mhz: round(r.freq_mhz, 4),
                measured: z_swr(r.measured),
                simulated: z_swr(r.simulated),
                converged: r.converged(nec::MAX_IMPEDANCE_CHANGE),
            })
            .collect(),
        measured_lowest: lowest(c.measured_lowest),
        simulated_lowest: lowest(c.simulated_lowest),
        coarse_mesh_lowest: lowest(c.coarse_lowest),
        shift_pct: round(c.shift_pct(), 2),
        step_mhz: round(c.step_mhz, 4),
        converged_share: round(c.converged_share(nec::MAX_IMPEDANCE_CHANGE), 2),
        source: engine_name(engine),
    })
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Cut {
    /// Gain against elevation, through one azimuth and its opposite.
    Elevation,
    /// Gain around the compass at one elevation.
    Azimuth,
}

#[derive(Serialize, JsonSchema)]
pub struct CutPoint {
    pub angle_deg: f64,
    pub gain_dbi: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct PatternOut {
    pub design_id: String,
    pub freq_mhz: f64,
    pub cut: &'static str,
    /// For an elevation cut, the azimuth it goes through; for an azimuth cut, the elevation.
    pub through_deg: f64,
    /// Elevation cut: 0 = horizon towards `through_deg`, 90 = overhead, 180 = horizon
    /// behind. Azimuth cut: degrees from +x towards +y. 5 degree steps.
    pub points: Vec<CutPoint>,
    pub reliable: bool,
    pub source: String,
}

pub fn pattern(
    engine: &Path,
    id: &str,
    d: &Design,
    freq_mhz: f64,
    cut: Cut,
    through_deg: Option<f64>,
) -> Result<PatternOut, String> {
    check_freq(freq_mhz)?;
    geometry(&d.antenna, freq_mhz)?;
    let c = nec::converge(engine, &d.antenna, freq_mhz).map_err(|e| e.to_string())?;
    let r = &c.fine;
    let (theta, phi) = r.cut_angles().ok_or("no pattern from the engine")?;
    // the pattern is sampled every 5 degrees
    let snap = |v: f64| (v / 5.0).round() * 5.0;
    let (through, points) = match cut {
        Cut::Elevation => {
            let phi = through_deg.map_or(phi, |v| snap(v.rem_euclid(360.0)));
            (phi, r.elevation_cut(phi))
        }
        Cut::Azimuth => {
            let elevation = through_deg.map_or(90.0 - theta, |v| snap(v.clamp(0.0, 90.0)));
            (elevation, r.azimuth_cut(90.0 - elevation))
        }
    };
    Ok(PatternOut {
        design_id: id.into(),
        freq_mhz,
        cut: match cut {
            Cut::Elevation => "elevation",
            Cut::Azimuth => "azimuth",
        },
        through_deg: through,
        points: points
            .into_iter()
            .map(|(angle_deg, gain_dbi)| CutPoint {
                angle_deg,
                gain_dbi,
            })
            .collect(),
        reliable: c.pattern_ok(),
        source: engine_name(engine),
    })
}

#[derive(Deserialize, JsonSchema, Clone, Copy, Default, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum ViewName {
    /// The app's starting 3D angle: a little round from the side and a little above.
    #[default]
    Oblique,
    /// Level, square to the longest horizontal wire, so it runs across the picture. Shows
    /// slope, sag-free shape and heights.
    Side,
    /// Level, looking along the longest horizontal wire.
    End,
    /// From straight above: x to the right, y up. Shows the layout on the ground.
    Top,
}

#[derive(Deserialize, JsonSchema, Clone, Copy, Default, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum OverlayName {
    #[default]
    None,
    /// Radiation pattern surface at freq_mhz (shape and gain only, not size in metres).
    Pattern,
    /// Current along the wires at freq_mhz.
    Current,
}

pub struct Rendered {
    pub png: Vec<u8>,
    pub svg: String,
    /// What the picture shows, for the agent and the user.
    pub caption: String,
}

/// Turn that puts the antenna's longest horizontal wire across the picture, left to right.
/// A vertical with no horizontal wire keeps x across.
fn side_on_yaw(a: &Antenna) -> f64 {
    let run = |w: &model::Wire| (w.end[0] - w.start[0]).hypot(w.end[1] - w.start[1]);
    a.wires
        .iter()
        .filter(|w| run(w) > 1e-6)
        .max_by(|p, q| run(p).total_cmp(&run(q)))
        .map_or(0.0, |w| {
            let (dx, dy) = (w.end[0] - w.start[0], w.end[1] - w.start[1]);
            // right = x cos(yaw) - y sin(yaw) lies along (dx, dy); either sense will do,
            // so keep the turn within +/-90 degrees
            let yaw = (-dy).atan2(dx);
            if yaw > std::f64::consts::FRAC_PI_2 {
                yaw - std::f64::consts::PI
            } else if yaw <= -std::f64::consts::FRAC_PI_2 - 1e-9 {
                yaw + std::f64::consts::PI
            } else {
                yaw
            }
        })
}

fn angle_of(
    a: &Antenna,
    view: ViewName,
    turn_deg: Option<f64>,
    tilt_deg: Option<f64>,
) -> view::Angle {
    use std::f64::consts::FRAC_PI_2;
    let preset = match view {
        ViewName::Oblique => view::Angle::default(),
        ViewName::Side => view::Angle {
            yaw: side_on_yaw(a),
            pitch: 0.0,
        },
        ViewName::End => view::Angle {
            yaw: side_on_yaw(a) - FRAC_PI_2,
            pitch: 0.0,
        },
        ViewName::Top => view::Angle {
            yaw: 0.0,
            pitch: FRAC_PI_2,
        },
    };
    view::Angle {
        yaw: turn_deg.map_or(preset.yaw, f64::to_radians),
        pitch: tilt_deg.map_or(preset.pitch, |t| t.clamp(0.0, 90.0).to_radians()),
    }
}

pub struct RenderRequest {
    pub view: ViewName,
    pub turn_deg: Option<f64>,
    pub tilt_deg: Option<f64>,
    pub overlay: OverlayName,
    pub freq_mhz: Option<f64>,
    pub width: u32,
    pub height: u32,
}

/// Draw a design as the app's 3D view does. An overlay costs one two-mesh solve.
pub fn render(engine: &Path, id: &str, d: &Design, q: &RenderRequest) -> Result<Rendered, String> {
    use crate::render::{self, Overlay, Picture};
    let side = render::MIN_SIDE_PX..=render::MAX_SIDE_PX;
    if !side.contains(&q.width) || !side.contains(&q.height) {
        return Err(format!(
            "width and height must be {}..{} px",
            render::MIN_SIDE_PX,
            render::MAX_SIDE_PX
        ));
    }
    let angle = angle_of(&d.antenna, q.view, q.turn_deg, q.tilt_deg);
    let solved = match q.overlay {
        OverlayName::None => None,
        _ => {
            let freq = q.freq_mhz.ok_or("an overlay needs freq_mhz")?;
            check_freq(freq)?;
            geometry(&d.antenna, freq)?;
            Some(nec::converge(engine, &d.antenna, freq).map_err(|e| e.to_string())?)
        }
    };
    let overlay = match (q.overlay, &solved) {
        (OverlayName::Pattern, Some(c)) => Overlay::Pattern(&c.fine),
        (OverlayName::Current, Some(c)) => Overlay::Current(&c.fine),
        _ => Overlay::None,
    };
    let mut title = format!("{} ({id})", d.antenna.name);
    if let Some(f) = q.freq_mhz.filter(|_| solved.is_some()) {
        let _ = std::fmt::Write::write_fmt(&mut title, format_args!(", {f} MHz"));
    }
    let picture = Picture {
        antenna: &d.antenna,
        angle,
        overlay,
        width: q.width,
        height: q.height,
        title,
    };
    let (svg, notes) = render::svg(&picture)?;
    let png = render::png(&svg)?;
    let mut caption = format!(
        "{:?} view of {id} (turn {:.0} deg, tilt {:.0} deg), {}x{} px. {}.",
        q.view,
        angle.yaw.to_degrees(),
        angle.pitch.to_degrees(),
        q.width,
        q.height,
        notes[1..].join("; ")
    );
    if let Some(c) = &solved {
        let verdict = if c.pattern_ok() {
            "converged"
        } else {
            "NOT converged: do not rely on its shape"
        };
        caption.push_str(&format!(" Pattern and currents {verdict}."));
    }
    caption.push_str(
        " Read dimensions from build_design/analyze results, not by measuring the picture.",
    );
    Ok(Rendered { png, svg, caption })
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// wirecraft project file, opens in the app.
    Toml,
    /// NEC-2 deck for other tools; needs a frequency.
    Nec,
}

/// The file's text. Writing it out is the caller's business.
pub fn export(d: &Design, format: Format, freq_mhz: Option<f64>) -> Result<String, String> {
    match format {
        Format::Toml => d.antenna.to_toml().map_err(|e| e.to_string()),
        Format::Nec => {
            let freq = freq_mhz.ok_or("a .nec deck needs freq_mhz")?;
            check_freq(freq)?;
            let (mesh, _) = geometry(&d.antenna, freq)?;
            let request = Request::Pattern { step_deg: 5 };
            nec::deck(&d.antenna, &mesh, Sweep::single(freq), request).map_err(|e| e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn efhw(dims: &[(&str, f64)]) -> BuildDesign {
        BuildDesign {
            kind: "efhw".into(),
            freq_mhz: 7.1,
            dimensions: dims.iter().map(|&(k, v)| (k.to_string(), v)).collect(),
            ground: None,
            wire: None,
            feedline: None,
            transformer_loss_db: None,
            transformer: None,
            tuner: None,
            name: None,
        }
    }

    #[test]
    fn every_template_lists_its_heights_as_site_dependent() {
        for k in Kind::ALL {
            let d = describe_template(kind_id(k), 14.2).unwrap();
            assert!(d.dimensions.iter().any(|d| d.site_dependent), "{k:?}");
            assert!(d.dimensions.iter().any(|d| !d.site_dependent), "{k:?}");
        }
    }

    #[test]
    fn dimension_keys_round_trip() {
        let d = build_design(&efhw(&[
            ("wire_length_m", 20.0),
            ("feed_height_m", 20.0),
            ("far_end_height_m", 30.0),
        ]))
        .unwrap();
        let radiator = &d.antenna.wires[0];
        assert!((radiator.length_m() - 20.0).abs() < 1e-9);
        assert_eq!((radiator.start[2], radiator.end[2]), (20.0, 30.0));
        let s = summary("d1", &d);
        assert!((s.horizontal_span_m - 300f64.sqrt()).abs() < 1e-3);
    }

    #[test]
    fn defaults_are_reported_and_site_choices_flagged() {
        let d = build_design(&efhw(&[])).unwrap();
        let all = d.assumptions.join("\n");
        assert!(all.contains("feed_height_m") && all.contains("NOT given, a site choice"));
        assert!(all.contains("ground = average soil"));
        assert!(all.contains("no feedline"));
        let given = build_design(&BuildDesign {
            ground: Some(GroundSpec::Named(GroundName::Good)),
            wire: Some(WireSpec::Copper),
            ..efhw(&[("feed_height_m", 10.0), ("far_end_height_m", 10.0)])
        })
        .unwrap();
        let all = given.assumptions.join("\n");
        assert!(!all.contains("ground =") && !all.contains("wire ="));
        assert!(!all.contains("feed_height_m"));
    }

    #[test]
    fn bad_input_is_refused() {
        assert!(build_design(&efhw(&[("height_m", 10.0)])).is_err());
        assert!(build_design(&efhw(&[("wire_length_m", -1.0)])).is_err());
        assert!(build_design(&BuildDesign {
            kind: "loop".into(),
            ..efhw(&[])
        })
        .is_err());
        let bad_cable = BuildDesign {
            feedline: Some(FeedlineSpec {
                cable: "RG-999".into(),
                length_m: 10.0,
            }),
            ..efhw(&[])
        };
        assert!(build_design(&bad_cable).is_err());
    }

    #[test]
    fn an_unreachable_far_end_is_pulled_in_and_said_so() {
        let d = build_design(&efhw(&[
            ("wire_length_m", 20.0),
            ("feed_height_m", 5.0),
            ("far_end_height_m", 30.0),
        ]))
        .unwrap();
        assert!(d.assumptions[0].contains("far_end_height_m changed from 30 to 25"));
    }

    #[test]
    fn ground_names_parse() {
        let g: GroundSpec = serde_json::from_str("\"salt_water\"").unwrap();
        assert_eq!(ground_of(g).unwrap(), SOILS[3].ground());
        let g: GroundSpec =
            serde_json::from_str(r#"{"permittivity": 10, "conductivity_s_m": 0.01}"#).unwrap();
        assert!(matches!(ground_of(g).unwrap(), Ground::Real { .. }));
        assert!(serde_json::from_str::<GroundSpec>("\"clay\"").is_err());
    }

    #[test]
    fn analyze_flags_the_end_fed_impedance() {
        let engine = nec::default_engine();
        let d = build_design(&BuildDesign {
            feedline: Some(FeedlineSpec {
                cable: "RG-8X".into(),
                length_m: 25.0,
            }),
            ..efhw(&[("feed_height_m", 20.0), ("far_end_height_m", 30.0)])
        })
        .unwrap();
        let out = analyze(&engine, "d1", &d, &[7.1], None, &Elevations::default()).unwrap();
        let r = &out.results[0];
        assert!(!r.feed_impedance.reliable, "end-fed impedance converged?");
        assert!(r.losses.reliable && r.peak.as_ref().unwrap().reliable);
        let budget = r.budget.as_ref().unwrap();
        assert!(!budget.reliable);
        assert!(r.warnings.iter().any(|w| w.contains("not reliable")));
        assert!(out.source.contains("NEC-2"));
    }

    #[test]
    fn a_dipole_converges() {
        let engine = nec::default_engine();
        let d = build_design(&BuildDesign {
            kind: "dipole".into(),
            freq_mhz: 14.1,
            ..efhw(&[])
        })
        .unwrap();
        let angles = Elevations {
            elevations_deg: vec![5.0, 10.0, 15.0, 90.0],
            azimuth_deg: Some(0.0),
            layer_km: Some(300.0),
        };
        let out = analyze(&engine, "d1", &d, &[14.1], Some(100.0), &angles).unwrap();
        let r = &out.results[0];
        assert!(r.feed_impedance.reliable && r.losses.reliable);
        // a half-wave-high dipole: stronger at 15 degrees than at 5, read off the samples
        let at = r.at_elevations.as_ref().unwrap();
        assert_eq!(at.len(), 4);
        assert!(
            at[2].best_dbi > at[0].best_dbi,
            "{:?}",
            at.iter().map(|a| a.best_dbi).collect::<Vec<_>>()
        );
        assert!(at
            .iter()
            .all(|a| a.towards_dbi.is_some_and(|t| t <= a.best_dbi)));
        // lower angles go further, and straight up comes straight down
        assert!(at[0].one_hop_km > at[1].one_hop_km && at[3].one_hop_km == Some(0.0));
        // off the 5 degree grid is refused, not interpolated
        let off = Elevations {
            elevations_deg: vec![12.0],
            azimuth_deg: None,
            layer_km: None,
        };
        let horizon = Elevations {
            elevations_deg: vec![0.0, 10.0],
            azimuth_deg: None,
            layer_km: None,
        };
        let Err(e) = analyze(&engine, "d1", &d, &[14.1], None, &horizon) else {
            panic!("the ground null at 0 degrees was accepted");
        };
        assert!(e.contains("null"), "{e}");
        let Err(e) = analyze(&engine, "d1", &d, &[14.1], None, &off) else {
            panic!("12 degrees was accepted");
        };
        assert!(e.contains("multiples of 5"), "{e}");
        assert!((40.0..100.0).contains(&r.feed_impedance.value.r_ohm));
        let cut = pattern(&engine, "d1", &d, 14.1, Cut::Elevation, None).unwrap();
        assert!(cut.points.len() > 30 && cut.reliable);
    }

    // a "measurement" made of the simulation itself must line up exactly
    #[test]
    fn a_sweep_of_the_design_itself_matches() {
        let engine = nec::default_engine();
        let d = build_design(&BuildDesign {
            kind: "dipole".into(),
            freq_mhz: 14.1,
            ..efhw(&[])
        })
        .unwrap();
        let sweep = nec::Sweep {
            start_mhz: 13.9,
            step_mhz: 0.02,
            count: 21,
        };
        let (_, fine) = nec::impedance_two_meshes(&engine, &d.antenna, sweep).unwrap();
        let mut text = String::from("# MHz Z RI R 1\n");
        for (i, r) in fine.iter().enumerate() {
            let f = 13.9 + 0.02 * i as f64;
            text.push_str(&format!("{f} {} {}\n", r.feed.r_ohm, r.feed.x_ohm));
        }
        let c = compare_measurement(&engine, "d1", &d, &text, Plane::Antenna, None).unwrap();
        assert_eq!(c.rows.len(), 21);
        assert!(c.shift_pct.abs() < 1e-9, "{}", c.shift_pct);
        assert!(c
            .rows
            .iter()
            .all(|r| (r.measured.r_ohm - r.simulated.r_ohm).abs() < 0.2 && r.converged));
        // the design has no coax, so a reading at the radio cannot be compared
        let Err(e) = compare_measurement(&engine, "d1", &d, &text, Plane::Radio, None) else {
            panic!("radio reading without coax accepted");
        };
        assert!(e.contains("needs the coax"), "{e}");
    }

    #[test]
    fn too_many_frequencies_are_refused_before_running() {
        let d = build_design(&efhw(&[])).unwrap();
        let freqs = [7.0; MAX_ANALYZE_FREQS + 1];
        let Err(e) = analyze(
            Path::new("/nonexistent"),
            "d1",
            &d,
            &freqs,
            None,
            &Elevations::default(),
        ) else {
            panic!("ran with too many frequencies");
        };
        assert!(e.contains("at most"));
    }

    #[test]
    fn side_view_shows_the_wire_across_and_end_view_along() {
        for (kind, freq) in [("dipole", 7.15), ("efhw", 7.1), ("yagi", 14.1)] {
            let d = build_design(&BuildDesign {
                kind: kind.into(),
                freq_mhz: freq,
                ..efhw(&[])
            })
            .unwrap();
            let w = &d.antenna.wires[0];
            let across = |view| {
                let angle = angle_of(&d.antenna, view, None, None);
                (angle.project(w.end).0 - angle.project(w.start).0).abs()
            };
            let run = (w.end[0] - w.start[0]).hypot(w.end[1] - w.start[1]);
            assert!((across(ViewName::Side) - run).abs() < 1e-6, "{kind} side");
            assert!(across(ViewName::End) < 1e-6, "{kind} end");
        }
        // a vertical's radials are its longest horizontal wires; it still draws
        let v = build_design(&BuildDesign {
            kind: "vertical".into(),
            freq_mhz: 14.1,
            ..efhw(&[])
        })
        .unwrap();
        let yaw = angle_of(&v.antenna, ViewName::Side, None, None).yaw;
        assert!(yaw.abs() <= std::f64::consts::FRAC_PI_2 + 1e-9);
    }

    #[test]
    fn designs_come_back_from_their_exported_text() {
        let d = build_design(&efhw(&[("feed_height_m", 20.0)])).unwrap();
        let text = export(&d, Format::Toml, None).unwrap();
        let back = design_from_text(&text, TextFormat::Toml, "text").unwrap();
        assert_eq!(back.antenna, d.antenna);
        let deck = export(&d, Format::Nec, Some(7.1)).unwrap();
        let from_deck = design_from_text(&deck, TextFormat::Nec, "text").unwrap();
        assert_eq!(from_deck.antenna.wires.len(), 2);
        assert!(design_from_text("name = 1", TextFormat::Toml, "text").is_err());
    }

    #[test]
    fn missing_files_say_which_machine_was_searched() {
        let e = read_design_file(Path::new("/nonexistent/40m-dipole.toml"))
            .err()
            .unwrap();
        assert!(e.contains(&host()) && e.contains("as `text`"), "{e}");
    }

    #[test]
    fn exports_parse_back() {
        let d = build_design(&efhw(&[])).unwrap();
        let toml = export(&d, Format::Toml, None).unwrap();
        assert_eq!(Antenna::from_toml(&toml).unwrap(), d.antenna);
        let deck = export(&d, Format::Nec, Some(7.1)).unwrap();
        assert!(deck.contains("GW") && deck.contains("FR"));
        assert!(export(&d, Format::Nec, None).is_err());
    }
}
