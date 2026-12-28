# Driving wirecraft from an agent (MCP) — design

Status: M1 and M1.5 (pictures) built 2026-12-02 (`crates/mcp`). M2 (jobs) and the proof layer
built 2026-12-10. Component spec sheets built 2026-12-10. M3 started 2026-12-10: G4 takeoff angles and G2 `fit_to_site` + `explore` done; G3 multi-band next. M4 not started.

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
bundled `nec2++`. Register with `claude mcp add -s user wirecraft -- /path/to/wirecraft-mcp`.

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
| `fit_to_site(kind, freq_mhz, heights, spacing)` | place an EFHW or dipole between two supports; returns dimensions for `build_design` and rope lengths, or why it does not fit and what would | none |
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
- **G2 Site model (done 2026-12-27: `fit_to_site`, `explore`).** Rope, wire and rope in
  one straight line between the attachment points (`model::Site`). EFHW hangs by the feed
  support with the spare rope at the far end, or the reverse (`spare_rope_at_feed`); dipole is centred and level at the lower support's
  height. A misfit returns the longest wire and lowered attachments that fit, never putting
  an end under 2.5 m. Was: two supports with heights and spacing, a feed end, ropes. The EFHW
  template only knows wire length and end heights. Straight wire only; say so.
- **G3 Multi-frequency goals.** `opt` optimises at one frequency. A multiband EFHW needs a
  weighted cost across 7.1/14.1/21.2/28.5.
- **G4 Takeoff-angle goals (done 2026-12-10).** `analyze` takes `elevations_deg` (multiples
  of 5, read off the engine's samples, never interpolated) and `azimuth_deg`, and reports per
  elevation the best gain over azimuth and the gain towards the azimuth, each with its own
  two-mesh check (0.2 dB). Opt-in, so earlier receipts still replay byte for byte. The
  optimiser has a `takeoff` goal: mean dBi across a band (`takeoff_deg: [10, 20]`) towards
  the starting design's strongest azimuth, held fixed through the search; the plan warns when
  no height is varied, and the result notes any dimension that stopped at its 25% limit.
  Was: `opt` judges gain at the peak elevation towards azimuth 0. DX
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
2. **M2 jobs (done, 2026-12-10):** `plan_job` / `run_job` / `job_status` / `cancel_job`, kinds
   `sweep` and `optimise` (`crates/mcp/src/jobs.rs`). `plan_job` times one solve on the design
   (a fine-mesh impedance solve for a sweep, a two-mesh convergence check for an optimise) and
   estimates the worst case from it: sweep = 2 meshes x points, optimise = `opt::MAX_TRIALS`
   + 3. Over 5 s it returns a 128-bit single-use token. The job's spec is stored at plan time
   and `run_job` takes only `job_id` + token, so nothing can be widened after the user agreed;
   a wrong token is refused without spending the right one; plans expire after an hour; one
   job runs at a time. `run_job` waits up to 50 s then returns progress (polling works for
   stateless HTTP clients too; no MCP progress notifications yet). Sweeps solve every point on
   both meshes and flag each; `lowest_swr` and the SWR <= 2 bands use reliable points only,
   at the radio end when there is coax. `optimise` refuses resonance/SWR goals when the
   starting design's impedance does not converge (G1), runs `opt` with the design's own
   station (coax, tuner, loads kept), re-checks the result on two meshes, and stores it as a
   new design (`new_design_id`). Designs now keep their template for this; loaded files
   cannot be optimised. `explore` added 2026-12-27. Not done: `compare`, multi-frequency goals (G3).
2b. **Proof layer (done, 2026-12-10):** see "Proving answers" below.
2c. **Component spec sheets (done, 2026-12-10):** see below.
3. **M3 site + goals:** G4 and G2 done; G3 next. `explore` (`crates/mcp/src/explore.rs`): up to 64
   combinations of `grid` values, with `site` hung by `fit_to_site` and fed from either
   support with the spare rope at either end (else the feed end gets the credit for what
   sliding the wire uphill does), two-mesh solve per frequency. Score = mean over frequencies of the takeoff-band
   gain (best azimuth) or far-field share; unreliable variants rank last, scores within
   0.2 dB / 2 points are ties, SWR is null where it does not converge. Directions are given in
   one site frame for both feed ends.
3b. **Phase 7 measurements (started 2026-12-10):** `compare_measurement` (Touchstone `.s1p`
   text, `at` antenna or radio) simulates up to 41 points across the sweep's range on both
   meshes, carries them to the analyser's plane (through the transformer ratio, and the
   design's coax for `radio`) and returns rows, both lowest-SWR frequencies and the shift.
   Same in `wirecraft vna` and the app's SWR plot. This is the instrument for G1.
   Takeoff angle vs distance (done 2026-12-10): `rf::hop` is the one-hop geometry of a thin
   layer over a spherical Earth (3836 km at 0° via a 300 km F2 layer); `analyze` adds
   `one_hop_km` per elevation with `layer_km`. No MUF, absorption or tilt.
4. **M4 end-fed:** G1, validated against real measurements before `optimise` lifts its
   refusal.

Testing: unit tests per tool on the example projects (golden JSON), a token test (changed
parameters or a reused token are refused), and an end-to-end check with Claude on ~10
queries, asserting that every number in the final answer appears in a tool result.

## Proving answers

The claim is "every number came from a deterministic tool, not from the model". That claim
has three parts, and each needs its own evidence:

| claim | evidence | where |
|---|---|---|
| this number is what the tools output on these inputs | **receipt + replay** | `proof.rs`, `replay.rs`, `verify_receipt`, `wirecraft-mcp verify` |
| the agent's answer contains only tool numbers | **audit** | `audit_answer` |
| the tools' numbers are right | **validation** | test suite (dipole theory, nec2c, golden decks), phase 7 measurements |

**Receipts.** Every tool result with numbers in it (describe_template, list_presets,
build_design, load_design, analyze, pattern, sweep, optimise) is appended to a JSON-lines
ledger: tool, arguments, the whole design worked on (antenna + template), the wirecraft
build (version + git commit, stamped by `build.rs`, `-dirty` if the tree was), the engine
binary's SHA-256, the result, and the SHA-256 of the result less its volatile fields
(timings, server-assigned ids). The result carries `provenance {receipt, result_sha256,
built_by}`. The ledger defaults to `$XDG_STATE_HOME/wirecraft/receipts.jsonl`; one write per
receipt on an O_APPEND file so two servers cannot tear a line, and a line torn by a crash
is ended on the next start; it is read back on start. load_design receipts hold the text
that was read, never a path, so a replay never reads the server's files. JSON floats
round-trip exactly (`float_roundtrip`), so a design read back from the ledger is bit-identical.
The build stamp reruns on any source change, so an uncommitted edit shows as `-dirty`.

**Replay.** A receipt is replayed from itself alone, not from server memory: the recorded
design and arguments go back through the same functions, and the new result's hash is
compared. NEC-2 and the rf models are deterministic, so the same engine binary and build give
byte-identical output; `verify` reports a different engine or build separately, and lists
the fields that moved if the hash differs. `verify_receipt` does it over MCP for the instant
tools and analyze/pattern; job receipts (sweep, optimise) are refused there, since a replay
would spend the job's engine time again without the user's yes; `wirecraft-mcp verify LEDGER [RECEIPT]...` does any
or all of them and exits non-zero on a mismatch. A cancelled optimise is filed as
`optimise (cancelled)` and not replayable, since its spec would run to the end. Tested end
to end: build, optimise, sweep, analyze, then replay all of them from the ledger in a fresh
process.

**Audit.** `audit_answer(text)` finds every number in the agent's draft answer and looks for
it in the receipts' results and arguments (the user's own inputs count), at the precision it
is written with: 6.5 matches 6.52, 6.6 does not. Numbers inside result text (notes,
assumptions) count. Skipped as names, not quantities: numbers glued to letters (RG-8X,
LMR-400, d12), list markers, band names ("40 m band", "40/20/15"). What is left is returned as
`ungrounded`; the instructions tell the agent to fix those before answering. By default it
checks only receipts made since the server started: against weeks of old sweeps nearly any
number finds a match somewhere. Older receipts can be named explicitly. It is
deterministic and needs no model; it cannot tell a number quoted in the wrong place (a 20 m
gain reported as the 40 m gain), so the context is returned with each match for a human to
check.

**What it does not prove.** That NEC-2 describes the real antenna. Reproducible is not
right: the limits resource says so, and validation against theory, other engines and Cody's
measurements (phase 7) is the only answer to that.

Deployment note: the service on .77 runs with `ProtectHome=read-only`, so it needs
`StateDirectory=wirecraft-mcp` and `--ledger /var/lib/wirecraft-mcp/receipts.jsonl`. The
ledger grows by a few KB per call (it holds designs and results); rotate it by renaming, and
verify old files with `wirecraft-mcp verify OLDFILE`.

## Component spec sheets (built 2026-12-10)

Goal: "use the Belden 9913F7 I actually bought" or "my unun is a Palomar 49:1, here is its
sheet" and have every number that comes from that sheet be as traceable as an engine number.
The model must not be the thing that turns a PDF into numbers on trust.

**Flow.**

1. `import_sheet(pdf as base64, or text)` stores the document by SHA-256 in the server's data
   dir and extracts text per page. Returns `sheet_id`, page count and page texts (long sheets:
   `read_sheet(sheet_id, page)`).
2. The agent reads the sheet and calls `propose_component(sheet_id, kind, name, fields)`, where
   each number is `{value, unit, page, quote}`: `quote` is the shortest verbatim span of the
   sheet holding it (a table row, a line).
3. The server checks, deterministically, and returns a draft with a report:
   - **evidence:** the quote is on the cited page (whitespace and hyphenation normalised), and
     the value is in the quote by the audit's number rule. A value without a matching quote
     is refused, not flagged;
   - **units:** known units only, converted to the library's (dB/100 ft and dB/100 m both
     accepted, stored as dB/100 m; pF, uH, W PEP vs CW kept apart);
   - **physics:** coax loss positive and rising with frequency, and within a factor of the
     sqrt(f) + f fit through its own points (catches a mis-read row); velocity factor in
     0.6..1.0; Z0 near 50/75/93/450/600 or flagged; transformer ratio vs turns squared if both
     given; transformer loss non-negative; trap self-resonance vs L and C;
   - **coverage:** the frequencies the table covers, so using it outside is flagged (as
     LMR-400 below 50 MHz is today).
4. The user reviews the draft (a table: each value, its quote, its page) and the agent calls
   `save_component(draft_id, confirm)` with a single-use token, as for jobs. Saved components
   are immutable; a correction is a new version (`name@2`).
5. Use: `build_design(feedline: {cable: "Belden 9913F7"}, transformer: "Palomar 49:1")`. A
   transformer with a loss-vs-frequency table replaces the 1 dB guess (and its assumption).
   Results cite component name, version and sheet SHA-256 + page in their notes; receipts
   embed the component record, so a replay does not depend on the library. Project files
   embed the components they use, so the GUI and other machines can open them.

**Kinds, first round:** coax (Z0, VF, attenuation table, power rating table), transformer /
unun (ratio, insertion loss vs frequency, power rating, optional measured SWR vs frequency
into a stated load), wire (diameter, material, insulation: insulation is flagged, NEC-2 has
no insulated wire). Later: traps and loading coils (L, Q at f, self-resonance), tuners.

**Code changes this needs:** `rf::Cable` from a static table to owned data (the five built-in
cables become library entries with their existing datasheet citations); a frequency-dependent
transformer loss in `rf::budget`; `model::Antenna` gains embedded components; a `components`
module in mcp with the store, checks and the three tools.

**Decided 2026-12-10 (Cody, the recommended options) and built:**

- Server-side extraction: `pdftotext -layout` (poppler-utils, or `$WIRECRAFT_PDFTOTEXT`), run
  as a subprocess with a 30 s limit; not bundled in the release archive, so the tools say to
  install it when it is missing. A sheet whose pages average under 40 non-blank characters is
  taken as a scan. Client-supplied text (a web datasheet) is accepted, and every result that
  uses it says the quotes were checked against text the client supplied.
- Scans: accepted, quotes not required, the part's `source.verified` is false and every note
  citing it says UNVERIFIED.
- Kinds: coax (`model::CoaxSpec`) and transformer (`model::TransformerSpec`; loss or
  efficiency rows, efficiency converted as -10 log10(eff)).
- Library: `--library DIR` (default `$XDG_DATA_HOME/wirecraft/library`; on .77
  `/var/lib/wirecraft-mcp/library`): `sheets/<sha256>.{pdf,json}` and
  `components/<kind>/<name>@<n>.json`, written create-new. `get_component` exports one.
  `Antenna.components` carries copies of the parts a design uses (`[[components.coax]]`,
  `[[components.transformer]]` in the project file), and `feed.transformer` names one, so
  projects open in the GUI and on servers without the library; the GUI keeps them and lists
  sheet coax beside the built-ins.

Tools: `import_sheet`, `read_sheet`, `propose_component`, `save_component` (single-use token,
draft expires after an hour), `list_components`, `get_component`; `build_design` takes a
library cable name in `feedline.cable` and a `transformer`, and its receipt pins the exact
`name@n` so a replay does not drift to a later version (`wirecraft-mcp verify --library`).
Quote matching: the quote must be on the cited page after collapsing white space and
mapping typographic minus, ligatures and non-breaking spaces; the value must equal a number
in the quote (velocity factor may be printed as a percent). Physics: coax Z0 10..1000 ohm
(unusual values warned), VF in (0, 1], loss positive and rising with frequency (an error),
and each row against a sqrt(f) + f fit through the others (over 30% off: a warning);
transformer ratio >= 1 (1:49 is read as 49), loss 0..10 dB (over 3 warned), power positive.
The rf budget uses sheet coax through `rf::Cable::from(&CoaxSpec)` as a line of its own Z0,
so a 53.5 ohm RG-58A/U or a 75 ohm hardline transforms the load as the real cable does, with SWR
still read against the radio's 50 ohm (0.2.0 refused coax more than 5% off 50 ohm), interpolates transformer loss linearly, holds it flat outside the sheet
(with a note), and requires the transformer's ratio to equal the feed's.

## Open questions

- Should `explore` results be written to disk for the GUI's A/B overlay?
- First live run (Claude Code headless, 2026-12-02, the two-trees EFHW): asked one grouped
  round of questions with defaults before running anything, quoted only tool numbers,
  withheld SWR as unreliable, listed assumptions and limits.
