# gui: the `antenna-studio` desktop app

Runs on: a Linux desktop (X11 or Wayland), by hand.
Deploy: none.
Config & secrets: none. Optional argument: a project file. `ANTENNA_NEC_ENGINE` or the pinned necpp.
Operate: `cargo run --release -p gui -- examples/efhw-40m.toml`; `cargo test -p gui`.
