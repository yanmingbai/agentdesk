use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::util::run_cmd;

#[derive(Debug, Clone, Serialize)]
pub struct SessionInfo {
    pub session_type: String,
    pub desktop: String,
    pub wayland_display: Option<String>,
    pub display: Option<String>,
    pub dbus_session: bool,
}

pub fn detect() -> SessionInfo {
    SessionInfo {
        session_type: std::env::var("XDG_SESSION_TYPE").unwrap_or_default(),
        desktop: std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        wayland_display: std::env::var("WAYLAND_DISPLAY").ok(),
        display: std::env::var("DISPLAY").ok(),
        dbus_session: std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some(),
    }
}

/// 通过 org.a11y.Bus 获取无障碍总线私有地址。
pub async fn a11y_bus_address() -> Result<String> {
    let conn = zbus::Connection::session()
        .await
        .context("连不上会话 D-Bus（确认在桌面会话中运行）")?;
    let proxy = zbus::Proxy::new(&conn, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus").await?;
    let reply = proxy
        .call_method("GetAddress", &())
        .await
        .context("org.a11y.Bus.GetAddress 调用失败（是否已装 at-spi2-core？）")?;
    let addr: String = reply.body().deserialize()?;
    Ok(addr)
}

/// 返回 (IsEnabled, ScreenReaderEnabled)。
pub async fn a11y_status() -> Result<(bool, bool)> {
    let conn = zbus::Connection::session().await?;
    let proxy = zbus::Proxy::new(&conn, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Status").await?;
    let enabled: bool = proxy.get_property("IsEnabled").await.unwrap_or(false);
    let reader: bool = proxy
        .get_property("ScreenReaderEnabled")
        .await
        .unwrap_or(false);
    Ok((enabled, reader))
}

/// 启用无障碍桥（用户态，无需 root）。GTK 的 toolkit-accessibility 顺带打开。
pub async fn enable_a11y() -> Result<()> {
    let conn = zbus::Connection::session().await?;
    let proxy = zbus::Proxy::new(&conn, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Status").await?;
    proxy
        .set_property("IsEnabled", true)
        .await
        .context("设置 org.a11y.Status.IsEnabled 失败")?;
    let _ = run_cmd(
        "gsettings",
        &[
            "set",
            "org.gnome.desktop.interface",
            "toolkit-accessibility",
            "true",
        ],
        Duration::from_secs(3),
    )
    .await;
    Ok(())
}
