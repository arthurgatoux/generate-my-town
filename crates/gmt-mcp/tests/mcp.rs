//! Client MCP factice (JSON-RPC sur stdio) + application factice sur le socket.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};
#[cfg(windows)]
use uds_windows::UnixListener;

struct Client {
    child: std::process::Child,
    out: BufReader<std::process::ChildStdout>,
    id: u64,
}

impl Client {
    fn send(&mut self, v: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{v}").unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}));
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        // Tout ce qui sort sur stdout doit être du JSON-RPC.
        let v: Value = serde_json::from_str(&line).expect("stdout non JSON");
        assert_eq!(v["id"], self.id);
        v
    }

    fn tool(&mut self, name: &str, args: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": args}))["result"].clone()
    }
}

#[test]
fn handshake_tools_and_calls() {
    let home = std::env::temp_dir().join(format!("gmt-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut client = {
        let mut child = Command::new(env!("CARGO_BIN_EXE_gmt-mcp"))
            .env("GMT_HOME", &home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        Client { child, out, id: 0 }
    };
    let init = client.request(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "generate-my-town");
    client.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));

    let tools = client.request("tools/list", json!({}));
    let list = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(list.len(), 18);
    assert!(
        list.iter()
            .all(|t| t["inputSchema"]["additionalProperties"] == false)
    );

    // Application fermée : message clair.
    let r = client.tool("get_project_state", json!({}));
    assert_eq!(r["isError"], true);
    assert!(
        r["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("pas lancée")
    );

    // Application factice.
    let listener = UnixListener::bind(home.join("gmt.sock")).unwrap();
    let app = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for stream in listener.incoming().take(2) {
            let stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let response = if request["tool"] == "capture_screenshot" {
                json!({"data":{"ok":true},"images":[{"mime":"image/png","base64":"iVBORw0KGgo=","caption":"vue"}]})
            } else {
                json!({"error":"aucun projet ouvert"})
            };
            writeln!(&stream, "{response}").unwrap();
            seen.push(request);
        }
        seen
    });
    let shot = client.tool("capture_screenshot", json!({"overview": true}));
    assert_eq!(shot["content"][2]["type"], "image");
    assert_eq!(shot["content"][2]["mimeType"], "image/png");
    let err = client.tool("get_scene_summary", json!({}));
    assert_eq!(err["isError"], true);
    // Champ inconnu : refusé avant d'atteindre l'application.
    let bad = client.tool("set_time_of_day", json!({"hours": 12, "minutes": 3}));
    assert_eq!(bad["isError"], true);
    assert!(
        client.request("tools/call", json!({"name":"nope","arguments":{}}))["error"].is_object()
    );

    let seen = app.join().unwrap();
    assert_eq!(seen[0]["args"]["overview"], true);
    client.child.kill().unwrap();
    client.child.wait().unwrap();
    std::fs::remove_dir_all(home).unwrap();
}
