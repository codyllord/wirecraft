# antenna-studio: design ham antennas, view their patterns, account for every lost watt

Runs on: a Linux desktop, by hand. No service, cron or port. Status: phase 1 (command line only, no GUI yet).
Deploy: none; `cargo run` from this checkout.
Config & secrets: no secrets. `ANTENNA_NEC_ENGINE` overrides the engine path,
`ANTENNA_NECPP_PREFIX` the install prefix used by the build script (set both together).
Operate:
- One-time setup: `sudo apt install cmake g++`, then `scripts/build-necpp.sh`
- Check: `cargo test` (needs the engine)
- Use: `cargo run -p cli -- run examples/dipole-20m.toml --freq 14.1`
  (also `check`, `sweep`, `deck`; `--engine /usr/bin/nec2c` to cross-check)

Layout: `crates/model` (antenna, project files, mesh, geometry rules), `crates/nec` (deck,
engine subprocess, parser, convergence and average gain checks), `crates/cli` (the `antenna`
command). Example project files are in `examples/`.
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
