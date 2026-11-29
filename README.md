# antenna-studio: design ham antennas, view their patterns, account for every lost watt

Runs on: a Linux desktop, by hand. No service, cron or port. Status: phase 2 (first desktop app, plus the command line).
Deploy: none; `cargo run` from this checkout.
Config & secrets: no secrets. `ANTENNA_NEC_ENGINE` overrides the engine path,
`ANTENNA_NECPP_PREFIX` the install prefix used by the build script (set both together).
Operate:
- One-time setup: `sudo apt install cmake g++`, then `scripts/build-necpp.sh`
- Check: `cargo test` (needs the engine)
- App: `cargo run --release -p gui` (optionally `-- examples/efhw-40m.toml`). Needs a desktop.
- Command line: `cargo run -p cli -- run examples/dipole-20m.toml --freq 14.1`
  (also `check`, `sweep`, `deck`; `--engine /usr/bin/nec2c` to cross-check)

Layout: `crates/model` (antenna, project files, mesh, geometry rules), `crates/nec` (deck,
engine subprocess, parser, convergence and average gain checks), `crates/cli` (the `antenna`
command), `crates/gui` (the `antenna-studio` app). Example project files are in `examples/`.
Plan: [docs/plan.md](docs/plan.md). Findings: [docs/phase0.md](docs/phase0.md).

## Project files

TOML, metres, z is height. `[ground]` (`free`, `perfect` or `real`), one or more `[[wire]]`
(name, start, end, diameter_mm, optional segments), one `[feed]` (wire, `at` 0..1, z0_ohm,
impedance_ratio) and optional `[[load]]` series R-L-C (wire, `at`, r_ohm, l_uh, c_pf).
Wires connect only where their ends coincide.

## Reading the output

`run` solves twice, the second time on a mesh about twice as fine, and prints the finer
result. `NOT CONVERGED` means the number moved too much between the two: impedance over 5%,
gain over 0.2 dB or efficiency over 2 points. End-fed antennas fail on impedance.

## The app

Pick a template, set the frequency, edit dimensions (drag a value or double-click to type).
Results recompute as you change things. Template sizes are starting points near resonance,
not optimised designs. A project opened from a file is shown and solved but not editable.
Save never overwrites an existing file. Pattern cuts go through the strongest direction.
The 3D view turns by dragging, zooms on the antenna with the wheel, pans with a right-drag, and its lower edge can be dragged; "Close up" frames the wires alone. A Yagi's
boom is drawn for orientation only; it is not part of the simulation.
