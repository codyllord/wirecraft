# Changelog

## Unreleased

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
