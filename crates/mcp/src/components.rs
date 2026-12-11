//! Parts from manufacturer spec sheets: coax and transformers whose numbers come from the
//! sheet, not from the model's reading of it.
//!
//! A sheet is imported once (its text pulled out here, by pdftotext), stored by SHA-256, and
//! read by the agent. The agent proposes a component with every number tied to a page and a
//! verbatim quote; the server checks each quote is on that page and holds that number, then
//! checks the physics. Nothing is saved without the user's confirm token. Saved components
//! are immutable: a correction is the next version. Designs carry copies of the parts they
//! use, so results and receipts never depend on the library afterwards.

use crate::proof::{numbers, sha256_hex};
use model::{CoaxSpec, Source, TransformerSpec};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_SHEET_BYTES: usize = 20 << 20;
const PDFTOTEXT_TIMEOUT: Duration = Duration::from_secs(30);
/// Fewer non-blank characters than this per page and the sheet is taken to be a scan.
const TEXT_PER_PAGE: usize = 40;
/// A loss point this far off a sqrt(f) + f curve through the other points is probably misread.
const OFF_CURVE: f64 = 0.3;
/// Pages returned whole by import_sheet; longer sheets are read with read_sheet.
pub const PAGES_RETURNED: usize = 6;

// ---------------------------------------------------------------- sheets

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Text pulled from the PDF by the server.
    Pdf,
    /// Text the client supplied (e.g. a web page's datasheet), not checked against a PDF.
    Text,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Sheet {
    pub sha256: String,
    pub title: String,
    pub origin: Origin,
    /// One string per page.
    pub pages: Vec<String>,
    /// False for scans: there is nothing to check quotes against.
    pub text_layer: bool,
}

impl Sheet {
    pub fn id(&self) -> &str {
        &self.sha256[..16]
    }
}

fn pdftotext() -> PathBuf {
    std::env::var_os("WIRECRAFT_PDFTOTEXT").map_or_else(|| "pdftotext".into(), PathBuf::from)
}

/// Text of each page, laid out as on the page (tables stay rows).
pub fn extract_pdf(bytes: &[u8]) -> Result<Vec<String>, String> {
    if !bytes.starts_with(b"%PDF") {
        return Err("that is not a PDF (no %PDF header)".into());
    }
    let dir = std::env::temp_dir().join(format!(
        "wirecraft-sheet-{}-{}",
        std::process::id(),
        &sha256_hex(bytes)[..12]
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let pdf = dir.join("sheet.pdf");
    let result = (|| {
        std::fs::write(&pdf, bytes).map_err(|e| e.to_string())?;
        let tool = pdftotext();
        let mut child = Command::new(&tool)
            .args(["-layout", "-enc", "UTF-8"])
            .arg(&pdf)
            .arg("-")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!(
                    "cannot run {} ({e}): install poppler-utils, or set WIRECRAFT_PDFTOTEXT",
                    tool.display()
                )
            })?;
        let started = Instant::now();
        // read while waiting, or a big sheet fills the pipe and both sides stall
        let mut stdout = child.stdout.take().ok_or("no pdftotext output")?;
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut stdout, &mut out).map(|_| out)
        });
        let status = loop {
            if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
                break s;
            }
            if started.elapsed() > PDFTOTEXT_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("pdftotext took over {PDFTOTEXT_TIMEOUT:?}"));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let out = reader
            .join()
            .map_err(|_| "pdftotext reader failed")?
            .map_err(|e| e.to_string())?;
        if !status.success() {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = std::io::Read::read_to_string(&mut e, &mut err);
            }
            return Err(format!("pdftotext failed ({status}): {}", err.trim()));
        }
        Ok(pages_of(&String::from_utf8_lossy(&out)))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Pages split on form feeds, as pdftotext writes them.
fn pages_of(text: &str) -> Vec<String> {
    let mut pages: Vec<String> = text.split('\u{c}').map(str::to_string).collect();
    if pages.len() > 1 && pages.last().is_some_and(|p| p.trim().is_empty()) {
        pages.pop();
    }
    pages
}

fn has_text(pages: &[String]) -> bool {
    let chars: usize = pages
        .iter()
        .map(|p| p.chars().filter(|c| !c.is_whitespace()).count())
        .sum();
    chars >= TEXT_PER_PAGE * pages.len().max(1)
}

/// The same text with the differences between a PDF's text and a quote of it taken out:
/// runs of white space, typographic minus signs, ligatures, non-breaking spaces.
fn normalise(s: &str) -> String {
    let s = s
        .replace(['\u{2212}', '\u{2013}', '\u{2010}'], "-")
        .replace('\u{fb01}', "fi")
        .replace('\u{fb02}', "fl")
        .replace(['\u{a0}', '\u{202f}'], " ")
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201c}', '\u{201d}'], "\"");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- library

pub struct Library {
    dir: PathBuf,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Component {
    Coax(CoaxSpec),
    Transformer(TransformerSpec),
}

impl Component {
    pub fn name(&self) -> &str {
        match self {
            Component::Coax(c) => &c.name,
            Component::Transformer(t) => &t.name,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Component::Coax(_) => "coax",
            Component::Transformer(_) => "transformer",
        }
    }

    fn source(&self) -> &Source {
        match self {
            Component::Coax(c) => &c.source,
            Component::Transformer(t) => &t.source,
        }
    }

    fn set_name(&mut self, name: String) {
        match self {
            Component::Coax(c) => c.name = name,
            Component::Transformer(t) => t.name = name,
        }
    }

    fn covers_mhz(&self) -> [f64; 2] {
        let t = match self {
            Component::Coax(c) => &c.loss_db_per_100m,
            Component::Transformer(t) => &t.loss_db,
        };
        [t[0][0], t[t.len() - 1][0]]
    }
}

/// "Belden 9913F7@2" -> ("Belden 9913F7", Some(2)).
fn split_version(name: &str) -> (&str, Option<u32>) {
    match name.rsplit_once('@') {
        Some((base, v)) => match v.parse() {
            Ok(n) => (base, Some(n)),
            Err(_) => (name, None),
        },
        None => (name, None),
    }
}

fn slug(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[derive(Serialize, JsonSchema)]
pub struct ComponentInfo {
    /// Name with version: what build_design takes.
    pub name: String,
    pub kind: &'static str,
    pub covers_mhz: [f64; 2],
    pub verified: bool,
    pub sheet: String,
}

impl Library {
    pub fn new(dir: PathBuf) -> Self {
        Library { dir }
    }

    fn sheets(&self) -> PathBuf {
        self.dir.join("sheets")
    }

    fn parts(&self) -> PathBuf {
        self.dir.join("components")
    }

    /// Store a sheet. The same bytes again give the same sheet, title and all.
    pub fn import(
        &self,
        title: &str,
        pdf: Option<&[u8]>,
        text: Option<&str>,
    ) -> Result<Sheet, String> {
        let title = title.trim();
        if title.is_empty() {
            return Err("give the sheet a title (maker and part, e.g. \"Belden 9913F7\")".into());
        }
        let (bytes, origin) = match (pdf, text) {
            (Some(b), None) => (b.to_vec(), Origin::Pdf),
            (None, Some(t)) => (t.as_bytes().to_vec(), Origin::Text),
            _ => return Err("give exactly one of pdf_base64 or text".into()),
        };
        if bytes.len() > MAX_SHEET_BYTES {
            return Err(format!(
                "sheets are limited to {} MB",
                MAX_SHEET_BYTES >> 20
            ));
        }
        let sha256 = sha256_hex(&bytes);
        let record = self.sheets().join(format!("{sha256}.json"));
        if record.exists() {
            return self.sheet(&sha256[..16]);
        }
        let pages = match origin {
            Origin::Pdf => extract_pdf(&bytes)?,
            Origin::Text => pages_of(text.unwrap_or_default()),
        };
        let sheet = Sheet {
            text_layer: has_text(&pages),
            sha256: sha256.clone(),
            title: title.into(),
            origin,
            pages,
        };
        std::fs::create_dir_all(self.sheets()).map_err(|e| e.to_string())?;
        if origin == Origin::Pdf {
            std::fs::write(self.sheets().join(format!("{sha256}.pdf")), &bytes)
                .map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string(&sheet).map_err(|e| e.to_string())?;
        std::fs::write(&record, json).map_err(|e| e.to_string())?;
        Ok(sheet)
    }

    pub fn sheet(&self, id: &str) -> Result<Sheet, String> {
        let id = id.trim().to_lowercase();
        if id.len() < 8 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("{id:?} is not a sheet id"));
        }
        let entries = std::fs::read_dir(self.sheets()).map_err(|_| format!("no sheet {id}"))?;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(&id) && name.ends_with(".json") {
                let text = std::fs::read_to_string(e.path()).map_err(|e| e.to_string())?;
                return serde_json::from_str(&text).map_err(|e| e.to_string());
            }
        }
        Err(format!("no sheet {id}: import_sheet it first"))
    }

    pub fn all(&self) -> Vec<Component> {
        let mut out = Vec::new();
        for kind in ["coax", "transformer"] {
            let Ok(entries) = std::fs::read_dir(self.parts().join(kind)) else {
                continue;
            };
            for e in entries.flatten() {
                let read = std::fs::read_to_string(e.path()).ok();
                if let Some(c) = read.and_then(|t| serde_json::from_str(&t).ok()) {
                    out.push(c);
                }
            }
        }
        out.sort_by(|a: &Component, b| a.name().cmp(b.name()));
        out
    }

    pub fn list(&self) -> Vec<ComponentInfo> {
        self.all()
            .iter()
            .map(|c| ComponentInfo {
                name: c.name().into(),
                kind: c.kind(),
                covers_mhz: c.covers_mhz(),
                verified: c.source().verified,
                sheet: c.source().cite(),
            })
            .collect()
    }

    /// A component by "name@version", or by bare name for its latest version.
    pub fn find(&self, name: &str) -> Option<Component> {
        let (base, version) = split_version(name.trim());
        self.all()
            .into_iter()
            .filter(|c| {
                let (b, v) = split_version(c.name());
                b.eq_ignore_ascii_case(base) && version.is_none_or(|want| v == Some(want))
            })
            .max_by_key(|c| split_version(c.name()).1)
    }

    /// Save as the next version of its name. Never overwrites.
    pub fn keep(&self, mut c: Component) -> Result<String, String> {
        let base = c.name().to_string();
        let version = self
            .all()
            .iter()
            .filter(|o| split_version(o.name()).0.eq_ignore_ascii_case(&base))
            .filter_map(|o| split_version(o.name()).1)
            .max()
            .unwrap_or(0)
            + 1;
        let name = format!("{base}@{version}");
        c.set_name(name.clone());
        let dir = self.parts().join(c.kind());
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{}@{version}.json", slug(&base)));
        let json = serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?;
        use std::io::Write;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| f.write_all(json.as_bytes()))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(name)
    }
}

// ---------------------------------------------------------------- proposals

/// One number from the sheet, with where it is.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct Ev {
    /// As printed on the sheet, in the units the sheet uses (say which in the unit fields).
    pub value: f64,
    /// Page of the sheet, from 1.
    pub page: u32,
    /// The shortest verbatim span of that page's text (as import_sheet returned it) that
    /// holds the number, e.g. the table row. White space may differ. Required unless the
    /// sheet has no text layer.
    pub quote: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum FreqUnit {
    Khz,
    #[default]
    Mhz,
    Ghz,
}

impl FreqUnit {
    fn to_mhz(self) -> f64 {
        match self {
            FreqUnit::Khz => 1e-3,
            FreqUnit::Mhz => 1.0,
            FreqUnit::Ghz => 1e3,
        }
    }
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, Debug)]
#[serde(rename_all = "snake_case")]
pub enum LossUnit {
    DbPer100ft,
    DbPer100m,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct CoaxRow {
    pub freq: Ev,
    pub loss: Ev,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct CoaxIn {
    pub z0_ohm: Ev,
    /// As a fraction (0.82) or percent (82) as the sheet prints it.
    pub velocity_factor: Ev,
    pub loss_unit: LossUnit,
    /// Unit of the freq values; default MHz.
    #[serde(default)]
    pub freq_unit: FreqUnit,
    /// Matched-line attenuation rows, as many as the sheet gives (at least 2).
    pub loss: Vec<CoaxRow>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct TransformerRow {
    pub freq: Ev,
    /// Insertion loss in dB, if the sheet gives loss.
    pub loss_db: Option<Ev>,
    /// Efficiency in percent, if the sheet gives that instead.
    pub efficiency_pct: Option<Ev>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct TransformerIn {
    /// Impedance ratio: 49 for "49:1" (or "1:49").
    pub ratio: Ev,
    #[serde(default)]
    pub freq_unit: FreqUnit,
    /// Loss or efficiency against frequency (at least 1 row).
    pub loss: Vec<TransformerRow>,
    pub max_power_w: Option<Ev>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct Proposal {
    /// From import_sheet.
    pub sheet_id: String,
    /// Maker and part, e.g. "Belden 9913F7" or "Palomar 49:1 unun". A version is added on
    /// saving.
    pub name: String,
    /// Give exactly one of coax or transformer.
    pub coax: Option<CoaxIn>,
    pub transformer: Option<TransformerIn>,
}

#[derive(Serialize, JsonSchema, Debug)]
pub struct Evidence {
    pub field: String,
    pub value: f64,
    pub page: u32,
    pub quote: Option<String>,
    /// The quote is on that page and holds that number.
    pub found: bool,
}

#[derive(Serialize, JsonSchema, Debug)]
pub struct Review {
    pub kind: &'static str,
    pub name: String,
    /// Every number was found on its page. False: nothing could be checked (a scan).
    pub verified: bool,
    pub evidence: Vec<Evidence>,
    /// Each blocks saving.
    pub errors: Vec<String>,
    /// Worth a second look at the sheet; do not block saving.
    pub warnings: Vec<String>,
    /// The frequencies the component's table covers, MHz.
    pub covers_mhz: Option<[f64; 2]>,
}

struct Checker<'a> {
    sheet: &'a Sheet,
    evidence: Vec<Evidence>,
    errors: Vec<String>,
}

impl Checker<'_> {
    /// Check `ev` and give its value times `scale`. `alternatives` are other ways the sheet
    /// may print the same value (percent for a fraction).
    fn take(&mut self, field: &str, ev: &Ev, alternatives: &[f64]) -> f64 {
        let mut found = false;
        if !ev.value.is_finite() {
            self.errors.push(format!("{field}: not a number"));
        } else if self.sheet.text_layer {
            let page = (ev.page as usize)
                .checked_sub(1)
                .and_then(|i| self.sheet.pages.get(i));
            match (page, &ev.quote) {
                (None, _) => self.errors.push(format!(
                    "{field}: page {} does not exist (the sheet has {})",
                    ev.page,
                    self.sheet.pages.len()
                )),
                (_, None) => self
                    .errors
                    .push(format!("{field}: needs a quote from page {}", ev.page)),
                (Some(text), Some(q)) => {
                    let on_page = normalise(text).contains(&normalise(q));
                    let holds = numbers(q).iter().any(|n| {
                        std::iter::once(1.0)
                            .chain(alternatives.iter().copied())
                            .any(|k| {
                                (n.value - ev.value * k).abs() <= 1e-9 * n.value.abs().max(1.0)
                            })
                    });
                    if !on_page {
                        self.errors.push(format!(
                            "{field}: quote {q:?} is not on page {} (quote the page text \
                             verbatim; white space may differ)",
                            ev.page
                        ));
                    } else if !holds {
                        self.errors
                            .push(format!("{field}: {} is not in the quote {q:?}", ev.value));
                    }
                    found = on_page && holds;
                }
            }
        }
        self.evidence.push(Evidence {
            field: field.into(),
            value: ev.value,
            page: ev.page,
            quote: ev.quote.clone(),
            found,
        });
        ev.value
    }
}

/// Least-squares a sqrt(f) + b f through points; None if too few or degenerate.
fn fit(points: &[[f64; 2]]) -> Option<(f64, f64)> {
    if points.len() < 2 {
        return None;
    }
    let (mut ss, mut sf, mut ff, mut sy, mut fy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &[f, y] in points {
        let r = f.sqrt();
        ss += r * r;
        sf += r * f;
        ff += f * f;
        sy += r * y;
        fy += f * y;
    }
    let det = ss * ff - sf * sf;
    if det.abs() < 1e-12 * ss * ff {
        return None;
    }
    Some(((sy * ff - fy * sf) / det, (ss * fy - sf * sy) / det))
}

/// Points sorted by frequency; duplicates are an error.
fn sorted(field: &str, mut points: Vec<[f64; 2]>, errors: &mut Vec<String>) -> Vec<[f64; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if points.iter().any(|p| p[0].is_nan() || p[0] <= 0.0) {
        errors.push(format!("{field}: frequencies must be positive"));
    }
    if points.windows(2).any(|w| w[0][0] == w[1][0]) {
        errors.push(format!("{field}: the same frequency twice"));
    }
    points
}

fn source(sheet: &Sheet, evidence: &[Evidence]) -> Source {
    let mut pages: Vec<u32> = evidence.iter().map(|e| e.page).collect();
    pages.sort_unstable();
    pages.dedup();
    Source {
        title: sheet.title.clone(),
        sheet_sha256: sheet.sha256.clone(),
        verified: sheet.text_layer && evidence.iter().all(|e| e.found),
        pages,
    }
}

const COMMON_Z0: [f64; 7] = [50.0, 75.0, 93.0, 95.0, 300.0, 450.0, 600.0];

fn check_coax(
    sheet: &Sheet,
    name: &str,
    c: &CoaxIn,
    ck: &mut Checker,
) -> (Option<Component>, Vec<String>) {
    let mut warnings = Vec::new();
    let z0 = ck.take("z0_ohm", &c.z0_ohm, &[]);
    let vf_printed = ck.take("velocity_factor", &c.velocity_factor, &[100.0, 0.01]);
    let vf = if vf_printed > 1.0 {
        vf_printed / 100.0
    } else {
        vf_printed
    };
    let per_100m = match c.loss_unit {
        LossUnit::DbPer100m => 1.0,
        LossUnit::DbPer100ft => 3.280_839_9,
    };
    let mut rows = Vec::new();
    for (i, r) in c.loss.iter().enumerate() {
        let f = ck.take(&format!("loss[{i}].freq"), &r.freq, &[]) * c.freq_unit.to_mhz();
        let l = ck.take(&format!("loss[{i}].loss"), &r.loss, &[]) * per_100m;
        rows.push([f, l]);
    }
    let rows = sorted("loss", rows, &mut ck.errors);
    if !(10.0..=1000.0).contains(&z0) {
        ck.errors
            .push(format!("z0_ohm {z0} is not a cable impedance"));
    } else if !COMMON_Z0.iter().any(|z| (z - z0).abs() <= 0.05 * z) {
        warnings.push(format!("z0_ohm {z0} is unusual: check it"));
    }
    if !(vf > 0.0 && vf <= 1.0) {
        ck.errors.push(format!(
            "velocity factor {vf_printed} is not between 0 and 1 (or 100%)"
        ));
    } else if vf < 0.6 {
        warnings.push(format!("velocity factor {vf} is low for coax: check it"));
    }
    if rows.len() < 2 {
        ck.errors.push("give at least two attenuation rows".into());
    }
    if rows.iter().any(|p| p[1].is_nan() || p[1] <= 0.0) {
        ck.errors.push("attenuation must be positive".into());
    }
    if let Some(w) = rows.windows(2).find(|w| w[1][1] < w[0][1]) {
        ck.errors.push(format!(
            "attenuation falls from {:.3} to {:.3} dB/100 m between {} and {} MHz: coax loss \
             rises with frequency, so a row is misread or a column swapped",
            w[0][1], w[1][1], w[0][0], w[1][0]
        ));
    }
    // each point against a curve through the others, so one misread row stands out
    if rows.len() >= 4 {
        for (i, &[f, l]) in rows.iter().enumerate() {
            let others: Vec<[f64; 2]> = rows
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, p)| *p)
                .collect();
            if let Some((a, b)) = fit(&others) {
                let expect = a * f.sqrt() + b * f;
                if expect > 0.0 && ((l - expect) / expect).abs() > OFF_CURVE {
                    warnings.push(format!(
                        "{f} MHz: {l:.3} dB/100 m is {:.0}% off the sqrt(f) + f curve \
                         through the other rows ({expect:.3}): check that row",
                        100.0 * (l - expect) / expect
                    ));
                }
            }
        }
    }
    let spec = CoaxSpec {
        name: name.into(),
        z0_ohm: z0,
        velocity_factor: vf,
        loss_db_per_100m: rows,
        source: source(sheet, &ck.evidence),
    };
    (Some(Component::Coax(spec)), warnings)
}

fn check_transformer(
    sheet: &Sheet,
    name: &str,
    t: &TransformerIn,
    ck: &mut Checker,
) -> (Option<Component>, Vec<String>) {
    let mut warnings = Vec::new();
    let printed = ck.take("ratio", &t.ratio, &[]);
    let ratio = if printed > 0.0 && printed < 1.0 {
        1.0 / printed
    } else {
        printed
    };
    let mut rows = Vec::new();
    for (i, r) in t.loss.iter().enumerate() {
        let f = ck.take(&format!("loss[{i}].freq"), &r.freq, &[]) * t.freq_unit.to_mhz();
        let loss = match (&r.loss_db, &r.efficiency_pct) {
            (Some(l), None) => ck.take(&format!("loss[{i}].loss_db"), l, &[]),
            (None, Some(e)) => {
                let eff = ck.take(&format!("loss[{i}].efficiency_pct"), e, &[]);
                if !(eff > 0.0 && eff <= 100.0) {
                    ck.errors
                        .push(format!("loss[{i}]: efficiency {eff}% is not in 0..100"));
                }
                -10.0 * (eff / 100.0).log10()
            }
            _ => {
                ck.errors.push(format!(
                    "loss[{i}]: give exactly one of loss_db or efficiency_pct"
                ));
                f64::NAN
            }
        };
        rows.push([f, loss]);
    }
    let rows = sorted("loss", rows, &mut ck.errors);
    let max_power_w = t
        .max_power_w
        .as_ref()
        .map(|p| ck.take("max_power_w", p, &[]));
    if !(ratio >= 1.0 && ratio.is_finite()) {
        ck.errors
            .push(format!("ratio {printed} is not an impedance ratio"));
    }
    if rows.is_empty() {
        ck.errors
            .push("give at least one loss or efficiency row".into());
    }
    for &[f, l] in &rows {
        if l < 0.0 {
            ck.errors.push(format!("{f} MHz: negative loss"));
        } else if l > 10.0 {
            ck.errors.push(format!(
                "{f} MHz: {l:.2} dB loss is not a working transformer"
            ));
        } else if l > 3.0 {
            warnings.push(format!(
                "{f} MHz: {l:.2} dB is a lot of loss: check the row"
            ));
        }
    }
    if max_power_w.is_some_and(|p| p.is_nan() || p <= 0.0) {
        ck.errors.push("max_power_w must be positive".into());
    }
    let spec = TransformerSpec {
        name: name.into(),
        ratio,
        loss_db: rows,
        max_power_w,
        source: source(sheet, &ck.evidence),
    };
    (Some(Component::Transformer(spec)), warnings)
}

/// Check a proposal against its sheet. The component comes back only if nothing blocks it.
pub fn review(sheet: &Sheet, p: &Proposal) -> (Review, Option<Component>) {
    let name = p.name.trim();
    let mut ck = Checker {
        sheet,
        evidence: Vec::new(),
        errors: Vec::new(),
    };
    if name.is_empty() || name.contains('@') {
        ck.errors
            .push("name must be non-empty and without '@' (the version is added on saving)".into());
    }
    let (kind, (component, mut warnings)) = match (&p.coax, &p.transformer) {
        (Some(c), None) => ("coax", check_coax(sheet, name, c, &mut ck)),
        (None, Some(t)) => ("transformer", check_transformer(sheet, name, t, &mut ck)),
        _ => {
            ck.errors
                .push("give exactly one of coax or transformer".into());
            ("none", (None, Vec::new()))
        }
    };
    if !sheet.text_layer {
        warnings.push(
            "the sheet has no text layer (a scan): nothing could be checked against it, so \
             the component will be marked UNVERIFIED wherever it is used"
                .into(),
        );
    }
    if sheet.origin == Origin::Text {
        warnings.push(
            "the sheet's text was supplied by the client, not pulled from a PDF here: quotes \
             are checked against that text"
                .into(),
        );
    }
    let covers_mhz = component
        .as_ref()
        .filter(|_| ck.errors.is_empty())
        .map(Component::covers_mhz);
    let review = Review {
        kind,
        name: name.into(),
        verified: component.as_ref().is_some_and(|c| c.source().verified),
        evidence: ck.evidence,
        warnings,
        covers_mhz,
        errors: ck.errors,
    };
    let ok = review.errors.is_empty();
    (review, component.filter(|_| ok))
}

/// The library's copy of a coax or transformer for a design, by name (latest version if no
/// "@n" is given).
pub fn coax(lib: &Library, name: &str) -> Result<Option<CoaxSpec>, String> {
    Ok(match lib.find(name) {
        Some(Component::Coax(c)) => Some(c),
        Some(Component::Transformer(_)) => {
            return Err(format!("{name} is a transformer, not coax"));
        }
        None => None,
    })
}

pub fn transformer_named(lib: &Library, name: &str) -> Result<TransformerSpec, String> {
    match lib.find(name) {
        Some(Component::Transformer(t)) => Ok(t),
        Some(Component::Coax(_)) => Err(format!("{name} is coax, not a transformer")),
        None => Err(format!(
            "no transformer {name:?} in the library: list_components, or import its sheet"
        )),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A one-page PDF whose text is `lines`, built by hand so tests need no files.
    pub fn pdf(lines: &[&str]) -> Vec<u8> {
        let mut content = String::from("BT /F1 10 Tf 40 780 Td 14 TL\n");
        for l in lines {
            content.push_str(&format!(
                "({}) Tj T*\n",
                l.replace('(', "\\(").replace(')', "\\)")
            ));
        }
        content.push_str("ET");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".into(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        ];
        let mut out = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
        }
        let xref = out.len();
        out.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for o in offsets {
            out.push_str(&format!("{o:010} 00000 n \n"));
        }
        out.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        out.into_bytes()
    }

    pub const RG8X_SHEET: [&str; 8] = [
        "Example Cable Co. 9258X Mini 8 coax",
        "Nominal impedance 50 Ohm   Velocity of propagation 82%",
        "Attenuation   MHz   dB/100 ft",
        "               1     0.3",
        "              10     0.9",
        "              50     2.1",
        "             100     3.1",
        "             400     6.6",
    ];

    fn ev(value: f64, quote: &str) -> Ev {
        Ev {
            value,
            page: 1,
            quote: Some(quote.into()),
        }
    }

    pub fn rg8x(rows: &[(f64, f64, &str)]) -> Proposal {
        Proposal {
            sheet_id: String::new(),
            name: "Example 9258X".into(),
            coax: Some(CoaxIn {
                z0_ohm: ev(50.0, "Nominal impedance 50 Ohm"),
                velocity_factor: ev(0.82, "Velocity of propagation 82%"),
                loss_unit: LossUnit::DbPer100ft,
                freq_unit: FreqUnit::Mhz,
                loss: rows
                    .iter()
                    .map(|&(f, l, q)| CoaxRow {
                        freq: ev(f, q),
                        loss: ev(l, q),
                    })
                    .collect(),
            }),
            transformer: None,
        }
    }

    pub fn good_rows() -> Vec<(f64, f64, &'static str)> {
        vec![
            (1.0, 0.3, "1 0.3"),
            (10.0, 0.9, "10 0.9"),
            (50.0, 2.1, "50 2.1"),
            (100.0, 3.1, "100 3.1"),
            (400.0, 6.6, "400 6.6"),
        ]
    }

    fn lib() -> (Library, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "wirecraft-lib-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("t")
                .replace("::", "-")
        ));
        let _ = std::fs::remove_dir_all(&dir);
        (Library::new(dir.clone()), dir)
    }

    #[test]
    fn a_pdf_sheet_is_read_and_its_numbers_checked() {
        let (lib, dir) = lib();
        let sheet = lib
            .import("Example 9258X", Some(&pdf(&RG8X_SHEET)), None)
            .unwrap();
        assert!(sheet.text_layer && sheet.origin == Origin::Pdf, "{sheet:?}");
        assert!(sheet.pages[0].contains("Velocity of propagation 82%"));
        let (r, c) = review(&sheet, &rg8x(&good_rows()));
        assert!(r.errors.is_empty() && r.verified, "{r:#?}");
        let Some(Component::Coax(c)) = c else {
            panic!()
        };
        // 0.9 dB/100 ft = 2.953 dB/100 m
        assert!((c.loss_db_per_100m[1][1] - 2.953).abs() < 1e-3);
        assert!((c.velocity_factor - 0.82).abs() < 1e-12);
        assert!(c.source.verified && c.source.pages == [1]);
        // same bytes, same sheet
        let again = lib
            .import("other title", Some(&pdf(&RG8X_SHEET)), None)
            .unwrap();
        assert_eq!(again.title, "Example 9258X");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invented_or_misplaced_numbers_are_refused() {
        let (lib, dir) = lib();
        let sheet = lib
            .import("Example", Some(&pdf(&RG8X_SHEET)), None)
            .unwrap();
        // a number the quote does not hold
        let mut rows = good_rows();
        rows[1] = (10.0, 0.8, "10 0.9");
        let (r, c) = review(&sheet, &rg8x(&rows));
        assert!(
            c.is_none() && r.errors.iter().any(|e| e.contains("0.8 is not in")),
            "{r:#?}"
        );
        // a quote that is not on the page
        rows[1] = (10.0, 0.9, "10 MHz: 0.9 dB");
        let (r, _) = review(&sheet, &rg8x(&rows));
        assert!(r.errors.iter().any(|e| e.contains("not on page")), "{r:#?}");
        // loss falling with frequency: a swapped column
        let mut rows = good_rows();
        rows[2] = (50.0, 0.3, "1 0.3");
        let (r, _) = review(&sheet, &rg8x(&rows));
        assert!(r.errors.iter().any(|e| e.contains("falls")), "{r:#?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_row_off_the_curve_is_flagged() {
        let text = "50 Ohm 82%\n1 0.3\n10 0.9\n50 4.5\n100 3.6\n400 6.6";
        let (lib, dir) = lib();
        let sheet = lib.import("t", None, Some(text)).unwrap();
        let mut p = rg8x(&[
            (1.0, 0.3, "1 0.3"),
            (10.0, 0.9, "10 0.9"),
            (50.0, 4.5, "50 4.5"),
            (100.0, 3.6, "100 3.6"),
            (400.0, 6.6, "400 6.6"),
        ]);
        let c = p.coax.as_mut().unwrap();
        c.z0_ohm = ev(50.0, "50 Ohm");
        c.velocity_factor = ev(0.82, "82%");
        let (r, _) = review(&sheet, &p);
        // 4.5 at 50 MHz is above 3.6 at 100 MHz: an error; and off the curve: a warning
        assert!(r.errors.iter().any(|e| e.contains("falls")));
        assert!(r.warnings.iter().any(|w| w.contains("50 MHz")), "{r:#?}");
        assert!(r
            .warnings
            .iter()
            .any(|w| w.contains("supplied by the client")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_scan_is_saved_unverified_and_versions_count_up() {
        let (lib, dir) = lib();
        let sheet = lib.import("Scanned unun", Some(&pdf(&[])), None).unwrap();
        assert!(!sheet.text_layer);
        let unchecked = |v: f64| Ev {
            value: v,
            page: 1,
            quote: None,
        };
        let p = Proposal {
            sheet_id: sheet.id().into(),
            name: "Scanned 49:1".into(),
            coax: None,
            transformer: Some(TransformerIn {
                ratio: unchecked(49.0),
                freq_unit: FreqUnit::Mhz,
                loss: vec![
                    TransformerRow {
                        freq: unchecked(7.0),
                        loss_db: None,
                        efficiency_pct: Some(unchecked(90.0)),
                    },
                    TransformerRow {
                        freq: unchecked(28.0),
                        loss_db: Some(unchecked(0.8)),
                        efficiency_pct: None,
                    },
                ],
                max_power_w: Some(unchecked(100.0)),
            }),
        };
        let (r, c) = review(&sheet, &p);
        assert!(r.errors.is_empty() && !r.verified, "{r:#?}");
        let c = c.unwrap();
        assert!(!c.source().verified && c.source().cite().contains("UNVERIFIED"));
        let Component::Transformer(t) = &c else {
            panic!()
        };
        // 90% efficient is 0.458 dB
        assert!((t.loss_db[0][1] - 0.4576).abs() < 1e-3);
        assert_eq!(lib.keep(c.clone()).unwrap(), "Scanned 49:1@1");
        assert_eq!(lib.keep(c).unwrap(), "Scanned 49:1@2");
        assert_eq!(lib.find("scanned 49:1").unwrap().name(), "Scanned 49:1@2");
        assert_eq!(lib.find("Scanned 49:1@1").unwrap().name(), "Scanned 49:1@1");
        assert!(transformer_named(&lib, "Scanned 49:1@3").is_err());
        assert!(coax(&lib, "Scanned 49:1").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn text_is_normalised_but_not_rewritten() {
        assert_eq!(normalise("50\u{a0}\u{2212}3   dB\n x"), "50 -3 dB x");
        assert_eq!(split_version("A 49:1@12"), ("A 49:1", Some(12)));
        assert_eq!(split_version("a@b"), ("a@b", None));
    }
}
