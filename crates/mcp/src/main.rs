//! wirecraft-mcp: wirecraft as a Model Context Protocol server, on stdio or streamable
//! HTTP, so an agent can design and analyse antennas from engine results instead of doing
//! the physics itself. Logs go to stderr; on stdio, stdout carries the protocol.

mod design;
mod http;
mod render;
mod server;
mod text;
mod viewer;

use rmcp::ServiceExt;
use std::process::ExitCode;

const USAGE: &str = "\
usage: wirecraft-mcp [--engine PATH]
       wirecraft-mcp --http ADDR [--token-file PATH] [--allow-host NAME]... [--files]

Serves wirecraft over MCP on stdin/stdout. Register it with an MCP client, e.g.
  claude mcp add wirecraft -- /path/to/wirecraft-mcp

With --http, serves streamable HTTP at http://ADDR/mcp instead (e.g. --http
127.0.0.1:8770). Clients send `Authorization: Bearer <token>`, the token read from
--token-file or $WIRECRAFT_MCP_TOKEN (at least 24 characters, e.g. `openssl rand -hex
32`); it may be left out only on a loopback address. Requests must name this server by
a known host: loopback names, the address bound, this machine's name, or any
--allow-host (e.g. the name a reverse proxy forwards). Over HTTP the tools do not read
or write files on this machine unless --files is given. GET /healthz needs no token.

The NEC engine is found as for `wirecraft`: --engine, $WIRECRAFT_NEC_ENGINE, nec2++ beside
this program, or the pinned necpp build.";

#[tokio::main]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut engine = None;
    let (mut http, mut token_file, mut hosts, mut files) = (None, None, Vec::new(), false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--engine" => engine = args.next().map(Into::into),
            "--http" => http = args.next(),
            "--token-file" => token_file = args.next().map(std::path::PathBuf::from),
            "--allow-host" => hosts.extend(args.next()),
            "--files" => files = true,
            "--version" | "-V" => {
                println!("wirecraft-mcp {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("wirecraft-mcp: unknown argument {other:?}\n\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let engine = engine.unwrap_or_else(nec::default_engine);
    if !engine.is_file() {
        eprintln!(
            "wirecraft-mcp: no NEC engine at {} (see --help)",
            engine.display()
        );
        return ExitCode::FAILURE;
    }
    if let Some(addr) = http {
        return match serve_http(engine, &addr, token_file, hosts, files).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("wirecraft-mcp: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if token_file.is_some() || !hosts.is_empty() || files {
        eprintln!("wirecraft-mcp: --token-file, --allow-host and --files go with --http");
        return ExitCode::from(2);
    }
    let service = match server::Wirecraft::new(engine, true)
        .serve(rmcp::transport::stdio())
        .await
    {
        Ok(s) => s,
        Err(e) => {
            eprintln!("wirecraft-mcp: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = service.waiting().await {
        eprintln!("wirecraft-mcp: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn serve_http(
    engine: std::path::PathBuf,
    addr: &str,
    token_file: Option<std::path::PathBuf>,
    hosts: Vec<String>,
    files: bool,
) -> Result<(), String> {
    let addr = addr.parse().map_err(|_| {
        format!("--http wants an address and port such as 127.0.0.1:8770, not {addr:?}")
    })?;
    let token = match (token_file, std::env::var("WIRECRAFT_MCP_TOKEN")) {
        (Some(path), _) => Some(http::read_token(&path)?),
        (None, Ok(t)) if !t.trim().is_empty() => Some(http::check_token(t.trim().to_string())?),
        _ => None,
    };
    let options = http::HttpOptions {
        addr,
        token,
        hosts,
        files,
    };
    http::serve(engine, options).await
}
