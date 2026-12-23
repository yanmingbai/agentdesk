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

// ---------- fcitx5 输入法（通过 fcitx5-remote 走 DBus，不注入键盘） ----------

/// 是否为键盘布局输入法（`keyboard-*`，字母会直接进应用、不被输入法候选拦截）。
pub fn is_keyboard_layout(name: &str) -> bool {
    name.starts_with("keyboard-")
}

/// fcitx5 profile 里的一个输入法组（~/.config/fcitx5/profile）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FcitxGroup {
    pub id: usize,
    pub name: String,
    pub default_layout: Option<String>,
    pub default_im: Option<String>,
    /// 组内输入法列表（按 Items/N 的 N 升序）。
    pub items: Vec<String>,
}

/// 解析 fcitx5 profile（INI 风格，只看 Groups/* 段）。返回按组 id 升序的组列表。
pub fn parse_fcitx_profile(text: &str) -> Vec<FcitxGroup> {
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Acc {
        name: String,
        default_layout: Option<String>,
        default_im: Option<String>,
        items: BTreeMap<usize, String>,
    }

    let mut groups: BTreeMap<usize, Acc> = BTreeMap::new();
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let Some(rest) = section.strip_prefix("Groups/") else {
            continue;
        };
        if let Ok(gid) = rest.parse::<usize>() {
            // [Groups/<gid>]
            let g = groups.entry(gid).or_default();
            match key {
                "Name" => g.name = value.to_string(),
                "Default Layout" => {
                    g.default_layout = (!value.is_empty()).then(|| value.to_string())
                }
                "DefaultIM" => g.default_im = (!value.is_empty()).then(|| value.to_string()),
                _ => {}
            }
        } else {
            // [Groups/<gid>/Items/<iid>]
            let mut parts = rest.split('/');
            if let (Some(gid), Some("Items"), Some(iid)) =
                (parts.next(), parts.next(), parts.next())
            {
                if let (Ok(gid), Ok(iid)) = (gid.parse::<usize>(), iid.parse::<usize>())
                    && key == "Name"
                    && !value.is_empty()
                {
                    groups
                        .entry(gid)
                        .or_default()
                        .items
                        .insert(iid, value.to_string());
                }
            }
        }
    }
    groups
        .into_iter()
        .map(|(id, a)| FcitxGroup {
            id,
            name: a.name,
            default_layout: a.default_layout,
            default_im: a.default_im,
            items: a.items.into_values().collect(),
        })
        .collect()
}

/// 选出当前组：优先按 `fcitx5-remote -q` 返回的组名匹配，否则取 id=0/第一个组。
pub fn select_fcitx_group<'a>(
    groups: &'a [FcitxGroup],
    current: Option<&str>,
) -> Option<&'a FcitxGroup> {
    current
        .and_then(|name| groups.iter().find(|g| g.name == name))
        .or_else(|| groups.iter().find(|g| g.id == 0))
        .or_else(|| groups.first())
}

/// 组内应切到的键盘布局输入法名（DefaultIM 是 keyboard-* 则用它，否则按 Default Layout 拼，最后回退 keyboard-us）。
fn keyboard_im_of(group: Option<&FcitxGroup>) -> String {
    if let Some(g) = group {
        if let Some(im) = g.default_im.as_deref().filter(|n| is_keyboard_layout(n)) {
            return im.to_string();
        }
        if let Some(layout) = g.default_layout.as_deref().filter(|l| !l.is_empty()) {
            return format!("keyboard-{layout}");
        }
    }
    "keyboard-us".to_string()
}

/// 组内首个非键盘布局输入法（中文引擎），用于切到中文。
fn ime_im_of(group: Option<&FcitxGroup>) -> Option<String> {
    group?
        .items
        .iter()
        .find(|n| !is_keyboard_layout(n))
        .cloned()
}

fn fcitx_profile_path() -> Option<std::path::PathBuf> {
    if let Some(cfg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(std::path::PathBuf::from(cfg).join("fcitx5/profile"));
    }
    std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config/fcitx5/profile"))
}

fn load_fcitx_groups() -> Vec<FcitxGroup> {
    let Some(path) = fcitx_profile_path() else {
        return Vec::new();
    };
    match std::fs::read_to_string(path) {
        Ok(text) => parse_fcitx_profile(&text),
        Err(_) => Vec::new(),
    }
}

/// 执行 `fcitx5-remote <args>`，成功且输出非空时返回去空白后的 stdout。
async fn fcitx_remote(args: &[&str]) -> Option<String> {
    let out = run_cmd("fcitx5-remote", args, Duration::from_secs(2))
        .await
        .ok()?;
    if !out.ok() {
        return None;
    }
    let s = out.stdout.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// `fcitx5-remote` 无参数输出：0=关闭 1=inactive 2=active。
async fn fcitx_state() -> Option<u8> {
    fcitx_remote(&[]).await?.parse::<u8>().ok()
}

/// 当前输入法名（`fcitx5-remote -n`，如 wowtype / pinyin / keyboard-us）。
async fn fcitx_im_name() -> Option<String> {
    fcitx_remote(&["-n"]).await
}

/// 当前输入法组名（`fcitx5-remote -q`）。
async fn fcitx_group_name() -> Option<String> {
    fcitx_remote(&["-q"]).await
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ImeStatus {
    pub available: bool,
    /// fcitx5 状态数：0=关闭 1=inactive 2=active；fcitx5 不可用时为 null。
    /// 注意：状态数不能直接判断中英文（pinyin 等中文引擎也可以是 2），看 im / keyboard_layout。
    pub state: Option<u8>,
    /// 当前输入法名（如 wowtype / pinyin / keyboard-us）
    pub im: Option<String>,
    /// 当前是否键盘布局（true=字母直接进应用；false=会被输入法候选拦截）
    pub keyboard_layout: bool,
}

pub async fn ime_status() -> ImeStatus {
    let state = fcitx_state().await;
    let im = fcitx_im_name().await;
    let keyboard_layout = im.as_deref().map(is_keyboard_layout).unwrap_or(false);
    ImeStatus {
        available: state.is_some(),
        state,
        im,
        keyboard_layout,
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ImeOutcome {
    pub action: String,
    /// 本次操作是否真的改变了状态（im 或 state 有变化）
    pub changed: bool,
    pub status: ImeStatus,
}

async fn ime_apply(action: &str, args: &[&str]) -> Result<ImeOutcome> {
    let before = ime_status().await;
    if !before.available {
        bail!("fcitx5 不可用（确认 fcitx5 正在运行且 fcitx5-remote 在 PATH）");
    }
    let out = run_cmd("fcitx5-remote", args, Duration::from_secs(2))
        .await
        .context("fcitx5-remote 不可用（确认已安装 fcitx5）")?;
    if !out.ok() {
        bail!(
            "fcitx5-remote {} 失败: {}",
            args.join(" "),
            out.stderr.trim()
        );
    }
    let status = ime_status().await;
    let changed = before.state != status.state || before.im != status.im;
    Ok(ImeOutcome {
        action: action.to_string(),
        changed,
        status,
    })
}

/// 活跃/非活跃状态互换（`fcitx5-remote -t`，等价 Ctrl+Space）。
/// 注意：多输入法组里 active 目标可能是上次选中的输入法（如 pinyin），不保证一定是英文；
/// 要确定切到英文/中文请用 [`ime_switch_en`] / [`ime_switch_zh`]。
pub async fn ime_toggle() -> Result<ImeOutcome> {
    ime_apply("toggle", &["-t"]).await
}

/// 按输入法名切换（`fcitx5-remote -s <name>`，如 keyboard-us / pinyin / wowtype）。
pub async fn ime_set(name: &str) -> Result<ImeOutcome> {
    let name = name.trim();
    if name.is_empty() || name.chars().any(|c| c.is_whitespace()) {
        bail!("输入法名无效: {name:?}");
    }
    ime_apply("set", &["-s", name]).await
}

/// 切到键盘布局（英文直输）。已经是键盘布局时不动。
pub async fn ime_switch_en() -> Result<ImeOutcome> {
    let before = ime_status().await;
    if !before.available {
        bail!("fcitx5 不可用（确认 fcitx5 正在运行且 fcitx5-remote 在 PATH）");
    }
    if before.keyboard_layout {
        return Ok(ImeOutcome {
            action: "en".into(),
            changed: false,
            status: before,
        });
    }
    let groups = load_fcitx_groups();
    let cur = fcitx_group_name().await;
    let target = keyboard_im_of(select_fcitx_group(&groups, cur.as_deref()));
    ime_apply("en", &["-s", &target]).await
}

/// 切到当前组内首个中文输入法。已经是中文引擎时不动。
pub async fn ime_switch_zh() -> Result<ImeOutcome> {
    let before = ime_status().await;
    if !before.available {
        bail!("fcitx5 不可用（确认 fcitx5 正在运行且 fcitx5-remote 在 PATH）");
    }
    if !before.keyboard_layout {
        return Ok(ImeOutcome {
            action: "zh".into(),
            changed: false,
            status: before,
        });
    }
    let groups = load_fcitx_groups();
    let cur = fcitx_group_name().await;
    let Some(target) = ime_im_of(select_fcitx_group(&groups, cur.as_deref())) else {
        bail!(
            "fcitx5 profile 当前组里没有非键盘输入法，无法切到中文（检查 ~/.config/fcitx5/profile）"
        );
    };
    ime_apply("zh", &["-s", &target]).await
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
/// - "keys"：强制 ydotool type（按 fcitx5 状态自动临时切到键盘布局并还原原输入法）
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
        // 输入法规避：当前是输入法引擎（非 keyboard-* 布局，如 wowtype/pinyin）时，
        // 临时切到当前组的键盘布局，输完按原名还原（不假设名字一定是 pinyin）。
        let prev_im = fcitx_im_name().await;
        let intercepting = prev_im
            .as_deref()
            .map(|n| !is_keyboard_layout(n))
            .unwrap_or(false);
        let mut switched = false;
        if intercepting {
            let groups = load_fcitx_groups();
            let cur = fcitx_group_name().await;
            let target = keyboard_im_of(select_fcitx_group(&groups, cur.as_deref()));
            let _ = run_cmd("fcitx5-remote", &["-s", &target], Duration::from_secs(2)).await;
            crate::util::sleep_ms(120).await;
            switched = true;
        }
        let r = run_cmd("ydotool", &["type", "--", text], Duration::from_secs(20)).await;
        if switched {
            if let Some(prev) = prev_im.as_deref() {
                let _ = run_cmd("fcitx5-remote", &["-s", prev], Duration::from_secs(2)).await;
            }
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

    const SAMPLE_PROFILE: &str = "\
[Groups/0]
# Group Name
Name=默认
# Layout
Default Layout=us
# Default Input Method
DefaultIM=keyboard-us

[Groups/0/Items/0]
# Name
Name=wowtype
# Layout
Layout=

[Groups/0/Items/1]
Name=keyboard-us
Layout=

[Groups/0/Items/2]
Name=pinyin
Layout=

[Groups/1]
Name=第二组
Default Layout=de
DefaultIM=

[Groups/1/Items/0]
Name=keyboard-de

[GroupOrder]
0=默认
1=第二组
";

    #[test]
    fn profile_parsing_and_resolution() {
        let groups = parse_fcitx_profile(SAMPLE_PROFILE);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].id, 0);
        assert_eq!(groups[0].name, "默认");
        assert_eq!(groups[0].default_layout.as_deref(), Some("us"));
        assert_eq!(groups[0].default_im.as_deref(), Some("keyboard-us"));
        assert_eq!(groups[0].items, vec!["wowtype", "keyboard-us", "pinyin"]);
        assert_eq!(groups[1].default_im, None);
        assert_eq!(groups[1].items, vec!["keyboard-de"]);

        let g0 = select_fcitx_group(&groups, Some("默认")).unwrap();
        assert_eq!(g0.id, 0);
        let g1 = select_fcitx_group(&groups, Some("第二组")).unwrap();
        assert_eq!(g1.id, 1);
        let gx = select_fcitx_group(&groups, Some("不存在")).unwrap();
        assert_eq!(gx.id, 0);
        assert_eq!(select_fcitx_group(&groups, None).unwrap().id, 0);

        assert!(is_keyboard_layout("keyboard-us"));
        assert!(is_keyboard_layout("keyboard-de"));
        assert!(!is_keyboard_layout("wowtype"));
        assert!(!is_keyboard_layout("pinyin"));

        assert_eq!(keyboard_im_of(Some(g0)), "keyboard-us");
        assert_eq!(keyboard_im_of(Some(g1)), "keyboard-de");
        assert_eq!(keyboard_im_of(None), "keyboard-us");
        assert_eq!(ime_im_of(Some(g0)).as_deref(), Some("wowtype"));
        assert_eq!(ime_im_of(Some(g1)), None);
        assert_eq!(ime_im_of(None), None);

        assert!(parse_fcitx_profile("").is_empty());
    }
}
