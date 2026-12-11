use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::process::Command;

pub fn debug_enabled() -> bool {
    std::env::var("AGENTDESK_LOG")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

pub fn debug(msg: impl std::fmt::Display) {
    if debug_enabled() {
        eprintln!("[agentdesk] {msg}");
    }
}

pub struct CmdOutput {
    pub status: std::process::ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl CmdOutput {
    pub fn ok(&self) -> bool {
        self.status.success()
    }
}

pub async fn run_cmd(program: &str, args: &[&str], timeout: Duration) -> Result<CmdOutput> {
    let fut = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output();
    match tokio::time::timeout(timeout, fut).await {
        Ok(Ok(out)) => Ok(CmdOutput {
            status: out.status,
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }),
        Ok(Err(e)) => Err(e).with_context(|| format!("无法执行 {program}（是否已安装？）")),
        Err(_) => bail!("{program} 执行超时（{}ms）", timeout.as_millis()),
    }
}

/// 去掉 ANSI 转义序列（cosmic-randr 等工具的彩色输出）。
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                for c2 in chars.by_ref() {
                    if ('@'..='~').contains(&c2) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                for c2 in chars.by_ref() {
                    if c2 == '\x07' || c2 == '\x1b' {
                        break;
                    }
                }
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    out
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn cache_dir() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".cache"));
    let dir = base.join("agentdesk");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn unique_dir(prefix: &str) -> Result<PathBuf> {
    let dir = cache_dir()?.join(format!("{prefix}-{}-{}", now_ms(), std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub async fn sleep_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

pub fn newest_file_with_ext(dir: &std::path::Path, ext: &str) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    rd.flatten()
        .filter(|e| e.path().extension().map(|x| x == ext).unwrap_or(false))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let modified = meta.modified().ok()?;
            Some((modified, e.path()))
        })
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_strip_works() {
        let input = "\u{1b}[1mHDMI-A-1\u{1b}[0m \u{1b}[1;32m(enabled)\u{1b}[1;33m";
        assert_eq!(strip_ansi(input), "HDMI-A-1 (enabled)");
    }
}
