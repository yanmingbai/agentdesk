use std::fmt::Write as _;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::clipboard;
use crate::util::run_cmd;

/// Linux input 键码（EV_KEY code）。覆盖常用键与标点。
pub fn key_code(name: &str) -> Option<u16> {
    let n = name.trim().to_ascii_lowercase();
    if n.chars().count() == 1 {
        let c = n.chars().next().unwrap();
        return Some(match c {
            'a' => 30,
            'b' => 48,
            'c' => 46,
            'd' => 32,
            'e' => 18,
            'f' => 33,
            'g' => 34,
            'h' => 35,
            'i' => 23,
            'j' => 36,
            'k' => 37,
            'l' => 38,
            'm' => 50,
            'n' => 49,
            'o' => 24,
            'p' => 25,
            'q' => 16,
            'r' => 19,
            's' => 31,
            't' => 20,
            'u' => 22,
            'v' => 47,
            'w' => 17,
            'x' => 45,
            'y' => 21,
            'z' => 44,
            '1' => 2,
            '2' => 3,
            '3' => 4,
            '4' => 5,
            '5' => 6,
            '6' => 7,
            '7' => 8,
            '8' => 9,
            '9' => 10,
            '0' => 11,
            '-' => 12,
            '=' => 13,
            ',' => 51,
            '.' => 52,
            '/' => 53,
            ';' => 39,
            '\'' => 40,
            '`' => 41,
            '\\' => 43,
            '[' => 26,
            ']' => 27,
            _ => return None,
        });
    }
    Some(match n.as_str() {
        "enter" | "return" => 28,
        "esc" | "escape" => 1,
        "tab" => 15,
        "space" => 57,
        "backspace" => 14,
        "delete" | "del" => 111,
        "insert" => 110,
        "home" => 102,
        "end" => 107,
        "pageup" | "pgup" => 104,
        "pagedown" | "pgdn" => 109,
        "up" => 103,
        "down" => 108,
        "left" => 105,
        "right" => 106,
        "f1" => 59,
        "f2" => 60,
        "f3" => 61,
        "f4" => 62,
        "f5" => 63,
        "f6" => 64,
        "f7" => 65,
        "f8" => 66,
        "f9" => 67,
        "f10" => 68,
        "f11" => 87,
        "f12" => 88,
        "ctrl" | "control" => 29,
        "shift" => 42,
        "alt" => 56,
        "super" | "meta" | "win" => 125,
        "capslock" => 58,
        "minus" => 12,
        "equal" => 13,
        "comma" => 51,
        "dot" | "period" => 52,
        "slash" => 53,
        "semicolon" => 39,
        "apostrophe" => 40,
        "grave" => 41,
        "backslash" => 43,
        "leftbrace" => 26,
        "rightbrace" => 27,
        "printscreen" | "print" => 99,
        _ => return None,
    })
}

/// 把 "ctrl+shift+t" 解析为 ydotool key 参数："29:1 42:1 20:1 20:0 42:0 29:0"。
pub fn build_key_sequence(combo: &str) -> Result<String> {
    let parts: Vec<&str> = combo
        .split('+')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        bail!("空按键序列");
    }
    let (mods, main) = parts.split_at(parts.len() - 1);
    let mut mod_codes = Vec::new();
    for m in mods {
        mod_codes.push(key_code(m).with_context(|| format!("未知修饰键: {m}"))?);
    }
    let main_code = key_code(main[0]).with_context(|| format!("未知按键: {}", main[0]))?;
    let mut seq = String::new();
    for c in &mod_codes {
        let _ = write!(seq, "{c}:1 ");
    }
    let _ = write!(seq, "{main_code}:1 {main_code}:0");
    for c in mod_codes.iter().rev() {
        let _ = write!(seq, " {c}:0");
    }
    Ok(seq)
}

/// 组合键序列的预检结果（不注入、不弹权限门，供 dry-run 与实际发送共用）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct KeyPlan {
    pub combos: Vec<String>,
    pub sequences: Vec<String>,
    pub gap_ms: u64,
}

pub fn plan_keys(combos: &[String], gap_ms: u64) -> Result<KeyPlan> {
    if combos.is_empty() {
        bail!("空按键序列");
    }
    let sequences = combos
        .iter()
        .map(|c| build_key_sequence(c))
        .collect::<Result<Vec<_>>>()?;
    Ok(KeyPlan {
        combos: combos.to_vec(),
        sequences,
        gap_ms,
    })
}

pub async fn send_keys(combo: &str) -> Result<String> {
    let seq = build_key_sequence(combo)?;
    crate::gate::ensure_input_allowed(&crate::gate::localized(
        format!("键盘按键：{combo}"),
        format!("Keyboard shortcut: {combo}"),
    ))
    .await?;
    run_key_seq(&seq).await?;
    Ok(seq)
}

async fn run_key_seq(seq: &str) -> Result<()> {
    let out = run_cmd("ydotool", &["key", seq], Duration::from_secs(5))
        .await
        .context("ydotool 不可用（确认已安装且 ydotoold 正在运行）")?;
    if !out.ok() {
        bail!("ydotool key 失败: {}", out.stderr.trim());
    }
    Ok(())
}

/// 连续发送多个组合键，间隔 gap_ms（展开弹层等场景建议 >= 800ms）。
pub async fn send_sequence(combos: &[String], gap_ms: u64) -> Result<Vec<String>> {
    let plan = plan_keys(combos, gap_ms)?;
    crate::gate::ensure_input_allowed(&crate::gate::localized(
        format!("键盘序列：{} 组按键", plan.combos.len()),
        if plan.combos.len() == 1 {
            "Key sequence: 1 combo".to_string()
        } else {
            format!("Key sequence: {} combos", plan.combos.len())
        },
    ))
    .await?;
    for (i, seq) in plan.sequences.iter().enumerate() {
        run_key_seq(seq).await?;
        if i + 1 < plan.sequences.len() {
            crate::util::sleep_ms(gap_ms.max(50)).await;
        }
    }
    Ok(plan.sequences)
}

async fn current_fcitx_layout() -> Option<String> {
    let out = run_cmd("fcitx5-remote", &["-n"], Duration::from_secs(2))
        .await
        .ok()?;
    if !out.ok() {
        return None;
    }
    let s = out.stdout.trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[derive(Debug, serde::Serialize)]
pub struct TypeOutcome {
    pub mode: String,
    pub chars: usize,
}

/// 文本输入的预检结果（不注入、不弹权限门，供 dry-run 与实际输入共用）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct TypePlan {
    pub mode: String,
    pub chars: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paste_key: Option<String>,
}

pub fn plan_type(text: &str, mode: &str, paste_key: Option<&str>) -> Result<TypePlan> {
    let chars = text.chars().count();
    let ascii = text.is_ascii() && !text.contains('\n') && !text.contains('\t');
    let effective = match mode.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => {
            if ascii && chars <= 40 {
                "keys"
            } else {
                "paste"
            }
        }
        "keys" => "keys",
        "paste" => "paste",
        other => bail!("未知输入模式: {other}（支持 auto/keys/paste）"),
    };
    let paste_key = if effective == "paste" {
        let pk = paste_key.unwrap_or("ctrl+v");
        build_key_sequence(pk).with_context(|| format!("粘贴快捷键无效: {pk}"))?;
        Some(pk.to_string())
    } else {
        None
    };
    Ok(TypePlan {
        mode: effective.to_string(),
        chars,
        paste_key,
    })
}

/// 文本输入。mode:
/// - "auto"（默认）：短 ASCII 走 uinput 按键，其余走剪贴板粘贴
/// - "keys"：强制 ydotool type（自动规避 fcitx5 拼音拦截）
/// - "paste"：强制剪贴板 + paste_key（默认 ctrl+v）
pub async fn type_text(text: &str, mode: &str, paste_key: Option<&str>) -> Result<TypeOutcome> {
    let plan = plan_type(text, mode, paste_key)?;
    let chars = plan.chars;
    crate::gate::ensure_input_allowed(&crate::gate::localized(
        format!("文本输入：{chars} 个字符"),
        format!("Text input: {chars} chars"),
    ))
    .await?;
    if plan.mode == "keys" {
        let prev = current_fcitx_layout().await;
        let was_pinyin = prev
            .as_deref()
            .map(|p| p.contains("pinyin"))
            .unwrap_or(false);
        if was_pinyin {
            let _ = run_cmd(
                "fcitx5-remote",
                &["-s", "keyboard-us"],
                Duration::from_secs(2),
            )
            .await;
            crate::util::sleep_ms(120).await;
        }
        let r = run_cmd("ydotool", &["type", "--", text], Duration::from_secs(20)).await;
        if was_pinyin {
            let _ = run_cmd("fcitx5-remote", &["-s", "pinyin"], Duration::from_secs(2)).await;
        }
        let out = r.context("ydotool 不可用（确认已安装且 ydotoold 正在运行）")?;
        if !out.ok() {
            bail!("ydotool type 失败: {}", out.stderr.trim());
        }
        Ok(TypeOutcome {
            mode: "keys".into(),
            chars,
        })
    } else {
        let saved = clipboard::get_text().await.ok().flatten();
        clipboard::set_text(text).await.context("写入剪贴板失败")?;
        crate::util::sleep_ms(80).await;
        let seq = build_key_sequence(plan.paste_key.as_deref().unwrap_or("ctrl+v"))?;
        run_key_seq(&seq)
            .await
            .context("发送粘贴快捷键失败（终端窗口请改用 paste_key=ctrl+shift+v）")?;
        crate::util::sleep_ms(500).await;
        if let Some(prev) = saved {
            if prev != text {
                let _ = clipboard::set_text(&prev).await;
            }
        }
        Ok(TypeOutcome {
            mode: "paste".into(),
            chars,
        })
    }
}

pub async fn mouse_move_rel(dx: i32, dy: i32) -> Result<()> {
    crate::gate::ensure_input_allowed(&crate::gate::localized(
        format!("鼠标移动：相对 ({dx}, {dy})"),
        format!("Mouse move: by ({dx}, {dy})"),
    ))
    .await?;
    let dxs = dx.to_string();
    let dys = dy.to_string();
    let out = run_cmd(
        "ydotool",
        &["mousemove", "-x", &dxs, "-y", &dys],
        Duration::from_secs(5),
    )
    .await
    .context("ydotool 不可用")?;
    if !out.ok() {
        bail!("ydotool mousemove 失败: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn mouse_move_abs(x: i32, y: i32) -> Result<()> {
    crate::gate::ensure_input_allowed(&crate::gate::localized(
        format!("鼠标移动：绝对坐标 ({x}, {y})"),
        format!("Mouse move: absolute ({x}, {y})"),
    ))
    .await?;
    let xs = x.to_string();
    let ys = y.to_string();
    let out = run_cmd(
        "ydotool",
        &["mousemove", "-a", "-x", &xs, "-y", &ys],
        Duration::from_secs(5),
    )
    .await
    .context("ydotool 不可用")?;
    if !out.ok() {
        bail!("ydotool mousemove -a 失败: {}", out.stderr.trim());
    }
    Ok(())
}

/// 校验鼠标按钮并返回 ydotool click 掩码。
pub fn mouse_button_code(button: &str) -> Result<&'static str> {
    match if button.is_empty() { "left" } else { button } {
        "left" => Ok("0x00"),
        "right" => Ok("0x01"),
        "middle" => Ok("0x02"),
        other => bail!("未知鼠标按钮: {other}（支持 left/right/middle）"),
    }
}

/// 点击。COSMIC 上对部分应用注入可能无效，UI 树动作是首选路径。
pub async fn mouse_click(button: &str, count: u32) -> Result<()> {
    let button = if button.is_empty() { "left" } else { button };
    let code = mouse_button_code(button)?;
    crate::gate::ensure_input_allowed(&crate::gate::localized(
        format!("鼠标点击：{button} ×{}", count.max(1)),
        format!("Mouse click: {button} ×{}", count.max(1)),
    ))
    .await?;
    for _ in 0..count.max(1) {
        let out = run_cmd("ydotool", &["click", code], Duration::from_secs(5))
            .await
            .context("ydotool 不可用")?;
        if !out.ok() {
            bail!("ydotool click 失败: {}", out.stderr.trim());
        }
        crate::util::sleep_ms(60).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycodes_known() {
        assert_eq!(key_code("tab"), Some(15));
        assert_eq!(key_code("Enter"), Some(28));
        assert_eq!(key_code("ctrl"), Some(29));
        assert_eq!(key_code("v"), Some(47));
        assert_eq!(key_code("esc"), Some(1));
        assert_eq!(key_code("up"), Some(103));
        assert_eq!(key_code("0"), Some(11));
        assert_eq!(key_code("-"), Some(12));
        assert_eq!(key_code("nonsense"), None);
    }

    #[test]
    fn combo_build() {
        assert_eq!(build_key_sequence("ctrl+v").unwrap(), "29:1 47:1 47:0 29:0");
        assert_eq!(
            build_key_sequence("ctrl+shift+t").unwrap(),
            "29:1 42:1 20:1 20:0 42:0 29:0"
        );
        assert!(build_key_sequence("bogus+v").is_err());
    }

    #[test]
    fn plan_validation_works() {
        let kp = plan_keys(&["ctrl+v".into(), "enter".into()], 500).unwrap();
        assert_eq!(kp.sequences.len(), 2);
        assert_eq!(kp.sequences[0], "29:1 47:1 47:0 29:0");
        assert_eq!(kp.gap_ms, 500);
        assert!(plan_keys(&[], 0).is_err());
        assert!(plan_keys(&["bogus+v".into()], 0).is_err());

        let tp = plan_type("hello", "auto", None).unwrap();
        assert_eq!(tp.mode, "keys");
        assert!(tp.paste_key.is_none());
        let tp = plan_type("你好", "auto", None).unwrap();
        assert_eq!(tp.mode, "paste");
        assert_eq!(tp.chars, 2);
        assert_eq!(tp.paste_key.as_deref(), Some("ctrl+v"));
        let long = "x".repeat(41);
        assert_eq!(plan_type(&long, "auto", None).unwrap().mode, "paste");
        let tp = plan_type("abc", "paste", Some("ctrl+shift+v")).unwrap();
        assert_eq!(tp.paste_key.as_deref(), Some("ctrl+shift+v"));
        assert!(plan_type("abc", "paste", Some("bogus+v")).is_err());
        assert!(plan_type("abc", "nonsense", None).is_err());

        assert_eq!(mouse_button_code("").unwrap(), "0x00");
        assert_eq!(mouse_button_code("right").unwrap(), "0x01");
        assert!(mouse_button_code("side").is_err());
    }
}
