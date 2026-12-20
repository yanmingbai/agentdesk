//! 屏幕高亮标注：通过 agentdesk-gate 的 highlight 模式在屏幕上叠加矩形框 + 文字标签。
//!
//! 截图协同：标注浮层把 pid 登记在缓存目录的 highlights/ 下；截图前经 SIGUSR1
//! 通知所有标注隐藏，截完再 SIGUSR2 恢复显示，避免标注遮挡截图画面。

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::a11y::BBox;
use crate::capture::Rect;

/// 截图前通知标注隐藏的信号。
pub const SIG_HIDE: i32 = libc::SIGUSR1;
/// 截图后通知标注恢复显示的信号。
pub const SIG_SHOW: i32 = libc::SIGUSR2;
/// 高亮最短显示时长（毫秒）。
pub const MIN_DURATION_MS: u64 = 500;
/// 高亮最长显示时长（毫秒）。
pub const MAX_DURATION_MS: u64 = 60_000;
/// 高亮默认显示时长（毫秒）。
pub const DEFAULT_DURATION_MS: u64 = 2500;

#[derive(Debug, Clone, Serialize)]
pub struct HighlightShown {
    pub rect: Rect,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub duration_ms: u64,
    pub pid: u32,
}

fn registry_dir() -> Result<PathBuf> {
    let dir = crate::util::cache_dir()?.join("highlights");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// 校验 /proc/<pid>/cmdline 确实是 agentdesk 的高亮浮层进程，避免 pid 复用误伤无关进程。
fn is_highlight_process(pid: i32) -> bool {
    let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
        return false;
    };
    let args: Vec<String> = raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    let Some(exe) = args.first() else {
        return false;
    };
    let exe_name = Path::new(exe)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    exe_name.contains("agentdesk") && args.iter().any(|a| a == "--highlight")
}

/// 标注进程启动时登记自己的 pid 文件；失败返回 None（标注本身仍可显示）。
pub fn register_pid() -> Option<PathBuf> {
    let dir = registry_dir().ok()?;
    rotate_stale(&dir);
    let file = dir.join(format!("{}.pid", std::process::id()));
    std::fs::write(&file, std::process::id().to_string()).ok()?;
    Some(file)
}

fn rotate_stale(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("pid") {
            continue;
        }
        let pid = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok());
        match pid {
            Some(p) if p > 0 && is_highlight_process(p) => {}
            _ => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

pub fn unregister_pid(file: &Path) {
    let _ = std::fs::remove_file(file);
}

fn signal_overlays(sig: i32) -> usize {
    let Ok(dir) = registry_dir() else {
        return 0;
    };
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let mut notified = 0;
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("pid") {
            continue;
        }
        let Some(pid) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .filter(|p| *p > 0)
        else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        if !is_highlight_process(pid) {
            // 进程已退出或 pid 已被其它程序复用：清掉陈旧登记，不向其发信号
            let _ = std::fs::remove_file(&path);
            continue;
        }
        // SAFETY: 已校验目标为本机 agentdesk 高亮浮层进程；kill(2) 不涉及内存安全
        let rc = unsafe { libc::kill(pid, sig) };
        if rc == 0 {
            notified += 1;
        } else if std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            let _ = std::fs::remove_file(&path);
        }
    }
    notified
}

/// 截图前通知所有标注浮层隐藏，返回通知到的进程数。
pub fn hide_for_capture() -> usize {
    signal_overlays(SIG_HIDE)
}

/// 截图后通知所有标注浮层恢复显示。
pub fn show_after_capture() {
    signal_overlays(SIG_SHOW);
}

/// 拉起高亮浮层；等窗口映射后返回，期间异常退出则报错。
pub async fn show(rect: Rect, text: Option<&str>, duration_ms: u64) -> Result<HighlightShown> {
    if rect.width == 0 || rect.height == 0 {
        bail!(
            "高亮区域宽高必须大于 0（收到 {}x{}）",
            rect.width,
            rect.height
        );
    }
    let duration_ms = duration_ms.clamp(MIN_DURATION_MS, MAX_DURATION_MS);
    let text = text
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from);
    let bin = crate::gate::gate_bin()
        .context("找不到 agentdesk-gate 可执行文件（高亮标注需要它，请重新安装）")?;
    let mut cmd = tokio::process::Command::new(&bin);
    cmd.arg("--highlight")
        .arg("--x")
        .arg(rect.x.to_string())
        .arg("--y")
        .arg(rect.y.to_string())
        .arg("--width")
        .arg(rect.width.to_string())
        .arg("--height")
        .arg(rect.height.to_string())
        .arg("--duration-ms")
        .arg(duration_ms.to_string());
    if let Some(t) = &text {
        cmd.arg("--text").arg(t);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("启动高亮浮层 {} 失败", bin.display()))?;
    let pid = child.id().unwrap_or(0);
    match tokio::time::timeout(std::time::Duration::from_millis(160), child.wait()).await {
        Ok(status) => {
            let status = status.context("等待高亮浮层退出失败")?;
            bail!(
                "高亮浮层异常退出（退出码 {:?}），请确认当前有可用的 GTK/Wayland 图形会话",
                status.code()
            );
        }
        Err(_) => {
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
        }
    }
    Ok(HighlightShown {
        rect,
        text,
        duration_ms,
        pid,
    })
}

/// 所有启用显示器缩放一致且大于 1 时返回该缩放；否则 None（混合缩放无法安全换算）。
async fn uniform_display_scale() -> Option<f64> {
    let mons = crate::capture::monitors().await.ok()?;
    let first = mons.first()?;
    let scale = first.scale;
    if scale <= 1.001 {
        return None;
    }
    if mons.iter().any(|m| (m.scale - scale).abs() > 0.01) {
        return None;
    }
    Some(scale)
}

fn scale_bbox(bbox: BBox, scale: f64) -> BBox {
    let div = |v: i32| (v as f64 / scale).round() as i32;
    BBox {
        x: div(bbox.x),
        y: div(bbox.y),
        width: div(bbox.width).max(1),
        height: div(bbox.height).max(1),
    }
}

/// 解析 element_id 对应的实时屏幕位置并高亮；缺省标签为元素名称。
pub async fn show_for_element(
    entry: &crate::store::StoreEntry,
    force: bool,
    text: Option<&str>,
    duration_ms: u64,
) -> Result<HighlightShown> {
    let client = crate::a11y::A11yClient::connect().await?;
    client.check_observation(entry, force).await?;
    let mut bbox = client.element_extents(entry).await.with_context(|| {
        format!(
            "读取元素 {}「{}」屏幕坐标失败（可能已关闭或不可见）",
            entry.role, entry.name
        )
    })?;
    // Chromium/Electron 系在缩放显示器上上报的 AT-SPI 坐标是物理像素，高亮浮层按逻辑坐标绘制
    if client
        .app_toolkit(&entry.bus)
        .await
        .eq_ignore_ascii_case("chromium")
        && let Some(scale) = uniform_display_scale().await
    {
        bbox = scale_bbox(bbox, scale);
    }
    if bbox.width <= 0 || bbox.height <= 0 {
        bail!(
            "元素 {}「{}」没有可见尺寸（{}x{}）",
            entry.role,
            entry.name,
            bbox.width,
            bbox.height
        );
    }
    let rect = Rect {
        x: bbox.x,
        y: bbox.y,
        width: bbox.width as u32,
        height: bbox.height as u32,
    };
    let label = text
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            if entry.name.trim().is_empty() {
                format!("[{}]", entry.role)
            } else {
                entry.name.clone()
            }
        });
    show(rect, Some(&label), duration_ms).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_bbox_converts_physical_to_logical() {
        let b = BBox {
            x: 717,
            y: 253,
            width: 76,
            height: 42,
        };
        assert_eq!(
            scale_bbox(b, 1.5),
            BBox {
                x: 478,
                y: 169,
                width: 51,
                height: 28
            }
        );
    }
}
