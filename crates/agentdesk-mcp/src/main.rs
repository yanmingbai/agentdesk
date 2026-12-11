//! agentdesk-mcp：MCP（Model Context Protocol）stdio 服务器。
//!
//! 自有最小实现：逐行 JSON-RPC 2.0，支持 initialize / tools/list / tools/call。
//! stdout 只输出协议消息，日志走 stderr（AGENTDESK_LOG=1 开启）。

use std::sync::Arc;

use agentdesk_core::a11y::{A11yClient, SnapshotOpts, WaitFound, WaitOpts};
use agentdesk_core::capture::{self, ShotRequest};
use agentdesk_core::{clipboard, doctor, input, store};
use anyhow::{Result, anyhow, bail};
use base64::Engine as _;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;
use tokio::task::JoinSet;

const PROTOCOL_VERSION: &str = "2024-11-05";

struct ToolOutput {
    text: String,
    image: Option<(String, Vec<u8>)>,
}

impl ToolOutput {
    fn json(v: Value) -> Self {
        Self {
            text: v.to_string(),
            image: None,
        }
    }
}

fn get_str(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(String::from)
}

fn get_u64(v: &Value, k: &str) -> Option<u64> {
    v.get(k).and_then(|x| x.as_u64())
}

fn get_i32(v: &Value, k: &str) -> Option<i32> {
    v.get(k)
        .and_then(|x| x.as_i64())
        .and_then(|x| i32::try_from(x).ok())
}

fn get_bool(v: &Value, k: &str) -> Option<bool> {
    v.get(k).and_then(|x| x.as_bool())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("agentdesk-mcp {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "agentdesk-mcp {}：MCP stdio 服务器。\n在 MCP 客户端（Qoder/Claude Code/Cline 等）中把 command 设为 agentdesk-mcp 即可。\n环境变量：AGENTDESK_LOG=1 输出调试日志（stderr）。",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }

    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let stdout = Arc::new(Mutex::new(tokio::io::stdout()));
    let mut tasks: JoinSet<()> = JoinSet::new();

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                send_line(
                    &stdout,
                    &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("JSON 解析失败: {e}")}}),
                )
                .await;
                continue;
            }
        };
        let Some(id) = msg.get("id").cloned() else {
            continue; // 通知（notifications/initialized 等），无需应答
        };
        let method = msg
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or_default()
            .to_string();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let out = stdout.clone();
        tasks.spawn(async move {
            let resp = match handle(&method, params).await {
                Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
                Err(e) => json!({"jsonrpc":"2.0","id":id,"error":{"code":-32603,"message":format!("{e:#}")}}),
            };
            send_line(&out, &resp).await;
        });
    }
    while tasks.join_next().await.is_some() {}
}

async fn send_line(out: &Arc<Mutex<tokio::io::Stdout>>, v: &Value) {
    let mut s = v.to_string();
    s.push('\n');
    let mut guard = out.lock().await;
    let _ = guard.write_all(s.as_bytes()).await;
    let _ = guard.flush().await;
}

async fn handle(method: &str, params: Value) -> Result<Value> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "agentdesk", "version": env!("CARGO_PKG_VERSION") }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_defs() })),
        "tools/call" => Ok(call_tool(params).await),
        "resources/list" => Ok(json!({ "resources": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        other => bail!("未知方法: {other}"),
    }
}

async fn call_tool(params: Value) -> Value {
    let name = params
        .get("name")
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string();
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let result = dispatch(&name, &args).await;
    match result {
        Ok(out) => {
            let mut content = vec![json!({"type":"text","text":out.text})];
            if let Some((mime, bytes)) = out.image {
                content.push(json!({
                    "type":"image",
                    "mimeType": mime,
                    "data": base64::engine::general_purpose::STANDARD.encode(bytes)
                }));
            }
            json!({"content": content, "isError": false})
        }
        Err(e) => json!({
            "content": [{"type":"text","text": format!("错误: {e:#}")}],
            "isError": true
        }),
    }
}

async fn dispatch(name: &str, args: &Value) -> Result<ToolOutput> {
    match name {
        "doctor" => {
            let fix = get_bool(args, "fix").unwrap_or(false);
            let report = doctor::run(fix).await?;
            Ok(ToolOutput::json(serde_json::to_value(&report)?))
        }
        "screenshot" => tool_screenshot(args).await,
        "windows" => {
            let c = A11yClient::connect().await?;
            Ok(ToolOutput::json(serde_json::to_value(c.windows().await?)?))
        }
        "ui_snapshot" => {
            let opts = SnapshotOpts {
                app: get_str(args, "app"),
                window: get_str(args, "window"),
                query: get_str(args, "query"),
                max_nodes: get_u64(args, "max_nodes")
                    .map(|v| v as usize)
                    .unwrap_or(300),
                max_depth: get_u64(args, "max_depth").map(|v| v as u32).unwrap_or(14),
                include_unnamed: get_bool(args, "include_unnamed").unwrap_or(false),
            };
            let c = A11yClient::connect().await?;
            let (out, map) = c.snapshot(&opts).await?;
            store::save_snapshot(&out.snapshot_id, &map)?;
            Ok(ToolOutput::json(serde_json::to_value(&out)?))
        }
        "ui_click" => {
            let element_id = require_str(args, "element_id")?;
            let entry = store::resolve_element(&element_id)?;
            let c = A11yClient::connect().await?;
            let action = get_str(args, "action");
            let performed = c.element_action(&entry, action.as_deref()).await?;
            Ok(ToolOutput::json(json!({
                "ok": true,
                "element": {"id": element_id, "role": entry.role, "name": entry.name},
                "action": performed
            })))
        }
        "ui_focus" => {
            let element_id = require_str(args, "element_id")?;
            let entry = store::resolve_element(&element_id)?;
            let c = A11yClient::connect().await?;
            let ok = c.element_focus(&entry).await?;
            Ok(ToolOutput::json(json!({
                "ok": ok,
                "element": {"id": element_id, "role": entry.role, "name": entry.name}
            })))
        }
        "ui_set_text" => {
            let element_id = require_str(args, "element_id")?;
            let text = require_str(args, "text")?;
            let entry = store::resolve_element(&element_id)?;
            let c = A11yClient::connect().await?;
            if c.element_set_text(&entry, &text).await.unwrap_or(false) {
                return Ok(ToolOutput::json(json!({
                    "ok": true, "via": "a11y",
                    "element": {"id": element_id, "role": entry.role, "name": entry.name}
                })));
            }
            let _ = c.element_focus(&entry).await;
            agentdesk_core::util::sleep_ms(120).await;
            let paste_key = get_str(args, "paste_key");
            let outcome = input::type_text(&text, "paste", paste_key.as_deref()).await?;
            Ok(ToolOutput::json(json!({
                "ok": true, "via": "paste-fallback", "mode": outcome.mode,
                "element": {"id": element_id, "role": entry.role, "name": entry.name}
            })))
        }
        "key" => {
            let keys_val = args
                .get("keys")
                .cloned()
                .ok_or_else(|| anyhow!("缺少 keys 参数"))?;
            let combos = parse_keys(&keys_val)?;
            let gap = get_u64(args, "gap_ms").unwrap_or(800);
            let sent = input::send_sequence(&combos, gap).await?;
            Ok(ToolOutput::json(
                json!({"ok": true, "sent": combos, "sequences": sent}),
            ))
        }
        "type_text" => {
            let text = require_str(args, "text")?;
            let mode = get_str(args, "mode").unwrap_or_else(|| "auto".into());
            let paste_key = get_str(args, "paste_key");
            let outcome = input::type_text(&text, &mode, paste_key.as_deref()).await?;
            Ok(ToolOutput::json(serde_json::to_value(&outcome)?))
        }
        "mouse" => {
            let action = get_str(args, "action").unwrap_or_else(|| "move".into());
            match action.as_str() {
                "move" => {
                    if get_bool(args, "absolute").unwrap_or(false) {
                        let x =
                            get_i32(args, "x").ok_or_else(|| anyhow!("absolute 移动需要 x/y"))?;
                        let y =
                            get_i32(args, "y").ok_or_else(|| anyhow!("absolute 移动需要 x/y"))?;
                        input::mouse_move_abs(x, y).await?;
                    } else {
                        let dx = get_i32(args, "dx").unwrap_or(0);
                        let dy = get_i32(args, "dy").unwrap_or(0);
                        input::mouse_move_rel(dx, dy).await?;
                    }
                    Ok(ToolOutput::json(json!({
                        "ok": true,
                        "note": "Wayland/COSMIC 下坐标点击不可靠，优先用 ui_click（无障碍动作）"
                    })))
                }
                "click" => {
                    let button = get_str(args, "button").unwrap_or_else(|| "left".into());
                    let count = get_u64(args, "count").unwrap_or(1) as u32;
                    input::mouse_click(&button, count).await?;
                    Ok(ToolOutput::json(json!({
                        "ok": true,
                        "note": "注入可能对部分应用无效，优先用 ui_click"
                    })))
                }
                other => bail!("未知 mouse action: {other}（支持 move/click）"),
            }
        }
        "clipboard" => {
            let action = get_str(args, "action").unwrap_or_else(|| "get".into());
            match action.as_str() {
                "get" => {
                    let text = clipboard::get_text().await?;
                    let types = clipboard::list_types().await.unwrap_or_default();
                    Ok(ToolOutput::json(json!({"text": text, "types": types})))
                }
                "set" => {
                    let text = require_str(args, "text")?;
                    clipboard::set_text(&text).await?;
                    Ok(ToolOutput::json(json!({"ok": true})))
                }
                other => bail!("未知 clipboard action: {other}（支持 get/set）"),
            }
        }
        "wait_for" => {
            let text = get_str(args, "text");
            let window = get_str(args, "window");
            if text.is_none() && window.is_none() {
                bail!("wait_for 需要 text 或 window 至少一个条件");
            }
            let opts = WaitOpts {
                text,
                window,
                timeout_ms: get_u64(args, "timeout_ms").unwrap_or(15000),
                interval_ms: get_u64(args, "interval_ms").unwrap_or(500),
            };
            let c = A11yClient::connect().await?;
            let found: Option<WaitFound> = c.wait_for(&opts).await?;
            Ok(ToolOutput::json(json!({
                "found": found.is_some(),
                "result": found
            })))
        }
        other => bail!("未知工具: {other}"),
    }
}

async fn tool_screenshot(args: &Value) -> Result<ToolOutput> {
    let req = ShotRequest {
        target: get_str(args, "target").unwrap_or_else(|| "full".into()),
        bbox: args
            .get("bbox")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?,
        format: get_str(args, "format").unwrap_or_else(|| "jpeg".into()),
        quality: get_u64(args, "quality").unwrap_or(82) as u8,
        max_width: get_u64(args, "max_width").map(|v| v as u32),
    };
    let shot = capture::screenshot(&req).await?;
    let bytes = tokio::fs::read(&shot.path).await?;
    let mime = if shot.format == "png" {
        "image/png"
    } else {
        "image/jpeg"
    };
    let meta = serde_json::to_value(&shot)?;
    Ok(ToolOutput {
        text: meta.to_string(),
        image: Some((mime.to_string(), bytes)),
    })
}

fn require_str(args: &Value, key: &str) -> Result<String> {
    get_str(args, key).ok_or_else(|| anyhow!("缺少参数 {key}"))
}

fn parse_keys(v: &Value) -> Result<Vec<String>> {
    match v {
        Value::String(s) => Ok(vec![s.clone()]),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(String::from)
                    .ok_or_else(|| anyhow!("keys 数组元素必须是字符串"))
            })
            .collect(),
        _ => bail!("keys 需要字符串或字符串数组，例如 \"ctrl+v\" 或 [\"ctrl+l\", \"enter\"]"),
    }
}

fn tool_defs() -> Vec<Value> {
    vec![
        json!({
            "name": "doctor",
            "description": "环境自检（screenshot/截图、ydotoold 键鼠注入、AT-SPI 无障碍树、剪贴板、显示器）。fix=true 时自动启用无障碍桥。新环境先跑一次。",
            "inputSchema": {"type":"object","properties":{"fix":{"type":"boolean","default":false}}}
        }),
        json!({
            "name": "screenshot",
            "description": "屏幕截图 screenshot：整屏/单个显示器/窗口。target: full | monitor:<名称或序号> | window:<标题子串>；bbox 可再按像素裁剪。返回图片和几何信息。优先用 ui_snapshot 获取结构化控件，截图作为兜底。",
            "inputSchema": {"type":"object","properties":{
                "target":{"type":"string","default":"full"},
                "bbox":{"type":"object","properties":{"x":{"type":"integer"},"y":{"type":"integer"},"width":{"type":"integer"},"height":{"type":"integer"}},"required":["x","y","width","height"]},
                "format":{"type":"string","enum":["jpeg","png"],"default":"jpeg"},
                "quality":{"type":"integer","default":82},
                "max_width":{"type":"integer","description":"超过该宽度则等比缩小"}
            }}
        }),
        json!({
            "name": "windows",
            "description": "列出桌面上的应用与顶层窗口（标题、坐标 bbox、聚焦状态）。做任何 UI 操作前先用它确定目标。",
            "inputSchema": {"type":"object","properties":{}}
        }),
        json!({
            "name": "ui_snapshot",
            "description": "读取无障碍 UI 树（AT-SPI）：返回结构化控件列表（文本、角色、bbox、可执行动作），按文本/角色过滤。比截图省 token。先用 windows 或 app 参数限定范围；query 直接检索目标文本。返回的 element id 供 ui_click / ui_set_text / ui_focus 使用。",
            "inputSchema": {"type":"object","properties":{
                "app":{"type":"string","description":"应用名子串，如 chrome / qoder / cosmic-files"},
                "window":{"type":"string","description":"窗口标题子串"},
                "query":{"type":"string","description":"按名称/角色/内容过滤（不区分大小写）"},
                "max_nodes":{"type":"integer","default":300},
                "max_depth":{"type":"integer","default":14},
                "include_unnamed":{"type":"boolean","default":false}
            }}
        }),
        json!({
            "name": "ui_click",
            "description": "对 ui_snapshot 返回的元素执行动作（默认 click/press/activate 优先）。不依赖鼠标坐标，Wayland 下最可靠。",
            "inputSchema": {"type":"object","properties":{
                "element_id":{"type":"string","description":"如 s1712345678-1234:0/1/2"},
                "action":{"type":"string","description":"指定动作名；缺省按 click/press/activate 顺序选择"}
            },"required":["element_id"]}
        }),
        json!({
            "name": "ui_set_text",
            "description": "向输入控件写文本：优先无障碍 EditableText.SetTextContents，失败自动回退为聚焦+剪贴板粘贴（支持中文）。",
            "inputSchema": {"type":"object","properties":{
                "element_id":{"type":"string"},
                "text":{"type":"string"},
                "paste_key":{"type":"string","description":"粘贴快捷键，终端窗口用 ctrl+shift+v，默认 ctrl+v"}
            },"required":["element_id","text"]}
        }),
        json!({
            "name": "ui_focus",
            "description": "把焦点移到指定元素（Component.GrabFocus）。",
            "inputSchema": {"type":"object","properties":{"element_id":{"type":"string"}},"required":["element_id"]}
        }),
        json!({
            "name": "key",
            "description": "发送键盘组合键（uinput 内核级，Wayland 可靠）：keys 可为单个 \"ctrl+v\" 或数组 [\"ctrl+l\",\"enter\"]，gap_ms 为步骤间隔（展开弹层后建议 ≥800ms）。",
            "inputSchema": {"type":"object","properties":{
                "keys":{"oneOf":[{"type":"string"},{"type":"array","items":{"type":"string"}}]},
                "gap_ms":{"type":"integer","default":800}
            },"required":["keys"]}
        }),
        json!({
            "name": "type_text",
            "description": "输入文本 keyboard type：mode=auto 时短 ASCII 走按键、其余（含中文）走剪贴板+粘贴并自动还原剪贴板；可直接用 keys 模式强制按键。",
            "inputSchema": {"type":"object","properties":{
                "text":{"type":"string"},
                "mode":{"type":"string","enum":["auto","keys","paste"],"default":"auto"},
                "paste_key":{"type":"string","default":"ctrl+v"}
            },"required":["text"]}
        }),
        json!({
            "name": "mouse",
            "description": "鼠标注入（尽力而为）：action=move（相对 dx/dy 或 absolute+x/y）| click（button=left/right/middle，count 次数）。COSMIC 下注入常对 libcosmic 应用无效，优先用 ui_click。",
            "inputSchema": {"type":"object","properties":{
                "action":{"type":"string","enum":["move","click"],"default":"move"},
                "dx":{"type":"integer"},"dy":{"type":"integer"},
                "x":{"type":"integer"},"y":{"type":"integer"},"absolute":{"type":"boolean","default":false},
                "button":{"type":"string","default":"left"},
                "count":{"type":"integer","default":1}
            }}
        }),
        json!({
            "name": "clipboard",
            "description": "剪贴板 clipboard：action=get 读文本（附类型列表）| set 写文本。",
            "inputSchema": {"type":"object","properties":{
                "action":{"type":"string","enum":["get","set"],"default":"get"},
                "text":{"type":"string"}
            }}
        }),
        json!({
            "name": "wait_for",
            "description": "轮询等待条件出现：text（UI 树中出现的文本）或 window（窗口标题子串）。替代盲等，超时返回 found=false。",
            "inputSchema": {"type":"object","properties":{
                "text":{"type":"string"},
                "window":{"type":"string"},
                "timeout_ms":{"type":"integer","default":15000},
                "interval_ms":{"type":"integer","default":500}
            }}
        }),
    ]
}
