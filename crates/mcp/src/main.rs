//! wirecraft-mcp: wirecraft as a Model Context Protocol server on stdio, so an agent can
//! design and analyse antennas from engine results instead of doing the physics itself.
//! Logs go to stderr; stdout carries the protocol.

mod design;
mod render;
mod server;
mod text;
mod viewer;

use rmcp::ServiceExt;
use std::process::ExitCode;

const USAGE: &str = "\
usage: wirecraft-mcp [--engine PATH]

Serves wirecraft over MCP on stdin/stdout. Register it with an MCP client, e.g.
  claude mcp add wirecraft -- /path/to/wirecraft-mcp
The NEC engine is found as for `wirecraft`: --engine, $WIRECRAFT_NEC_ENGINE, nec2++ beside
this program, or the pinned necpp build.";

#[tokio::main]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut engine = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--engine" => engine = args.next().map(Into::into),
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
    let service = match server::Wirecraft::new(engine)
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
