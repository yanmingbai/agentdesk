use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

use crate::capture::{self, ShotRequest};
use crate::env::{self, SessionInfo};
use crate::util::run_cmd;

#[derive(Debug, Serialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub session: SessionInfo,
    pub ok: bool,
    pub checks: Vec<Check>,
}

fn check(name: &str, ok: bool, detail: impl Into<String>) -> Check {
    Check {
        name: name.to_string(),
        ok,
        detail: detail.into(),
    }
}

fn load_image(path: &str) -> Option<image::DynamicImage> {
    let reader = image::ImageReader::open(path).ok()?;
    reader.with_guessed_format().ok()?.decode().ok()
}

fn sample_brightness(path: &str) -> f64 {
    let Some(img) = load_image(path) else {
        return 0.0;
    };
    let small = img.thumbnail(32, 32).to_rgb8();
    let mut sum: u64 = 0;
    let mut n: u64 = 0;
    for p in small.pixels() {
        sum += (p[0] as u64 + p[1] as u64 + p[2] as u64) / 3;
        n += 1;
    }
    if n == 0 { 0.0 } else { sum as f64 / n as f64 }
}

fn ydotool_socket() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("YDOTOOL_SOCKET").map(PathBuf::from) {
        if p.exists() {
            return Some(p);
        }
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let p = PathBuf::from(dir).join(".ydotool_socket");
        if p.exists() {
            return Some(p);
        }
    }
    let p = PathBuf::from("/tmp/.ydotool_socket");
    p.exists().then_some(p)
}

pub async fn run(fix: bool) -> Result<DoctorReport> {
    let session = env::detect();
    let mut checks: Vec<Check> = Vec::new();

    // cosmic-screenshot
    match run_cmd("cosmic-screenshot", &["--version"], Duration::from_secs(3)).await {
        Ok(o) if o.ok() => checks.push(check(
            "cosmic-screenshot",
            true,
            o.stdout.trim().to_string(),
        )),
        Ok(o) => checks.push(check(
            "cosmic-screenshot",
            false,
            format!("版本命令失败: {}", o.stderr.trim()),
        )),
        Err(e) => checks.push(check("cosmic-screenshot", false, e.to_string())),
    }

    // 截图冒烟 + 非黑屏检测
    let shot = capture::screenshot(&ShotRequest {
        target: "full".to_string(),
        bbox: None,
        format: "jpeg".to_string(),
        quality: 60,
        max_width: Some(800),
    })
    .await;
    match shot {
        Ok(s) => {
            let bright = sample_brightness(&s.path);
            let luminance_ok = bright > 1.0 && bright < 254.0;
            checks.push(check(
                "截图冒烟",
                luminance_ok,
                format!(
                    "{}x{}，平均亮度 {:.0}{}",
                    s.width,
                    s.height,
                    bright,
                    if luminance_ok {
                        ""
                    } else {
                        "（疑似黑屏/白屏）"
                    }
                ),
            ));
        }
        Err(e) => checks.push(check("截图冒烟", false, e.to_string())),
    }

    // ydotool / ydotoold
    let pgrep = run_cmd("pgrep", &["-x", "ydotoold"], Duration::from_secs(2)).await;
    let daemon_running = pgrep.map(|o| o.ok()).unwrap_or(false);
    let sock = ydotool_socket();
    let uinput_writable = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/uinput")
        .is_ok();
    checks.push(check(
        "ydotoold",
        daemon_running || sock.is_some(),
        format!(
            "守护进程={}，套接字={}，/dev/uinput 可写={}",
            if daemon_running {
                "运行中"
            } else {
                "未运行"
            },
            sock.as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "无".into()),
            if uinput_writable { "是" } else { "否" }
        ),
    ));

    // wl-clipboard
    let wl = run_cmd("wl-copy", &["--version"], Duration::from_secs(3)).await;
    checks.push(check(
        "wl-clipboard",
        wl.map(|o| o.ok()).unwrap_or(false),
        "wl-copy / wl-paste",
    ));

    // 显示器
    match capture::monitors().await {
        Ok(ms) => checks.push(check(
            "显示器",
            !ms.is_empty(),
            ms.iter()
                .map(|m| format!("{} {}x{}+{}+{}", m.name, m.width, m.height, m.x, m.y))
                .collect::<Vec<_>>()
                .join("；"),
        )),
        Err(e) => checks.push(check("显示器", false, e.to_string())),
    }

    // 无障碍
    if fix {
        let _ = env::enable_a11y().await;
        crate::util::sleep_ms(300).await;
    }
    let (enabled, _reader) = env::a11y_status().await.unwrap_or((false, false));
    let mut a11y_apps = 0usize;
    let mut a11y_err = None;
    if enabled && let Ok(c) = crate::a11y::A11yClient::connect().await {
        match c.registry_children().await {
            Ok(apps) => a11y_apps = apps.len(),
            Err(e) => a11y_err = Some(e.to_string()),
        }
    }
    checks.push(check(
        "无障碍 AT-SPI",
        enabled && a11y_err.is_none(),
        format!(
            "IsEnabled={enabled}，已注册应用={a11y_apps}{}{}",
            if a11y_apps == 0 {
                "（为空：可稍后重试，或重启目标应用）"
            } else {
                ""
            },
            a11y_err.map(|e| format!("，错误: {e}")).unwrap_or_default()
        ),
    ));

    // 输入权限门
    {
        let settings = crate::gate::load_settings();
        let bin = crate::gate::gate_bin();
        let ok = !settings.enabled || bin.is_some();
        let detail = if settings.enabled {
            format!(
                "已启用（{}s 超时自动{}，{}）",
                settings.timeout_secs,
                match settings.default_action {
                    crate::gate::DefaultAction::Accept => "同意",
                    crate::gate::DefaultAction::Reject => "拒绝",
                },
                bin.map(|p| p.display().to_string())
                    .unwrap_or_else(|| "但找不到 agentdesk-gate".into())
            )
        } else {
            "已关闭（配置 enabled=false 或 AGENTDESK_GATE=0）".to_string()
        };
        checks.push(check("输入权限门", ok, detail));
    }

    let core_ok = [
        "cosmic-screenshot",
        "截图冒烟",
        "ydotoold",
        "无障碍 AT-SPI",
        "输入权限门",
    ]
    .iter()
    .all(|n| checks.iter().any(|c| c.name == *n && c.ok));

    Ok(DoctorReport {
        session,
        ok: core_ok,
        checks,
    })
}
