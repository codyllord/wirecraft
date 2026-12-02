# Plan (agreed 2026-11-28)

A desktop app for designing ham antennas. Rust, egui. Engine: necpp's `nec2++`, run as a
subprocess (its C API returns only impedance and gain, not currents or power budget).

| crate | job |
|---|---|
| `model` | wires, sources, loads, ground, units, project file (TOML) |
| `nec` | deck writer, runner, listing parser, sweeps |
| `rf` | SWR, matching, coax and transformer losses, efficiency |
| `gui` | editor, 3D view, plots |
| `cli` | headless runs |

Crates are split out when they are needed.

Phase 3 (done): 3a coax, transformer, budget and measured impedance; 3b tuner networks, coil
and trap editing and a Smith chart. Matching networks at the antenna feed are not covered. The GUI uses egui's painter; phase 4 also uses the painter (wgpu was not needed).

Efficiency is a loss budget: tuner/match, feedline (with SWR), balun/unun, coil and trap Q,
wire conductor, ground. NEC covers coil and wire loss; ground loss comes from integrating the
far field; the rest is our own math.

| phase | delivers | size |
|---|---|---|
| 0 spike | dipole and 40 m EFHW through the engine, checked against theory | S (done) |
| 1 engine | `model`, `nec`, `cli`, golden tests, geometry validation | M (done) |
| 2 first app | templates (dipole, vertical, EFHW, Yagi), form, wire preview, polar plots, SWR sweep | M (done) |
| 3 efficiency | loss waterfall, coax library, transformers, coils, match calculator, Smith chart | M |
| 4 3D (done) | pattern surface, current distribution, ground | M |
| 5 editor | freeform wires, undo, `.nec` import/export | L (done) |
| 6 optimizer | trim to resonance, parameter search, A/B overlay | M (done) |
| 7 real world | NanoVNA import, PSKReporter spots over the pattern, takeoff angle vs distance | M |

Real-world test cases: the 40 m EFHW and the A148-10S Yagi.
