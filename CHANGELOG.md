# Changelog

## Unreleased

- Antennas over 6000 segments are refused: a mistyped length could take all memory
- `explore` jobs over MCP: every combination of a few dimension values, and between two
  supports both feed ends and both places for the spare rope, solved at up to 8 frequencies and ranked by gain over a takeoff band
  or by least loss. Near-ties are marked, and the best is kept as a design
- `fit_to_site` MCP tool: hang an EFHW or dipole between two supports from their heights and
  spacing. Gives wire end heights for `build_design` and the rope at each end, or the longest
  wire that fits and attachment heights that would make it fit

- Takeoff angle vs distance: `analyze` gives each elevation's one-hop ground distance with
  `layer_km` (300 for F2), and the app lists where 5-45° land under the elevation plot.
  Geometry only (`rf::hop`), not a propagation forecast

- Takeoff angles: `analyze` reports gain at chosen elevations (`elevations_deg`, best over
  azimuth and towards `azimuth_deg`), each checked on two meshes
- Optimiser goal "gain between two elevations" (mean gain across the band, e.g. 10-20° for
  DX or 60-90° for NVIS), in the app and as the `takeoff` goal of optimise jobs
- Optimise jobs say when a dimension stopped at its 25% limit

## Unreleased

- Analyser sweeps: read NanoVNA (Touchstone `.s1p`) files and compare them with the
  simulation at the point the analyser was connected, on both meshes:
  `wirecraft vna SWEEP.s1p [PROJECT] [--at antenna|radio]`, an overlay on the app's SWR plot,
  and the `compare_measurement` MCP tool
- The radio-end impedance (app SWR curve, Smith chart, sweep jobs' `swr_at_radio`) uses the
  coax's own impedance, missed in 0.2.1: receipts of sweeps through non-50-ohm sheet coax
  made with 0.2.1 replay as changed
- SWR is infinite, not negative, for a reflection of 1 or more

## 0.2.1 (2026-12-10)

- Coax of any impedance: a sheet cable is modelled as a line of its rated Z0 (53.5 ohm
  RG-58A/U, 75 ohm hardline), with SWR at the radio against 50 ohm. 0.2.0 refused coax more
  than 5% off 50 ohm, which shut out common RG-58A/U types
- Docs: `claude mcp add -s user`, so the server is available in every folder

## 0.2.0 (2026-12-10)

AI agent support: an MCP server whose every number can be replayed and checked, and parts
read off manufacturer spec sheets.


- `wirecraft-mcp`: an MCP server on stdio so AI agents can build and analyse designs from
  engine results, with convergence flags and assumptions on every result
- `render_design`: pictures of a design drawn like the app's 3D view (oblique, side, end or top;
  pattern or current overlay), as PNG or SVG
- `load_design` takes the project text itself, so a design survives a server restart and
  works when the server runs on another machine; path errors name the server's host
- `render_design` side and end views follow the antenna's longest horizontal wire
- `view_design`: an interactive 3D view in clients with MCP Apps (Claude Desktop): drag to
  turn, zoom, side/end/top, pattern and current overlays
- `wirecraft-mcp --http ADDR`: streamable HTTP beside stdio, behind a bearer token and a
  Host allowlist; no file access over HTTP unless `--files`; sessions share designs
- Salt water added to the ground presets
- Jobs: `plan_job` / `run_job` / `job_status` / `cancel_job` for SWR sweeps and the optimiser;
  anything estimated over 5 s needs a single-use confirm token the user agreed to
- Receipts: every numeric result is recorded (tool, inputs, design, build, engine hash) in a
  ledger; `verify_receipt` and `wirecraft-mcp verify LEDGER` replay them and check the results
  are byte-identical; `audit_answer` lists numbers in a draft answer that no tool produced
- Spec sheets: `import_sheet` (by URL, PDF or text), `propose_component` (each number with its
  page and a verbatim quote, checked by the server, plus physics checks), `save_component`,
  `list_components`, `get_component`. Coax and transformers/ununs/baluns; parts from scans
  or pasted text are marked UNVERIFIED wherever used
- Project files carry the sheet parts a design uses (`[[components.coax]]`,
  `[[components.transformer]]`, `feed.transformer`); the app lists sheet coax and uses a sheet
  transformer's loss against frequency instead of the 1 dB guess
- The release archives include `wirecraft-mcp`

## 0.1.0 (2026-12-01)

First public release.

- Desktop app (`wirecraft-gui`) and command line tool (`wirecraft`) built on the NEC-2 engine
  necpp 2.3.5
- Templates: dipole, vertical with radials, end-fed half wave, 3-element Yagi; free wire editor
  with undo and redo
- Free-space, perfect and real ground
- Results: feed impedance, SWR sweep, Smith chart, polar cuts, 3D pattern and current
  distribution, each solved on two meshes with a convergence check
- Power budget: coax library, transformer loss, L/pi/T tuners, coils and traps with Q, wire and
  ground loss
- Optimiser for resonance, SWR, gain and front-to-back, with A/B comparison
- NEC deck import and export
- Prebuilt Linux x86_64 and macOS Apple Silicon archives with the engine bundled
