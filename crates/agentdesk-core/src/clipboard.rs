use anyhow::{Result, bail};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// 读取剪贴板文本；剪贴板为空或无文本时返回 None。
pub async fn get_text() -> Result<Option<String>> {
    let out = Command::new("wl-paste")
        .arg("--no-newline")
        .stdin(Stdio::null())
        .output()
        .await?;
    if out.status.success() {
        Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
    } else {
        Ok(None)
    }
}

pub async fn set_text(text: &str) -> Result<()> {
    let mut child = Command::new("wl-copy").stdin(Stdio::piped()).spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).await?;
        drop(stdin);
    }
    let status = child.wait().await?;
    if !status.success() {
        bail!("wl-copy 退出码非零（剪贴板不可用？）");
    }
    Ok(())
}

/// 列出剪贴板中的 MIME 类型。
pub async fn list_types() -> Result<Vec<String>> {
    let out = Command::new("wl-paste")
        .arg("--list-types")
        .stdin(Stdio::null())
        .output()
        .await?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect())
}
