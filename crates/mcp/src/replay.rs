//! Run a receipt again from what it recorded, nothing else.

use crate::components::Parts;
use crate::design::{self, BuildDesign, Cut};
use crate::explore;
use crate::jobs::{self, JobKind, JobSpec};
use crate::proof::{judge, EngineId, Receipt, Verdict};
use crate::site;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// Tools whose receipts can be replayed, and how long that takes.
pub fn replayable(tool: &str) -> bool {
    matches!(
        tool,
        "describe_template"
            | "list_presets"
            | "fit_to_site"
            | "build_design"
            | "load_design"
            | "analyze"
            | "compare_measurement"
            | "pattern"
            | "sweep"
            | "optimise"
            | "explore"
    )
}

fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("receipt argument {name}: {e}"))
}

fn to_value(v: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// The result the receipt's tool gives today on the receipt's inputs.
pub fn rerun(engine: &Path, r: &Receipt) -> Result<Value, String> {
    let design = || {
        r.design
            .as_ref()
            .ok_or_else(|| "receipt has no design".to_string())
    };
    let id = || -> String {
        r.args
            .get("design_id")
            .or_else(|| r.result.get("design_id"))
            .and_then(Value::as_str)
            .unwrap_or("d?")
            .to_string()
    };
    match r.tool.as_str() {
        "describe_template" => to_value(design::describe_template(
            &arg::<String>(&r.args, "kind")?,
            arg(&r.args, "freq_mhz")?,
        )?),
        "list_presets" => to_value(design::list_presets()),
        "fit_to_site" => {
            let q = serde_json::from_value(r.args.clone()).map_err(|e| e.to_string())?;
            to_value(site::fit_to_site(&q)?)
        }
        "build_design" => {
            let b: BuildDesign =
                serde_json::from_value(r.args.clone()).map_err(|e| e.to_string())?;
            // parts come from the copies the recorded design carries, not the library
            let parts = r
                .design
                .as_ref()
                .map(|d| Parts::Carried(&d.antenna.components));
            to_value(design::summary(
                &id(),
                &design::build_design_with(&b, parts.as_ref())?,
            ))
        }
        "load_design" => {
            let d = design::design_from_text(
                &arg::<String>(&r.args, "text")?,
                arg(&r.args, "format")?,
                &arg::<String>(&r.args, "from")?,
            )?;
            to_value(design::summary(&id(), &d))
        }
        "analyze" => to_value(design::analyze(
            engine,
            &id(),
            design()?,
            &arg::<Vec<f64>>(&r.args, "freqs_mhz")?,
            arg(&r.args, "power_w")?,
            &serde_json::from_value::<design::Elevations>(r.args.clone())
                .map_err(|e| format!("receipt arguments: {e}"))?,
        )?),
        "compare_measurement" => to_value(design::compare_measurement(
            engine,
            &id(),
            design()?,
            &arg::<String>(&r.args, "touchstone")?,
            arg(&r.args, "at")?,
            // as many points as the recorded run simulated
            r.result
                .get("rows")
                .and_then(serde_json::Value::as_array)
                .map(|rows| rows.len() as u32),
        )?),
        "pattern" => to_value(design::pattern(
            engine,
            &id(),
            design()?,
            arg(&r.args, "freq_mhz")?,
            arg::<Cut>(&r.args, "cut")?,
            arg(&r.args, "through_deg")?,
        )?),
        "sweep" | "optimise" | "explore" => {
            let spec: JobSpec =
                serde_json::from_value(r.args.clone()).map_err(|e| e.to_string())?;
            let never = AtomicBool::new(false);
            match spec.kind {
                JobKind::Sweep => to_value(jobs::sweep(engine, &spec.design_id, design()?, &spec)?),
                JobKind::Explore => {
                    let got = explore::explore(
                        engine,
                        &spec.design_id,
                        design()?,
                        &spec,
                        &never,
                        |_| {},
                    )?;
                    to_value(got.out)
                }
                JobKind::Optimise => {
                    let got = jobs::optimise(
                        engine,
                        &spec.design_id,
                        design()?,
                        &spec,
                        &never,
                        |_, _| {},
                    )?;
                    to_value(got.out)
                }
            }
        }
        other => Err(format!("receipts from {other} cannot be replayed")),
    }
}

pub fn verify(engine: &Path, engine_id: Option<&EngineId>, r: &Receipt) -> Verdict {
    judge(r, rerun(engine, r), engine_id)
}
