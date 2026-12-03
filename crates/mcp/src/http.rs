//! MCP over streamable HTTP, beside stdio: for clients that cannot start a program on this
//! machine. One endpoint, `/mcp`, behind a bearer token; `/healthz` answers without one.
//!
//! Every session shares one design store (see `Wirecraft::designs`), because clients on the
//! 2026-07-28 protocol send stateless requests with no session to hang designs on. The token
//! is the only access control, so whoever holds it sees every design.

use crate::server::Wirecraft;
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub struct HttpOptions {
    pub addr: SocketAddr,
    /// Bearer token clients must send; `None` only on a loopback address.
    pub token: Option<String>,
    /// Host names (or host:port) clients reach this server by, besides loopback.
    pub hosts: Vec<String>,
    pub files: bool,
}

/// Shortest token accepted: a guessable one is no lock at all.
pub const MIN_TOKEN: usize = 24;

pub fn read_token(path: &std::path::Path) -> Result<String, String> {
    let token = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read token file {}: {e}", path.display()))?
        .trim()
        .to_string();
    check_token(token)
}

pub fn check_token(token: String) -> Result<String, String> {
    if token.len() < MIN_TOKEN || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!(
            "the token must be at least {MIN_TOKEN} characters with no spaces \
             (e.g. `openssl rand -hex 32`)"
        ));
    }
    Ok(token)
}

/// Compares in time independent of where the strings first differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

async fn require_token(
    State(token): State<Arc<Option<String>>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(want) = token.as_deref() else {
        return next.run(request).await;
    };
    let given = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    match given {
        Some(g) if same(g.as_bytes(), want.as_bytes()) => next.run(request).await,
        _ => (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            "wirecraft-mcp: missing or wrong bearer token\n",
        )
            .into_response(),
    }
}

fn host_name() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
}

/// Loopback names, plus the address bound and this machine's name when it is reachable
/// from elsewhere, plus whatever the user named.
fn allowed_hosts(o: &HttpOptions) -> Vec<String> {
    let mut hosts: Vec<String> = ["localhost", "127.0.0.1", "::1"].map(String::from).into();
    if !o.addr.ip().is_loopback() {
        if !o.addr.ip().is_unspecified() {
            hosts.push(o.addr.ip().to_string());
        }
        hosts.extend(host_name());
    }
    hosts.extend(o.hosts.iter().cloned());
    hosts.dedup();
    hosts
}

async fn stopped(cancel: CancellationToken) {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = ctrl_c.await;
    eprintln!("wirecraft-mcp: stopping");
    cancel.cancel();
}

pub async fn serve(engine: PathBuf, o: HttpOptions) -> Result<(), String> {
    if o.token.is_none() && !o.addr.ip().is_loopback() {
        return Err(format!(
            "{} is reachable from other machines: give --token-file (or \
             WIRECRAFT_MCP_TOKEN), or bind 127.0.0.1",
            o.addr
        ));
    }
    let hosts = allowed_hosts(&o);
    let cancel = CancellationToken::new();
    let config = StreamableHttpServerConfig::default()
        .with_allowed_hosts(hosts.clone())
        .with_cancellation_token(cancel.child_token());
    let base = Wirecraft::new(engine, o.files);
    let mcp = StreamableHttpService::new(
        move || Ok(base.clone()),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let app = Router::new()
        .nest_service("/mcp", mcp)
        .layer(middleware::from_fn_with_state(
            Arc::new(o.token.clone()),
            require_token,
        ))
        .route("/healthz", get(|| async { "ok\n" }));
    let listener = tokio::net::TcpListener::bind(o.addr)
        .await
        .map_err(|e| format!("cannot listen on {}: {e}", o.addr))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    eprintln!(
        "wirecraft-mcp: serving http://{bound}/mcp (token {}, files {}, hosts {})",
        if o.token.is_some() { "required" } else { "off" },
        if o.files { "on" } else { "off" },
        hosts.join(" ")
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(stopped(cancel))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_compare_whole_and_must_be_long() {
        assert!(same(b"abc", b"abc") && !same(b"abc", b"abd") && !same(b"abc", b"abcd"));
        assert!(check_token("short".into()).is_err());
        assert!(check_token("a".repeat(MIN_TOKEN - 1)).is_err());
        assert!(check_token(format!("{} x", "a".repeat(MIN_TOKEN))).is_err());
        assert!(check_token("a".repeat(MIN_TOKEN)).is_ok());
    }

    #[test]
    fn reachable_addresses_add_their_own_host_names() {
        let o = |addr: &str| HttpOptions {
            addr: addr.parse().unwrap(),
            token: None,
            hosts: vec!["wirecraft.example".into()],
            files: false,
        };
        let local = allowed_hosts(&o("127.0.0.1:8770"));
        assert_eq!(
            local,
            ["localhost", "127.0.0.1", "::1", "wirecraft.example"]
        );
        assert!(allowed_hosts(&o("192.168.1.5:8770")).contains(&"192.168.1.5".to_string()));
        assert!(!allowed_hosts(&o("0.0.0.0:8770")).contains(&"0.0.0.0".to_string()));
    }
}
