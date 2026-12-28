# wirecraft

[![CI](https://github.com/codyllord/wirecraft/actions/workflows/ci.yml/badge.svg)](https://github.com/codyllord/wirecraft/actions/workflows/ci.yml)

Design wire antennas for ham radio, see their radiation patterns, and account for every lost watt
between the transmitter and the far field.

wirecraft is a desktop app (and a command line tool) built on the NEC-2 method-of-moments
engine. Start from a template (dipole, vertical, end-fed half-wave, Yagi) or draw your own
wires, then read off impedance, SWR across the band, gain, polar cuts and a 3D pattern. A power
budget follows the power through coax, transformer, tuner, traps and ground loss, so "how much
actually gets radiated?" has a number.

![A 3-element 20 m Yagi: 3D pattern, polar cuts, SWR sweep and power budget](docs/images/main.png)

Features:
- Templates with live recompute as you drag dimensions; a free wire editor with undo
- SWR sweep, Smith chart, polar plots, 3D pattern surface and current distribution
- Real, perfect or free-space ground
- Coax library, baluns/ununs, L/pi/T tuner networks, loading coils and traps with Q
- Optimiser for resonance, SWR, gain, front-to-back or gain at chosen takeoff angles, with an
  A/B overlay
- NEC deck (`.nec`) import and export
- Every result solved twice on two meshes, flagged when it has not converged

Status: early, but working. Developed on Linux; CI also builds and tests on macOS.

<p>
<img src="docs/images/pattern-3d.png" alt="Large 3D pattern view of the Yagi" width="49%">
<img src="docs/images/efhw-budget.png" alt="A 40 m end-fed half wave with 15 m of RG-8X and a 49:1 unun: where the 100 W goes, flagged where the end-fed impedance has not converged" width="49%">
</p>

## Download

Prebuilt builds with the NEC engine included are on the
[releases page](https://github.com/codyllord/wirecraft/releases). No Rust or build tools needed.

- **Linux (x86_64):** `tar xzf wirecraft-*-linux-x86_64.tar.gz`, then `./wirecraft-gui` in the
  unpacked folder. Needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 and later)
  and an X11 or Wayland desktop with OpenGL.
- **macOS (Apple Silicon, macOS 11 or later):** unzip and move `wirecraft.app` wherever you
  like. It is not signed by Apple, so open it the first time with right-click → Open → Open, or
  run `xattr -dr com.apple.quarantine wirecraft.app`. The command line tool is in `cli/`.
- **Intel Macs, Windows, other Linux CPUs:** build from source below. Windows is untested.

Each archive has the example projects. From the unpacked folder (`cli/` on macOS):

```sh
./wirecraft run examples/dipole-20m.toml --freq 14.1
./wirecraft --help
```

`SHA256SUMS` on the release page lists checksums (`sha256sum -c SHA256SUMS --ignore-missing`).
Changes between versions: [CHANGELOG.md](CHANGELOG.md).

## Build from source

You need a Rust toolchain (`rustup`), `git`, `cmake` and a C++ compiler.

```sh
# Debian/Ubuntu: sudo apt install cmake g++     macOS: xcode-select --install && brew install cmake
git clone https://github.com/codyllord/wirecraft && cd wirecraft
scripts/build-necpp.sh          # builds the NEC engine (necpp 2.3.5) into ~/.local/opt
cargo run --release -p wirecraft-gui -- examples/efhw-40m.toml
```

The command line tool:

```sh
cargo run --release -p wirecraft-cli -- run examples/dipole-20m.toml --freq 14.1
# also: check, sweep, deck. --engine /usr/bin/nec2c cross-checks against another engine
cargo run --release -p wirecraft-cli -- vna mysweep.s1p examples/efhw-40m.toml --at radio
# compares a NanoVNA sweep (Touchstone .s1p) with the simulation of the same range
```

`cargo test` runs the test suite (it needs the engine). The engine is looked for in this
order: `WIRECRAFT_NEC_ENGINE`, a `nec2++` beside the program (as in the release archives), then
where the build script installs it. `WIRECRAFT_NECPP_PREFIX` changes that install location
(set both together). `scripts/package-release.sh <version>` builds a release archive for the
machine it runs on.

## Use from an AI agent (MCP)

`wirecraft-mcp` serves wirecraft over the [Model Context Protocol](https://modelcontextprotocol.io)
on stdio, so an assistant can answer "what does a 40 m EFHW between trees at 20 and 30 m do?"
from engine results rather than its own arithmetic. Every number it returns says whether it
converged and lists the inputs that were assumed.

```sh
claude mcp add -s user wirecraft -- /path/to/wirecraft-mcp    # Claude Code; other clients similarly
```

`-s user` makes it available in every folder; without it, Claude Code registers the server only
for the folder the command was run from.

Tools: `list_templates`, `describe_template`, `list_presets`, `fit_to_site`, `build_design`, `load_design`,
`analyze`, `pattern`, `render_design` (a picture like the app's 3D view, PNG or SVG, with the
pattern or currents laid over), `export_design`; a `design_antenna` prompt; a `wirecraft://limits`
resource.

- **Jobs:** `plan_job` / `run_job` / `job_status` / `cancel_job` for SWR sweeps, the
  optimiser and `explore` (compare feed ends, lengths and heights at a site). Anything estimated over 5 s needs a single-use confirm token the user agreed to.
- **Proof:** every numeric result gets a receipt in a ledger (`--ledger`, default
  `~/.local/state/wirecraft/receipts.jsonl`). `verify_receipt` or `wirecraft-mcp verify LEDGER`
  replays receipts and checks the results come out byte-identical; `audit_answer` lists any
  number in a draft answer that no tool produced.
- **Parts from spec sheets:** `import_sheet` (PDF text via `pdftotext` from poppler-utils),
  `propose_component` (every number with its page and a verbatim quote, checked by the
  server), `save_component`, `list_components`, `get_component`. Coax and transformers are
  supported; `build_design` uses them by name and project files carry copies.

`wirecraft-mcp` is in the release archives beside `nec2++`. Spec sheets need `pdftotext`
(`sudo apt install poppler-utils`, `brew install poppler`); everything else works without it.
Design and plan: [docs/mcp.md](docs/mcp.md).

### Running it as a server for other machines

`--http` serves the same tools as streamable HTTP, for clients on other machines (Claude
Code, or any MCP client that speaks HTTP) and so several people share one design store,
ledger and parts library:

```sh
openssl rand -hex 32 > ~/.config/wirecraft-mcp.token && chmod 600 ~/.config/wirecraft-mcp.token
./wirecraft-mcp --http 0.0.0.0:8770 --token-file ~/.config/wirecraft-mcp.token \
    --allow-host myserver.lan
curl http://myserver.lan:8770/healthz        # ok
# on each client:
claude mcp add -s user --transport http wirecraft http://myserver.lan:8770/mcp \
    --header "Authorization: Bearer $(cat wirecraft-mcp.token)"
```

Clients need the token; requests must name the server by a known host (`--allow-host` for
each name clients use). Over HTTP the tools never touch the server's files unless `--files`
is given, and `import_sheet` fetches only from public addresses. It is plain HTTP: keep it
on your LAN or VPN, or put a TLS reverse proxy in front. claude.ai's web and mobile
connectors need public HTTPS with OAuth, which this does not do.

As a systemd service (ledger and library in `/var/lib/wirecraft-mcp`):

```ini
[Unit]
Description=wirecraft MCP server
After=network-online.target
Wants=network-online.target

[Service]
User=wirecraft
ExecStart=/opt/wirecraft/wirecraft-mcp --http 0.0.0.0:8770 \
    --token-file /etc/wirecraft-mcp.token --allow-host myserver.lan \
    --ledger /var/lib/wirecraft-mcp/receipts.jsonl --library /var/lib/wirecraft-mcp/library
StateDirectory=wirecraft-mcp
Restart=always
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
NoNewPrivileges=yes

[Install]
WantedBy=multi-user.target
```

The token file must be readable by the service user (`chown wirecraft /etc/wirecraft-mcp.token`,
mode 600). Check a ledger with `wirecraft-mcp verify /var/lib/wirecraft-mcp/receipts.jsonl`.

## Layout

| crate | job |
|---|---|
| `crates/model` | antenna description, project files, meshing, geometry rules |
| `crates/nec` | deck writer, engine subprocess, listing parser, convergence and average-gain checks |
| `crates/rf` | coax, transmission line math, power budget, tuners |
| `crates/opt` | optimiser |
| `crates/cli` | the `wirecraft` command |
| `crates/gui` | the `wirecraft-gui` desktop app |
| `crates/mcp` | the `wirecraft-mcp` server for AI agents |
| `crates/view` | what the 3D view shows (shared by the app and the server's pictures) |

Example projects are in `examples/`. Plan: [docs/plan.md](docs/plan.md). Engine validation
notes: [docs/phase0.md](docs/phase0.md).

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

## Known limitations

- **End-fed antennas:** feed impedance does not converge as the wire is meshed finer, so
  impedance and SWR for end-feds are shown with a warning. Pattern and efficiency are stable.
  A measured impedance (`[measured]`, or the checkbox in the app) replaces the simulated one.
- **Closing the app mid-solve** can leave a `nec2++` process and its temporary folder behind.
- **NEC-2 limits apply:** thin wires only, no surface patches in decks, ground modelled as a
  plane (no buried radials).
- The optimiser finds a nearby improvement, not a global best.

Bugs and ideas: [GitHub issues](https://github.com/codyllord/wirecraft/issues). Please include
`wirecraft --version` and the project file.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your
option. The NEC engine (necpp) is GPL and is run as a separate program; it is not part of this
repository.
