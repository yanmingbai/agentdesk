use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
fn mcp_handshake() {
    let bin = env!("CARGO_BIN_EXE_agentdesk-mcp");
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("启动 agentdesk-mcp 失败");
    let mut stdin = child.stdin.take().unwrap();

    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"handshake-test","version":"0"}}}"#;
    let initialized = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
    writeln!(stdin, "{init}").unwrap();
    writeln!(stdin, "{initialized}").unwrap();
    writeln!(stdin, "{list}").unwrap();
    stdin.flush().unwrap();

    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut got_init = false;
    let mut got_tools = false;
    for _ in 0..6 {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 {
            break;
        }
        let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        match v["id"].as_i64() {
            Some(1) => {
                assert_eq!(v["result"]["serverInfo"]["name"], "agentdesk");
                got_init = true;
            }
            Some(2) => {
                let tools = v["result"]["tools"].as_array().expect("tools 应为数组");
                assert!(tools.len() >= 10, "工具数量不足: {}", tools.len());
                let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
                for expected in [
                    "doctor",
                    "screenshot",
                    "windows",
                    "ui_snapshot",
                    "ui_click",
                    "key",
                    "type_text",
                    "clipboard",
                    "wait_for",
                ] {
                    assert!(names.contains(&expected), "缺少工具 {expected}");
                }
                got_tools = true;
            }
            _ => {}
        }
        if got_init && got_tools {
            break;
        }
    }
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    assert!(got_init, "未收到 initialize 响应");
    assert!(got_tools, "未收到 tools/list 响应");
}
