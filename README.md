# antenna-studio: design ham antennas, view their patterns, account for every lost watt

Runs on: a Linux desktop, by hand. No service, cron or port. Status: phases 0-6 (desktop app with wire editor, optimiser, 3D pattern and current, power budget; command line).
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
command), `crates/rf` (coax, line math, power budget), `crates/opt` (optimiser), `crates/gui` (the `antenna-studio` app). Example project files are in `examples/`.
Plan: [docs/plan.md](docs/plan.md). Findings: [docs/phase0.md](docs/phase0.md).

## Project files

TOML, metres, z is height.

| table | contents |
|---|---|
| `[ground]` | `type` = `free`, `perfect` or `real` (with permittivity, conductivity_s_m) |
| `[[wire]]` | name, start, end, diameter_mm, optional segments |
| `[feed]` | wire, `at` 0..1, z0_ohm, impedance_ratio, transformer_loss_db |
| `[[load]]` | wire, `at`, r_ohm, l_uh, c_pf; `parallel = true` for a trap; `q` gives the coil a Q |
| `[feedline]` | cable, length_m |
| `[tuner]` | kind = `l`, `pi` or `t`; inductor_q, capacitor_q, network_q |
| `[measured]` | r_ohm, x_ohm, freq_mhz, at = `radio` or `antenna` |

Wires connect only where their ends coincide.

## Reading the output

`run` solves twice, the second time on a mesh about twice as fine, and prints the finer
result. `NOT CONVERGED` means the number moved too much between the two: impedance over 5%,
gain over 0.2 dB or efficiency over 2 points. End-fed antennas fail on impedance.

## The app

Pick a template, set the frequency, edit dimensions (drag a value or double-click to type).
Results recompute as you change things. Template sizes are starting points near resonance,
not optimised designs. Save never overwrites an existing file. Pattern cuts go through the strongest direction.
The 3D view turns by dragging, zooms on the antenna with the wheel, pans with a right-drag, and its lower edge can be dragged; "Close up" frames the wires alone. A Yagi's
boom is drawn for orientation only; it is not part of the simulation.

**Pattern** shows the far field as a surface: distance from its centre and colour both mean gain,
over the same 30 dB range as the polar plots; its size has no meaning in metres. **Current** draws
the current along each wire, with the curve crossing to the other side where the phase reverses
along that wire (phase between different wires is not shown).
**Large view** gives the 3D view the whole middle of the window.

**Edit wires** turns a template into a free antenna: edit end coordinates and diameters, add,
split and delete wires, join ends, move the feed, with undo and redo (Ctrl+Z, Ctrl+Y). A project
or a deck opened from a file is editable the same way. There is no dragging in the 3D view.

**NEC decks:** Open and the command line read `.nec` files (CM, CE, GW, GS, GE, GN, LD types 0, 1
and 5, EX 0, FR, EN). Other geometry cards (GM, GX, GR, GA, GH, patches) are refused rather than
skipped; other cards are skipped with a warning. Export writes a `.nec` beside the project name;
coax, tuner and other station data do not go into a deck.

**Optimise** (templates only) changes the ticked dimensions, up to 25% either way, towards the
ticked goals: resonance, SWR, gain or front-to-back towards azimuth 0. Whatever the goals, SWR is
held to 3 (or its starting value if worse). It finds a nearby improvement, not a global best, and
nothing changes until you press Apply. **Keep for comparison** holds the current solution, drawn
grey on the polar plots and as a second SWR curve.

## The power budget

Transmitter power, less coax loss (including what standing waves add), less transformer loss,
gives the power into the antenna; the solver splits that into wire and loads, ground and far
field. Cables: RG-58, RG-8X, RG-213, LMR-240, LMR-400, from datasheet tables (`crates/rf`).

Assumptions to keep in mind:
- The transmitter delivers its full power, into the tuner if there is one.
- The tuner sits at the radio end of the coax. Its component values assume ideal parts; its loss
  and leftover SWR use the Q figures given (defaults: inductor 100, capacitor 1000, network 3,
  all guesses).
- The transformer is an ideal ratio plus a fixed loss; 1 dB is assumed until you give one.
- A measured impedance replaces the simulated one, only within 0.5% of its frequency.
- The coax does not radiate: no common-mode current.
