//! Showing where a number came from, after the fact.
//!
//! Every tool result that carries numbers is written to a ledger as a receipt: the tool,
//! its arguments, the whole design it worked on, the engine binary's SHA-256, the wirecraft
//! build, and the result with its own SHA-256. Three checks follow from that:
//!
//! - **replay** (`verify_receipt`, `wirecraft-mcp verify`): run the receipt again from the
//!   receipt alone and compare result hashes. The engine and the rf models are
//!   deterministic, so the same inputs on the same engine give the same bytes.
//! - **audit** (`audit_answer`): every number in a piece of text the agent wrote must be
//!   found in a receipt's result or in the inputs the user gave. What is not found is listed.
//! - **validation** is the test suite against theory, nec2c and measurements (docs), which is
//!   what says the deterministic answer is also a right one.

use crate::design::Design;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// Receipts kept in memory for audits; the ledger file keeps all of them.
const KEEP: usize = 2000;
/// Fields that differ between two runs of the same thing and so are left out of the hash.
/// Top-level fields a replay need not reproduce: timings, ids, and `advice`, text derived
/// wholly from the compared fields (and added after some receipts were made).
const VOLATILE: [&str; 5] = [
    "engine_seconds",
    "provenance",
    "new_design_id",
    "elapsed_s",
    "advice",
];

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The wirecraft build: version and the git commit it was built from.
pub fn build_id() -> String {
    format!(
        "wirecraft {} ({})",
        env!("CARGO_PKG_VERSION"),
        env!("WIRECRAFT_COMMIT")
    )
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct EngineId {
    pub file: String,
    pub sha256: String,
}

impl EngineId {
    pub fn of(engine: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(engine)
            .map_err(|e| format!("cannot read engine {}: {e}", engine.display()))?;
        Ok(EngineId {
            file: engine
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into()),
            sha256: sha256_hex(&bytes),
        })
    }
}

/// What a result says about itself, in the result.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
pub struct Provenance {
    /// Quote this when the user asks where a number came from; verify_receipt replays it.
    pub receipt: String,
    pub result_sha256: String,
    /// The wirecraft build and the engine binary's SHA-256 that produced it.
    pub built_by: String,
}

/// A result with its receipt.
#[derive(Serialize, JsonSchema)]
pub struct Proved<T> {
    #[serde(flatten)]
    pub result: T,
    pub provenance: Provenance,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Receipt {
    pub id: String,
    pub at_unix: u64,
    pub tool: String,
    pub args: Value,
    /// The design the tool worked on, whole, so the receipt replays without the server's
    /// memory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub design: Option<Design>,
    pub wirecraft: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineId>,
    pub result: Value,
    pub result_sha256: String,
}

/// The part of a result that must come out the same on a replay.
pub fn stable(result: &Value) -> Value {
    let mut v = result.clone();
    if let Value::Object(o) = &mut v {
        for k in VOLATILE {
            o.remove(k);
        }
    }
    v
}

pub fn hash_result(result: &Value) -> String {
    // serde_json writes object keys in insertion order, which is the struct's field order,
    // and floats by the shortest round-trip form: the same value gives the same bytes
    sha256_hex(stable(result).to_string().as_bytes())
}

pub struct Ledger {
    file: Option<PathBuf>,
    recent: VecDeque<Receipt>,
    next: u64,
    /// Serial of the first receipt made by this process.
    first: u64,
    pub engine: Option<EngineId>,
}

impl Ledger {
    /// A ledger that also appends to `file`, reading back what is already there.
    pub fn open(file: Option<PathBuf>, engine: Option<EngineId>) -> Result<Self, String> {
        let mut ledger = Ledger {
            file: None,
            recent: VecDeque::new(),
            next: 1,
            first: 1,
            engine,
        };
        let Some(path) = file else {
            return Ok(ledger);
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        if path.exists() {
            for r in read_ledger(&path)? {
                ledger.next = ledger.next.max(serial(&r.id) + 1);
                ledger.push(r);
            }
        }
        ledger.first = ledger.next;
        // fail now, not on the first tool call
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("cannot write ledger {}: {e}", path.display()))?;
        // a crash mid-line leaves no newline: end that line, or the next receipt joins it
        let torn = std::fs::read(&path)
            .map(|b| b.last().is_some_and(|&c| c != b'\n'))
            .unwrap_or(false);
        if torn {
            f.write_all(b"\n")
                .map_err(|e| format!("cannot write ledger {}: {e}", path.display()))?;
        }
        ledger.file = Some(path);
        Ok(ledger)
    }

    fn push(&mut self, r: Receipt) {
        if self.recent.len() >= KEEP {
            self.recent.pop_front();
        }
        self.recent.push_back(r);
    }

    /// File a result. `engine_used` says whether the engine's identity belongs on it.
    pub fn record(
        &mut self,
        tool: &str,
        args: Value,
        design: Option<&Design>,
        engine_used: bool,
        result: Value,
    ) -> Result<Provenance, String> {
        let result_sha256 = hash_result(&result);
        let id = format!("r{}-{}", self.next, &result_sha256[..8]);
        self.next += 1;
        let engine = engine_used.then(|| self.engine.clone()).flatten();
        let receipt = Receipt {
            id: id.clone(),
            at_unix: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            tool: tool.into(),
            args,
            design: design.cloned(),
            wirecraft: build_id(),
            engine: engine.clone(),
            result: stable(&result),
            result_sha256: result_sha256.clone(),
        };
        if let Some(path) = &self.file {
            let mut line = serde_json::to_string(&receipt).map_err(|e| e.to_string())?;
            line.push('\n');
            // one write per receipt on an O_APPEND file, so two servers sharing a ledger
            // cannot interleave inside a line
            std::fs::OpenOptions::new()
                .append(true)
                .open(path)
                .and_then(|mut f| f.write_all(line.as_bytes()))
                .map_err(|e| format!("cannot write ledger {}: {e}", path.display()))?;
        }
        self.push(receipt);
        let built_by = match &engine {
            Some(e) => format!("{}, engine {} sha256 {}", build_id(), e.file, e.sha256),
            None => format!("{} (no engine run)", build_id()),
        };
        Ok(Provenance {
            receipt: id,
            result_sha256,
            built_by,
        })
    }

    pub fn get(&self, id: &str) -> Option<&Receipt> {
        self.recent.iter().rev().find(|r| r.id == id)
    }

    /// Receipts made since this process started: an audit's default, since against weeks
    /// of old results nearly any number finds a match somewhere.
    pub fn this_run(&self) -> impl Iterator<Item = &Receipt> {
        self.recent.iter().filter(|r| serial(&r.id) >= self.first)
    }

    pub fn recent(&self) -> impl Iterator<Item = &Receipt> {
        self.recent.iter()
    }
}

fn serial(id: &str) -> u64 {
    id.trim_start_matches('r')
        .split('-')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

pub fn read_ledger(path: &Path) -> Result<Vec<Receipt>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = Vec::new();
    for (n, line) in std::io::BufReader::new(f).lines().enumerate() {
        let line = line.map_err(|e| format!("{}: {e}", path.display()))?;
        if line.trim().is_empty() {
            continue;
        }
        // a torn last line from a crash is skipped, not fatal
        match serde_json::from_str(&line) {
            Ok(r) => out.push(r),
            Err(e) => eprintln!("wirecraft-mcp: {} line {}: {e}", path.display(), n + 1),
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- replay

#[derive(Serialize, JsonSchema, Debug)]
pub struct Verdict {
    pub receipt: String,
    pub tool: String,
    /// The replay gave byte-for-byte the same result.
    pub reproduced: bool,
    pub recorded_sha256: String,
    pub replayed_sha256: Option<String>,
    /// Was the engine the same binary as when recorded?
    pub same_engine: Option<bool>,
    pub same_wirecraft: bool,
    /// Fields that came out differently, as JSON paths with both values.
    pub differences: Vec<String>,
    pub error: Option<String>,
}

/// Compare a replayed result with the receipt.
pub fn judge(r: &Receipt, replayed: Result<Value, String>, engine: Option<&EngineId>) -> Verdict {
    let same_engine = r.engine.as_ref().map(|e| Some(e) == engine);
    let (replayed_sha256, differences, error) = match replayed {
        Ok(v) => {
            let mut diffs = Vec::new();
            diff("$", &r.result, &stable(&v), &mut diffs);
            (Some(hash_result(&v)), diffs, None)
        }
        Err(e) => (None, Vec::new(), Some(e)),
    };
    Verdict {
        receipt: r.id.clone(),
        tool: r.tool.clone(),
        reproduced: replayed_sha256.as_deref() == Some(&r.result_sha256),
        recorded_sha256: r.result_sha256.clone(),
        replayed_sha256,
        same_engine,
        same_wirecraft: r.wirecraft == build_id(),
        differences,
        error,
    }
}

const MAX_DIFFS: usize = 20;

fn diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    if out.len() >= MAX_DIFFS || a == b {
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, va) in x {
                diff(
                    &format!("{path}.{k}"),
                    va,
                    y.get(k).unwrap_or(&Value::Null),
                    out,
                );
            }
            for k in y.keys().filter(|k| !x.contains_key(*k)) {
                diff(&format!("{path}.{k}"), &Value::Null, &y[k], out);
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (va, vb)) in x.iter().zip(y).enumerate() {
                diff(&format!("{path}[{i}]"), va, vb, out);
            }
        }
        _ => out.push(format!("{path}: recorded {a}, replayed {b}")),
    }
}

// ---------------------------------------------------------------- audit

#[derive(Serialize, JsonSchema, Debug)]
pub struct Found {
    /// The number as written.
    pub number: String,
    /// The words around it.
    pub context: String,
    /// Where it was found: receipt id and JSON path, or "input" for a value the user gave.
    pub source: Option<String>,
}

#[derive(Serialize, JsonSchema, Debug)]
pub struct Audit {
    /// Every number found in a result or an input.
    pub grounded: bool,
    pub ungrounded: Vec<Found>,
    pub matched: Vec<Found>,
    /// Numbers that are names, not quantities: list markers, band names, cable models.
    pub skipped: Vec<Found>,
    #[schemars(schema_with = "crate::design::count_schema")]
    pub receipts_checked: usize,
    pub rule: &'static str,
}

const RULE: &str = "a number is grounded when a receipt's result or arguments hold a value \
    that rounds to it at the precision it is written with (6.5 matches 6.52, not 6.6); sign \
    is ignored; numbers inside text fields of results count";

const BANDS_M: [u32; 13] = [160, 80, 60, 40, 30, 20, 17, 15, 12, 10, 6, 2, 70];

/// A number in prose: its text, value, decimals and where it sits.
pub(crate) struct Num {
    pub(crate) text: String,
    pub(crate) value: f64,
    pub(crate) decimals: i32,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

pub(crate) fn numbers(text: &str) -> Vec<Num> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        let mut j = i;
        let mut digits = String::new();
        let mut decimals = 0;
        let mut seen_point = false;
        while j < b.len() {
            let c = b[j];
            if c.is_ascii_digit() {
                digits.push(c as char);
                if seen_point {
                    decimals += 1;
                }
                j += 1;
            } else if c == b'.' && !seen_point && j + 1 < b.len() && b[j + 1].is_ascii_digit() {
                seen_point = true;
                digits.push('.');
                j += 1;
            } else if c == b','
                && !seen_point
                && j + 3 < b.len() + 1
                && b[j + 1..].iter().take(3).all(u8::is_ascii_digit)
                && b.get(j + 4).is_none_or(|n| !n.is_ascii_digit())
            {
                // thousands separator
                j += 1;
            } else {
                break;
            }
        }
        if let Ok(value) = digits.parse::<f64>() {
            out.push(Num {
                text: text[start..j].to_string(),
                value,
                decimals,
                start,
                end: j,
            });
        }
        i = j;
    }
    out
}

/// Numbers that name something rather than measure it.
fn is_name(text: &str, n: &Num) -> bool {
    let before = &text[..n.start];
    let after = text[n.end..].to_lowercase();
    let prev = before.chars().next_back();
    // d12, r5-ab12, RG-8X, LMR-400, 49:1 stays a quantity
    let glued = prev.is_some_and(|c| c.is_ascii_alphabetic())
        || (prev == Some('-')
            && before[..before.len() - 1]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphabetic()));
    if glued {
        return true;
    }
    // a list marker at the start of a line: "1." or "2)"
    let line_start =
        before.trim_end_matches([' ', '\t']).ends_with('\n') || before.trim().is_empty();
    if line_start && n.decimals == 0 && (after.starts_with(". ") || after.starts_with(") ")) {
        return true;
    }
    // band names: "40 m band", "20m/15m", "40/20/15/10 m"
    let whole = n.decimals == 0 && BANDS_M.contains(&(n.value as u32));
    if whole {
        let rest = after.trim_start();
        let bandish = ["m band", "m-band", "meter", "metre", "m/", "/"];
        if bandish.iter().any(|p| rest.starts_with(p)) || before.ends_with('/') {
            return true;
        }
    }
    false
}

/// Every number in a JSON value, with its path. Numbers inside strings count too.
fn leaves(path: &str, v: &Value, out: &mut Vec<(String, f64)>) {
    match v {
        Value::Number(n) => out.extend(n.as_f64().map(|f| (path.to_string(), f))),
        Value::String(s) => {
            // ids and model names (d12, LMR-400) are not evidence for a quantity
            for n in numbers(s).into_iter().filter(|n| !is_name(s, n)) {
                out.push((path.to_string(), n.value));
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                leaves(&format!("{path}[{i}]"), x, out);
            }
        }
        Value::Object(o) => {
            for (k, x) in o {
                leaves(&format!("{path}.{k}"), x, out);
            }
        }
        _ => {}
    }
}

fn matches(written: &Num, value: f64) -> bool {
    let k = 10f64.powi(written.decimals);
    ((value.abs() * k).round() - written.value * k).abs() < 1e-6
}

fn context(text: &str, n: &Num) -> String {
    let mut from = n.start.saturating_sub(30);
    while !text.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = (n.end + 30).min(text.len());
    while !text.is_char_boundary(to) {
        to += 1;
    }
    text[from..to]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn audit<'a>(text: &str, receipts: impl IntoIterator<Item = &'a Receipt>) -> Audit {
    let mut sources: Vec<(String, f64)> = Vec::new();
    let mut count = 0;
    for r in receipts {
        count += 1;
        leaves(&format!("{}:$", r.id), &r.result, &mut sources);
        let mut inputs = Vec::new();
        leaves("", &r.args, &mut inputs);
        sources.extend(
            inputs
                .into_iter()
                .map(|(p, v)| (format!("input {}{p}", r.id), v)),
        );
    }
    let (mut matched, mut ungrounded, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    for n in numbers(text) {
        let mut found = Found {
            number: n.text.clone(),
            context: context(text, &n),
            source: None,
        };
        if is_name(text, &n) {
            skipped.push(found);
            continue;
        }
        found.source = sources
            .iter()
            .find(|(_, v)| matches(&n, *v))
            .map(|(p, _)| p.clone());
        if found.source.is_some() {
            matched.push(found);
        } else {
            ungrounded.push(found);
        }
    }
    Audit {
        grounded: ungrounded.is_empty(),
        ungrounded,
        matched,
        skipped,
        receipts_checked: count,
        rule: RULE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn receipt(result: Value, args: Value) -> Receipt {
        Receipt {
            id: "r1-abcdef12".into(),
            at_unix: 0,
            tool: "analyze".into(),
            args,
            design: None,
            wirecraft: build_id(),
            engine: None,
            result_sha256: hash_result(&result),
            result,
        }
    }

    #[test]
    fn hashes_ignore_timing_but_not_values() {
        let a = json!({"gain": 6.52, "engine_seconds": 0.4});
        let b = json!({"gain": 6.52, "engine_seconds": 0.9});
        let c = json!({"gain": 6.53, "engine_seconds": 0.4});
        assert_eq!(hash_result(&a), hash_result(&b));
        assert_ne!(hash_result(&a), hash_result(&c));
    }

    #[test]
    fn audit_finds_invented_numbers() {
        let r = receipt(
            json!({"peak": {"gain_dbi": 6.52, "elevation_deg": 25.0}, "notes": ["transformer loss of 1 dB is a guess"], "x_ohm": -597.0}),
            json!({"freqs_mhz": [7.1], "power_w": 100}),
        );
        let text = "1. At 7.1 MHz the 40 m band peak is 6.5 dBi at 25 degrees, \
                    reactance 597 ohm, from 100 W with a 1 dB guess on RG-8X. \
                    Expect about 2.3 dB more in practice.";
        let a = audit(text, [&r]);
        let bad: Vec<&str> = a.ungrounded.iter().map(|f| f.number.as_str()).collect();
        assert_eq!(bad, ["2.3"], "{a:#?}");
        let skipped: Vec<&str> = a.skipped.iter().map(|f| f.number.as_str()).collect();
        assert!(
            skipped.contains(&"40") && skipped.contains(&"8"),
            "{skipped:?}"
        );
        // ids and cable names in results are not evidence
        let ids = receipt(json!({"design_id": "d12", "cable": "LMR-400"}), json!({}));
        assert!(!audit("12 dB and 400 W", [&ids]).grounded);
        // precision is honoured: 6.6 is not 6.52
        assert!(!audit("6.6 dBi", [&r]).grounded);
        assert!(audit("6.52 dBi", [&r]).grounded);
    }

    #[test]
    fn numbers_parse_with_separators_and_decimals() {
        let ns: Vec<(String, f64, i32)> = numbers("1,500 W, 0.25 m, 14.175, 3,2")
            .into_iter()
            .map(|n| (n.text, n.value, n.decimals))
            .collect();
        assert_eq!(ns[0], ("1,500".into(), 1500.0, 0));
        assert_eq!(ns[1], ("0.25".into(), 0.25, 2));
        assert_eq!(ns[2], ("14.175".into(), 14.175, 3));
        assert_eq!(ns[3].1, 3.0);
    }

    #[test]
    fn replay_reports_differences() {
        let r = receipt(json!({"a": 1.0, "b": [1, 2]}), json!({}));
        let same = judge(
            &r,
            Ok(json!({"a": 1.0, "b": [1, 2], "engine_seconds": 3})),
            None,
        );
        assert!(same.reproduced && same.differences.is_empty());
        let other = judge(&r, Ok(json!({"a": 1.5, "b": [1, 2]})), None);
        assert!(!other.reproduced);
        assert_eq!(other.differences, ["$.a: recorded 1.0, replayed 1.5"]);
    }

    #[test]
    fn the_ledger_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("wirecraft-ledger-{}", std::process::id()));
        let path = dir.join("receipts.jsonl");
        let _ = std::fs::remove_dir_all(&dir);
        let mut l = Ledger::open(Some(path.clone()), None).unwrap();
        let p = l
            .record("t", json!({}), None, false, json!({"v": 1}))
            .unwrap();
        l.record("t", json!({}), None, false, json!({"v": 2}))
            .unwrap();
        let back = Ledger::open(Some(path.clone()), None).unwrap();
        assert!(back.get(&p.receipt).is_some());
        assert_eq!(back.next, 3);
        // old receipts are kept but are not this run's
        assert_eq!(back.this_run().count(), 0);
        // a torn last line does not swallow the next receipt
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"id\":\"r3-")
            .unwrap();
        let mut l = Ledger::open(Some(path.clone()), None).unwrap();
        let q = l
            .record("t", json!({}), None, false, json!({"v": 3}))
            .unwrap();
        let back = Ledger::open(Some(path), None).unwrap();
        assert!(back.get(&q.receipt).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
