//! wirecraft-mcp: wirecraft as a Model Context Protocol server, on stdio or streamable
//! HTTP, so an agent can design and analyse antennas from engine results instead of doing
//! the physics itself. Logs go to stderr; on stdio, stdout carries the protocol.

mod components;
mod design;
mod http;
mod jobs;
mod proof;
mod render;
mod replay;
mod server;
mod text;
mod viewer;

use rmcp::ServiceExt;
use std::process::ExitCode;

const USAGE: &str = "\
usage: wirecraft-mcp [--engine PATH] [--ledger PATH | --no-ledger] [--library DIR | --no-library]
       wirecraft-mcp --http ADDR [--token-file PATH] [--allow-host NAME]... [--files] [ledger/library]
       wirecraft-mcp verify LEDGER [RECEIPT]... [--engine PATH] [--library DIR]

Serves wirecraft over MCP on stdin/stdout. Register it with an MCP client, e.g.
  claude mcp add wirecraft -- /path/to/wirecraft-mcp

With --http, serves streamable HTTP at http://ADDR/mcp instead (e.g. --http
127.0.0.1:8770). Clients send `Authorization: Bearer <token>`, the token read from
--token-file or $WIRECRAFT_MCP_TOKEN (at least 24 characters, e.g. `openssl rand -hex
32`); it may be left out only on a loopback address. Requests must name this server by
a known host: loopback names, the address bound, this machine's name, or any
--allow-host (e.g. the name a reverse proxy forwards). Over HTTP the tools do not read
or write files on this machine unless --files is given. GET /healthz needs no token.

Every result with numbers in it gets a receipt, appended to the ledger (JSON lines):
--ledger PATH, else $XDG_STATE_HOME/wirecraft/receipts.jsonl (~/.local/state/...).
--no-ledger keeps receipts in memory only. `verify` replays receipts from a ledger,
all of them or those named, and reports which reproduce byte for byte.

Coax and transformers imported from manufacturer sheets live in the component library:
--library DIR, else $XDG_DATA_HOME/wirecraft/library (~/.local/share/...). Sheet text is
pulled out with pdftotext (poppler-utils), or $WIRECRAFT_PDFTOTEXT.

The NEC engine is found as for `wirecraft`: --engine, $WIRECRAFT_NEC_ENGINE, nec2++ beside
this program, or the pinned necpp build.";

#[tokio::main]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("verify") {
        args.next();
        return verify(args.collect());
    }
    let mut engine = None;
    let (mut ledger_path, mut no_ledger) = (None, false);
    let (mut library_dir, mut no_library) = (None, false);
    let (mut http, mut token_file, mut hosts, mut files) = (None, None, Vec::new(), false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--engine" => engine = args.next().map(Into::into),
            "--http" => http = args.next(),
            "--token-file" => token_file = args.next().map(std::path::PathBuf::from),
            "--allow-host" => hosts.extend(args.next()),
            "--files" => files = true,
            "--ledger" => ledger_path = args.next().map(std::path::PathBuf::from),
            "--no-ledger" => no_ledger = true,
            "--library" => library_dir = args.next().map(std::path::PathBuf::from),
            "--no-library" => no_library = true,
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
    let ledger = match open_ledger(&engine, ledger_path, no_ledger) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("wirecraft-mcp: {e}");
            return ExitCode::FAILURE;
        }
    };
    let library = match (library_dir, no_library) {
        (Some(_), true) => {
            eprintln!("wirecraft-mcp: --library and --no-library together");
            return ExitCode::from(2);
        }
        (_, true) => None,
        (Some(dir), false) => Some(components::Library::new(dir)),
        (None, false) => default_library().map(components::Library::new),
    };
    if let Some(addr) = http {
        let server = server::Wirecraft::new(engine, files, ledger, library);
        return match serve_http(server, &addr, token_file, hosts, files).await {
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
    let service = match server::Wirecraft::new(engine, true, ledger, library)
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

/// An XDG base directory, or its default under $HOME.
fn default_dir(var: &str, under_home: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(var)
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(under_home)))
}

fn default_ledger() -> Option<std::path::PathBuf> {
    Some(
        default_dir("XDG_STATE_HOME", ".local/state")?
            .join("wirecraft")
            .join("receipts.jsonl"),
    )
}

fn default_library() -> Option<std::path::PathBuf> {
    Some(
        default_dir("XDG_DATA_HOME", ".local/share")?
            .join("wirecraft")
            .join("library"),
    )
}

fn open_ledger(
    engine: &std::path::Path,
    path: Option<std::path::PathBuf>,
    off: bool,
) -> Result<proof::Ledger, String> {
    if off && path.is_some() {
        return Err("--ledger and --no-ledger together".into());
    }
    // without a readable engine, receipts just do not name one; engine tools report their own errors
    let engine_id = proof::EngineId::of(engine)
        .map_err(|e| eprintln!("wirecraft-mcp: {e}; receipts will not name the engine"))
        .ok();
    let path = if off {
        None
    } else {
        Some(
            path.or_else(default_ledger)
                .ok_or("no place for the receipt ledger: give --ledger PATH (or --no-ledger)")?,
        )
    };
    proof::Ledger::open(path, engine_id)
        .map_err(|e| format!("{e} (or run with --ledger PATH / --no-ledger)"))
}

/// `wirecraft-mcp verify LEDGER [RECEIPT]... [--engine PATH]`
fn verify(args: Vec<String>) -> ExitCode {
    let mut engine = None;
    let mut library = None;
    let mut rest = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--engine" {
            engine = it.next().map(std::path::PathBuf::from);
        } else if a == "--library" {
            library = it.next().map(std::path::PathBuf::from);
        } else {
            rest.push(a);
        }
    }
    let Some((ledger, ids)) = rest.split_first() else {
        eprintln!(
            "usage: wirecraft-mcp verify LEDGER [RECEIPT]... [--engine PATH] [--library DIR]"
        );
        return ExitCode::from(2);
    };
    let engine = engine.unwrap_or_else(nec::default_engine);
    let library = library
        .or_else(default_library)
        .map(components::Library::new);
    let run = || -> Result<bool, String> {
        let engine_id = proof::EngineId::of(&engine)?;
        let receipts = proof::read_ledger(std::path::Path::new(ledger))?;
        let picked: Vec<&proof::Receipt> = receipts
            .iter()
            .filter(|r| ids.is_empty() || ids.contains(&r.id))
            .filter(|r| replay::replayable(&r.tool))
            .collect();
        if let Some(missing) = ids.iter().find(|i| !receipts.iter().any(|r| &r.id == *i)) {
            return Err(format!("no receipt {missing} in {ledger}"));
        }
        let mut all = true;
        for r in &picked {
            let v = replay::verify(&engine, library.as_ref(), Some(&engine_id), r);
            let mark = if v.reproduced { "ok  " } else { "FAIL" };
            println!("{mark} {} {}", v.receipt, v.tool);
            if v.same_engine == Some(false) {
                println!(
                    "     engine differs from the one recorded ({})",
                    engine.display()
                );
            }
            if !v.same_wirecraft {
                println!(
                    "     recorded by {}, replayed by {}",
                    r.wirecraft,
                    proof::build_id()
                );
            }
            for d in &v.differences {
                println!("     {d}");
            }
            if let Some(e) = &v.error {
                println!("     {e}");
            }
            all &= v.reproduced;
        }
        println!("{} receipts replayed", picked.len());
        Ok(all)
    };
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("wirecraft-mcp: {e}");
            ExitCode::from(2)
        }
    }
}

async fn serve_http(
    server: server::Wirecraft,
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
    http::serve(server, options).await
}
