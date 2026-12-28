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
        Self::start_with(&["--no-ledger", "--no-library"])
    }

    fn start_with(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_wirecraft-mcp"))
            .args(args)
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
        "fit_to_site",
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
fn a_site_fit_builds_and_its_receipt_replays() {
    let mut s = Session::start();
    let site = json!({
        "kind": "efhw", "freq_mhz": 7.1,
        "feed_support_height_m": 20, "far_support_height_m": 30, "spacing_m": 25
    });
    let fit = s.tool("fit_to_site", site).unwrap();
    assert_eq!(fit["fits"], true);
    let built = s
        .tool(
            "build_design",
            json!({
                "kind": "efhw", "freq_mhz": 7.1,
                "dimensions": fit["placement"]["dimensions"]
            }),
        )
        .unwrap();
    let highest = built["highest_point_m"].as_f64().unwrap();
    assert!(highest > 20.0 && highest < 30.0, "{highest}");
    let verdict = s
        .tool(
            "verify_receipt",
            json!({"receipt": fit["provenance"]["receipt"]}),
        )
        .unwrap();
    assert_eq!(verdict["reproduced"], true, "{verdict}");
}

#[test]
fn an_explore_ranks_a_site_and_its_receipt_replays_on_the_command_line() {
    let dir = std::env::temp_dir().join(format!("wirecraft-explore-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ledger = dir.join("receipts.jsonl");
    let mut s = Session::start_with(&["--ledger", ledger.to_str().unwrap(), "--no-library"]);
    let built = s
        .tool("build_design", json!({"kind": "efhw", "freq_mhz": 7.1}))
        .unwrap();
    let plan = s
        .tool(
            "plan_job",
            json!({
                "kind": "explore", "design_id": built["design_id"], "freqs_mhz": [7.1],
                "grid": {"counterpoise_m": [1, 3]}, "takeoff_deg": [10, 20],
                "site": {
                    "feed_support_height_m": 9, "far_support_height_m": 14, "spacing_m": 25
                }
            }),
        )
        .unwrap();
    assert_eq!(plan["engine_runs_max"], 16, "{plan}");
    let mut status = s
        .tool(
            "run_job",
            json!({"job_id": plan["job_id"], "confirm": plan["confirm"], "wait_s": 50}),
        )
        .unwrap();
    while status["phase"] == "running" {
        std::thread::sleep(std::time::Duration::from_millis(100));
        status = s
            .tool("job_status", json!({"job_id": plan["job_id"]}))
            .unwrap();
    }
    assert_eq!(status["phase"], "done", "{status}");
    assert_eq!(status["trials_done"], 16);
    let result = &status["result"];
    assert_eq!(result["variants"].as_array().unwrap().len(), 8);
    let best = result["new_design_id"].as_str().expect("a best design");
    s.tool(
        "export_design",
        json!({"design_id": best, "format": "toml"}),
    )
    .unwrap();
    drop(s);
    let out = Command::new(env!("CARGO_BIN_EXE_wirecraft-mcp"))
        .args(["verify", ledger.to_str().unwrap()])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("explore"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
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

#[test]
fn jobs_need_their_token_and_results_can_be_proved() {
    let dir = std::env::temp_dir().join(format!("wirecraft-proof-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ledger = dir.join("receipts.jsonl");
    let mut s = Session::start_with(&["--ledger", ledger.to_str().unwrap()]);
    let built = s
        .tool(
            "build_design",
            json!({"kind": "dipole", "freq_mhz": 14.1, "dimensions": {"length_m": 9.8}}),
        )
        .unwrap();
    let id = built["design_id"].as_str().unwrap().to_string();
    assert!(built["provenance"]["receipt"]
        .as_str()
        .unwrap()
        .starts_with('r'));

    // an optimise always needs the user's yes: no token, wrong token, then the right one
    let plan = s
        .tool(
            "plan_job",
            json!({"kind": "optimise", "design_id": id, "freq_mhz": 14.1, "goals": ["resonance"]}),
        )
        .unwrap();
    let job = plan["job_id"].as_str().unwrap().to_string();
    let token = plan["confirm"]
        .as_str()
        .expect("optimise needs a token")
        .to_string();
    let e = s.tool("run_job", json!({"job_id": job})).unwrap_err();
    assert!(e.contains("confirm token"), "{e}");
    let e = s
        .tool("run_job", json!({"job_id": job, "confirm": "0".repeat(32)}))
        .unwrap_err();
    assert!(e.contains("refused"), "{e}");
    let mut status = s
        .tool(
            "run_job",
            json!({"job_id": job, "confirm": token, "wait_s": 50}),
        )
        .unwrap();
    while status["phase"] == "running" {
        status = s.tool("job_status", json!({"job_id": job})).unwrap();
    }
    assert_eq!(status["phase"], "done", "{status}");
    let result = &status["result"];
    assert!(
        result["after"]["x_ohm"].as_f64().unwrap().abs() < 1.0,
        "{result}"
    );
    let better = result["new_design_id"].as_str().unwrap().to_string();
    // the token was spent
    let e = s
        .tool("run_job", json!({"job_id": job, "confirm": token}))
        .unwrap_err();
    assert!(e.contains("not waiting"), "{e}");

    // a short sweep needs no token, and its receipt replays to the same bytes
    let plan = s
        .tool(
            "plan_job",
            json!({"kind": "sweep", "design_id": better, "start_mhz": 14.0, "stop_mhz": 14.2, "step_mhz": 0.1}),
        )
        .unwrap();
    assert!(plan["confirm"].is_null(), "{plan}");
    let done = s
        .tool("run_job", json!({"job_id": plan["job_id"]}))
        .unwrap();
    assert_eq!(done["phase"], "done");
    let analysed = s
        .tool("analyze", json!({"design_id": better, "freqs_mhz": [14.1]}))
        .unwrap();
    let receipt = analysed["provenance"]["receipt"]
        .as_str()
        .unwrap()
        .to_string();
    let v = s
        .tool("verify_receipt", json!({"receipt": receipt}))
        .unwrap();
    assert_eq!(v["reproduced"], true, "{v}");
    // a job's replay costs the job again: only on the server's command line (below)
    let sweep_receipt = done["result"]["provenance"]["receipt"].as_str().unwrap();
    let e = s
        .tool("verify_receipt", json!({"receipt": sweep_receipt}))
        .unwrap_err();
    assert!(e.contains("wirecraft-mcp verify"), "{e}");

    // an answer quoting a tool number passes; one with an invented number does not
    let gain = analysed["results"][0]["peak"]["value"]["gain_dbi"]
        .as_f64()
        .unwrap();
    let honest = format!("Peak gain is {gain} dBi at 14.1 MHz on the 20 m band.");
    let a = s.tool("audit_answer", json!({"text": honest})).unwrap();
    assert_eq!(a["grounded"], true, "{a}");
    let a = s
        .tool(
            "audit_answer",
            json!({"text": format!("{honest} Expect 3.7 dB more.")}),
        )
        .unwrap();
    assert_eq!(a["ungrounded"][0]["number"], "3.7", "{a}");
    drop(s);

    // the ledger outlives the server, and the command line replays all of it
    let s = Session::start_with(&["--ledger", ledger.to_str().unwrap()]);
    drop(s);
    let out = Command::new(env!("CARGO_BIN_EXE_wirecraft-mcp"))
        .args(["verify", ledger.to_str().unwrap()])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("optimise") && text.contains("sweep") && !text.contains("FAIL"),
        "{text}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A one-page PDF with these lines of text (as components::tests::pdf builds it).
fn pdf(lines: &[&str]) -> Vec<u8> {
    let mut content = String::from("BT /F1 10 Tf 40 780 Td 14 TL\n");
    for l in lines {
        content.push_str(&format!("({l}) Tj T*\n"));
    }
    content.push_str("ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".into(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        objects.len() + 1
    ));
    for o in offsets {
        out.push_str(&format!("{o:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    ));
    out.into_bytes()
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn a_spec_sheet_becomes_a_part_a_design_uses() {
    let dir = std::env::temp_dir().join(format!("wirecraft-parts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (ledger, library) = (dir.join("receipts.jsonl"), dir.join("library"));
    let args = [
        "--ledger",
        ledger.to_str().unwrap(),
        "--library",
        library.to_str().unwrap(),
    ];
    let mut s = Session::start_with(&args);
    let sheet = pdf(&[
        "Example Antennas EF-49 end-fed transformer",
        "Impedance ratio 49:1   Power 100 W PEP",
        "Band   MHz    Insertion loss dB",
        "80m    3.5    0.25",
        "40m    7.1    0.30",
        "20m    14.2   0.45",
        "10m    28.5   0.90",
    ]);
    let imported = s
        .tool(
            "import_sheet",
            json!({"title": "Example EF-49 sheet", "pdf_base64": base64(&sheet)}),
        )
        .unwrap();
    assert_eq!(imported["text_layer"], true, "{imported}");
    let id = imported["sheet_id"].as_str().unwrap().to_string();
    let ev = |v: f64, q: &str| json!({"value": v, "page": 1, "quote": q});
    let row = |f: f64, l: f64, q: &str| json!({"freq": ev(f, q), "loss_db": ev(l, q)});
    let mut proposal = json!({
        "sheet_id": id,
        "name": "Example EF-49",
        "transformer": {
            "ratio": ev(49.0, "Impedance ratio 49:1"),
            "max_power_w": ev(100.0, "Power 100 W PEP"),
            "loss": [
                row(3.5, 0.25, "80m 3.5 0.25"),
                row(7.1, 0.30, "40m 7.1 0.30"),
                row(14.2, 0.45, "20m 14.2 0.45"),
                row(28.5, 0.90, "10m 28.5 0.90"),
            ]
        }
    });
    // a misread value is refused with no draft
    proposal["transformer"]["loss"][1] = row(7.1, 0.03, "40m 7.1 0.30");
    let refused = s.tool("propose_component", proposal.clone()).unwrap();
    assert!(refused["draft_id"].is_null(), "{refused}");
    assert!(refused["errors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e.as_str().unwrap().contains("0.03 is not in")));
    proposal["transformer"]["loss"][1] = row(7.1, 0.30, "40m 7.1 0.30");
    let draft = s.tool("propose_component", proposal).unwrap();
    assert_eq!(draft["verified"], true, "{draft}");
    let draft_id = draft["draft_id"].as_str().unwrap();
    let e = s
        .tool(
            "save_component",
            json!({"draft_id": draft_id, "confirm": "nope"}),
        )
        .unwrap_err();
    assert!(e.contains("refused"), "{e}");
    let saved = s
        .tool(
            "save_component",
            json!({"draft_id": draft_id, "confirm": draft["confirm"]}),
        )
        .unwrap();
    assert_eq!(saved["name"], "Example EF-49@1");

    // a design that uses it: the sheet's loss, cited, and no guess
    let built = s
        .tool(
            "build_design",
            json!({"kind": "efhw", "freq_mhz": 7.1, "transformer": "example ef-49",
                   "feedline": {"cable": "RG-8X", "length_m": 15}}),
        )
        .unwrap();
    let design = built["design_id"].as_str().unwrap().to_string();
    let all = built["assumptions"].to_string();
    assert!(
        all.contains("Example EF-49@1 from its manufacturer's sheet"),
        "{all}"
    );
    let analysed = s
        .tool("analyze", json!({"design_id": design, "freqs_mhz": [7.1]}))
        .unwrap();
    let notes = analysed["results"][0]["budget"]["notes"].to_string();
    assert!(
        notes.contains("transformer loss 0.30 dB from Example EF-49@1"),
        "{notes}"
    );
    assert!(!notes.contains("guess"), "{notes}");
    // the project file carries the part, so it loads on a server without the library
    let text = s
        .tool(
            "export_design",
            json!({"design_id": design, "format": "toml"}),
        )
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.contains("[[components.transformer]]"), "{text}");
    drop(s);
    let mut bare = Session::start();
    let back = bare.tool("load_design", json!({"text": text})).unwrap();
    let again = bare
        .tool(
            "analyze",
            json!({"design_id": back["design_id"], "freqs_mhz": [7.1]}),
        )
        .unwrap();
    assert_eq!(
        again["results"][0]["budget"]["notes"],
        analysed["results"][0]["budget"]["notes"]
    );
    drop(bare);
    // and every receipt replays, the build with its part included, without the library
    std::fs::remove_dir_all(&library).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_wirecraft-mcp"))
        .args(["verify", ledger.to_str().unwrap()])
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && report.contains("build_design"),
        "{report}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
