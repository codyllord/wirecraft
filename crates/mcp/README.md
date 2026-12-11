# wirecraft-mcp: wirecraft for agents (MCP)

Runs on: started by an MCP client (Claude Code, Claude Desktop) over stdio, or as a
streamable HTTP server with `--http ADDR`.
Deploy: none; ships in the release archive beside `wirecraft`.
Config & secrets: none on stdio. Over HTTP a bearer token from `--token-file` or
`WIRECRAFT_MCP_TOKEN` (24+ characters), required unless bound to loopback. Engine as for `wirecraft`: `--engine`, `WIRECRAFT_NEC_ENGINE`, `nec2++`
beside the binary, or the pinned necpp build.
Operate: `claude mcp add -s user wirecraft -- /path/to/wirecraft-mcp`, or over HTTP
`wirecraft-mcp --http 0.0.0.0:8770 --token-file ~/.secrets/wirecraft_mcp_token --allow-host
NAME` and `claude mcp add -s user --transport http wirecraft http://NAME:8770/mcp --header
"Authorization: Bearer <token>"`. Over HTTP all sessions share one design store and file
paths are refused unless `--files`. `GET /healthz` needs no token. Designs live in memory,
the newest 200, until the process ends. `render_design` returns PNG pictures (SVG on request); `view_design` opens an interactive
3D view in clients with MCP Apps. Design and roadmap:
`docs/mcp.md`.
