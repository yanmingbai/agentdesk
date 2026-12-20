//! 输入权限门：键鼠注入前必须经用户确认（接受 / 拒绝 / 等待）。
//!
//! 配置：`~/.config/agentdesk/config.toml`（`AGENTDESK_CONFIG` 可改路径）：
//!
//! ```toml
//! [gate]
//! enabled = true        # AGENTDESK_GATE=0 可临时关闭
//! timeout_secs = 15     # 超时未操作按默认动作执行
//! default_action = "reject"   # 或 "accept"
//! ```
//!
//! 弹窗由独立进程 `agentdesk-gate` 提供（layer-shell 置顶、可拖动），
//! 本模块负责配置、排队（一次只弹一个）与退出码判定。

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

const GATE_BIN_NAME: &str = "agentdesk-gate";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DefaultAction {
    Accept,
    #[default]
    Reject,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GateSettings {
    pub enabled: bool,
    pub timeout_secs: u64,
    pub default_action: DefaultAction,
}

/// 界面语言
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Zh,
    En,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Language::Zh => "zh",
            Language::En => "en",
        }
    }

    pub fn from_code(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "chinese" => Some(Language::Zh),
            "en" | "en-us" | "english" => Some(Language::En),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub language: Language,
}

impl Default for GateSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            timeout_secs: 15,
            default_action: DefaultAction::Reject,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct FileConfig {
    #[serde(default)]
    gate: GateSettings,
    #[serde(default)]
    ui: UiSettings,
}

/// 配置文件路径：`AGENTDESK_CONFIG` > `$XDG_CONFIG_HOME/agentdesk/config.toml` > `~/.config/...`
pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("AGENTDESK_CONFIG") {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("agentdesk").join("config.toml")
}

/// 读取配置；文件缺失或损坏时回退默认值。`AGENTDESK_GATE` 环境变量优先。
pub fn load_settings() -> GateSettings {
    let mut settings = std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| toml::from_str::<FileConfig>(&s).ok())
        .map(|c| c.gate)
        .unwrap_or_default();
    if let Ok(v) = std::env::var("AGENTDESK_GATE") {
        settings.enabled = !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        );
    }
    settings
}

/// 读取界面语言；文件缺失时为中文，`AGENTDESK_LANG=zh|en` 优先。
pub fn load_language() -> Language {
    let mut lang = std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| toml::from_str::<FileConfig>(&s).ok())
        .map(|c| c.ui.language)
        .unwrap_or_default();
    if let Ok(v) = std::env::var("AGENTDESK_LANG")
        && let Some(l) = Language::from_code(&v)
    {
        lang = l;
    }
    lang
}

/// 按当前界面语言二选一取文案。
pub fn localized(zh: String, en: String) -> String {
    match load_language() {
        Language::Zh => zh,
        Language::En => en,
    }
}

/// 写回界面语言（保留文件里的其它小节与未知字段）。
pub fn save_language(language: Language) -> Result<PathBuf> {
    let path = config_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("创建配置目录 {} 失败", dir.display()))?;
    }
    let mut root: toml::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_else(|| toml::Value::Table(Default::default()));
    let table = root.as_table_mut().context("配置文件根不是 TOML 表")?;
    table.insert("ui".into(), toml::Value::try_from(UiSettings { language })?);
    std::fs::write(&path, toml::to_string_pretty(&root)?)
        .with_context(|| format!("写入配置 {} 失败", path.display()))?;
    Ok(path)
}

/// 写回配置（保留文件里的其它小节与未知字段）。
pub fn save_settings(settings: &GateSettings) -> Result<PathBuf> {
    let path = config_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("创建配置目录 {} 失败", dir.display()))?;
    }
    let mut root: toml::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_else(|| toml::Value::Table(Default::default()));
    let table = root.as_table_mut().context("配置文件根不是 TOML 表")?;
    table.insert("gate".into(), toml::Value::try_from(settings)?);
    std::fs::write(&path, toml::to_string_pretty(&root)?)
        .with_context(|| format!("写入配置 {} 失败", path.display()))?;
    Ok(path)
}

/// 定位 agentdesk-gate 可执行文件：`AGENTDESK_GATE_BIN` > 与当前程序同目录 > PATH。
pub fn gate_bin() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AGENTDESK_GATE_BIN") {
        return Some(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let cand = dir.join(GATE_BIN_NAME);
        if cand.is_file() {
            return Some(cand);
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join(GATE_BIN_NAME))
            .find(|p| p.is_file())
    })
}

fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_CACHE_HOME") {
        return PathBuf::from(dir).join("agentdesk");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".cache").join("agentdesk");
    }
    std::env::temp_dir().join("agentdesk")
}

fn lock_path() -> PathBuf {
    state_dir().join("gate.lock")
}

/// 全局急停标志文件路径：`AGENTDESK_STOP_FLAG` > XDG 缓存目录。
pub fn stop_flag_path() -> PathBuf {
    if let Some(p) = std::env::var_os("AGENTDESK_STOP_FLAG") {
        return PathBuf::from(p);
    }
    state_dir().join("input-stopped")
}

/// 全局急停是否生效（标志文件存在即生效，fail-closed）。
pub fn is_input_stopped() -> bool {
    stop_flag_path().is_file()
}

/// 写入全局急停标志；之后所有输入注入与 UI 动作都被拒绝，直到 [`resume_input`]。
pub fn stop_input(reason: &str) -> Result<PathBuf> {
    let path = stop_flag_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("创建急停标志目录 {} 失败", dir.display()))?;
    }
    let data = serde_json::json!({
        "stopped_ms": crate::util::now_ms(),
        "reason": reason,
    });
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(&data)?)
        .with_context(|| format!("写入急停标志 {} 失败", tmp.display()))?;
    std::fs::rename(&tmp, &path)
        .with_context(|| format!("写入急停标志 {} 失败", path.display()))?;
    Ok(path)
}

/// 解除全局急停；返回此前是否处于急停状态。
pub fn resume_input() -> Result<bool> {
    let path = stop_flag_path();
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(anyhow::Error::new(e))
            .with_context(|| format!("删除急停标志 {} 失败", path.display())),
    }
}

fn stopped_message(lang: Language) -> String {
    match lang {
        Language::Zh => {
            "全局急停生效中，输入操作被禁止。恢复：agentdesk gate resume（或 MCP 工具 session_resume）"
                .to_string()
        }
        Language::En => {
            "Global emergency stop is active; input operations are blocked. Resume with `agentdesk gate resume` (or MCP tool session_resume)"
                .to_string()
        }
    }
}

/// 仅检查全局急停（不弹权限门），供无障碍 UI 动作复用。
pub fn ensure_not_stopped() -> Result<()> {
    if is_input_stopped() {
        bail!(stopped_message(load_language()));
    }
    Ok(())
}

/// 独占排队锁：多个并发请求一次只弹一个窗，其余排队等待。
fn acquire_queue_lock() -> Result<std::fs::File> {
    let path = lock_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("打开权限门锁 {} 失败", path.display()))?;
    fs2::FileExt::lock_exclusive(&file)
        .with_context(|| format!("等待权限门锁 {} 失败", path.display()))?;
    Ok(file)
}

async fn focused_window_label(lang: Language) -> Option<String> {
    let (app, title) = crate::a11y::focused_window().await?;
    Some(match lang {
        Language::Zh => format!("目标窗口：{app} — {title}"),
        Language::En => format!("Target window: {app} — {title}"),
    })
}

fn rejection_message(lang: Language) -> String {
    let path = config_path();
    let path = path.display();
    match lang {
        Language::Zh => format!(
            "用户拒绝或未批准本次输入操作（agentdesk 权限门）。可调时间与默认项：{path}；临时关闭：AGENTDESK_GATE=0"
        ),
        Language::En => format!(
            "Input operation rejected or not approved by the user (agentdesk permission gate). Settings: {path}; temporarily disable with AGENTDESK_GATE=0"
        ),
    }
}

fn decide(exit_code: Option<i32>, default_action: DefaultAction, lang: Language) -> Result<()> {
    match exit_code {
        Some(0) => Ok(()),
        Some(2) => bail!(rejection_message(lang)),
        Some(other) => match lang {
            Language::Zh => bail!(
                "权限门异常退出（code={other}），已按拒绝处理。{}",
                rejection_message(lang)
            ),
            Language::En => bail!(
                "Permission gate exited abnormally (code={other}); treated as a rejection. {}",
                rejection_message(lang)
            ),
        },
        None => match default_action {
            // 被信号终止（极端情况）：保守按默认动作处理
            DefaultAction::Accept => Ok(()),
            DefaultAction::Reject => bail!(rejection_message(lang)),
        },
    }
}

/// 输入操作前调用：需要用户批准才返回 Ok。
pub async fn ensure_input_allowed(action: &str) -> Result<()> {
    let lang = load_language();
    if is_input_stopped() {
        bail!(stopped_message(lang));
    }
    let settings = load_settings();
    if !settings.enabled {
        return Ok(());
    }
    let bin = gate_bin().with_context(|| match lang {
        Language::Zh => format!(
            "权限门已启用但找不到 {GATE_BIN_NAME} 可执行文件（请重新安装，或设置 AGENTDESK_GATE=0 临时关闭）"
        ),
        Language::En => format!(
            "The permission gate is enabled but {GATE_BIN_NAME} was not found (reinstall, or set AGENTDESK_GATE=0 to disable temporarily)"
        ),
    })?;

    let _lock = tokio::task::spawn_blocking(acquire_queue_lock)
        .await
        .context("权限门排队任务失败")??;
    // 排队期间可能已被急停（如上一个弹窗点了「拒绝并停止」），拿到锁后再查一次
    if is_input_stopped() {
        bail!(stopped_message(lang));
    }

    let detail = tokio::time::timeout(Duration::from_millis(800), focused_window_label(lang))
        .await
        .ok()
        .flatten()
        .unwrap_or_default();

    let mut cmd = tokio::process::Command::new(&bin);
    cmd.arg("--action")
        .arg(action)
        .arg("--timeout-secs")
        .arg(settings.timeout_secs.to_string())
        .arg("--default")
        .arg(match settings.default_action {
            DefaultAction::Accept => "accept",
            DefaultAction::Reject => "reject",
        });
    if !detail.is_empty() {
        cmd.arg("--detail").arg(&detail);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("启动权限门 {} 失败", bin.display()))?;

    // 窗口自身负责按时超时；这里只是防呆，防止 UI 卡死导致永久挂起
    let grace = Duration::from_secs(settings.timeout_secs.saturating_add(15));
    let wait = tokio::time::timeout(grace, child.wait()).await;
    let code = match wait {
        Ok(status) => status.context("等待权限门退出失败")?.code(),
        Err(_) => {
            let _ = child.kill().await;
            match lang {
                Language::Zh => bail!(
                    "权限门无响应（{}s 未退出），已拒绝本次操作。{}",
                    settings.timeout_secs.saturating_add(15),
                    rejection_message(lang)
                ),
                Language::En => bail!(
                    "The permission gate became unresponsive (no exit within {}s); treated as a rejection. {}",
                    settings.timeout_secs.saturating_add(15),
                    rejection_message(lang)
                ),
            }
        }
    };
    decide(code, settings.default_action, lang)?;
    // 弹窗期间可能被急停（如其它进程执行了 gate stop），批准也不放行
    if is_input_stopped() {
        bail!(stopped_message(lang));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_flow() {
        let dir = std::env::temp_dir().join(format!("agentdesk-gate-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        // SAFETY: 本测试内串行设置该环境变量，不与其它测试并行争用
        unsafe { std::env::set_var("AGENTDESK_CONFIG", &path) };

        // 1) 缺文件 → 默认值
        let s = load_settings();
        assert!(s.enabled);
        assert_eq!(s.timeout_secs, 15);
        assert_eq!(s.default_action, DefaultAction::Reject);

        // 2) 文件解析
        std::fs::write(
            &path,
            "[gate]\nenabled = false\ntimeout_secs = 42\ndefault_action = \"accept\"\n",
        )
        .unwrap();
        let s = load_settings();
        assert!(!s.enabled);
        assert_eq!(s.timeout_secs, 42);
        assert_eq!(s.default_action, DefaultAction::Accept);

        // 3) 环境变量优先
        unsafe { std::env::set_var("AGENTDESK_GATE", "1") };
        assert!(load_settings().enabled);
        unsafe { std::env::remove_var("AGENTDESK_GATE") };

        // 4) 部分字段小节逐项回退默认，保存时保留未知字段
        std::fs::write(&path, "other = 1\n[gate]\ntimeout_secs = 5\n").unwrap();
        let s = load_settings();
        assert_eq!(s.timeout_secs, 5);
        assert!(s.enabled);
        let mut s = s;
        s.timeout_secs = 30;
        s.default_action = DefaultAction::Accept;
        save_settings(&s).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("other = 1"));
        let back = load_settings();
        assert_eq!(back.timeout_secs, 30);
        assert_eq!(back.default_action, DefaultAction::Accept);

        // 5) 界面语言：默认中文、文件解析、环境变量优先、保存保留 gate 小节
        assert_eq!(load_language(), Language::Zh);
        std::fs::write(
            &path,
            "[ui]\nlanguage = \"en\"\n[gate]\ntimeout_secs = 42\n",
        )
        .unwrap();
        assert_eq!(load_language(), Language::En);
        unsafe { std::env::set_var("AGENTDESK_LANG", "zh-cn") };
        assert_eq!(load_language(), Language::Zh);
        unsafe { std::env::remove_var("AGENTDESK_LANG") };
        save_language(Language::En).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[ui]"));
        assert_eq!(load_language(), Language::En);
        // 保存语言后 gate 小节仍然完好
        assert_eq!(load_settings().timeout_secs, 42);

        unsafe { std::env::remove_var("AGENTDESK_CONFIG") };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decide_maps_exit_codes() {
        assert!(decide(Some(0), DefaultAction::Reject, Language::Zh).is_ok());
        assert!(decide(Some(2), DefaultAction::Accept, Language::Zh).is_err());
        assert!(decide(Some(3), DefaultAction::Accept, Language::En).is_err());
        assert!(decide(None, DefaultAction::Accept, Language::Zh).is_ok());
        assert!(decide(None, DefaultAction::Reject, Language::En).is_err());
    }

    #[test]
    fn stop_flag_flow() {
        let dir = std::env::temp_dir().join(format!("agentdesk-stop-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let flag = dir.join("input-stopped");
        // SAFETY: 独立环境变量，仅本测试使用，不与其它测试争用
        unsafe { std::env::set_var("AGENTDESK_STOP_FLAG", &flag) };
        assert!(!is_input_stopped());
        assert!(ensure_not_stopped().is_ok());
        stop_input("test").unwrap();
        assert!(is_input_stopped());
        assert!(ensure_not_stopped().is_err());
        assert!(resume_input().unwrap());
        assert!(!is_input_stopped());
        assert!(!resume_input().unwrap());
        unsafe { std::env::remove_var("AGENTDESK_STOP_FLAG") };
        let _ = std::fs::remove_dir_all(&dir);
    }
}
