# wirecraft-mcp: wirecraft for agents (MCP)

Runs on: by hand, or started by an MCP client (Claude Code, Claude Desktop) over stdio.
Deploy: none; ships in the release archive beside `wirecraft`.
Config & secrets: none. Engine as for `wirecraft`: `--engine`, `WIRECRAFT_NEC_ENGINE`, `nec2++`
beside the binary, or the pinned necpp build.
Operate: `claude mcp add wirecraft -- /path/to/wirecraft-mcp`. Designs live in memory for the
session only. `render_design` returns PNG pictures (SVG on request); `view_design` opens an interactive
3D view in clients with MCP Apps. Design and roadmap:
`docs/mcp.md`.
