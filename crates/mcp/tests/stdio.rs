//! The server as a client sees it: JSON-RPC lines over the binary's stdin and stdout.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: u64,
}

impl Session {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_wirecraft-mcp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start wirecraft-mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut s = Session {
            child,
            stdin,
            stdout,
            next: 0,
        };
        let init = s.call(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }),
        );
        assert_eq!(init["serverInfo"]["name"], "wirecraft");
        assert!(init["instructions"]
            .as_str()
            .unwrap()
            .contains("Do no antenna physics"));
        s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        s
    }

    fn send(&mut self, v: Value) {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
    }

    /// The result of a request; panics on a protocol error.
    fn call(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            assert!(
                self.stdout.read_line(&mut line).unwrap() > 0,
                "server closed"
            );
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == id {
                assert!(v.get("error").is_none(), "{method}: {v}");
                return v["result"].clone();
            }
        }
    }

    /// A tool's structured result, or its error text.
    fn tool(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let r = self.call("tools/call", json!({"name": name, "arguments": args}));
        if r["isError"] == true {
            return Err(r["content"][0]["text"].as_str().unwrap_or("").to_string());
        }
        Ok(r["structuredContent"].clone())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn lists_tools_prompt_and_limits() {
    let mut s = Session::start();
    let tools = s.call("tools/list", json!({}));
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for want in [
        "list_templates",
        "describe_template",
        "list_presets",
        "build_design",
        "load_design",
        "analyze",
        "pattern",
        "export_design",
        "render_design",
    ] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    let prompt = s.call(
        "prompts/get",
        json!({"name": "design_antenna", "arguments": {"request": "a 40 m EFHW"}}),
    );
    let text = prompt["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(text.contains("a 40 m EFHW") && text.contains("ONE grouped message"));
    let limits = s.call("resources/read", json!({"uri": "wirecraft://limits"}));
    let text = limits["contents"][0]["text"].as_str().unwrap();
    assert!(text.contains("End-fed feed impedance does not converge"));
}

#[test]
fn the_two_trees_efhw_end_to_end() {
    let mut s = Session::start();
    let detail = s
        .tool(
            "describe_template",
            json!({"kind": "efhw", "freq_mhz": 7.1}),
        )
        .unwrap();
    assert!(detail["ask_user"].as_array().unwrap().len() >= 4);
    let built = s
        .tool(
            "build_design",
            json!({
                "kind": "efhw", "freq_mhz": 7.1,
                "dimensions": {"feed_height_m": 20, "far_end_height_m": 30},
                "ground": "average",
                "feedline": {"cable": "RG-8X", "length_m": 25}
            }),
        )
        .unwrap();
    let id = built["design_id"].as_str().unwrap().to_string();
    assert!(built["horizontal_span_m"].as_f64().unwrap() > 15.0);
    let out = s
        .tool(
            "analyze",
            json!({"design_id": id, "freqs_mhz": [7.1, 14.1]}),
        )
        .unwrap();
    let r = &out["results"][0];
    assert_eq!(r["feed_impedance"]["reliable"], false);
    assert_eq!(r["peak"]["reliable"], true);
    let elevation = r["peak"]["value"]["elevation_deg"].as_f64().unwrap();
    assert!((5.0..60.0).contains(&elevation), "{elevation}");
    let cut = s
        .tool(
            "pattern",
            json!({"design_id": id, "freq_mhz": 7.1, "cut": "elevation"}),
        )
        .unwrap();
    assert!(cut["points"].as_array().unwrap().len() > 30);
    let exported = s
        .tool("export_design", json!({"design_id": id, "format": "toml"}))
        .unwrap();
    assert!(exported["text"].as_str().unwrap().contains("RG-8X"));
}

#[test]
fn mistakes_come_back_as_tool_errors() {
    let mut s = Session::start();
    let e = s
        .tool("analyze", json!({"design_id": "d99", "freqs_mhz": [7.1]}))
        .unwrap_err();
    assert!(e.contains("no design"), "{e}");
    let e = s
        .tool(
            "build_design",
            json!({"kind": "efhw", "freq_mhz": 7.1, "dimensions": {"height": 3}}),
        )
        .unwrap_err();
    assert!(e.contains("unknown dimension"), "{e}");
    let dir = std::env::temp_dir().join(format!("wirecraft-mcp-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("taken.toml");
    std::fs::write(&path, "keep me").unwrap();
    let built = s
        .tool("build_design", json!({"kind": "dipole", "freq_mhz": 14.1}))
        .unwrap();
    let e = s
        .tool(
            "export_design",
            json!({"design_id": built["design_id"], "format": "toml", "path": path}),
        )
        .unwrap_err();
    assert!(e.contains("exists"), "{e}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep me");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn renders_come_back_as_png_and_save_without_overwriting() {
    let mut s = Session::start();
    let built = s
        .tool("build_design", json!({"kind": "efhw", "freq_mhz": 7.1}))
        .unwrap();
    let id = built["design_id"].clone();
    let r = s.call(
        "tools/call",
        json!({"name": "render_design", "arguments": {
            "design_id": id, "view": "side", "overlay": "pattern", "freq_mhz": 7.1,
            "include_svg": true
        }}),
    );
    assert_ne!(r["isError"], true, "{r}");
    let image = &r["content"][0];
    assert_eq!(image["type"], "image");
    assert_eq!(image["mimeType"], "image/png");
    // base64 of the PNG signature
    assert!(image["data"].as_str().unwrap().starts_with("iVBORw0KGgo"));
    let caption = r["content"][1]["text"].as_str().unwrap();
    assert!(
        caption.contains("Side view") && caption.contains("converged"),
        "{caption}"
    );
    assert!(r["content"][2]["text"]
        .as_str()
        .unwrap()
        .starts_with("<svg"));

    let e = s
        .tool(
            "render_design",
            json!({"design_id": id, "overlay": "current"}),
        )
        .unwrap_err();
    assert!(e.contains("freq_mhz"), "{e}");
    let dir = std::env::temp_dir().join(format!("wirecraft-render-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("efhw.svg");
    let r = s.call(
        "tools/call",
        json!({"name": "render_design", "arguments": {"design_id": id, "save_to": path}}),
    );
    assert_ne!(r["isError"], true, "{r}");
    assert!(std::fs::read_to_string(&path).unwrap().starts_with("<svg"));
    let again = s
        .tool("render_design", json!({"design_id": id, "save_to": path}))
        .unwrap_err();
    assert!(again.contains("exists"), "{again}");
    let e = s
        .tool(
            "render_design",
            json!({"design_id": id, "save_to": "relative.png"}),
        )
        .unwrap_err();
    assert!(e.contains("absolute"), "{e}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_viewer_is_an_mcp_app_with_an_app_only_overlay() {
    let mut s = Session::start();
    let tools = s.call("tools/list", json!({}));
    let meta = |name: &str| {
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap()["_meta"]["ui"]
            .clone()
    };
    assert_eq!(meta("view_design")["resourceUri"], "ui://wirecraft/viewer");
    assert_eq!(meta("viewer_overlay")["visibility"], json!(["app"]));
    let page = s.call("resources/read", json!({"uri": "ui://wirecraft/viewer"}));
    let page = &page["contents"][0];
    assert_eq!(page["mimeType"], "text/html;profile=mcp-app");
    let html = page["text"].as_str().unwrap();
    assert!(html.contains("appInfo") && !html.contains("<script src"));

    let d = s
        .tool(
            "build_design",
            json!({"kind": "dipole", "freq_mhz": 14.1, "ground": "average"}),
        )
        .unwrap();
    let id = d["design_id"].as_str().unwrap();
    let scene = s
        .tool("view_design", json!({"design_id": id, "freq_mhz": 14.1}))
        .unwrap();
    assert_eq!(scene["wires"].as_array().unwrap().len(), 1);
    assert!(
        scene.to_string().len() < 8_000,
        "the model sees this, keep it small"
    );
    let o = s
        .tool("viewer_overlay", json!({"design_id": id, "freq_mhz": 14.1}))
        .unwrap();
    assert!(!o["patches"].as_array().unwrap().is_empty() && o["reliable"] == true);
    assert!(s.tool("view_design", json!({"design_id": "d99"})).is_err());
}

#[test]
fn a_design_survives_as_text() {
    let mut s = Session::start();
    let built = s
        .tool("build_design", json!({"kind": "dipole", "freq_mhz": 7.15}))
        .unwrap();
    let text = s
        .tool(
            "export_design",
            json!({"design_id": built["design_id"], "format": "toml"}),
        )
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    // a fresh server knows nothing of d1, but takes the text
    let mut fresh = Session::start();
    let loaded = fresh.tool("load_design", json!({"text": text})).unwrap();
    assert_eq!(loaded["wires"], built["wires"]);
    let e = fresh
        .tool("load_design", json!({"path": "/no/such/40m-dipole.toml"}))
        .unwrap_err();
    assert!(e.contains("on the server's machine"), "{e}");
    let e = fresh.tool("load_design", json!({})).unwrap_err();
    assert!(e.contains("exactly one"), "{e}");
}
