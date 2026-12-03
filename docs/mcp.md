# Driving wirecraft from an agent (MCP) — design

Status: M1 and M1.5 (pictures) built 2026-12-02 (`crates/mcp`). M2-M4 not started.

Decided 2026-12-02: stdio transport now, streamable HTTP later; confirm threshold 5 s of
estimated engine time; M1 before the end-fed fix.

## Goal

A question like *"give me an optimal 40 m EFHW strung between two trees at 20 and 30 m"* should
be answered with numbers that came out of the NEC engine and the `rf` loss models, not out of
an LLM's head. The agent's job is to turn the question into tool calls, ask for what is
missing, get a yes before anything slow, and report what the tools said, caveats included.

Rules the design enforces, in the server where possible rather than in a prompt:

1. **The agent never does physics.** Every number in an answer must be traceable to a tool
   result. Even "a 40 m half wave is about 20 m" comes from a tool (`describe_template`).
2. **Assumptions are explicit.** Anything the user did not give and the server defaulted
   (soil, wire gauge, transformer loss, counterpoise) comes back in an `assumptions` list.
3. **Unreliable numbers are labelled at the source.** Results that failed the two-mesh
   convergence check carry `"reliable": false`; the prompt tells the agent not to present
   them as answers.
4. **Expensive work needs a confirmed plan.** The server refuses to start a costly job
   without a token from a plan the user saw.

## What the example query actually needs

Running the EFHW template at those heights today (wire 20.18 m, 2 m counterpoise, average
ground, 49:1, RG-8X) gives:

| | feed 20 m, far end 30 m | feed 30 m, far end 20 m |
|---|---|---|
| horizontal span the wire needs | 17.5 m | 17.5 m |
| 7.1 MHz far field / input | 63.6% | 62.7% |
| 7.1 MHz peak | 6.5 dBi at 25° | 6.5 dBi at 25° |
| 14.1 MHz peak | 6.5 dBi at 10° | 6.7 dBi at 10° |
| 7.1 MHz feed Z | 2770 +597j, **not converged (30%)** | 2537 +436j, **not converged (30%)** |

So the tools can already ground the pattern, takeoff angle and loss answers. They cannot
ground the one thing people mean by "optimal EFHW" — trim length and SWR — because end-fed
impedance does not converge (known since phase 0). That is gap G1 below and it gates the
optimiser for this antenna.

Details missing from the query that change the answer, which the agent must ask about or
state as assumed:

- **Distance between the trees.** A 20.2 m wire with ends 10 m apart in height needs 17.5 m
  of span. Wider: rope makes up the rest. Narrower: the wire does not fit straight, and we
  do not model bent or sagging wire.
- **Which tree the feed goes on**, and how the feedline/counterpoise comes down from 20 or 30 m
  (the coax is 20+ m long and part of the radiating system).
- **Bands.** 40 m only, or the 40/20/15/10 harmonics an EFHW is usually bought for. "Optimal"
  for one is a compromise for the others.
- **What optimal means:** low takeoff for DX, high for NVIS, flattest multiband SWR, least loss.
- **Soil** (or a named preset), **feedline** type and length, **power**, wire gauge.

## Shape

A new crate `crates/mcp`, binary `wirecraft-mcp`, stdio transport (HTTP later: keep tool
logic in `design.rs`, free of transport), built on `rmcp` 3.x (the official Rust SDK). It calls `model`/`nec`/`rf`/`opt` in-process: no shelling out to the CLI,
no parsing of human-readable text. It ships in the release archive beside `wirecraft` and the
bundled `nec2++`. Register with `claude mcp add wirecraft -- /path/to/wirecraft-mcp`.

State lives in the server process: designs and jobs are kept in memory, keyed by short ids,
and gone when the session ends. `export_design` writes a project file the GUI can open.

## Tools

Cheap tools run immediately. Each result is JSON with values, units, `reliable` flags where
they apply, `assumptions`, and `source` (engine + version + segment count, or which `rf`
model).

| tool | does | cost |
|---|---|---|
| `list_templates` | kinds, what each is for, its parameters | none |
| `describe_template(kind, freq_mhz)` | starting dimensions, which parameters are site-dependent and must be asked, defaults for the rest | none |
| `list_presets` | soils (poor/average/good/salt water with εr, σ), cables, wire gauges, transformers | none |
| `fit_to_site(kind, freq_mhz, site)` | place a template between supports (heights, spacing, which end fed); reports span needed, rope lengths, or why it does not fit | none |
| `build_design(...)` | turn template + site + station into a design id; runs geometry checks | none |
| `analyze(design, freqs)` | one solve per frequency on two meshes: impedance, SWR, pattern peak, takeoff angle, loss budget, convergence | ~0.1–1 s |
| `pattern(design, freq, cut)` | azimuth or elevation cut, gain at given elevations | ~0.1 s |
| `export_design(design, format)` | `.toml` project or `.nec` deck | none |
| `plan_job(kind, ...)` | estimate for a sweep, optimise or site exploration: engine runs, wall time, what varies, what it optimises; returns `job_id` | none |
| `run_job(job_id, confirm)` | runs a planned job; refused without the token `plan_job` returned | seconds to minutes |
| `job_status(job_id)` / `cancel_job` | progress, partial best, stop | none |

Jobs: `sweep` (frequency range), `optimise` (existing `opt` search), `explore` (grid over
site choices, e.g. feed end × counterpoise length × wire length), `compare` (several designs
on the same frequencies).

**Confirmation.** `plan_job` returns `{job_id, confirm, engine_runs, est_seconds, varies,
goal}`. The token is single-use and tied to those exact parameters, so the agent cannot
quietly widen a job after the user agreed to it. Jobs under a threshold (default 5 s) come
back with `confirm: null` and can run straight away. Where the client supports MCP
elicitation the server can also ask the user itself; the token works everywhere.
Timing comes from measured per-run time on this design (one `analyze` first), so estimates
follow the machine and the mesh.

Long jobs send MCP progress notifications and honour cancellation, as the GUI optimiser does.

## Prompt and resources

- Prompt `design_antenna`: the workflow. Restate the goal → `describe_template` /
  `fit_to_site` → ask for missing site-dependent inputs (one round, grouped, defaults
  offered) → `analyze` the starting point → `plan_job` → show the plan and wait for yes →
  `run_job` → report. The report quotes tool numbers with units, lists assumptions, and calls
  out anything unreliable. It never fills an unreliable value with its own estimate.
- Resource `wirecraft://limits`: what NEC-2 here does not cover (end-fed impedance, wires
  very near ground, ground wave, sag, nearby objects, real transformer behaviour). Short, so
  the agent can quote it.

## Gaps the example exposes

These are wirecraft changes, independent of MCP, and the MCP is only as grounded as they are.

- **G1 End-fed feed model.** Impedance moves 30% between meshes, so trim and SWR for an EFHW
  are not facts today. Candidates to evaluate against measurements: feeding across a short
  wire between radiator end and counterpoise, finer segments at the feed end only, or a
  network-modelled transformer. Until then, `optimise` on an end-fed design refuses
  impedance goals and says why; pattern and loss goals are fine (they converge to 0.02 dB).
  Cody's NanoVNA readings of the real EFHW (phase 7) are the test case.
- **G2 Site model.** Two supports with heights and spacing, a feed end, ropes. The EFHW
  template only knows wire length and end heights. Straight wire only; say so.
- **G3 Multi-frequency goals.** `opt` optimises at one frequency. A multiband EFHW needs a
  weighted cost across 7.1/14.1/21.2/28.5.
- **G4 Takeoff-angle goals.** `opt` judges gain at the peak elevation towards azimuth 0. DX
  vs NVIS needs "gain at 10–20°" or "at 60–90°". Overlaps phase 7's takeoff angle vs distance.
  Seen in the first live run: comparing a sloping and a flat EFHW, the agent read gain at
  10/15/20° off elevation cuts through different azimuths (90° vs 85°) and had to caveat it.
  `analyze` should report gain at fixed elevations, best over azimuth and towards a given one.
- **G5 Soil presets.** Ground is `real` with raw εr/σ. Named presets stop the agent from
  inventing numbers.
- **G6 Feedline as part of the antenna.** From 20–30 m the coax is long and, on an EFHW
  without a good choke, radiates. Today the 2 m counterpoise stands in for it.

## Order of work

1. **M1 read-only server (done):** `list_templates`, `describe_template`, `list_presets`,
   `build_design`, `load_design`, `analyze` (max 8 frequencies a call), `pattern`,
   `export_design` (never overwrites), the prompt and the limits resource. G5 done: soil
   presets live in `model::SOILS`, shared with the GUI, salt water added. Results are rounded
   at the source so the agent does not quote 15 digits.
1d. **Streamable HTTP (done, 2026-12-02):** `--http ADDR` serves `/mcp` with rmcp's
   `StreamableHttpService` under axum. Auth is a static bearer token (constant-time compare,
   24+ chars), mandatory off loopback; rmcp's Host check stays on, allowlist = loopback +
   bound IP + hostname + `--allow-host`. One design store shared by every session, because
   2026-07-28 clients are stateless (no session to hang designs on), so the token holder sees
   all designs: single-user by design. Paths in load_design/export_design/save_to are
   refused over HTTP unless `--files` (the token would otherwise grant file read/write as the
   server's user). The store now evicts the oldest past 200 instead of refusing. Not done:
   OAuth, which claude.ai custom connectors need; a public deployment would put nginx +
   TLS in front and need an OAuth shim, a separate decision.
1c. **Interactive viewer (done, 2026-12-02):** `view_design` is an MCP Apps tool (spec
   2026-01-26, `_meta.ui.resourceUri = ui://wirecraft/viewer`). The page is one
   self-contained HTML file (`crates/mcp/src/viewer.html`, no CDN, so the default CSP is
   fine), a canvas port of the SVG renderer: drag to turn, wheel zoom, right/shift-drag pan,
   3D/Side/End/Top, Pattern/Current toggles, host light/dark theme. The model gets only the
   ~1.5 KB scene (`viewer::scene`); the page fetches the ~140 KB overlay itself through
   `viewer_overlay`, marked `visibility: ["app"]` so it stays out of the model's context.
   Probe first (branch mcp-apps-probe, unmerged): Claude Desktop's Linux build supports it.
   Handshake gotchas: `ui/initialize` takes `appInfo` (the spec's snippet says
   `clientInfo`), and the view must send nothing, not even size-changed, before
   `ui/notifications/initialized`, or the host leaves it at "Rendering widget" forever.
1b. **M1.5 pictures (done):** `render_design` draws the app's 3D view as SVG and rasterises it
   to PNG (`resvg`, the app's own Ubuntu Light font, so it looks the same on every machine).
   Views oblique/side/end/top or any turn and tilt; optional pattern or current overlay
   (one two-mesh solve); `save_to` a .png/.svg (never overwrites), `include_svg` for
   artifacts. Side/end follow the longest horizontal wire (a dipole lies along y). First
   remote use (Claude Desktop on the laptop, server on .77 over ssh) showed paths are on
   the server's disk and designs die with the process: load_design now takes `text`, and
   the instructions tell the agent to keep export_design's text. The scene geometry moved from the GUI into `crates/view`, so the app and the
   server cannot drift apart. Later: an interactive view through MCP Apps, where clients
   support it.
2. **M2 jobs:** `plan_job`/`run_job` with tokens, `sweep`, `optimise`, progress, cancel.
3. **M3 site + goals:** G2 `fit_to_site`, `explore`, G3, G4.
4. **M4 end-fed:** G1, validated against real measurements before `optimise` lifts its
   refusal.

Testing: unit tests per tool on the example projects (golden JSON), a token test (changed
parameters or a reused token are refused), and an end-to-end check with Claude on ~10
queries, asserting that every number in the final answer appears in a tool result.

## Open questions

- Should `explore` results be written to disk for the GUI's A/B overlay?
- First live run (Claude Code headless, 2026-12-02, the two-trees EFHW): asked one grouped
  round of questions with defaults before running anything, quoted only tool numbers,
  withheld SWR as unreliable, listed assumptions and limits.
