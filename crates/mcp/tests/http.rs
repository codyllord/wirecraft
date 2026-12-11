//! The server over streamable HTTP: token, host check, a design shared between sessions,
//! and no file access. Plain HTTP/1.0 over a socket, so no client library is needed.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

const TOKEN: &str = "test-token-0123456789abcdef";

struct Server {
    child: Child,
    addr: String,
}

impl Server {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_wirecraft-mcp"))
            .args(["--http", "127.0.0.1:0", "--no-ledger", "--no-library"])
            .env("WIRECRAFT_MCP_TOKEN", TOKEN)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let addr = line
            .split("http://")
            .nth(1)
            .and_then(|r| r.split('/').next())
            .unwrap_or_else(|| panic!("no address in {line:?}"))
            .to_string();
        Server { child, addr }
    }

    /// Status, headers and body of one POST to /mcp.
    fn post(&self, headers: &[(&str, &str)], body: &Value) -> (u16, String, String) {
        let body = body.to_string();
        let mut s = TcpStream::connect(&self.addr).unwrap();
        let mut req = format!(
            "POST /mcp HTTP/1.0\r\nHost: {}\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nContent-Length: {}\r\n",
            self.addr,
            body.len()
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        req.push_str(&body);
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, head.to_string(), body.to_string())
    }

    fn session(&self) -> String {
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}}});
        let auth = format!("Bearer {TOKEN}");
        let (status, head, _) = self.post(&[("Authorization", &auth)], &init);
        assert_eq!(status, 200, "{head}");
        let id = head
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case("mcp-session-id")
                    .then(|| v.trim().to_string())
            })
            .expect("session id");
        let done = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        self.post(&[("Authorization", &auth), ("Mcp-Session-Id", &id)], &done);
        id
    }

    fn tool(&self, session: &str, name: &str, args: Value) -> Value {
        let auth = format!("Bearer {TOKEN}");
        let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": name, "arguments": args}});
        let (_, _, body) = self.post(
            &[
                ("Authorization", &auth),
                ("Mcp-Session-Id", session),
                ("MCP-Protocol-Version", "2025-06-18"),
            ],
            &call,
        );
        let data = body
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .find(|d| d.starts_with('{'))
            .unwrap_or_else(|| panic!("no reply in {body:?}"));
        serde_json::from_str::<Value>(data).unwrap()["result"].clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn http_needs_the_token_and_a_known_host() {
    let s = Server::start();
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    assert_eq!(s.post(&[], &ping).0, 401);
    assert_eq!(s.post(&[("Authorization", "Bearer wrong")], &ping).0, 401);
    let mut stream = TcpStream::connect(&s.addr).unwrap();
    stream
        .write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).unwrap();
    assert!(
        out.starts_with("HTTP/1.0 200") && out.ends_with("ok\n"),
        "{out}"
    );

    // a page on another site that rebinds its name to us still names its own host
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "1"}}});
    let body = init.to_string();
    let mut stream = TcpStream::connect(&s.addr).unwrap();
    write!(
        stream,
        "POST /mcp HTTP/1.0\r\nHost: evil.example\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.0 403"), "{out}");
}

#[test]
fn http_sessions_share_designs_and_touch_no_files() {
    let s = Server::start();
    let (a, b) = (s.session(), s.session());
    assert_ne!(a, b);
    let built = s.tool(
        &a,
        "build_design",
        json!({"kind": "dipole", "freq_mhz": 14.1}),
    );
    let id = built["structuredContent"]["design_id"].as_str().unwrap();
    let exported = s.tool(
        &b,
        "export_design",
        json!({"design_id": id, "format": "toml"}),
    );
    assert!(exported["structuredContent"]["text"]
        .as_str()
        .unwrap()
        .contains("[[wire]]"));
    for (tool, args) in [
        ("load_design", json!({"path": "/etc/hostname"})),
        (
            "export_design",
            json!({"design_id": id, "format": "toml", "path": "/tmp/x.toml"}),
        ),
        (
            "render_design",
            json!({"design_id": id, "save_to": "/tmp/x.png"}),
        ),
    ] {
        let r = s.tool(&b, tool, args);
        assert_eq!(r["isError"], true, "{tool}: {r}");
        assert!(r["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("does not read or write files"));
    }
}
