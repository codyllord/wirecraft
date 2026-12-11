Prebuilt wirecraft with the nec2++ engine included. Download, unpack, run. No Rust or build
tools needed.

**Linux (x86_64):** `tar xzf wirecraft-*-linux-x86_64.tar.gz`, then run `./wirecraft-gui` from
the unpacked folder, or `./wirecraft --help` for the command line. Needs glibc 2.35 or newer
(Ubuntu 22.04, Debian 12, Fedora 36 and later) and an X11 or Wayland desktop.

**macOS (Apple Silicon):** unzip and drag `wirecraft.app` wherever you like. The app is not
signed by Apple, so the first launch needs right-click → Open → Open (or run
`xattr -dr com.apple.quarantine wirecraft.app`). The command line tool is in `cli/`.

`wirecraft-mcp` (beside the others; `cli/` on macOS) serves wirecraft to AI agents over MCP:
`claude mcp add -s user wirecraft -- /path/to/wirecraft-mcp`. Importing spec sheets also needs
`pdftotext` (`apt install poppler-utils` / `brew install poppler`).

The `nec2++` engine is necpp 2.3.5 (GPL-2.0-or-later), a separate program run by wirecraft.
Its exact source is attached here as `necpp-2.3.5-source.tar.gz`; see `THIRD-PARTY.md`.
`SHA256SUMS` lists checksums for every file.

Changes in this version: see CHANGELOG.md.
