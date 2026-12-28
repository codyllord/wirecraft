//! The MCP face of `design`: tools, the workflow prompt and the limits resource.

use crate::components::{self, Component, Library, Proposal};
use crate::design::{self, BuildDesign, Cut, Design, Format, OverlayName, ViewName};
use crate::explore;
use crate::jobs::{self, JobSpec, Plan};
use crate::proof::{self, Ledger, Proved};
use crate::site::{self, FitToSite};
use crate::{replay, text};
use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::MetaObject;
use rmcp::model::{
    CallToolResult, ContentBlock, ListResourcesResult, PaginatedRequestParams, PromptMessage,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
    ResourceContents, Role, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{
    prompt, prompt_handler, prompt_router, tool, tool_handler, tool_router, ErrorData, Json,
    RoleServer, ServerHandler,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Designs are kept in memory for the life of the process; past this many the oldest go.
const MAX_DESIGNS: usize = 200;

#[derive(Clone)]
pub struct Wirecraft {
    engine: PathBuf,
    /// Shared by every clone, so every HTTP session (and the stateless requests of newer
    /// protocol versions, which have no session) sees the same designs.
    designs: Arc<Mutex<Designs>>,
    /// Whether tools may read and write files on this machine.
    files: bool,
    /// Receipts for every result with numbers in it (see `proof`).
    ledger: Arc<Mutex<Ledger>>,
    jobs: Arc<Mutex<Jobs>>,
    /// Coax and transformers from manufacturer sheets; None if started with --no-library.
    library: Option<Arc<Library>>,
    drafts: Arc<Mutex<HashMap<String, Draft>>>,
    next_draft: Arc<std::sync::atomic::AtomicU32>,
    tool_router: ToolRouter<Self>,
    prompt_router: PromptRouter<Self>,
}

#[derive(Default)]
struct Designs {
    next: u32,
    by_id: HashMap<String, Design>,
}

impl Designs {
    fn keep(&mut self, design: Design) -> String {
        while self.by_id.len() >= MAX_DESIGNS {
            let oldest = self
                .by_id
                .keys()
                .min_by_key(|k| k[1..].parse::<u32>().unwrap_or(0))
                .cloned();
            match oldest {
                Some(k) => self.by_id.remove(&k),
                None => break,
            };
        }
        self.next += 1;
        let id = format!("d{}", self.next);
        self.by_id.insert(id.clone(), design);
        id
    }
}

/// Jobs kept, finished or not; past this the oldest that are not running go.
const MAX_JOBS: usize = 50;
/// A plan the user agreed to an hour ago is not the plan they would agree to now.
const PLAN_LIFETIME: Duration = Duration::from_secs(3600);
const DEFAULT_WAIT_S: u32 = 20;
/// Under common client request timeouts (60 s).
const MAX_WAIT_S: u32 = 50;

#[derive(Serialize, JsonSchema, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Waiting for run_job.
    Planned,
    Running,
    Done,
    Failed,
    /// Stopped by cancel_job. A cancelled optimise or explore still reports what it has.
    Cancelled,
}

struct Job {
    spec: JobSpec,
    plan: Plan,
    /// Single use; None when the plan needs no confirmation or it has been spent.
    token: Option<String>,
    planned_at: Instant,
    phase: Phase,
    trials: Option<u32>,
    started: Option<Instant>,
    took_s: Option<f64>,
    result: Option<serde_json::Value>,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Jobs {
    next: u32,
    by_id: HashMap<String, Job>,
}

#[derive(Serialize, JsonSchema)]
pub struct PlanOut {
    pub job_id: String,
    /// Pass to run_job once the user has agreed. Null: the job is quick, run it directly.
    pub confirm: Option<String>,
    #[serde(flatten)]
    pub plan: Plan,
    pub next: &'static str,
}

#[derive(Deserialize, JsonSchema)]
pub struct RunJob {
    pub job_id: String,
    /// The token plan_job returned, given only after the user agreed to that plan.
    pub confirm: Option<String>,
    /// Seconds to wait for the result before returning the job's progress instead;
    /// default 20, at most 50. Poll job_status after that.
    pub wait_s: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct JobId {
    pub job_id: String,
}

#[derive(Serialize, JsonSchema)]
pub struct JobStatus {
    pub job_id: String,
    pub phase: Phase,
    pub summary: String,
    pub est_seconds_max: f64,
    /// Optimise and explore: engine runs so far.
    #[schemars(schema_with = "design::maybe_count_schema")]
    pub trials_done: Option<u32>,
    pub elapsed_s: Option<f64>,
    /// The job's result, with its provenance receipt, once it has one.
    pub result: Option<serde_json::Value>,
    pub error: Option<String>,
}

/// A checked component waiting for the user's yes.
struct Draft {
    component: Component,
    token: String,
    at: Instant,
}

#[derive(Deserialize, JsonSchema)]
pub struct ImportSheet {
    /// Maker and part, e.g. "Belden 9913F7 datasheet".
    pub title: String,
    /// Link to the PDF on the maker's site: the server downloads it (public sites only).
    /// Best: the PDF never passes through the conversation.
    pub url: Option<String>,
    /// The PDF, base64, when there is no link. The server pulls its text out page by page.
    pub pdf_base64: Option<String>,
    /// Absolute path of the PDF ON THE SERVER'S MACHINE (servers that may read files only).
    pub path: Option<String>,
    /// Or the sheet's text, when there is no PDF (a web page). Pages split by form feeds.
    /// Quotes are then checked against this text, which is less of a check.
    pub text: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct SheetOut {
    pub sheet_id: String,
    pub title: String,
    pub origin: components::Origin,
    /// False for a scan: numbers cannot be checked and the part will be marked unverified.
    pub text_layer: bool,
    /// Pages without text (scanned): numbers from them cannot be checked.
    pub scanned_pages: Vec<u32>,
    #[schemars(schema_with = "design::count_schema")]
    pub page_count: usize,
    /// The first pages' text, as quotes must match it.
    pub pages: Vec<String>,
    pub next: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct ReadSheet {
    pub sheet_id: String,
    /// From 1.
    pub page: u32,
}

#[derive(Serialize, JsonSchema)]
pub struct PageOut {
    pub sheet_id: String,
    pub page: u32,
    pub text: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ProposeOut {
    #[serde(flatten)]
    pub review: components::Review,
    /// Present only when nothing blocks saving.
    pub draft_id: Option<String>,
    pub confirm: Option<String>,
    pub next: &'static str,
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveComponent {
    pub draft_id: String,
    /// From propose_component, given only after the user approved the values.
    pub confirm: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Saved {
    /// What build_design takes.
    pub name: String,
    pub covers_mhz: [f64; 2],
    pub verified: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct ComponentList {
    pub components: Vec<components::ComponentInfo>,
    /// Built-in cables (from datasheets, without sheet records), usable by name.
    pub builtin_cables: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ComponentOut {
    /// kind, name@version, values in SI-ish units (MHz, dB per 100 m, dB), and source.
    pub component: serde_json::Value,
}

#[derive(Deserialize, JsonSchema)]
pub struct ComponentName {
    /// "name@n", or a bare name for the latest version.
    pub name: String,
}

fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("no randomness for a token: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn json<T: Serialize>(v: &T) -> Result<serde_json::Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// Run a started job and file its receipt. Locks one store at a time, never two.
fn execute(
    engine: &Path,
    d: &Design,
    spec: &JobSpec,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize),
    designs: &Mutex<Designs>,
    ledger: &Mutex<Ledger>,
) -> Result<serde_json::Value, String> {
    let mut finished = true;
    let (tool, mut value, keep) = match spec.kind {
        jobs::JobKind::Sweep => (
            "sweep",
            json(&jobs::sweep(engine, &spec.design_id, d, spec)?)?,
            None,
        ),
        jobs::JobKind::Optimise => {
            let got = jobs::optimise(engine, &spec.design_id, d, spec, cancel, |t, _| progress(t))?;
            let moved = got.out.changes.iter().any(|c| c.from_m != c.to_m);
            ("optimise", json(&got.out)?, moved.then_some(got.design))
        }
        jobs::JobKind::Explore => {
            let got = explore::explore(engine, &spec.design_id, d, spec, cancel, progress)?;
            finished = got.out.complete;
            ("explore", json(&got.out)?, got.best)
        }
    };
    // a stopped search is a partial result: replaying the spec would run it to the end
    let tool = match spec.kind {
        jobs::JobKind::Optimise if cancel.load(Ordering::Relaxed) => "optimise (cancelled)",
        jobs::JobKind::Explore if !finished => "explore (cancelled)",
        _ => tool,
    };
    let provenance = ledger.lock().map_err(|_| "ledger poisoned")?.record(
        tool,
        json(spec)?,
        Some(d),
        true,
        value.clone(),
    )?;
    if let Some(better) = keep {
        let id = designs
            .lock()
            .map_err(|_| "design store poisoned")?
            .keep(better);
        value["new_design_id"] = id.into();
    }
    value["provenance"] = json(&provenance)?;
    Ok(value)
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct VerifyArgs {
    /// A receipt id from a result's provenance.
    pub receipt: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct AuditArgs {
    /// The answer as you are about to give it to the user, whole.
    pub text: String,
    /// Receipts to check against; default those made since this server started.
    pub receipts: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct DescribeTemplate {
    /// Template kind from list_templates.
    pub kind: String,
    /// Main operating frequency, MHz.
    pub freq_mhz: f64,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct LoadDesign {
    /// The file's contents, e.g. from export_design or the user's own file. Use this
    /// rather than `path` for anything not on the server's machine.
    pub text: Option<String>,
    /// Format of `text`; default toml.
    pub format: Option<design::TextFormat>,
    /// Absolute path of a .toml project or .nec deck ON THE SERVER'S MACHINE.
    pub path: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct Analyze {
    pub design_id: String,
    /// MHz, at most 8.
    pub freqs_mhz: Vec<f64>,
    /// Transmitter power for the budget; default 100 W.
    pub power_w: Option<f64>,
    /// Gain at chosen elevations (takeoff angles), e.g. for DX vs NVIS questions.
    #[serde(flatten)]
    pub angles: design::Elevations,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct CompareMeasurement {
    pub design_id: String,
    /// The analyser's sweep as Touchstone one-port text (.s1p, as NanoVNA-Saver writes).
    pub touchstone: String,
    /// Where the analyser was connected.
    pub at: design::Plane,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct PatternArgs {
    pub design_id: String,
    pub freq_mhz: f64,
    pub cut: Cut,
    /// Elevation cut: azimuth to cut through. Azimuth cut: elevation above the horizon.
    /// Default: through the strongest direction.
    pub through_deg: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ExportArgs {
    pub design_id: String,
    pub format: Format,
    /// Needed for a .nec deck.
    pub freq_mhz: Option<f64>,
    /// Absolute path ON THE SERVER'S MACHINE to write. An existing file is never
    /// overwritten. Left out (best when the server is remote), the text
    /// comes back instead.
    pub path: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct Exported {
    pub written_to: Option<String>,
    pub text: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct RenderArgs {
    pub design_id: String,
    /// Default oblique, the desktop app's starting 3D angle.
    pub view: Option<ViewName>,
    /// Override the turn about the vertical, degrees (oblique is -34).
    pub turn_deg: Option<f64>,
    /// Override the tilt, degrees: 0 level, 90 from straight above (oblique is 20).
    pub tilt_deg: Option<f64>,
    /// Default none. pattern or current need freq_mhz and cost one solve.
    pub overlay: Option<OverlayName>,
    pub freq_mhz: Option<f64>,
    /// Pixels, 300..2000; default 900 x 600.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Absolute path ON THE SERVER'S MACHINE, ending .png or .svg, to also save the
    /// picture to. Never overwrites. The PNG is returned either way.
    pub save_to: Option<String>,
    /// Also return the SVG text, e.g. to put in an artifact. Default false.
    pub include_svg: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ViewArgs {
    pub design_id: String,
    /// Show the radiation pattern and wire currents at this frequency, MHz. Left out,
    /// the view shows the geometry only.
    pub freq_mhz: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct OverlayArgs {
    pub design_id: String,
    pub freq_mhz: f64,
}

fn meta(value: serde_json::Value) -> MetaObject {
    match value {
        serde_json::Value::Object(o) => MetaObject(o),
        _ => MetaObject(Default::default()),
    }
}

/// The interactive viewer is this tool's MCP Apps view.
fn viewer_meta() -> MetaObject {
    meta(serde_json::json!({"ui": {"resourceUri": crate::viewer::URI}}))
}

/// Called by the viewer page only; hosts keep it from the model.
fn viewer_only_meta() -> MetaObject {
    meta(serde_json::json!({"ui": {"resourceUri": crate::viewer::URI, "visibility": ["app"]}}))
}

#[derive(Deserialize, JsonSchema)]
pub struct DesignRequest {
    /// The user's request, in their words.
    pub request: String,
}

/// Engine runs are blocking subprocesses: keep them off the async workers.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("analysis task failed: {e}"))?
}

#[tool_router]
impl Wirecraft {
    pub fn new(engine: PathBuf, files: bool, ledger: Ledger, library: Option<Library>) -> Self {
        Wirecraft {
            engine,
            designs: Arc::default(),
            files,
            ledger: Arc::new(Mutex::new(ledger)),
            jobs: Arc::default(),
            library: library.map(Arc::new),
            drafts: Arc::default(),
            next_draft: Arc::default(),
            tool_router: Self::tool_router(),
            prompt_router: Self::prompt_router(),
        }
    }

    fn library(&self) -> Result<Arc<Library>, String> {
        self.library.clone().ok_or_else(|| {
            "this server has no component library (started with --no-library)".into()
        })
    }

    fn keep(&self, design: Design) -> Result<String, String> {
        Ok(self
            .designs
            .lock()
            .map_err(|_| "design store poisoned")?
            .keep(design))
    }

    /// File a result in the ledger and attach its receipt.
    fn prove<T: Serialize>(
        &self,
        tool: &str,
        args: &impl Serialize,
        design: Option<&Design>,
        engine_used: bool,
        result: T,
    ) -> Result<Json<Proved<T>>, String> {
        let provenance = self.ledger.lock().map_err(|_| "ledger poisoned")?.record(
            tool,
            json(args)?,
            design,
            engine_used,
            json(&result)?,
        )?;
        Ok(Json(Proved { result, provenance }))
    }

    fn status(&self, id: &str) -> Result<JobStatus, String> {
        let store = self.jobs.lock().map_err(|_| "job store poisoned")?;
        let j = store.by_id.get(id).ok_or_else(|| {
            format!("no job {id:?}: plan_job first (jobs do not outlive the server)")
        })?;
        Ok(JobStatus {
            job_id: id.into(),
            phase: j.phase,
            summary: j.plan.summary.clone(),
            est_seconds_max: j.plan.est_seconds_max,
            trials_done: j.trials,
            elapsed_s: j
                .took_s
                .or_else(|| j.started.map(|s| s.elapsed().as_secs_f64()))
                .map(|s| design::round(s, 1)),
            result: j.result.clone(),
            error: j.error.clone(),
        })
    }

    fn get(&self, id: &str) -> Result<Design, String> {
        let store = self.designs.lock().map_err(|_| "design store poisoned")?;
        store.by_id.get(id).cloned().ok_or_else(|| {
            format!(
                "no design {id:?}: build_design or load_design first (the server keeps \
                     the last {MAX_DESIGNS} designs, and none across a restart)"
            )
        })
    }

    fn files_allowed(&self, what: &str) -> Result<(), String> {
        if self.files {
            return Ok(());
        }
        Err(format!(
            "this server does not read or write files on its machine, so {what} is off: \
             pass the design as text to load_design, and leave out export_design's path \
             and render_design's save_to"
        ))
    }

    #[tool(
        description = "The antenna templates wirecraft can build, what each is, and \
        its dimension keys. Instant."
    )]
    async fn list_templates(&self) -> Json<design::TemplateList> {
        Json(design::list_templates())
    }

    #[tool(
        description = "Starting dimensions of a template for a frequency, which of them \
        depend on the site, and what to ask the user before building. Call before \
        build_design. Instant."
    )]
    async fn describe_template(
        &self,
        Parameters(p): Parameters<DescribeTemplate>,
    ) -> Result<Json<Proved<design::TemplateDetail>>, String> {
        let out = design::describe_template(&p.kind, p.freq_mhz)?;
        self.prove("describe_template", &p, None, false, out)
    }

    #[tool(
        description = "Named grounds, coax cables (with datasheet loss) and tuner types \
        that build_design accepts. Instant."
    )]
    async fn list_presets(&self) -> Result<Json<Proved<design::Presets>>, String> {
        let none = serde_json::json!({});
        self.prove("list_presets", &none, None, false, design::list_presets())
    }

    #[tool(
        description = "Hang an efhw or dipole between two supports (trees, masts): from \
        their attachment heights and the distance between them, whether the straight wire \
        fits, the rope at each end, and the wire end heights as dimensions for \
        build_design. If it does not fit: the longest wire that would, and attachment \
        heights that make it fit. Swap the two heights to try feeding the other end. \
        Geometry only; instant."
    )]
    async fn fit_to_site(
        &self,
        Parameters(q): Parameters<FitToSite>,
    ) -> Result<Json<Proved<site::Fit>>, String> {
        let out = site::fit_to_site(&q)?;
        self.prove("fit_to_site", &q, None, false, out)
    }

    #[tool(
        description = "Build a design from a template: dimensions by key (others keep \
        the template's starting values), ground, wire, feedline, transformer loss, tuner. \
        Returns a design_id, the wire geometry, span and heights, and every assumption \
        made. No engine run; instant."
    )]
    async fn build_design(
        &self,
        Parameters(b): Parameters<BuildDesign>,
    ) -> Result<Json<Proved<design::DesignSummary>>, String> {
        let parts = self.library.as_deref().map(components::Parts::Library);
        let d = design::build_design_with(&b, parts.as_ref())?;
        let id = self.keep(d.clone())?;
        // the receipt names the exact library versions used, not "the latest"
        let mut pinned = b.clone();
        if let (Some(f), Some(used)) = (&mut pinned.feedline, &d.antenna.feedline) {
            f.cable = used.cable.clone();
        }
        pinned.transformer = d.antenna.feed.transformer.clone();
        self.prove(
            "build_design",
            &pinned,
            Some(&d),
            false,
            design::summary(&id, &d),
        )
    }

    #[tool(
        description = "Load a design from a wirecraft project (.toml) or NEC deck (.nec), \
        given as text, or as a path on the server's machine. Designs live only as long as \
        the server process: to keep one across restarts, keep export_design's text and load \
        it back here. Instant."
    )]
    async fn load_design(
        &self,
        Parameters(p): Parameters<LoadDesign>,
    ) -> Result<Json<Proved<design::DesignSummary>>, String> {
        let (text, format, from) = match (p.text, p.path) {
            (Some(text), None) => (
                text,
                p.format.unwrap_or(design::TextFormat::Toml),
                "text".to_string(),
            ),
            (None, Some(path)) => {
                self.files_allowed("load_design's path")?;
                design::read_design_file(Path::new(&path))?
            }
            _ => return Err("give exactly one of text or path".into()),
        };
        let d = design::design_from_text(&text, format, &from)?;
        let id = self.keep(d.clone())?;
        // the receipt holds the text read, so a replay never touches the file
        let args = serde_json::json!({"text": text, "format": format, "from": from});
        self.prove("load_design", &args, None, false, design::summary(&id, &d))
    }

    #[tool(
        description = "Solve a design with NEC-2 at up to 8 frequencies, each on two \
        meshes. Per frequency: feed impedance, SWR, loss split, peak gain and takeoff angle, \
        power budget to the far field, and a reliable flag on each (false = did not \
        converge, do not quote it as an answer). Typically 0.1-1 s per frequency; \
        engine_seconds reports the time taken."
    )]
    async fn analyze(
        &self,
        Parameters(p): Parameters<Analyze>,
    ) -> Result<Json<Proved<design::Analysis>>, String> {
        let d = self.get(&p.design_id)?;
        let (engine, id, freqs, power, design) = (
            self.engine.clone(),
            p.design_id.clone(),
            p.freqs_mhz.clone(),
            p.power_w,
            d.clone(),
        );
        let angles = p.angles.clone();
        let out = blocking(move || design::analyze(&engine, &id, &design, &freqs, power, &angles))
            .await?;
        self.prove("analyze", &p, Some(&d), true, out)
    }

    #[tool(
        description = "Compare an analyser sweep of the real antenna (NanoVNA etc., \
        Touchstone .s1p text) with the design's simulation over the same range, at the \
        point the analyser was connected (antenna, or radio end of the coax). Per frequency: \
        measured and simulated impedance and SWR, and whether the simulation converged; the \
        lowest-SWR frequency of each and the shift between them. Simulates up to 41 \
        frequencies on two meshes, fewer on slow designs so it takes about 5 s at most \
        (step_mhz says how far apart they are)."
    )]
    async fn compare_measurement(
        &self,
        Parameters(p): Parameters<CompareMeasurement>,
    ) -> Result<Json<Proved<design::Comparison>>, String> {
        if p.touchstone.len() > 4 << 20 {
            return Err("the sweep text is over 4 MiB".into());
        }
        let d = self.get(&p.design_id)?;
        let (engine, id, design) = (self.engine.clone(), p.design_id.clone(), d.clone());
        let (text, at) = (p.touchstone.clone(), p.at);
        let out =
            blocking(move || design::compare_measurement(&engine, &id, &design, &text, at, None))
                .await?;
        self.prove("compare_measurement", &p, Some(&d), true, out)
    }

    #[tool(
        description = "One cut through a design's radiation pattern at a frequency: \
        gain against elevation (takeoff angle) through an azimuth, or around the compass \
        at an elevation. 5 degree steps. About as fast as one analyze frequency."
    )]
    async fn pattern(
        &self,
        Parameters(p): Parameters<PatternArgs>,
    ) -> Result<Json<Proved<design::PatternOut>>, String> {
        let d = self.get(&p.design_id)?;
        let (engine, id, design) = (self.engine.clone(), p.design_id.clone(), d.clone());
        let (freq, cut, through) = (p.freq_mhz, p.cut, p.through_deg);
        let out =
            blocking(move || design::pattern(&engine, &id, &design, freq, cut, through)).await?;
        self.prove("pattern", &p, Some(&d), true, out)
    }

    #[tool(
        description = "Plan a slow job and get its estimate before running anything: a \
        sweep (feed impedance and SWR from start_mhz to stop_mhz in step_mhz steps, at most \
        201 points, two meshes), an explore (compare listed choices: every combination of \
        the values in `grid`, and with `site` both feed ends and both places for the spare rope, at \
        freqs_mhz, ranked by gain over takeoff_deg or by least loss) or an optimise (search a build_design design's template \
        lengths, `vary` by key, default the tuning lengths, for `goals` at freq_mhz). Times \
        one solve on the design to estimate. Impedance goals are refused where the feed \
        impedance does not converge (end-fed wires). Returns job_id and, when the job may \
        take over 5 s, a single-use confirm token: show the user the summary, estimate and \
        notes, and only after they agree call run_job with it."
    )]
    async fn plan_job(
        &self,
        Parameters(spec): Parameters<JobSpec>,
    ) -> Result<Json<PlanOut>, String> {
        let d = self.get(&spec.design_id)?;
        let (engine, s) = (self.engine.clone(), spec.clone());
        let plan = blocking(move || jobs::plan(&engine, &d, &s)).await?;
        let token = if plan.needs_confirm {
            Some(new_token()?)
        } else {
            None
        };
        let mut store = self.jobs.lock().map_err(|_| "job store poisoned")?;
        while store.by_id.len() >= MAX_JOBS {
            let oldest = store
                .by_id
                .iter()
                .filter(|(_, j)| j.phase != Phase::Running)
                .min_by_key(|(k, _)| k[1..].parse::<u32>().unwrap_or(0))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => store.by_id.remove(&k),
                None => break,
            };
        }
        store.next += 1;
        let job_id = format!("j{}", store.next);
        store.by_id.insert(
            job_id.clone(),
            Job {
                spec,
                plan: plan.clone(),
                token: token.clone(),
                planned_at: Instant::now(),
                phase: Phase::Planned,
                trials: None,
                started: None,
                took_s: None,
                result: None,
                error: None,
                cancel: Arc::default(),
            },
        );
        let next = if token.is_some() {
            "Show the user the summary, est_seconds_max and notes. Only after they agree, \
             call run_job with job_id and this confirm token. The token works once and only \
             for this exact job; to change anything, plan again."
        } else {
            "Quick: call run_job with job_id, no token needed."
        };
        Ok(Json(PlanOut {
            job_id,
            confirm: token,
            plan,
            next,
        }))
    }

    #[tool(
        description = "Run a planned job: the job_id from plan_job and, if it gave one, its \
        confirm token (only after the user agreed). One job runs at a time. Waits up to \
        wait_s (default 20) for the result, then returns progress; poll job_status for the \
        rest. An optimise stores its improved design, and an explore its best \
        variant, as new_design_id."
    )]
    async fn run_job(&self, Parameters(p): Parameters<RunJob>) -> Result<Json<JobStatus>, String> {
        let (spec, cancel, d) = {
            let mut store = self.jobs.lock().map_err(|_| "job store poisoned")?;
            if let Some((id, _)) = store.by_id.iter().find(|(_, j)| j.phase == Phase::Running) {
                return Err(format!(
                    "job {id} is running; one job at a time: wait for it or cancel_job it"
                ));
            }
            let job = store
                .by_id
                .get_mut(&p.job_id)
                .ok_or_else(|| format!("no job {:?}: plan_job first", p.job_id))?;
            if job.phase != Phase::Planned {
                return Err(format!(
                    "job {} is {:?}, not waiting to run: plan_job again to run it again",
                    p.job_id, job.phase
                ));
            }
            if job.planned_at.elapsed() > PLAN_LIFETIME {
                job.phase = Phase::Cancelled;
                job.token = None;
                return Err("this plan is over an hour old: plan_job again".into());
            }
            if let Some(token) = &job.token {
                if p.confirm.as_deref() != Some(token.as_str()) {
                    return Err(
                        "refused: this job needs the confirm token from its plan_job, \
                                given after the user agreed to the plan"
                            .into(),
                    );
                }
            }
            let d = self.get(&job.spec.design_id)?;
            job.token = None;
            job.phase = Phase::Running;
            job.started = Some(Instant::now());
            (job.spec.clone(), job.cancel.clone(), d)
        };
        let (engine, designs, ledger, jobs, id) = (
            self.engine.clone(),
            self.designs.clone(),
            self.ledger.clone(),
            self.jobs.clone(),
            p.job_id.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let tell = |trials: usize| {
                if let Some(j) = jobs.lock().ok().as_mut().and_then(|s| s.by_id.get_mut(&id)) {
                    j.trials = Some(trials as u32);
                }
            };
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                execute(&engine, &d, &spec, &cancel, tell, &designs, &ledger)
            }))
            .unwrap_or_else(|_| {
                Err("the job crashed (a bug in wirecraft); nothing was kept".into())
            });
            let mut store = jobs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(j) = store.by_id.get_mut(&id) {
                j.took_s = j.started.map(|s| s.elapsed().as_secs_f64());
                match outcome {
                    Ok(v) => {
                        // a sweep cannot be stopped part way, so it always finishes
                        let stopped = match spec.kind {
                            jobs::JobKind::Sweep => false,
                            jobs::JobKind::Optimise => cancel.load(Ordering::Relaxed),
                            jobs::JobKind::Explore => v["complete"] == false,
                        };
                        j.phase = if stopped {
                            Phase::Cancelled
                        } else {
                            Phase::Done
                        };
                        j.result = Some(v);
                    }
                    Err(e) => {
                        j.phase = Phase::Failed;
                        j.error = Some(e);
                    }
                }
            }
        });
        let wait = Duration::from_secs(u64::from(
            p.wait_s.unwrap_or(DEFAULT_WAIT_S).min(MAX_WAIT_S),
        ));
        let deadline = Instant::now() + wait;
        loop {
            let status = self.status(&p.job_id)?;
            if status.phase != Phase::Running || Instant::now() >= deadline {
                return Ok(Json(status));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    #[tool(description = "A job's phase, progress and, once finished, its result. Instant.")]
    async fn job_status(
        &self,
        Parameters(p): Parameters<JobId>,
    ) -> Result<Json<JobStatus>, String> {
        self.status(&p.job_id).map(Json)
    }

    #[tool(
        description = "Stop a running job after its current engine run, or drop a planned \
        one. A stopped optimise or explore keeps and reports its best design so far."
    )]
    async fn cancel_job(
        &self,
        Parameters(p): Parameters<JobId>,
    ) -> Result<Json<JobStatus>, String> {
        {
            let mut store = self.jobs.lock().map_err(|_| "job store poisoned")?;
            let j = store
                .by_id
                .get_mut(&p.job_id)
                .ok_or_else(|| format!("no job {:?}", p.job_id))?;
            j.cancel.store(true, Ordering::Relaxed);
            if j.phase == Phase::Planned {
                j.phase = Phase::Cancelled;
                j.token = None;
            }
        }
        self.status(&p.job_id).map(Json)
    }

    #[tool(
        description = "Bring in a manufacturer's spec sheet (coax, transformer/unun/balun) \
        so its numbers can be used: best a url to the PDF (the server downloads it and \
        extracts the text), else the PDF as base64, or without a PDF the sheet's text. Returns sheet_id and the page text that quotes must \
        match. Next: read the values off it and propose_component. Instant."
    )]
    async fn import_sheet(
        &self,
        Parameters(p): Parameters<ImportSheet>,
    ) -> Result<Json<SheetOut>, String> {
        let lib = self.library()?;
        let given = [
            p.url.is_some(),
            p.pdf_base64.is_some(),
            p.path.is_some(),
            p.text.is_some(),
        ];
        if given.iter().filter(|g| **g).count() != 1 {
            return Err("give exactly one of url, pdf_base64, path or text".into());
        }
        if p.path.is_some() {
            self.files_allowed("import_sheet's path")?;
        }
        // a server that may read local files may also fetch from the local network
        let anywhere = self.files;
        let sheet = blocking(move || {
            let pdf = match (&p.url, &p.pdf_base64, &p.path) {
                (Some(url), _, _) => Some(components::fetch(url, anywhere)?),
                (_, Some(b), _) => {
                    use base64::Engine;
                    Some(
                        base64::engine::general_purpose::STANDARD
                            .decode(b.trim())
                            .map_err(|e| format!("pdf_base64: {e}"))?,
                    )
                }
                (_, _, Some(path)) => Some(
                    std::fs::read(path)
                        .map_err(|e| design::path_error(std::path::Path::new(path), e))?,
                ),
                _ => None,
            };
            lib.import(&p.title, pdf.as_deref(), p.text.as_deref())
        })
        .await?;
        let shown = sheet.pages.len().min(components::PAGES_RETURNED);
        let next = if !sheet.text_layer() {
            "This sheet has no text layer (a scan). Read the values off the PDF yourself; \
             propose_component without quotes, and tell the user the part will be marked \
             UNVERIFIED wherever it is used."
                .to_string()
        } else if shown < sheet.pages.len() {
            format!(
                "Pages {}..{} with read_sheet. Then propose_component.",
                shown + 1,
                sheet.pages.len()
            )
        } else {
            "Find the values and propose_component, quoting each number's line verbatim.".into()
        };
        Ok(Json(SheetOut {
            sheet_id: sheet.id().into(),
            title: sheet.title.clone(),
            origin: sheet.origin,
            text_layer: sheet.text_layer(),
            scanned_pages: (1..)
                .zip(&sheet.text_pages)
                .filter(|(_, t)| !**t)
                .map(|(n, _)| n)
                .collect(),
            page_count: sheet.pages.len(),
            pages: sheet.pages[..shown].to_vec(),
            next,
        }))
    }

    #[tool(description = "One page of an imported sheet's text. Instant.")]
    async fn read_sheet(
        &self,
        Parameters(p): Parameters<ReadSheet>,
    ) -> Result<Json<PageOut>, String> {
        let sheet = self.library()?.sheet(&p.sheet_id)?;
        let text = (p.page as usize)
            .checked_sub(1)
            .and_then(|i| sheet.pages.get(i))
            .ok_or_else(|| format!("no page {}: the sheet has {}", p.page, sheet.pages.len()))?;
        Ok(Json(PageOut {
            sheet_id: sheet.id().into(),
            page: p.page,
            text: text.clone(),
        }))
    }

    #[tool(
        description = "Propose a coax or transformer from an imported sheet. Every number \
        comes with its page and a verbatim quote of the line holding it; give values in the \
        sheet's own units and say which (loss_unit, freq_unit). The server checks each quote \
        is on its page and holds the number, then the physics (impedance, velocity factor, \
        loss rising with frequency, rows off the curve). Errors block it: fix them from the \
        sheet, never by guessing. Without errors it returns a draft and a confirm token: show \
        the user the values with their quotes and warnings, and save_component only after \
        they approve."
    )]
    async fn propose_component(
        &self,
        Parameters(p): Parameters<Proposal>,
    ) -> Result<Json<Proved<ProposeOut>>, String> {
        let lib = self.library()?;
        let sheet = lib.sheet(&p.sheet_id)?;
        let (review, component) = components::review(&sheet, &p);
        let (draft_id, confirm, next) = match component {
            Some(component) => {
                let token = new_token()?;
                let mut drafts = self.drafts.lock().map_err(|_| "draft store poisoned")?;
                drafts.retain(|_, d| d.at.elapsed() < PLAN_LIFETIME);
                let id = format!("c{}", self.next_draft.fetch_add(1, Ordering::Relaxed) + 1);
                drafts.insert(
                    id.clone(),
                    Draft {
                        component,
                        token: token.clone(),
                        at: Instant::now(),
                    },
                );
                (
                    Some(id),
                    Some(token),
                    "Show the user each value with its page and quote, and the warnings. Only \
                     after they approve, save_component with draft_id and confirm.",
                )
            }
            None => (
                None,
                None,
                "Not saved: fix every error from the sheet itself and propose again.",
            ),
        };
        let out = ProposeOut {
            review,
            draft_id,
            confirm,
            next,
        };
        self.prove(
            "propose_component",
            &serde_json::json!({"sheet_id": p.sheet_id, "name": p.name}),
            None,
            false,
            out,
        )
    }

    #[tool(
        description = "Save an approved component draft to the library as the next version \
        of its name (never overwriting). Needs propose_component's confirm token, given after \
        the user approved the values. Returns the name build_design takes."
    )]
    async fn save_component(
        &self,
        Parameters(p): Parameters<SaveComponent>,
    ) -> Result<Json<Saved>, String> {
        let lib = self.library()?;
        let draft = {
            let mut drafts = self.drafts.lock().map_err(|_| "draft store poisoned")?;
            let d = drafts
                .get(&p.draft_id)
                .ok_or_else(|| format!("no draft {:?}: propose_component again", p.draft_id))?;
            if d.at.elapsed() > PLAN_LIFETIME {
                drafts.remove(&p.draft_id);
                return Err("this draft is over an hour old: propose_component again".into());
            }
            if d.token != p.confirm {
                return Err("refused: save_component needs the confirm token from its \
                            propose_component, given after the user approved"
                    .into());
            }
            drafts.remove(&p.draft_id).map(|d| d.component)
        }
        .ok_or("draft vanished")?;
        let name = blocking(move || lib.keep(draft)).await?;
        let saved = self
            .library()?
            .find(&name)
            .ok_or("saved component not found")?;
        let info = self
            .library()?
            .list()
            .into_iter()
            .find(|c| c.name == saved.name())
            .ok_or("saved component not listed")?;
        Ok(Json(Saved {
            name,
            covers_mhz: info.covers_mhz,
            verified: info.verified,
        }))
    }

    #[tool(
        description = "Coax and transformers in the component library (from manufacturer \
        sheets, by name@version), and the built-in cables. Instant."
    )]
    async fn list_components(&self) -> Result<Json<ComponentList>, String> {
        let components = self.library.as_ref().map(|l| l.list()).unwrap_or_default();
        Ok(Json(ComponentList {
            components,
            builtin_cables: rf::CABLES.iter().map(|c| c.name.to_string()).collect(),
        }))
    }

    #[tool(
        description = "One library component whole: every value, the sheet it came from, \
        verified or not. Also its export: the JSON can be kept and shared. Instant."
    )]
    async fn get_component(
        &self,
        Parameters(p): Parameters<ComponentName>,
    ) -> Result<Json<Proved<ComponentOut>>, String> {
        let c = self
            .library()?
            .find(&p.name)
            .ok_or_else(|| format!("no component {:?}", p.name))?;
        let out = ComponentOut {
            component: json(&c)?,
        };
        self.prove(
            "get_component",
            &serde_json::json!({"name": p.name}),
            None,
            false,
            out,
        )
    }

    #[tool(
        description = "Prove a result: run the tool call behind a receipt again from the \
        receipt alone (its arguments, the whole design, nothing from memory) and compare \
        result hashes. reproduced=true means the same engine binary and wirecraft build \
        give byte-identical numbers. Same cost as the original call; job receipts \
        (sweep, optimise, explore) are refused here (replay those with `wirecraft-mcp verify` on the \
        server)."
    )]
    async fn verify_receipt(
        &self,
        Parameters(p): Parameters<VerifyArgs>,
    ) -> Result<Json<proof::Verdict>, String> {
        let (receipt, engine_id) = {
            let ledger = self.ledger.lock().map_err(|_| "ledger poisoned")?;
            let r = ledger.get(&p.receipt).cloned().ok_or_else(|| {
                format!(
                    "no receipt {:?} in the last receipts this server holds",
                    p.receipt
                )
            })?;
            (r, ledger.engine.clone())
        };
        if matches!(receipt.tool.as_str(), "sweep" | "optimise" | "explore") {
            return Err(
                "a job's replay costs the whole job again, without the user's yes: \
                        replay it with `wirecraft-mcp verify LEDGER RECEIPT` on the server"
                    .into(),
            );
        }
        if !replay::replayable(&receipt.tool) {
            return Err(format!("receipts from {} cannot be replayed", receipt.tool));
        }
        let engine = self.engine.clone();
        blocking(move || Ok(replay::verify(&engine, engine_id.as_ref(), &receipt)))
            .await
            .map(Json)
    }

    #[tool(
        description = "Check an answer before giving it: finds every number in `text` and \
        looks for it in the receipts' results and the user's inputs, at the precision it is \
        written with. Lists numbers not found (ungrounded): remove them, or replace them \
        with a tool result, before answering. Band names, list markers and model numbers \
        are skipped. Instant."
    )]
    async fn audit_answer(
        &self,
        Parameters(p): Parameters<AuditArgs>,
    ) -> Result<Json<proof::Audit>, String> {
        let ledger = self.ledger.lock().map_err(|_| "ledger poisoned")?;
        let picked: Vec<&proof::Receipt> = match &p.receipts {
            None => ledger.this_run().collect(),
            Some(ids) => {
                let missing: Vec<&String> =
                    ids.iter().filter(|i| ledger.get(i).is_none()).collect();
                if !missing.is_empty() {
                    return Err(format!("no receipts {missing:?}"));
                }
                ledger.recent().filter(|r| ids.contains(&r.id)).collect()
            }
        };
        Ok(Json(proof::audit(&p.text, picked)))
    }

    #[tool(
        description = "A design as a wirecraft project (.toml, opens in the app) or a \
        NEC-2 deck (.nec). Writes to `path` if given (never overwriting), else returns \
        the text. Instant."
    )]
    async fn export_design(
        &self,
        Parameters(p): Parameters<ExportArgs>,
    ) -> Result<Json<Exported>, String> {
        let d = self.get(&p.design_id)?;
        let text = design::export(&d, p.format, p.freq_mhz)?;
        let Some(path) = p.path else {
            return Ok(Json(Exported {
                written_to: None,
                text: Some(text),
            }));
        };
        self.files_allowed("export_design's path")?;
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err("path must be absolute".into());
        }
        write_new(&path, text.as_bytes())?;
        Ok(Json(Exported {
            written_to: Some(path.display().to_string()),
            text: None,
        }))
    }

    #[tool(
        description = "Interactive 3D view of a design, shown to the user in the chat by \
        clients that support MCP Apps: drag to turn, scroll to zoom, side/end/top buttons, \
        and the radiation pattern and wire currents at freq_mhz. You do not see it \
        yourself: use render_design for a picture you can look at, and for clients without \
        MCP Apps. Instant; with freq_mhz the view runs one solve.",
        meta = viewer_meta()
    )]
    async fn view_design(
        &self,
        Parameters(p): Parameters<ViewArgs>,
    ) -> Result<CallToolResult, String> {
        let d = self.get(&p.design_id)?;
        if let Some(f) = p.freq_mhz {
            if !(f.is_finite() && (0.1..=3000.0).contains(&f)) {
                return Err(format!("frequency {f} MHz is outside 0.1..3000 MHz"));
            }
        }
        let scene = crate::viewer::scene(&p.design_id, &d.antenna, p.freq_mhz);
        let overlay = p.freq_mhz.map_or(String::new(), |f| {
            format!(", with its radiation pattern and currents at {f} MHz")
        });
        let summary = format!(
            "Showing {} ({}) in the interactive viewer{overlay}. Clients without MCP Apps \
             show nothing: use render_design for a picture instead.",
            d.antenna.name, p.design_id
        );
        let mut result = CallToolResult::success(vec![ContentBlock::text(summary)]);
        result.structured_content = Some(serde_json::to_value(&scene).map_err(|e| e.to_string())?);
        Ok(result)
    }

    #[tool(
        description = "For the wirecraft viewer page only: pattern surface and current \
        curves of a design at a frequency.",
        meta = viewer_only_meta()
    )]
    async fn viewer_overlay(
        &self,
        Parameters(p): Parameters<OverlayArgs>,
    ) -> Result<CallToolResult, String> {
        let d = self.get(&p.design_id)?;
        let engine = self.engine.clone();
        let overlay = blocking(move || {
            let freq = p.freq_mhz;
            if !(freq.is_finite() && (0.1..=3000.0).contains(&freq)) {
                return Err(format!("frequency {freq} MHz is outside 0.1..3000 MHz"));
            }
            let mesh = model::Mesh::new(&d.antenna, freq);
            let errors: Vec<String> = model::check(&d.antenna, &mesh, freq)
                .into_iter()
                .filter(|i| i.severity == model::Severity::Error)
                .map(|i| i.to_string())
                .collect();
            if !errors.is_empty() {
                return Err(errors.join("; "));
            }
            let c = nec::converge(&engine, &d.antenna, freq).map_err(|e| e.to_string())?;
            crate::viewer::overlay(&d.antenna, &c.fine, c.pattern_ok())
        })
        .await?;
        let text = format!(
            "pattern and currents at {} MHz ({})",
            overlay.freq_mhz,
            if overlay.reliable {
                "converged"
            } else {
                "NOT converged"
            }
        );
        let mut result = CallToolResult::success(vec![ContentBlock::text(text)]);
        result.structured_content =
            Some(serde_json::to_value(&overlay).map_err(|e| e.to_string())?);
        Ok(result)
    }

    #[tool(
        description = "A picture of a design, drawn as the desktop app's 3D view: wires, \
        feed point, wire lengths, heights above ground, ground grid and a 1.75 m person for \
        scale. Views: oblique (default), side (shows slope and heights), end, top (layout on \
        the ground). Optional overlay of the radiation pattern or wire currents at a \
        frequency. Returns a PNG; can also save it or return SVG. Instant without an \
        overlay, one solve with one."
    )]
    async fn render_design(
        &self,
        Parameters(p): Parameters<RenderArgs>,
    ) -> Result<CallToolResult, String> {
        let d = self.get(&p.design_id)?;
        if p.save_to.is_some() {
            self.files_allowed("render_design's save_to")?;
        }
        let save_to = match &p.save_to {
            Some(s) => {
                let path = PathBuf::from(s);
                let kind = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_lowercase);
                if !path.is_absolute() || !matches!(kind.as_deref(), Some("png" | "svg")) {
                    return Err("save_to must be an absolute path ending .png or .svg".into());
                }
                Some((path, kind == Some("svg".into())))
            }
            None => None,
        };
        let request = design::RenderRequest {
            view: p.view.unwrap_or_default(),
            turn_deg: p.turn_deg,
            tilt_deg: p.tilt_deg,
            overlay: p.overlay.unwrap_or_default(),
            freq_mhz: p.freq_mhz,
            width: p.width.unwrap_or(900),
            height: p.height.unwrap_or(600),
        };
        let engine = self.engine.clone();
        let id = p.design_id.clone();
        let out = blocking(move || design::render(&engine, &id, &d, &request)).await?;
        let mut caption = out.caption;
        if let Some((path, is_svg)) = save_to {
            let bytes = if is_svg {
                out.svg.as_bytes()
            } else {
                &out.png[..]
            };
            write_new(&path, bytes)?;
            caption.push_str(&format!(" Saved to {}.", path.display()));
        }
        use base64::Engine;
        let mut content = vec![
            ContentBlock::image(
                base64::engine::general_purpose::STANDARD.encode(&out.png),
                "image/png",
            ),
            ContentBlock::text(caption),
        ];
        if p.include_svg == Some(true) {
            content.push(ContentBlock::text(out.svg));
        }
        Ok(CallToolResult::success(content))
    }
}

/// Create `path` with `bytes`, refusing if it exists.
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| design::path_error(path, e))?;
    f.write_all(bytes).map_err(|e| design::path_error(path, e))
}

#[prompt_router]
impl Wirecraft {
    #[prompt(
        name = "design_antenna",
        description = "Design or analyse an antenna from a plain-language request, asking \
            for missing details and grounding every number in wirecraft results."
    )]
    async fn design_antenna(&self, Parameters(p): Parameters<DesignRequest>) -> Vec<PromptMessage> {
        vec![PromptMessage::new_text(
            Role::User,
            text::design_prompt(&p.request),
        )]
    }
}

#[tool_handler(router = self.tool_router)]
#[prompt_handler(router = self.prompt_router)]
impl ServerHandler for Wirecraft {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .enable_resources()
                .build(),
        )
        .with_server_info(rmcp::model::Implementation::new(
            "wirecraft",
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(if self.files {
            text::INSTRUCTIONS.to_string()
        } else {
            format!("{}\n\n{}", text::INSTRUCTIONS, text::NO_FILES)
        })
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let limits = Resource::new(text::LIMITS_URI, "limits")
            .with_description("What wirecraft's results do not cover. Read before advising.");
        let mut viewer = Resource::new(crate::viewer::URI, "viewer")
            .with_description("Interactive 3D view used by view_design (MCP Apps).");
        viewer.mime_type = Some(crate::viewer::MIME.into());
        Ok(ListResourcesResult::with_all_items(vec![limits, viewer]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if request.uri == crate::viewer::URI {
            let page = ResourceContents::TextResourceContents {
                uri: crate::viewer::URI.into(),
                mime_type: Some(crate::viewer::MIME.into()),
                text: crate::viewer::HTML.into(),
                meta: Some(meta(serde_json::json!({"ui": {"prefersBorder": false}}))),
            };
            return Ok(ReadResourceResult::new(vec![page]).into());
        }
        if request.uri != text::LIMITS_URI {
            return Err(ErrorData::resource_not_found(
                format!("no resource {}", request.uri),
                None,
            ));
        }
        Ok(
            ReadResourceResult::new(vec![ResourceContents::text(text::LIMITS, text::LIMITS_URI)])
                .into(),
        )
    }
}
