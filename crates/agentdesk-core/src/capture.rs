use std::io::BufWriter;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::util::{debug, newest_file_with_ext, run_cmd, strip_ansi, unique_dir};

#[derive(Debug, Clone, Serialize)]
pub struct Monitor {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct ShotRequest {
    /// full | monitor:<名称或序号>
    pub target: String,
    /// 额外裁剪（像素，基于整屏拼接图）
    pub bbox: Option<Rect>,
    /// jpeg | png
    pub format: String,
    pub quality: u8,
    pub max_width: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct ShotResult {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub target: String,
    pub crop: Option<Rect>,
    pub full_width: u32,
    pub full_height: u32,
    pub monitors: Vec<Monitor>,
}

pub async fn monitors() -> Result<Vec<Monitor>> {
    let out = run_cmd("cosmic-randr", &["list"], Duration::from_secs(5)).await?;
    if !out.ok() {
        bail!("cosmic-randr 不可用: {}", out.stderr.trim());
    }
    Ok(parse_cosmic_randr(&strip_ansi(&out.stdout)))
}

/// 解析 `cosmic-randr list` 输出（已去 ANSI）。
pub fn parse_cosmic_randr(text: &str) -> Vec<Monitor> {
    #[derive(Default)]
    struct Builder {
        name: String,
        enabled: bool,
        x: Option<i32>,
        y: Option<i32>,
        width: Option<u32>,
        height: Option<u32>,
        scale: f64,
    }

    fn finish(list: &mut Vec<Monitor>, b: Builder) {
        if !b.enabled {
            return;
        }
        if let (Some(x), Some(y), Some(width), Some(height)) = (b.x, b.y, b.width, b.height) {
            list.push(Monitor {
                name: b.name,
                x,
                y,
                width,
                height,
                scale: if b.scale > 0.0 { b.scale } else { 1.0 },
            });
        }
    }

    let mut list: Vec<Monitor> = Vec::new();
    let mut cur: Option<Builder> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if !t.contains(':') && t.ends_with("(enabled)") {
            if let Some(b) = cur.take() {
                finish(&mut list, b);
            }
            cur = Some(Builder {
                name: t.trim_end_matches("(enabled)").trim().to_string(),
                enabled: true,
                scale: 1.0,
                ..Default::default()
            });
            continue;
        }
        if !t.contains(':') && t.ends_with("(disabled)") {
            if let Some(b) = cur.take() {
                finish(&mut list, b);
            }
            cur = Some(Builder::default());
            continue;
        }
        let Some(b) = cur.as_mut() else { continue };
        if let Some(rest) = t.strip_prefix("Position:") {
            let parts: Vec<&str> = rest.split(',').collect();
            if parts.len() == 2 {
                b.x = parts[0].trim().parse().ok();
                b.y = parts[1].trim().parse().ok();
            }
        } else if let Some(rest) = t.strip_prefix("Scale:") {
            let s = rest.trim().trim_end_matches('%');
            if let Ok(v) = s.parse::<f64>() {
                b.scale = if v > 10.0 {
                    v / 100.0
                } else if v > 0.0 {
                    v
                } else {
                    1.0
                };
            }
        } else if t.contains("(current)")
            && let Some(tok) = t.split_whitespace().next()
            && let Some((w, h)) = tok.split_once('x')
            && let (Ok(w), Ok(h)) = (w.parse(), h.parse())
        {
            b.width = Some(w);
            b.height = Some(h);
        }
    }
    if let Some(b) = cur.take() {
        finish(&mut list, b);
    }
    list
}

fn clamp_rect(r: Rect, img_w: u32, img_h: u32) -> Rect {
    let x = r.x.max(0) as u32;
    let y = r.y.max(0) as u32;
    let width = r.width.min(img_w.saturating_sub(x));
    let height = r.height.min(img_h.saturating_sub(y));
    Rect {
        x: x as i32,
        y: y as i32,
        width,
        height,
    }
}

/// 用 cosmic-screenshot 免交互截整屏，再按需裁剪/缩放/编码。
pub async fn screenshot(req: &ShotRequest) -> Result<ShotResult> {
    // window:<标题子串> —— 先经无障碍树解析窗口 bbox，再按 bbox 裁剪
    let mut req = req.clone();
    if let Some(want) = req.target.strip_prefix("window:").map(str::to_owned) {
        let client = crate::a11y::A11yClient::connect()
            .await
            .context("窗口截图需要可用的无障碍树")?;
        let (_label, bbox) = client
            .find_window_bbox(&want)
            .await
            .with_context(|| format!("找不到标题包含「{want}」的窗口"))?;
        req.bbox = Some(Rect {
            x: bbox.x,
            y: bbox.y,
            width: bbox.width.max(1) as u32,
            height: bbox.height.max(1) as u32,
        });
    }
    let req = &req;
    let monitor_list = monitors().await.unwrap_or_default();
    let dir = unique_dir("shots")?;
    let dir_str = dir.to_string_lossy().into_owned();
    // 截图前让高亮标注浮层暂时隐藏，避免把标注框画进截图
    let overlays = crate::highlight::hide_for_capture();
    if overlays > 0 {
        crate::util::sleep_ms(140).await;
    }
    let out_res = run_cmd(
        "cosmic-screenshot",
        &[
            "--interactive=false",
            "--modal=false",
            "--notify=false",
            "--save-dir",
            &dir_str,
        ],
        Duration::from_secs(20),
    )
    .await;
    if overlays > 0 {
        crate::highlight::show_after_capture();
    }
    let out = out_res.context("cosmic-screenshot 不可用（本机请确认已安装 cosmic-utils）")?;
    if !out.ok() {
        bail!("cosmic-screenshot 失败: {}", out.stderr.trim());
    }
    let png = newest_file_with_ext(&dir, "png")
        .context("未找到 cosmic-screenshot 输出文件（保存目录可能被重定向）")?;
    let img = image::ImageReader::open(&png)?
        .with_guessed_format()?
        .decode()
        .context("解码截图失败")?;
    let (full_w, full_h) = (img.width(), img.height());
    debug(format!(
        "截图原始尺寸 {full_w}x{full_h}，文件 {}",
        png.display()
    ));

    let mut rect = req.bbox;
    if let Some(spec) = req.target.strip_prefix("monitor:") {
        let m = spec.trim();
        let found = m
            .parse::<usize>()
            .ok()
            .and_then(|i| monitor_list.get(i).cloned())
            .or_else(|| {
                monitor_list
                    .iter()
                    .find(|mm| mm.name.eq_ignore_ascii_case(m))
                    .cloned()
            })
            .with_context(|| {
                format!(
                    "找不到显示器「{m}」，可用: {:?}",
                    monitor_list.iter().map(|x| &x.name).collect::<Vec<_>>()
                )
            })?;
        rect = Some(Rect {
            x: found.x,
            y: found.y,
            width: found.width,
            height: found.height,
        });
    }

    let mut image = match rect {
        Some(r) => {
            let r = clamp_rect(r, full_w, full_h);
            if r.width == 0 || r.height == 0 {
                bail!("裁剪区域超出截图范围: {r:?}（整图 {full_w}x{full_h}）");
            }
            img.crop_imm(r.x as u32, r.y as u32, r.width, r.height)
        }
        None => img,
    };

    if let Some(mw) = req.max_width
        && image.width() > mw
    {
        let th = ((image.height() as u64 * mw as u64) / image.width().max(1) as u64).max(1) as u32;
        image = image.resize(mw, th, image::imageops::FilterType::Lanczos3);
    }

    let format = if req.format.eq_ignore_ascii_case("png") {
        "png"
    } else {
        "jpeg"
    };
    let out_path = dir.join(if format == "png" {
        "shot.png"
    } else {
        "shot.jpg"
    });
    if format == "png" {
        image.save(&out_path).context("保存 PNG 失败")?;
    } else {
        let file = std::fs::File::create(&out_path).context("创建 JPEG 文件失败")?;
        let mut writer = BufWriter::new(file);
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut writer,
            req.quality.clamp(30, 100),
        );
        enc.encode_image(&image).context("编码 JPEG 失败")?;
    }

    Ok(ShotResult {
        path: out_path.to_string_lossy().into_owned(),
        width: image.width(),
        height: image.height(),
        format: format.to_string(),
        target: req.target.clone(),
        crop: rect,
        full_width: full_w,
        full_height: full_h,
        monitors: monitor_list,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\u{1b}[1mHDMI-A-1\u{1b}[0m \u{1b}[1;32m(enabled)\u{1b}[1;33m\n  Scale: \u{1b}[0m100%\n  Position: \u{1b}[0m1707,0\n  Modes:\n    \u{1b}[35m1920x1080\u{1b}[0m @ \u{1b}[36m 60.000 Hz\u{1b}[0m\u{1b}[1;35m (current)\u{1b}[0m (preferred)\n\u{1b}[1mDP-2\u{1b}[0m \u{1b}[1;32m(enabled)\u{1b}[1;33m\n  Scale: \u{1b}[0m100%\n  Position: \u{1b}[0m0,0\n  Modes:\n    \u{1b}[35m1200x900\u{1b}[0m @ \u{1b}[36m 60.000 Hz\u{1b}[0m\u{1b}[1;35m (current)\u{1b}[0m\n";

    #[test]
    fn parse_randr() {
        let list = parse_cosmic_randr(&strip_ansi(SAMPLE));
        assert_eq!(list.len(), 2);
        let hdmi = list.iter().find(|m| m.name == "HDMI-A-1").unwrap();
        assert_eq!(
            (hdmi.x, hdmi.y, hdmi.width, hdmi.height),
            (1707, 0, 1920, 1080)
        );
        let dp = list.iter().find(|m| m.name == "DP-2").unwrap();
        assert_eq!((dp.x, dp.y, dp.width, dp.height), (0, 0, 1200, 900));
    }

    #[test]
    fn clamp_works() {
        let r = clamp_rect(
            Rect {
                x: -5,
                y: 100,
                width: 5000,
                height: 50,
            },
            1000,
            200,
        );
        assert_eq!(r.x, 0);
        assert_eq!(r.width, 1000);
        assert_eq!(r.height, 50);
    }
}
