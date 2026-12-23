use agentdesk_core::a11y::{A11yClient, SnapshotOpts, WaitOpts};
use agentdesk_core::capture::{self, Rect, ShotRequest};
use agentdesk_core::{clipboard, doctor, gate, highlight, input, store};
use anyhow::Result;
use clap::{Parser, Subcommand};
use serde_json::{Value, json};

#[derive(Parser)]
#[command(
    name = "agentdesk",
    version,
    about = "面向 AI 智能体的桌面交互 CLI：截图 / 无障碍 UI 树 / 键鼠注入 / 剪贴板"
)]
struct Cli {
    /// JSON 缩进输出
    #[arg(long, global = true)]
    pretty: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 环境自检（fix 时启用无障碍桥）
    Doctor {
        #[arg(long)]
        fix: bool,
    },
    /// 截图：full | monitor:<名称或序号>；可再加像素裁剪
    Shot {
        #[arg(long, default_value = "full")]
        target: String,
        #[arg(long)]
        x: Option<i32>,
        #[arg(long)]
        y: Option<i32>,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
        #[arg(long, default_value = "jpeg")]
        format: String,
        #[arg(long, default_value_t = 82)]
        quality: u8,
        #[arg(long)]
        max_width: Option<u32>,
    },
    /// 列出应用与顶层窗口
    Windows,
    /// 无障碍 UI 树快照（会落盘，element id 供 click/set-text/focus 使用）
    Snapshot {
        #[arg(long)]
        app: Option<String>,
        #[arg(long)]
        window: Option<String>,
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        max_nodes: Option<usize>,
        #[arg(long)]
        max_depth: Option<u32>,
        #[arg(long)]
        include_unnamed: bool,
    },
    /// 点击元素（无障碍动作；执行前做观测绑定校验）
    Click {
        element_id: String,
        #[arg(long)]
        action: Option<String>,
        /// 跳过观测绑定校验（元素名称动态变化时用）
        #[arg(long)]
        force: bool,
    },
    /// 聚焦元素（执行前做观测绑定校验）
    Focus {
        element_id: String,
        #[arg(long)]
        force: bool,
    },
    /// 向输入控件写文本（EditableText 优先，失败回退粘贴；执行前做观测绑定校验）
    SetText {
        element_id: String,
        #[arg(long)]
        text: String,
        #[arg(long)]
        paste_key: Option<String>,
        #[arg(long)]
        force: bool,
    },
    /// 发送组合键，如 key "ctrl+v" 或 key ctrl+l enter --gap-ms 800
    Key {
        keys: Vec<String>,
        #[arg(long, default_value_t = 800)]
        gap_ms: u64,
        /// 只校验并返回将发送的按键与目标窗口，不注入、不弹权限门
        #[arg(long)]
        dry_run: bool,
    },
    /// 输入文本（auto：短 ASCII 按键，其余剪贴板粘贴）
    Type {
        #[arg(long)]
        text: String,
        #[arg(long, default_value = "auto")]
        mode: String,
        #[arg(long)]
        paste_key: Option<String>,
        /// 只校验并返回执行计划，不注入、不改剪贴板、不弹权限门
        #[arg(long)]
        dry_run: bool,
    },
    /// 输入法状态与中英文切换（fcitx5-remote，不注入键盘、不弹权限门）
    Ime {
        /// status（默认）| toggle | en | zh | set
        action: Option<String>,
        /// action=set 时的输入法名，如 keyboard-us / pinyin / wowtype
        #[arg(long)]
        name: Option<String>,
    },
    /// 鼠标注入（尽力而为）
    Mouse {
        #[command(subcommand)]
        action: MouseCmd,
    },
    /// 全局急停开关：停止/恢复一切自动化输入与 UI 动作
    Gate {
        #[command(subcommand)]
        action: GateCmd,
    },
    /// 屏幕高亮标注（矩形框+文字，鼠标穿透，自动消失）
    Highlight {
        /// 来自 snapshot 的元素 id（与 x/y/width/height 二选一，实时读取坐标）
        #[arg(long)]
        element_id: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        x: Option<i32>,
        #[arg(long, allow_hyphen_values = true)]
        y: Option<i32>,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
        #[arg(long)]
        text: Option<String>,
        #[arg(long, default_value_t = 2500)]
        duration_ms: u64,
        /// element_id 时跳过观测绑定校验
        #[arg(long)]
        force: bool,
    },
    /// 剪贴板读写
    Clip {
        #[command(subcommand)]
        action: ClipCmd,
    },
    /// 等待文本或窗口出现
    Wait {
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        window: Option<String>,
        #[arg(long, default_value_t = 15000)]
        timeout_ms: u64,
        #[arg(long, default_value_t = 500)]
        interval_ms: u64,
    },
    /// 查看/修改配置（输入权限门等）
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// 打印当前配置与配置文件路径
    Get,
    /// 修改配置项：gate.enabled / gate.timeout_secs / gate.default_action / gate.trust_enabled / gate.trust_secs / ui.language
    Set { key: String, value: String },
    /// 打开图形设置窗口（空闲时调整默认动作、等待时间与免询问时长）
    Ui,
}

#[derive(Subcommand)]
enum GateCmd {
    /// 开启全局急停：拒绝所有输入注入与 UI 动作，直到 resume
    Stop,
    /// 解除全局急停
    Resume,
}

#[derive(Subcommand)]
enum MouseCmd {
    Move {
        #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
        dx: i32,
        #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
        dy: i32,
        #[arg(long)]
        absolute: bool,
        #[arg(long, allow_hyphen_values = true)]
        x: Option<i32>,
        #[arg(long, allow_hyphen_values = true)]
        y: Option<i32>,
        /// 只校验并返回动作摘要，不注入、不弹权限门
        #[arg(long)]
        dry_run: bool,
    },
    Click {
        #[arg(long, default_value = "left")]
        button: String,
        #[arg(long, default_value_t = 1)]
        count: u32,
        /// 只校验并返回动作摘要，不注入、不弹权限门
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum ClipCmd {
    Get,
    Set { text: String },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let value = run(cli.cmd).await?;
    if cli.pretty {
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        println!("{value}");
    }
    Ok(())
}

async fn dry_run_output(mut would: Value) -> Value {
    let target = match tokio::time::timeout(
        std::time::Duration::from_millis(800),
        agentdesk_core::a11y::focused_window(),
    )
    .await
    .ok()
    .flatten()
    {
        Some((app, title)) => json!({"app": app, "title": title}),
        None => Value::Null,
    };
    if let Some(obj) = would.as_object_mut() {
        obj.insert("target_window".into(), target);
        obj.insert("input_stopped".into(), json!(gate::is_input_stopped()));
    }
    json!({
        "ok": true,
        "dry_run": true,
        "would": would,
        "note": "dry_run：未注入任何事件，未弹权限门"
    })
}

async fn run(cmd: Cmd) -> Result<Value> {
    match cmd {
        Cmd::Doctor { fix } => {
            let report = doctor::run(fix).await?;
            Ok(serde_json::to_value(&report)?)
        }
        Cmd::Shot {
            target,
            x,
            y,
            width,
            height,
            format,
            quality,
            max_width,
        } => {
            let bbox = match (x, y, width, height) {
                (Some(x), Some(y), Some(width), Some(height)) => Some(Rect {
                    x,
                    y,
                    width,
                    height,
                }),
                _ => None,
            };
            let shot = capture::screenshot(&ShotRequest {
                target,
                bbox,
                format,
                quality,
                max_width,
            })
            .await?;
            Ok(serde_json::to_value(&shot)?)
        }
        Cmd::Windows => {
            let c = A11yClient::connect().await?;
            Ok(serde_json::to_value(c.windows().await?)?)
        }
        Cmd::Snapshot {
            app,
            window,
            query,
            max_nodes,
            max_depth,
            include_unnamed,
        } => {
            let opts = SnapshotOpts {
                app,
                window,
                query,
                max_nodes: max_nodes.unwrap_or(300),
                max_depth: max_depth.unwrap_or(14),
                include_unnamed,
            };
            let c = A11yClient::connect().await?;
            let (out, map) = c.snapshot(&opts).await?;
            store::save_snapshot(&out.snapshot_id, &map)?;
            Ok(serde_json::to_value(&out)?)
        }
        Cmd::Click {
            element_id,
            action,
            force,
        } => {
            gate::ensure_not_stopped()?;
            let entry = store::resolve_element(&element_id)?;
            let c = A11yClient::connect().await?;
            c.check_observation(&entry, force).await?;
            let performed = c.element_action(&entry, action.as_deref()).await?;
            Ok(json!({
                "ok": true,
                "element": {"id": element_id, "role": entry.role, "name": entry.name},
                "action": performed
            }))
        }
        Cmd::Focus { element_id, force } => {
            gate::ensure_not_stopped()?;
            let entry = store::resolve_element(&element_id)?;
            let c = A11yClient::connect().await?;
            c.check_observation(&entry, force).await?;
            let ok = c.element_focus(&entry).await?;
            Ok(json!({"ok": ok, "element": {"id": element_id}}))
        }
        Cmd::SetText {
            element_id,
            text,
            paste_key,
            force,
        } => {
            gate::ensure_not_stopped()?;
            let entry = store::resolve_element(&element_id)?;
            let c = A11yClient::connect().await?;
            c.check_observation(&entry, force).await?;
            if c.element_set_text(&entry, &text).await.unwrap_or(false) {
                return Ok(json!({"ok": true, "via": "a11y", "element": {"id": element_id}}));
            }
            let _ = c.element_focus(&entry).await;
            agentdesk_core::util::sleep_ms(120).await;
            let outcome = input::type_text(&text, "paste", paste_key.as_deref()).await?;
            Ok(
                json!({"ok": true, "via": "paste-fallback", "mode": outcome.mode, "element": {"id": element_id}}),
            )
        }
        Cmd::Key {
            keys,
            gap_ms,
            dry_run,
        } => {
            if keys.is_empty() {
                anyhow::bail!("至少给一个组合键，例如 agentdesk key \"ctrl+v\"");
            }
            if dry_run {
                let plan = input::plan_keys(&keys, gap_ms)?;
                return Ok(dry_run_output(json!({
                    "tool": "key", "keys": plan.combos, "sequences": plan.sequences, "gap_ms": plan.gap_ms
                }))
                .await);
            }
            let sent = input::send_sequence(&keys, gap_ms).await?;
            Ok(json!({"ok": true, "sent": keys, "sequences": sent}))
        }
        Cmd::Type {
            text,
            mode,
            paste_key,
            dry_run,
        } => {
            if dry_run {
                let plan = input::plan_type(&text, &mode, paste_key.as_deref())?;
                return Ok(dry_run_output(json!({
                    "tool": "type_text", "mode": plan.mode, "chars": plan.chars, "paste_key": plan.paste_key
                }))
                .await);
            }
            let outcome = input::type_text(&text, &mode, paste_key.as_deref()).await?;
            Ok(serde_json::to_value(&outcome)?)
        }
        Cmd::Ime { action, name } => {
            let action = action.unwrap_or_else(|| "status".into());
            match action.as_str() {
                "status" => {
                    let status = input::ime_status().await;
                    Ok(json!({"ok": true, "action": "status", "status": status}))
                }
                "toggle" => {
                    gate::ensure_not_stopped()?;
                    let out = input::ime_toggle().await?;
                    Ok(
                        json!({"ok": true, "action": out.action, "changed": out.changed, "status": out.status}),
                    )
                }
                "en" => {
                    gate::ensure_not_stopped()?;
                    let out = input::ime_switch_en().await?;
                    Ok(
                        json!({"ok": true, "action": out.action, "changed": out.changed, "status": out.status}),
                    )
                }
                "zh" => {
                    gate::ensure_not_stopped()?;
                    let out = input::ime_switch_zh().await?;
                    Ok(
                        json!({"ok": true, "action": out.action, "changed": out.changed, "status": out.status}),
                    )
                }
                "set" => {
                    gate::ensure_not_stopped()?;
                    let name = name.as_deref().unwrap_or_default();
                    if name.trim().is_empty() {
                        anyhow::bail!("ime set 需要 --name <输入法名>，如 --name keyboard-us");
                    }
                    let out = input::ime_set(name).await?;
                    Ok(
                        json!({"ok": true, "action": out.action, "changed": out.changed, "status": out.status}),
                    )
                }
                other => anyhow::bail!("未知 ime 动作 {other}（支持 status/toggle/en/zh/set）"),
            }
        }
        Cmd::Gate { action } => match action {
            GateCmd::Stop => {
                let path = gate::stop_input("cli: agentdesk gate stop")?;
                Ok(json!({
                    "ok": true,
                    "stopped": true,
                    "path": path,
                    "note": "已开启全局急停：之后所有输入注入与 UI 动作都会被拒绝，直到 agentdesk gate resume"
                }))
            }
            GateCmd::Resume => {
                let was_stopped = gate::resume_input()?;
                Ok(json!({"ok": true, "stopped": false, "was_stopped": was_stopped}))
            }
        },
        Cmd::Highlight {
            element_id,
            x,
            y,
            width,
            height,
            text,
            duration_ms,
            force,
        } => {
            let shown = if let Some(id) = element_id {
                let entry = store::resolve_element(&id)?;
                highlight::show_for_element(&entry, force, text.as_deref(), duration_ms).await?
            } else {
                match (x, y, width, height) {
                    (Some(x), Some(y), Some(width), Some(height)) => {
                        highlight::show(
                            Rect {
                                x,
                                y,
                                width,
                                height,
                            },
                            text.as_deref(),
                            duration_ms,
                        )
                        .await?
                    }
                    _ => anyhow::bail!(
                        "highlight 需要 --element-id 或完整的 --x --y --width --height"
                    ),
                }
            };
            Ok(json!({
                "ok": true,
                "highlight": serde_json::to_value(&shown)?,
                "note": "标注显示期间 agentdesk 自己的 shot 会自动隐藏它、截完恢复；duration_ms 后自动关闭"
            }))
        }
        Cmd::Mouse { action } => match action {
            MouseCmd::Move {
                dx,
                dy,
                absolute,
                x,
                y,
                dry_run,
            } => {
                if absolute {
                    let (ax, ay) = match (x, y) {
                        (Some(x), Some(y)) => (x, y),
                        _ => anyhow::bail!("--absolute 需要 --x 与 --y"),
                    };
                    if dry_run {
                        return Ok(dry_run_output(json!({
                            "tool": "mouse", "action": "move", "absolute": true, "x": ax, "y": ay
                        }))
                        .await);
                    }
                    input::mouse_move_abs(ax, ay).await?;
                } else {
                    if dry_run {
                        return Ok(dry_run_output(json!({
                            "tool": "mouse", "action": "move", "absolute": false, "dx": dx, "dy": dy
                        }))
                        .await);
                    }
                    input::mouse_move_rel(dx, dy).await?;
                }
                Ok(json!({"ok": true, "note": "COSMIC 下坐标点击不可靠，优先用 ui 动作"}))
            }
            MouseCmd::Click {
                button,
                count,
                dry_run,
            } => {
                if dry_run {
                    let norm = if button.is_empty() {
                        "left"
                    } else {
                        button.as_str()
                    };
                    input::mouse_button_code(norm)?;
                    return Ok(dry_run_output(json!({
                        "tool": "mouse", "action": "click", "button": norm, "count": count.max(1)
                    }))
                    .await);
                }
                input::mouse_click(&button, count).await?;
                Ok(json!({"ok": true, "note": "注入可能对部分应用无效，优先用 ui_click"}))
            }
        },
        Cmd::Clip { action } => match action {
            ClipCmd::Get => {
                let text = clipboard::get_text().await?;
                let types = clipboard::list_types().await.unwrap_or_default();
                Ok(json!({"text": text, "types": types}))
            }
            ClipCmd::Set { text } => {
                clipboard::set_text(&text).await?;
                Ok(json!({"ok": true}))
            }
        },
        Cmd::Wait {
            text,
            window,
            timeout_ms,
            interval_ms,
        } => {
            if text.is_none() && window.is_none() {
                anyhow::bail!("wait 需要 --text 或 --window");
            }
            let c = A11yClient::connect().await?;
            let found = c
                .wait_for(&WaitOpts {
                    text,
                    window,
                    timeout_ms,
                    interval_ms,
                })
                .await?;
            Ok(json!({"found": found.is_some(), "result": found}))
        }
        Cmd::Config { action } => match action {
            ConfigCmd::Get => {
                let settings = gate::load_settings();
                let trust_remaining_ms = gate::trust_remaining_ms();
                Ok(json!({
                    "path": gate::config_path(),
                    "gate": settings,
                    "ui": { "language": gate::load_language().code() },
                    "gate_bin": gate::gate_bin(),
                    "trust": {
                        "active": settings.trust_enabled && trust_remaining_ms.is_some(),
                        "remaining_secs": trust_remaining_ms.map(|ms| ms.div_ceil(1000)).unwrap_or(0),
                    },
                }))
            }
            ConfigCmd::Set { key, value } => {
                if key == "ui.language" {
                    let lang = gate::Language::from_code(&value)
                        .ok_or_else(|| anyhow::anyhow!("ui.language 需为 zh 或 en"))?;
                    let path = gate::save_language(lang)?;
                    return Ok(json!({
                        "ok": true,
                        "path": path,
                        "ui": { "language": lang.code() },
                    }));
                }
                let mut settings = gate::load_settings();
                match key.as_str() {
                    "gate.enabled" => {
                        settings.enabled = match value.as_str() {
                            "1" | "true" | "on" | "yes" => true,
                            "0" | "false" | "off" | "no" => false,
                            _ => anyhow::bail!("gate.enabled 需为 true/false"),
                        }
                    }
                    "gate.timeout_secs" => {
                        settings.timeout_secs = value
                            .parse::<u64>()
                            .map_err(|_| anyhow::anyhow!("gate.timeout_secs 需为正整数"))?
                            .max(1)
                    }
                    "gate.default_action" => {
                        settings.default_action = match value.as_str() {
                            "accept" => gate::DefaultAction::Accept,
                            "reject" => gate::DefaultAction::Reject,
                            _ => anyhow::bail!("gate.default_action 需为 accept 或 reject"),
                        }
                    }
                    "gate.trust_enabled" => {
                        settings.trust_enabled = match value.as_str() {
                            "1" | "true" | "on" | "yes" => true,
                            "0" | "false" | "off" | "no" => false,
                            _ => anyhow::bail!("gate.trust_enabled 需为 true/false"),
                        }
                    }
                    "gate.trust_secs" => {
                        settings.trust_secs = value
                            .parse::<u64>()
                            .map_err(|_| anyhow::anyhow!("gate.trust_secs 需为正整数"))?
                            .max(1)
                    }
                    other => anyhow::bail!(
                        "未知配置项 {other}（支持 gate.enabled / gate.timeout_secs / gate.default_action / gate.trust_enabled / gate.trust_secs / ui.language）"
                    ),
                }
                let path = gate::save_settings(&settings)?;
                Ok(json!({
                    "ok": true,
                    "path": path,
                    "gate": settings,
                }))
            }
            ConfigCmd::Ui => {
                let bin = gate::gate_bin().ok_or_else(|| {
                    anyhow::anyhow!("找不到 agentdesk-gate 可执行文件（请重新安装）")
                })?;
                let status = tokio::process::Command::new(&bin)
                    .arg("--settings")
                    .stdin(std::process::Stdio::null())
                    .status()
                    .await
                    .map_err(|e| anyhow::anyhow!("启动设置窗口 {} 失败: {e}", bin.display()))?;
                if !status.success() {
                    anyhow::bail!("设置窗口异常退出（code={:?}）", status.code());
                }
                Ok(json!({"ok": true}))
            }
        },
    }
}
