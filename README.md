# antenna-studio: design ham antennas, view their patterns, account for every lost watt

Runs on: a Linux desktop, by hand. No service, cron or port. Status: phase 0 (no GUI yet).
Deploy: none; `cargo run` from this checkout.
Config & secrets: no secrets. `ANTENNA_NEC_ENGINE` overrides the engine path,
`ANTENNA_NECPP_PREFIX` the install prefix used by the build script (set both together).
Operate:
- One-time setup: `sudo apt install cmake g++`, then `scripts/build-necpp.sh`
- Check: `cargo test` (needs the engine)
- Spike: `cargo run --release --example phase0` (pass `/usr/bin/nec2c` to cross-check)

Layout: `crates/nec` writes NEC-2 decks, runs the engine as a subprocess and parses its listing.
Plan: [docs/plan.md](docs/plan.md). Findings: [docs/phase0.md](docs/phase0.md).
