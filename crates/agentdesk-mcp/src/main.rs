//! agentdesk-mcp：MCP（Model Context Protocol）stdio 服务器。
//!
//! 自有最小实现：逐行 JSON-RPC 2.0，支持 initialize / tools/list / tools/call。
//! stdout 只输出协议消息，日志走 stderr（AGENTDESK_LOG=1 开启）。

use std::sync::Arc;

use agentdesk_core::a11y::{A11yClient, SnapshotOpts, WaitFound, WaitOpts};
use agentdesk_core::capture::{self, Rect, ShotRequest};
use agentdesk_core::{clipboard, doctor, gate, highlight, input, store};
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

    fn text(t: String) -> Self {
        Self {
            text: t,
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

/// 执行类工具的自动 diff 参数：return_diff 默认 true；diff_wait_ms 为稳定轮询等待上限
/// （默认 500、钳制 0–1000）；wait_stable 默认 true；expect_text 仅 ui_click/key 暴露。
fn diff_params(args: &Value) -> (bool, u64, bool, Option<String>) {
    (
        get_bool(args, "return_diff").unwrap_or(true),
        get_u64(args, "diff_wait_ms").unwrap_or(500).min(1000),
        get_bool(args, "wait_stable").unwrap_or(true),
        get_str(args, "expect_text").filter(|s| !s.is_empty()),
    )
}

/// 执行前取 diff 基准：最近一次带 DSL 落盘的快照；return_diff=false 时不取。
fn diff_base(return_diff: bool) -> Option<String> {
    if return_diff {
        agentdesk_core::store::latest_dsl_id()
    } else {
        None
    }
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
            let mut opts = SnapshotOpts {
                app: get_str(args, "app"),
                window: get_str(args, "window"),
                query: get_str(args, "query"),
                max_nodes: get_u64(args, "max_nodes")
                    .map(|v| v as usize)
                    .unwrap_or(300),
                max_depth: get_u64(args, "max_depth").map(|v| v as u32).unwrap_or(14),
                include_unnamed: get_bool(args, "include_unnamed").unwrap_or(false),
            };
            let scope = get_str(args, "scope").unwrap_or_else(|| "focused".into());
            if !matches!(scope.as_str(), "focused" | "all") {
                bail!("未知 scope: {scope}（支持 focused/all）");
            }
            let format = get_str(args, "format").unwrap_or_else(|| "dsl".into());
            let include_bounds = get_bool(args, "include_bounds").unwrap_or(false);
            let diff_from = get_str(args, "diff_from").filter(|s| !s.is_empty());
            let c = A11yClient::connect().await?;
            // 默认聚焦收敛：未显式指定 app 时只扫当前聚焦应用；找不到焦点则回退全量
            let mut scope_note: Option<String> = None;
            if opts.app.is_none() && scope == "focused" {
                let focused = c
                    .windows()
                    .await
                    .ok()
                    .and_then(|ws| {
                        ws.into_iter()
                            .find_map(|a| a.windows.iter().any(|w| w.focused).then_some(a.app))
                    })
                    .filter(|name| !name.trim().is_empty());
                match focused {
                    Some(app) => {
                        opts.app = Some(app);
                        scope_note = Some("scope: focused".to_string());
                    }
                    None => scope_note = Some("scope: all_fallback".to_string()),
                }
            }
            let (out, map) = c.snapshot(&opts).await?;
            // diff 目标必须在本次快照落盘前解析，否则 "latest" 会指向自己
            let prev_id = match diff_from.as_deref() {
                Some("latest") => store::latest_snapshot_id().filter(|id| *id != out.snapshot_id),
                Some(id) => Some(id.to_string()),
                None => None,
            };
            store::save_snapshot(&out.snapshot_id, &map)?;
            match format.as_str() {
                "dsl" => {
                    let (header, dnodes) = agentdesk_core::a11y::dsl_parts(
                        &out,
                        include_bounds,
                        scope_note.as_deref(),
                    );
                    let full = agentdesk_core::a11y::assemble_dsl(&header, &dnodes);
                    let _ = store::save_dsl(
                        &out.snapshot_id,
                        &store::DslSnapshot {
                            apps: out.apps.clone(),
                            nodes: dnodes.clone(),
                        },
                    );
                    let Some(pid) = prev_id else {
                        return Ok(ToolOutput::text(full));
                    };
                    let text = match store::load_dsl(&pid) {
                        Ok(prev) => agentdesk_core::a11y::format_snapshot_diff(
                            &prev.nodes,
                            &dnodes,
                            &pid,
                            &out.snapshot_id,
                            &full,
                        ),
                        Err(_) => agentdesk_core::a11y::mark_fallback(&full, "missing_prev"),
                    };
                    Ok(ToolOutput::text(text))
                }
                "json" => Ok(ToolOutput::json(serde_json::to_value(&out)?)),
                other => bail!("未知 format: {other}（支持 dsl/json）"),
            }
        }
        "ui_click" => {
            let element_id = require_str(args, "element_id")?;
            gate::ensure_not_stopped()?;
            let entry = store::resolve_element(&element_id)?;
            let (return_diff, diff_wait, wait_stable, expect_text) = diff_params(args);
            let prev_id = diff_base(return_diff);
            let c = A11yClient::connect().await?;
            let force = get_bool(args, "force").unwrap_or(false);
            c.check_observation(&entry, force).await?;
            let action = get_str(args, "action");
            let performed = c.element_action(&entry, action.as_deref()).await?;
            let summary = json!({
                "ok": true,
                "element": {"id": element_id, "role": entry.role, "name": entry.name},
                "action": performed
            })
            .to_string();
            let diff = agentdesk_core::a11y::post_action_diff(
                prev_id,
                diff_wait,
                wait_stable,
                expect_text.as_deref(),
            )
            .await;
            Ok(ToolOutput::text(agentdesk_core::a11y::merge_action_output(
                &summary,
                diff.as_deref(),
            )))
        }
        "ui_focus" => {
            let element_id = require_str(args, "element_id")?;
            gate::ensure_not_stopped()?;
            let entry = store::resolve_element(&element_id)?;
            let c = A11yClient::connect().await?;
            let force = get_bool(args, "force").unwrap_or(false);
            c.check_observation(&entry, force).await?;
            let ok = c.element_focus(&entry).await?;
            Ok(ToolOutput::json(json!({
                "ok": ok,
                "element": {"id": element_id, "role": entry.role, "name": entry.name}
            })))
        }
        "ui_set_text" => {
            let element_id = require_str(args, "element_id")?;
            let text = require_str(args, "text")?;
            gate::ensure_not_stopped()?;
            let entry = store::resolve_element(&element_id)?;
            let (return_diff, diff_wait, wait_stable, expect_text) = diff_params(args);
            let prev_id = diff_base(return_diff);
            let c = A11yClient::connect().await?;
            let force = get_bool(args, "force").unwrap_or(false);
            c.check_observation(&entry, force).await?;
            let summary = if c.element_set_text(&entry, &text).await.unwrap_or(false) {
                json!({
                    "ok": true, "via": "a11y",
                    "element": {"id": element_id, "role": entry.role, "name": entry.name}
                })
            } else {
                let _ = c.element_focus(&entry).await;
                agentdesk_core::util::sleep_ms(120).await;
                let paste_key = get_str(args, "paste_key");
                let outcome = input::type_text(&text, "paste", paste_key.as_deref()).await?;
                json!({
                    "ok": true, "via": "paste-fallback", "mode": outcome.mode,
                    "element": {"id": element_id, "role": entry.role, "name": entry.name}
                })
            }
            .to_string();
            let diff = agentdesk_core::a11y::post_action_diff(
                prev_id,
                diff_wait,
                wait_stable,
                expect_text.as_deref(),
            )
            .await;
            Ok(ToolOutput::text(agentdesk_core::a11y::merge_action_output(
                &summary,
                diff.as_deref(),
            )))
        }
        "key" => {
            let keys_val = args
                .get("keys")
                .cloned()
                .ok_or_else(|| anyhow!("缺少 keys 参数"))?;
            let combos = parse_keys(&keys_val)?;
            let gap = get_u64(args, "gap_ms").unwrap_or(800);
            if get_bool(args, "dry_run").unwrap_or(false) {
                let plan = input::plan_keys(&combos, gap)?;
                return Ok(dry_run_output(json!({
                    "tool": "key",
                    "keys": plan.combos,
                    "sequences": plan.sequences,
                    "gap_ms": plan.gap_ms,
                    "input_stopped": agentdesk_core::gate::is_input_stopped(),
                }))
                .await);
            }
            let (return_diff, diff_wait, wait_stable, expect_text) = diff_params(args);
            let prev_id = diff_base(return_diff);
            let sent = input::send_sequence(&combos, gap).await?;
            let summary = json!({"ok": true, "sent": combos, "sequences": sent}).to_string();
            let diff = agentdesk_core::a11y::post_action_diff(
                prev_id,
                diff_wait,
                wait_stable,
                expect_text.as_deref(),
            )
            .await;
            Ok(ToolOutput::text(agentdesk_core::a11y::merge_action_output(
                &summary,
                diff.as_deref(),
            )))
        }
        "type_text" => {
            let text = require_str(args, "text")?;
            let mode = get_str(args, "mode").unwrap_or_else(|| "auto".into());
            let paste_key = get_str(args, "paste_key");
            if get_bool(args, "dry_run").unwrap_or(false) {
                let plan = input::plan_type(&text, &mode, paste_key.as_deref())?;
                return Ok(dry_run_output(json!({
                    "tool": "type_text",
                    "mode": plan.mode,
                    "chars": plan.chars,
                    "paste_key": plan.paste_key,
                    "input_stopped": agentdesk_core::gate::is_input_stopped(),
                }))
                .await);
            }
            let (return_diff, diff_wait, wait_stable, expect_text) = diff_params(args);
            let prev_id = diff_base(return_diff);
            let outcome = input::type_text(&text, &mode, paste_key.as_deref()).await?;
            let summary = serde_json::to_value(&outcome)?.to_string();
            let diff = agentdesk_core::a11y::post_action_diff(
                prev_id,
                diff_wait,
                wait_stable,
                expect_text.as_deref(),
            )
            .await;
            Ok(ToolOutput::text(agentdesk_core::a11y::merge_action_output(
                &summary,
                diff.as_deref(),
            )))
        }
        "ime" => {
            let action = get_str(args, "action").unwrap_or_else(|| "status".into());
            match action.as_str() {
                "status" => {
                    let status = input::ime_status().await;
                    Ok(ToolOutput::json(
                        json!({"ok": true, "action": "status", "status": status}),
                    ))
                }
                "toggle" => {
                    gate::ensure_not_stopped()?;
                    let out = input::ime_toggle().await?;
                    Ok(ToolOutput::json(json!({
                        "ok": true, "action": out.action, "changed": out.changed, "status": out.status
                    })))
                }
                "en" => {
                    gate::ensure_not_stopped()?;
                    let out = input::ime_switch_en().await?;
                    Ok(ToolOutput::json(json!({
                        "ok": true, "action": out.action, "changed": out.changed, "status": out.status
                    })))
                }
                "zh" => {
                    gate::ensure_not_stopped()?;
                    let out = input::ime_switch_zh().await?;
                    Ok(ToolOutput::json(json!({
                        "ok": true, "action": out.action, "changed": out.changed, "status": out.status
                    })))
                }
                "set" => {
                    gate::ensure_not_stopped()?;
                    let name = require_str(args, "name")?;
                    let out = input::ime_set(&name).await?;
                    Ok(ToolOutput::json(json!({
                        "ok": true, "action": out.action, "changed": out.changed, "status": out.status
                    })))
                }
                other => bail!("未知 ime 动作 {other}（支持 status/toggle/en/zh/set）"),
            }
        }
        "mouse" => {
            let action = get_str(args, "action").unwrap_or_else(|| "move".into());
            let dry = get_bool(args, "dry_run").unwrap_or(false);
            match action.as_str() {
                "move" => {
                    if get_bool(args, "absolute").unwrap_or(false) {
                        let x =
                            get_i32(args, "x").ok_or_else(|| anyhow!("absolute 移动需要 x/y"))?;
                        let y =
                            get_i32(args, "y").ok_or_else(|| anyhow!("absolute 移动需要 x/y"))?;
                        if dry {
                            return Ok(dry_run_output(json!({
                                "tool": "mouse", "action": "move", "absolute": true, "x": x, "y": y,
                                "input_stopped": agentdesk_core::gate::is_input_stopped(),
                            }))
                            .await);
                        }
                        input::mouse_move_abs(x, y).await?;
                    } else {
                        let dx = get_i32(args, "dx").unwrap_or(0);
                        let dy = get_i32(args, "dy").unwrap_or(0);
                        if dry {
                            return Ok(dry_run_output(json!({
                                "tool": "mouse", "action": "move", "absolute": false, "dx": dx, "dy": dy,
                                "input_stopped": agentdesk_core::gate::is_input_stopped(),
                            }))
                            .await);
                        }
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
                    if dry {
                        let norm = if button.is_empty() {
                            "left"
                        } else {
                            button.as_str()
                        };
                        input::mouse_button_code(norm)?;
                        return Ok(dry_run_output(json!({
                            "tool": "mouse", "action": "click", "button": norm, "count": count.max(1),
                            "input_stopped": agentdesk_core::gate::is_input_stopped(),
                        }))
                        .await);
                    }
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
        "highlight" => {
            let duration_ms =
                get_u64(args, "duration_ms").unwrap_or(highlight::DEFAULT_DURATION_MS);
            let text = get_str(args, "text");
            let force = get_bool(args, "force").unwrap_or(false);
            let shown = if let Some(element_id) = get_str(args, "element_id") {
                let entry = store::resolve_element(&element_id)?;
                highlight::show_for_element(&entry, force, text.as_deref(), duration_ms).await?
            } else if let Some(rect) = parse_bbox(args)? {
                highlight::show(rect, text.as_deref(), duration_ms).await?
            } else {
                bail!("highlight 需要 bbox {{x,y,width,height}} 或 element_id");
            };
            Ok(ToolOutput::json(json!({
                "ok": true,
                "highlight": serde_json::to_value(&shown)?,
                "note": "标注显示期间 agentdesk 自己的 screenshot 会自动隐藏它、截完恢复；duration_ms 后自动关闭"
            })))
        }
        "session_stop" => {
            let path = gate::stop_input("mcp: session_stop")?;
            Ok(ToolOutput::json(json!({
                "ok": true,
                "stopped": true,
                "path": path,
                "note": "已开启全局急停：之后所有输入注入与 UI 动作都会被拒绝，直到调用 session_resume（或 CLI: agentdesk gate resume）"
            })))
        }
        "session_resume" => {
            let was_stopped = gate::resume_input()?;
            Ok(ToolOutput::json(json!({
                "ok": true,
                "stopped": false,
                "was_stopped": was_stopped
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

fn parse_bbox(args: &Value) -> Result<Option<Rect>> {
    let Some(b) = args.get("bbox").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let x = b
        .get("x")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| anyhow!("bbox.x 缺失或不是整数"))?;
    let y = b
        .get("y")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| anyhow!("bbox.y 缺失或不是整数"))?;
    let width = b
        .get("width")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| anyhow!("bbox.width 缺失或不是非负整数"))?;
    let height = b
        .get("height")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| anyhow!("bbox.height 缺失或不是非负整数"))?;
    if width == 0 || height == 0 {
        bail!("bbox 的 width/height 必须大于 0");
    }
    Ok(Some(Rect {
        x: i32::try_from(x).map_err(|_| anyhow!("bbox.x 超出范围"))?,
        y: i32::try_from(y).map_err(|_| anyhow!("bbox.y 超出范围"))?,
        width: u32::try_from(width).map_err(|_| anyhow!("bbox.width 超出范围"))?,
        height: u32::try_from(height).map_err(|_| anyhow!("bbox.height 超出范围"))?,
    }))
}

const DRY_RUN_NOTE: &str = "dry_run：未注入任何事件，未弹权限门";

async fn dry_run_target() -> Value {
    match tokio::time::timeout(
        std::time::Duration::from_millis(800),
        agentdesk_core::a11y::focused_window(),
    )
    .await
    .ok()
    .flatten()
    {
        Some((app, title)) => json!({"app": app, "title": title}),
        None => Value::Null,
    }
}

async fn dry_run_output(mut would: Value) -> ToolOutput {
    if let Some(obj) = would.as_object_mut() {
        obj.insert("target_window".into(), dry_run_target().await);
    }
    ToolOutput::json(json!({
        "ok": true,
        "dry_run": true,
        "would": would,
        "note": DRY_RUN_NOTE
    }))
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
            "description": "读取无障碍 UI 树（AT-SPI）。默认 scope=focused 只扫当前聚焦应用（头行标 `| scope: focused`；找不到焦点应用时回退全量并标 `| scope: all_fallback`），跨应用时显式传 scope=all；显式传 app 时按 app 过滤、忽略 scope。默认返回紧凑 DSL 文本（比 JSON 省约 5 倍 token）：首行 `#s <snapshot_id> | apps: … | scanned: …[ | trunc: true]`，之后每节点一行 `<短id> <role> \"<name>\"[ label:\"<关联标签>\"][ =\"<value>\"][ [states…]][ act:<动作…>][ key:<快捷键…>][ @x,y,w,h]`。无名输入框会自动关联同级相邻 label/static 的文本（label: 后缀，原 name 不变）。有效节点 ≤3 时头行标 `| a11y_sparse: true hint: use screenshot`（自绘界面/游戏请改用 screenshot）。短 id（如 a2/0/1）可直接回传给 ui_click / ui_set_text / ui_focus / highlight，自动配对最近一次快照。带 key: 的菜单项可直接用 key 工具发送快捷键，跳过二次 snapshot。连续操作时传 diff_from（\"latest\" 或指定 snapshot_id）只返回变化行：`+` 新增、`-` 删除、`~` 属性变化，首行 `#diff … | +a -r ~m`；无变化返回 no change；旧快照缺失/过期或变更超 70% 时自动回退全量 DSL（首行标 fallback）。format=json 返回完整结构（调试用，不支持 diff），include_bounds=true 时 DSL 行尾附 @x,y,w,h 坐标。",
            "inputSchema": {"type":"object","properties":{
                "app":{"type":"string","description":"应用名子串，如 chrome / qoder / cosmic-files；显式传入时忽略 scope"},
                "window":{"type":"string","description":"窗口标题子串"},
                "query":{"type":"string","description":"按名称/角色/内容过滤（不区分大小写）"},
                "scope":{"type":"string","enum":["focused","all"],"default":"focused","description":"focused=只扫当前聚焦应用（默认），all=扫全部应用"},
                "max_nodes":{"type":"integer","default":300},
                "max_depth":{"type":"integer","default":14},
                "include_unnamed":{"type":"boolean","default":false},
                "format":{"type":"string","enum":["dsl","json"],"default":"dsl","description":"dsl=紧凑文本（默认），json=完整结构"},
                "include_bounds":{"type":"boolean","default":false,"description":"DSL 行尾附元素屏幕坐标 @x,y,w,h（需要 highlight 或空间判断时开）"},
                "diff_from":{"type":"string","description":"增量模式：\"latest\" 与最近一次快照对比，或传具体 snapshot_id；仅 format=dsl 时生效"}
            }}
        }),
        json!({
            "name": "ui_click",
            "description": "对 ui_snapshot 返回的元素执行动作（默认 click/press/activate 优先）。不依赖鼠标坐标，Wayland 下最可靠。执行前会做观测绑定校验：元素当前的名称/角色与快照不一致则拒绝，需重新 ui_snapshot。成功后默认做稳定轮询（初始 40ms、每 60ms 采样，界面稳定即返回，上限 diff_wait_ms=500ms）并自动附带界面变化 #diff（对比最近一次快照），无需再紧跟一次 ui_snapshot；连续盲操作可传 return_diff=false 跳过。可传 expect_text 断言（快照出现该文本即提前结束轮询）。",
            "inputSchema": {"type":"object","properties":{
                "element_id":{"type":"string","description":"如 s1712345678-1234:a2/0/1，或 DSL 短路径 a2/0/1（自动配对最近一次快照）"},
                "action":{"type":"string","description":"指定动作名；缺省按 click/press/activate 顺序选择"},
                "force":{"type":"boolean","default":false,"description":"跳过观测绑定校验（元素名称本身动态变化时用）"},
                "return_diff":{"type":"boolean","default":true,"description":"成功后自动附带 #diff；false 跳过额外快照"},
                "wait_stable":{"type":"boolean","default":true,"description":"true=稳定轮询（40ms 起每 60ms 采样，界面稳定即提前结束）；false=固定等待 diff_wait_ms"},
                "diff_wait_ms":{"type":"integer","default":500,"description":"等待上限毫秒数（0–1000）；稳定轮询下通常远早于上限返回"},
                "expect_text":{"type":"string","description":"可选断言：快照出现该文本即提前结束轮询（超时不报错，正常返回当前 diff）"}
            },"required":["element_id"]}
        }),
        json!({
            "name": "ui_set_text",
            "description": "向输入控件写文本：优先无障碍 EditableText.SetTextContents，失败自动回退为聚焦+剪贴板粘贴（支持中文）。执行前会做观测绑定校验，不一致则拒绝并提示重新 ui_snapshot。成功后默认做稳定轮询（≤500ms，界面稳定即返回）并自动附带界面变化 #diff（return_diff=false 可跳过）。",
            "inputSchema": {"type":"object","properties":{
                "element_id":{"type":"string"},
                "text":{"type":"string"},
                "paste_key":{"type":"string","description":"粘贴快捷键，终端窗口用 ctrl+shift+v，默认 ctrl+v"},
                "force":{"type":"boolean","default":false,"description":"跳过观测绑定校验"},
                "return_diff":{"type":"boolean","default":true,"description":"成功后自动附带 #diff；false 跳过额外快照"},
                "wait_stable":{"type":"boolean","default":true,"description":"true=稳定轮询（40ms 起每 60ms 采样，界面稳定即提前结束）；false=固定等待 diff_wait_ms"},
                "diff_wait_ms":{"type":"integer","default":500,"description":"等待上限毫秒数（0–1000）；稳定轮询下通常远早于上限返回"},
                "expect_text":{"type":"string","description":"可选断言：快照出现该文本即提前结束轮询（超时不报错，正常返回当前 diff）"}
            },"required":["element_id","text"]}
        }),
        json!({
            "name": "ui_focus",
            "description": "把焦点移到指定元素（Component.GrabFocus）。执行前会做观测绑定校验，不一致则拒绝并提示重新 ui_snapshot。",
            "inputSchema": {"type":"object","properties":{
                "element_id":{"type":"string"},
                "force":{"type":"boolean","default":false,"description":"跳过观测绑定校验"}
            },"required":["element_id"]}
        }),
        json!({
            "name": "key",
            "description": "发送键盘组合键（uinput 内核级，Wayland 可靠）：keys 可为单个 \"ctrl+v\" 或数组 [\"ctrl+l\",\"enter\"]，gap_ms 为步骤间隔（展开弹层后建议 ≥800ms）。dry_run=true 时只校验并返回将发送的按键与目标窗口，不注入、不弹权限门。成功后默认做稳定轮询（≤500ms，界面稳定即返回）并自动附带界面变化 #diff（return_diff=false 可跳过；连续盲打建议关）。",
            "inputSchema": {"type":"object","properties":{
                "keys":{"oneOf":[{"type":"string"},{"type":"array","items":{"type":"string"}}]},
                "gap_ms":{"type":"integer","default":800},
                "dry_run":{"type":"boolean","default":false,"description":"只做参数校验并返回执行计划，不注入事件、不弹权限门"},
                "return_diff":{"type":"boolean","default":true,"description":"成功后自动附带 #diff；false 跳过额外快照"},
                "wait_stable":{"type":"boolean","default":true,"description":"true=稳定轮询（40ms 起每 60ms 采样，界面稳定即提前结束）；false=固定等待 diff_wait_ms"},
                "diff_wait_ms":{"type":"integer","default":500,"description":"等待上限毫秒数（0–1000）；稳定轮询下通常远早于上限返回"},
                "expect_text":{"type":"string","description":"可选断言：快照出现该文本即提前结束轮询（超时不报错，正常返回当前 diff）"}
            },"required":["keys"]}
        }),
        json!({
            "name": "type_text",
            "description": "输入文本 keyboard type：mode=auto 时短 ASCII 走按键、其余（含中文）走剪贴板+粘贴并自动还原剪贴板；可直接用 keys 模式强制按键。dry_run=true 时只返回将采用的模式、字符数与目标窗口，不注入、不改剪贴板、不弹权限门。成功后默认做稳定轮询（≤500ms，界面稳定即返回）并自动附带界面变化 #diff（return_diff=false 可跳过；连续盲打建议关）。",
            "inputSchema": {"type":"object","properties":{
                "text":{"type":"string"},
                "mode":{"type":"string","enum":["auto","keys","paste"],"default":"auto"},
                "paste_key":{"type":"string","default":"ctrl+v"},
                "dry_run":{"type":"boolean","default":false,"description":"只做参数校验并返回执行计划，不注入事件、不改剪贴板、不弹权限门"},
                "return_diff":{"type":"boolean","default":true,"description":"成功后自动附带 #diff；false 跳过额外快照"},
                "wait_stable":{"type":"boolean","default":true,"description":"true=稳定轮询（40ms 起每 60ms 采样，界面稳定即提前结束）；false=固定等待 diff_wait_ms"},
                "diff_wait_ms":{"type":"integer","default":500,"description":"等待上限毫秒数（0–1000）；稳定轮询下通常远早于上限返回"},
                "expect_text":{"type":"string","description":"可选断言：快照出现该文本即提前结束轮询（超时不报错，正常返回当前 diff）"}
            },"required":["text"]}
        }),
        json!({
            "name": "ime",
            "description": "输入法（fcitx5）状态与中英文切换：直接走 fcitx5 DBus（fcitx5-remote），不注入键盘、不弹权限门、结果可查。action=status 查询（state 0=关闭 1=inactive 2=active；注意状态数不能判断中英文，pinyin 等中文引擎也可能是 2，看 keyboard_layout：true=键盘布局、字母直接进应用；false=会被输入法候选拦截）；action=en 切到当前组的键盘布局（英文直输；已是键盘布局则不动）；action=zh 切到当前组内首个中文输入法（已是中文引擎则不动）；action=toggle 等同 fcitx5-remote -t（active/inactive 互换，多输入法组里 active 目标可能是上次选中的输入法，不保证一定是英文，确定中英文请用 en/zh）；action=set 按名字切（name 如 keyboard-us / pinyin / wowtype，会改变用户 Ctrl+Space 的切换目标）。切换输入法不要注入 Ctrl+Space（实测 COSMIC + GTK fcitx 模块下不生效）。",
            "inputSchema": {"type":"object","properties":{
                "action":{"type":"string","enum":["status","toggle","en","zh","set"],"default":"status"},
                "name":{"type":"string","description":"action=set 时的输入法名（fcitx5-remote -s），如 keyboard-us / pinyin / wowtype"}
            }}
        }),
        json!({
            "name": "mouse",
            "description": "鼠标注入（尽力而为）：action=move（相对 dx/dy 或 absolute+x/y）| click（button=left/right/middle，count 次数）。COSMIC 下注入常对 libcosmic 应用无效，优先用 ui_click。dry_run=true 时只校验并返回动作摘要，不注入、不弹权限门。",
            "inputSchema": {"type":"object","properties":{
                "action":{"type":"string","enum":["move","click"],"default":"move"},
                "dx":{"type":"integer"},"dy":{"type":"integer"},
                "x":{"type":"integer"},"y":{"type":"integer"},"absolute":{"type":"boolean","default":false},
                "button":{"type":"string","default":"left"},
                "count":{"type":"integer","default":1},
                "dry_run":{"type":"boolean","default":false,"description":"只做参数校验并返回执行计划，不注入事件、不弹权限门"}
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
        json!({
            "name": "highlight",
            "description": "屏幕高亮标注：在指定位置叠加醒目矩形框+文字标签（透明浮层，鼠标穿透、不抢键盘焦点），用来向用户展示「即将操作哪里」。定位用 bbox {x,y,width,height}（逻辑屏幕坐标，与 ui_snapshot/windows 返回的 bbox 一致）或 element_id（实时读取元素坐标并做观测绑定校验；标签缺省显示元素名）。duration_ms 后自动消失（默认 2500）。不需要输入权限门；agentdesk 自己的 screenshot 截图时会自动隐藏标注、截完恢复。",
            "inputSchema": {"type":"object","properties":{
                "bbox":{"type":"object","properties":{"x":{"type":"integer"},"y":{"type":"integer"},"width":{"type":"integer"},"height":{"type":"integer"}},"required":["x","y","width","height"]},
                "element_id":{"type":"string","description":"来自 ui_snapshot 的元素 id；与 bbox 二选一"},
                "text":{"type":"string","description":"标签文字；element_id 时缺省为元素名"},
                "duration_ms":{"type":"integer","default":2500,"description":"显示时长（毫秒，钳制在 500–60000）"},
                "force":{"type":"boolean","default":false,"description":"element_id 时跳过观测绑定校验"}
            }}
        }),
        json!({
            "name": "session_stop",
            "description": "全局急停：写入停止标志，之后 key / type_text / mouse / ime 切换 / ui_click / ui_focus / ui_set_text 与粘贴回退全部被拒绝（包括正在排队的权限门请求），直到 session_resume。用户要求停下或你发现操作偏离目标时立即调用。",
            "inputSchema": {"type":"object","properties":{}}
        }),
        json!({
            "name": "session_resume",
            "description": "解除全局急停：删除停止标志，恢复正常输入权限门流程。",
            "inputSchema": {"type":"object","properties":{}}
        }),
    ]
}
