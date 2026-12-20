use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use tokio::time::timeout;
use zbus::zvariant::OwnedObjectPath;

use crate::store::{SnapshotMap, StoreEntry};
use crate::util::debug;

const I_ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const I_ACTION: &str = "org.a11y.atspi.Action";
const I_APPLICATION: &str = "org.a11y.atspi.Application";
const I_COMPONENT: &str = "org.a11y.atspi.Component";
const I_EDITABLE: &str = "org.a11y.atspi.EditableText";
const I_TEXT: &str = "org.a11y.atspi.Text";
const REGISTRY_DEST: &str = "org.a11y.atspi.Registry";
const REGISTRY_PATH: &str = "/org/a11y/atspi/accessible/root";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BBox {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Element {
    pub id: String,
    pub role: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BBox>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<String>,
    pub depth: u32,
}

#[derive(Debug, Clone)]
pub struct SnapshotOpts {
    pub app: Option<String>,
    pub window: Option<String>,
    pub query: Option<String>,
    pub max_nodes: usize,
    pub max_depth: u32,
    pub include_unnamed: bool,
}

impl Default for SnapshotOpts {
    fn default() -> Self {
        Self {
            app: None,
            window: None,
            query: None,
            max_nodes: 300,
            max_depth: 14,
            include_unnamed: false,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SnapshotOut {
    pub snapshot_id: String,
    pub apps: Vec<String>,
    pub scanned: usize,
    pub truncated: bool,
    pub nodes: Vec<Element>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowInfo {
    pub title: String,
    pub bbox: Option<BBox>,
    pub focused: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppWindows {
    pub app: String,
    pub windows: Vec<WindowInfo>,
}

#[derive(Debug, Clone)]
pub struct WaitOpts {
    pub text: Option<String>,
    pub window: Option<String>,
    pub timeout_ms: u64,
    pub interval_ms: u64,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind")]
pub enum WaitFound {
    Element {
        element: Element,
    },
    Window {
        app: String,
        title: String,
        bbox: Option<BBox>,
    },
}

/// AT-SPI 状态位（atspi-constants.h）。
const STATE_TABLE: &[(u32, &str)] = &[
    (0, "active"),
    (1, "armed"),
    (2, "busy"),
    (3, "checked"),
    (4, "collapsed"),
    (5, "defunct"),
    (6, "editable"),
    (7, "enabled"),
    (8, "expandable"),
    (9, "expanded"),
    (10, "focusable"),
    (11, "focused"),
    (12, "has_tooltip"),
    (13, "modal"),
    (16, "opaque"),
    (17, "pressed"),
    (18, "resizable"),
    (19, "selectable"),
    (20, "selected"),
    (21, "sensitive"),
    (22, "showing"),
    (24, "stale"),
    (25, "transient"),
    (27, "visible"),
    (29, "indeterminate"),
    (30, "truncated"),
    (31, "required"),
    (35, "selectable_text"),
    (36, "is_default"),
    (38, "checkable"),
    (39, "has_popup"),
];

/// 输出时保留的状态子集，避免噪音。
const STATES_KEPT: &[&str] = &[
    "enabled",
    "focused",
    "focusable",
    "editable",
    "checked",
    "pressed",
    "selected",
    "expanded",
    "modal",
    "showing",
    "selectable",
    "has_popup",
    "is_default",
];

fn role_has_text(role: &str) -> bool {
    role.contains("text") || role == "label" || role == "caption" || role == "paragraph"
}

pub struct A11yClient {
    conn: zbus::Connection,
}

impl A11yClient {
    pub async fn connect() -> Result<Self> {
        let addr = crate::env::a11y_bus_address().await?;
        let conn = zbus::connection::Builder::address(addr.as_str())
            .context("无法连接无障碍总线")?
            .build()
            .await
            .context("建立无障碍总线连接失败")?;
        Ok(Self { conn })
    }

    async fn call_raw(
        &self,
        dest: &str,
        path: &str,
        iface: &str,
        method: &str,
        body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
    ) -> Result<zbus::Message> {
        let proxy = zbus::Proxy::new(&self.conn, dest, path, iface).await?;
        let fut = proxy.call_method(method, body);
        timeout(Duration::from_millis(1500), fut)
            .await
            .map_err(|_| anyhow!("AT-SPI 调用超时: {iface}.{method} @ {path}"))?
            .map_err(|e| anyhow!("AT-SPI 调用失败 {iface}.{method}: {e}"))
    }

    pub async fn registry_children(&self) -> Result<Vec<(String, String)>> {
        let msg = self
            .call_raw(
                REGISTRY_DEST,
                REGISTRY_PATH,
                I_ACCESSIBLE,
                "GetChildren",
                &(),
            )
            .await
            .context("读取无障碍注册表失败（at-spi2-core 是否在运行？）")?;
        let arr: Vec<(String, OwnedObjectPath)> = msg.body().deserialize()?;
        Ok(arr.into_iter().map(|(d, p)| (d, p.to_string())).collect())
    }

    async fn get_children(&self, dest: &str, path: &str) -> Result<Vec<(String, String)>> {
        let msg = self
            .call_raw(dest, path, I_ACCESSIBLE, "GetChildren", &())
            .await?;
        let arr: Vec<(String, OwnedObjectPath)> = msg.body().deserialize()?;
        Ok(arr.into_iter().map(|(d, p)| (d, p.to_string())).collect())
    }

    // AT-SPI 协议里 Name 是 D-Bus 只读属性，不是方法（GetName 不存在）
    async fn get_name(&self, dest: &str, path: &str) -> String {
        let fut = async {
            let proxy = zbus::Proxy::new(&self.conn, dest, path, I_ACCESSIBLE)
                .await
                .ok()?;
            proxy.get_property::<String>("Name").await.ok()
        };
        match timeout(Duration::from_millis(1500), fut).await {
            Ok(Some(name)) => name,
            _ => String::new(),
        }
    }

    /// 应用声明的 AT-SPI 工具包名（如 "gtk" / "Chromium" / "qt"）。
    pub async fn app_toolkit(&self, dest: &str) -> String {
        let fut = async {
            let proxy = zbus::Proxy::new(&self.conn, dest, REGISTRY_PATH, I_APPLICATION)
                .await
                .ok()?;
            proxy.get_property::<String>("ToolkitName").await.ok()
        };
        match timeout(Duration::from_millis(1500), fut).await {
            Ok(Some(name)) => name,
            _ => String::new(),
        }
    }

    async fn get_role(&self, dest: &str, path: &str) -> String {
        match self
            .call_raw(dest, path, I_ACCESSIBLE, "GetRoleName", &())
            .await
        {
            Ok(msg) => msg.body().deserialize::<String>().unwrap_or_default(),
            Err(_) => String::new(),
        }
    }

    async fn get_state_raw(&self, dest: &str, path: &str) -> Vec<u32> {
        match self
            .call_raw(dest, path, I_ACCESSIBLE, "GetState", &())
            .await
        {
            Ok(msg) => msg.body().deserialize::<Vec<u32>>().unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    async fn get_actions_raw(&self, dest: &str, path: &str) -> Vec<(String, String, String)> {
        match self.call_raw(dest, path, I_ACTION, "GetActions", &()).await {
            Ok(msg) => msg.body().deserialize().unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    async fn get_actions(&self, dest: &str, path: &str) -> Vec<String> {
        self.get_actions_raw(dest, path)
            .await
            .into_iter()
            .map(|(n, _, _)| n)
            .collect()
    }

    async fn get_extents(&self, dest: &str, path: &str) -> Option<BBox> {
        // coordType: 0 = screen
        let msg = match self
            .call_raw(dest, path, I_COMPONENT, "GetExtents", &0u32)
            .await
        {
            Ok(m) => m,
            Err(e) => {
                debug(format!("GetExtents 调用失败 {dest}{path}: {e:#}"));
                return None;
            }
        };
        let body = msg.body();
        let Ok((x, y, w, h)) = body.deserialize::<(i32, i32, i32, i32)>() else {
            debug(format!("GetExtents 返回结构不符 {dest}{path}"));
            return None;
        };
        if w > 0 && h > 0 {
            return Some(BBox {
                x,
                y,
                width: w,
                height: h,
            });
        }
        None
    }

    async fn get_text_value(&self, dest: &str, path: &str) -> Option<String> {
        let msg = self
            .call_raw(dest, path, I_TEXT, "GetText", &(0i32, -1i32))
            .await
            .ok()?;
        let s: String = msg.body().deserialize().ok()?;
        if s.trim().is_empty() {
            None
        } else {
            Some(s.chars().take(400).collect())
        }
    }

    /// 遍历无障碍树并产出快照（同时返回落盘用的映射表）。
    pub async fn snapshot(&self, opts: &SnapshotOpts) -> Result<(SnapshotOut, SnapshotMap)> {
        // 未启用时自动打开（用户态、无害），并给应用一点反应时间。
        if let Ok((enabled, _)) = crate::env::a11y_status().await
            && !enabled
        {
            debug("自动启用 AT-SPI 无障碍");
            let _ = crate::env::enable_a11y().await;
            crate::util::sleep_ms(300).await;
        }

        let apps = self.registry_children().await?;
        let snap_id = crate::store::new_snapshot_id();
        let mut map: SnapshotMap = HashMap::new();
        let mut nodes: Vec<Element> = Vec::new();
        let mut apps_matched: Vec<String> = Vec::new();
        let mut scanned = 0usize;
        let mut truncated = false;

        let app_filter = opts.app.as_ref().map(|s| s.to_ascii_lowercase());
        let win_filter = opts.window.as_ref().map(|s| s.to_ascii_lowercase());
        let query = opts.query.as_ref().map(|s| s.to_ascii_lowercase());

        'apps: for (aidx, (abus, apath)) in apps.into_iter().enumerate() {
            let arole = self.get_role(&abus, &apath).await;
            if arole != "application" {
                continue;
            }
            let aname = self.get_name(&abus, &apath).await;
            if let Some(f) = &app_filter
                && !aname.to_ascii_lowercase().contains(f)
            {
                continue;
            }
            let app_children = match self.get_children(&abus, &apath).await {
                Ok(c) => c,
                Err(_) => continue,
            };
            let nodes_before = nodes.len();
            let mut queue: VecDeque<(String, String, u32, String)> = VecDeque::new();
            for (i, (cb, cp)) in app_children.into_iter().enumerate() {
                queue.push_back((cb, cp, 1, format!("a{aidx}/{i}")));
            }
            while let Some((bus, path, depth, idpath)) = queue.pop_front() {
                if map.len() >= opts.max_nodes {
                    truncated = true;
                    break 'apps;
                }
                let role = self.get_role(&bus, &path).await;
                if role.is_empty() {
                    continue;
                }
                if depth == 1
                    && let Some(f) = &win_filter
                {
                    let title = self.get_name(&bus, &path).await.to_ascii_lowercase();
                    if !title.contains(f) {
                        continue;
                    }
                }
                let name = self.get_name(&bus, &path).await;
                let raw_states = self.get_state_raw(&bus, &path).await;
                if decode_states(&raw_states).iter().any(|s| s == "defunct") {
                    continue;
                }
                let states = decode_states(&raw_states);
                let actions = self.get_actions(&bus, &path).await;
                let bbox = self.get_extents(&bus, &path).await;
                scanned += 1;
                let value = if role_has_text(&role) || states.iter().any(|s| s == "editable") {
                    self.get_text_value(&bus, &path).await
                } else {
                    None
                };
                let named = !name.trim().is_empty();
                let keep = opts.include_unnamed
                    || named
                    || !actions.is_empty()
                    || value.as_deref().is_some_and(|v| !v.is_empty())
                    || states.iter().any(|s| s == "focused")
                    || matches!(
                        role.as_str(),
                        "entry text"
                            | "text"
                            | "label"
                            | "check box"
                            | "radio button"
                            | "combo box"
                            | "slider"
                            | "spin button"
                            | "frame"
                            | "dialog"
                            | "alert"
                            | "push button"
                            | "toggle button"
                            | "menu item"
                            | "page tab"
                            | "list item"
                            | "table row"
                            | "link"
                    );
                if keep {
                    let el_id = format!("{snap_id}:{idpath}");
                    let qmatch = match &query {
                        None => true,
                        Some(q) => {
                            name.to_ascii_lowercase().contains(q)
                                || role.to_ascii_lowercase().contains(q)
                                || value
                                    .as_deref()
                                    .map(|v| v.to_ascii_lowercase().contains(q))
                                    .unwrap_or(false)
                        }
                    };
                    if qmatch {
                        nodes.push(Element {
                            id: el_id,
                            role: role.clone(),
                            name: name.clone(),
                            value,
                            bbox,
                            actions: actions.clone(),
                            states: compact_states(&states),
                            depth,
                        });
                    }
                    map.insert(
                        idpath.clone(),
                        StoreEntry {
                            bus: bus.clone(),
                            path: path.clone(),
                            role: role.clone(),
                            name: name.clone(),
                        },
                    );
                }
                if depth < opts.max_depth {
                    if let Ok(children) = self.get_children(&bus, &path).await {
                        for (i, (cb, cp)) in children.into_iter().enumerate() {
                            queue.push_back((cb, cp, depth + 1, format!("{idpath}/{i}")));
                        }
                    }
                }
            }
            if nodes.len() > nodes_before {
                apps_matched.push(if aname.is_empty() {
                    "(未命名)".to_string()
                } else {
                    aname
                });
            }
        }

        Ok((
            SnapshotOut {
                snapshot_id: snap_id,
                apps: apps_matched,
                scanned,
                truncated,
                nodes,
            },
            map,
        ))
    }

    /// 列出应用与其顶层窗口（轻量概览）。
    pub async fn windows(&self) -> Result<Vec<AppWindows>> {
        let apps = self.registry_children().await?;
        let mut out = Vec::new();
        for (abus, apath) in apps.into_iter().take(60) {
            let arole = self.get_role(&abus, &apath).await;
            if arole != "application" {
                continue;
            }
            let aname = self.get_name(&abus, &apath).await;
            let Ok(children) = self.get_children(&abus, &apath).await else {
                continue;
            };
            let mut wins = Vec::new();
            for (cb, cp) in children.into_iter().take(20) {
                let role = self.get_role(&cb, &cp).await;
                if !matches!(role.as_str(), "frame" | "dialog" | "window" | "alert") {
                    continue;
                }
                let title = self.get_name(&cb, &cp).await;
                let bbox = self.get_extents(&cb, &cp).await;
                let states = decode_states(&self.get_state_raw(&cb, &cp).await);
                let focused = states.iter().any(|s| s == "focused" || s == "active");
                wins.push(WindowInfo {
                    title,
                    bbox,
                    focused,
                });
            }
            if !wins.is_empty() {
                out.push(AppWindows {
                    app: aname,
                    windows: wins,
                });
            }
        }
        Ok(out)
    }

    /// 按窗口标题子串找窗口 bbox（用于窗口截图）。
    pub async fn find_window_bbox(&self, title_substr: &str) -> Result<(String, BBox)> {
        let needle = title_substr.to_ascii_lowercase();
        let mut best: Option<(String, BBox)> = None;
        for app in self.windows().await? {
            for w in app.windows {
                if w.title.to_ascii_lowercase().contains(&needle)
                    && let Some(bbox) = w.bbox
                {
                    let label = format!("{} — {}", app.app, w.title);
                    if best.is_none() {
                        best = Some((label.clone(), bbox));
                    }
                }
            }
        }
        best.ok_or_else(|| anyhow!("找不到标题包含「{title_substr}」且有有效坐标的窗口"))
    }

    /// 观测绑定校验：执行动作前核对元素当前的名称/角色是否仍与快照一致。
    /// 不一致或元素已不可访问时拒绝执行；`force` 为 true 时跳过校验。
    pub async fn check_observation(&self, e: &StoreEntry, force: bool) -> Result<()> {
        if force {
            return Ok(());
        }
        let live_role = self.get_role(&e.bus, &e.path).await;
        let live_name = self.get_name(&e.bus, &e.path).await;
        if live_role.is_empty() {
            bail!(
                "观测绑定校验失败：元素 {}「{}」已无法访问（可能已关闭或界面已变化）。请重新 ui_snapshot 获取最新 element_id",
                e.role,
                e.name
            );
        }
        if live_role != e.role || live_name != e.name {
            bail!(
                "观测绑定校验失败：快照为 {}「{}」，当前为 {}「{}」——界面已变化。请重新 ui_snapshot；若该元素名称本身是动态的，可传 force=true 跳过校验",
                e.role,
                e.name,
                live_role,
                live_name
            );
        }
        Ok(())
    }

    /// 元素当前的屏幕坐标（实时查询，非快照值）。
    pub async fn element_extents(&self, e: &StoreEntry) -> Option<BBox> {
        self.get_extents(&e.bus, &e.path).await
    }

    /// 对元素执行首选动作（默认 click/press/activate 优先）。
    pub async fn element_action(&self, e: &StoreEntry, action: Option<&str>) -> Result<String> {
        let acts = self.get_actions_raw(&e.bus, &e.path).await;
        if acts.is_empty() {
            bail!(
                "元素「{}」（{}）没有可执行动作，请改用坐标点击或键盘路径",
                e.name,
                e.role
            );
        }
        let idx = if let Some(want) = action {
            acts.iter()
                .position(|(n, _, _)| n.eq_ignore_ascii_case(want))
                .ok_or_else(|| {
                    anyhow!(
                        "动作 {want} 不存在，可用: {:?}",
                        acts.iter().map(|x| &x.0).collect::<Vec<_>>()
                    )
                })?
        } else {
            let prefs = [
                "click",
                "press",
                "activate",
                "toggle",
                "open",
                "jump",
                "show menu",
            ];
            let mut found = None;
            for p in prefs {
                if let Some(i) = acts.iter().position(|(n, _, _)| n.eq_ignore_ascii_case(p)) {
                    found = Some(i);
                    break;
                }
            }
            found.unwrap_or(0)
        };
        let ok = self.do_action(&e.bus, &e.path, idx as i32).await;
        if !ok {
            let _ = self
                .call_raw(&e.bus, &e.path, I_COMPONENT, "GrabFocus", &())
                .await;
            crate::util::sleep_ms(80).await;
            if !self.do_action(&e.bus, &e.path, idx as i32).await {
                bail!("DoAction「{}」返回失败（元素可能不可交互）", acts[idx].0);
            }
        }
        Ok(acts[idx].0.clone())
    }

    async fn do_action(&self, dest: &str, path: &str, idx: i32) -> bool {
        match self.call_raw(dest, path, I_ACTION, "DoAction", &idx).await {
            Ok(msg) => msg.body().deserialize().unwrap_or(false),
            Err(_) => false,
        }
    }

    pub async fn element_focus(&self, e: &StoreEntry) -> Result<bool> {
        match self
            .call_raw(&e.bus, &e.path, I_COMPONENT, "GrabFocus", &())
            .await
        {
            Ok(msg) => Ok(msg.body().deserialize().unwrap_or(false)),
            Err(_) => Ok(false),
        }
    }

    /// 尝试通过无障碍接口直接设值；false 表示需回退到键盘/粘贴路径。
    pub async fn element_set_text(&self, e: &StoreEntry, text: &str) -> Result<bool> {
        match self
            .call_raw(&e.bus, &e.path, I_EDITABLE, "SetTextContents", &text)
            .await
        {
            Ok(msg) => Ok(msg.body().deserialize().unwrap_or(false)),
            Err(_) => Ok(false),
        }
    }

    /// 轮询等待文本（或窗口标题）出现。
    pub async fn wait_for(&self, opts: &WaitOpts) -> Result<Option<WaitFound>> {
        if opts.text.is_none() && opts.window.is_none() {
            bail!("wait_for 需要至少一个条件：text 或 window");
        }
        let start = std::time::Instant::now();
        loop {
            if let Some(text) = &opts.text {
                let so = SnapshotOpts {
                    window: opts.window.clone(),
                    query: Some(text.clone()),
                    max_nodes: 400,
                    ..Default::default()
                };
                if let Ok((out, map)) = self.snapshot(&so).await {
                    if let Some(element) = out.nodes.into_iter().next() {
                        let _ = crate::store::save_snapshot(&out.snapshot_id, &map);
                        return Ok(Some(WaitFound::Element { element }));
                    }
                }
            } else if let Some(win) = &opts.window {
                let needle = win.to_ascii_lowercase();
                if let Ok(apps) = self.windows().await {
                    for a in apps {
                        for w in a.windows {
                            if w.title.to_ascii_lowercase().contains(&needle) {
                                return Ok(Some(WaitFound::Window {
                                    app: a.app,
                                    title: w.title,
                                    bbox: w.bbox,
                                }));
                            }
                        }
                    }
                }
            }
            if start.elapsed() >= Duration::from_millis(opts.timeout_ms) {
                return Ok(None);
            }
            crate::util::sleep_ms(opts.interval_ms.max(150)).await;
        }
    }
}

/// 当前聚焦窗口（应用名, 标题）；拿不到时为 None。
pub async fn focused_window() -> Option<(String, String)> {
    let client = A11yClient::connect().await.ok()?;
    let apps = client.windows().await.ok()?;
    apps.into_iter()
        .flat_map(|a| {
            let app = a.app.clone();
            a.windows
                .into_iter()
                .filter(|w| w.focused)
                .map(move |w| (app.clone(), w.title.clone()))
        })
        .next()
}

fn decode_states(words: &[u32]) -> Vec<String> {
    let mut out = Vec::new();
    for (bit, name) in STATE_TABLE {
        let w = (bit / 32) as usize;
        let b = bit % 32;
        if words.get(w).map(|v| v & (1 << b) != 0).unwrap_or(false) {
            out.push((*name).to_string());
        }
    }
    out
}

fn compact_states(states: &[String]) -> Vec<String> {
    states
        .iter()
        .filter(|s| STATES_KEPT.contains(&s.as_str()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_decode() {
        // enabled(7) + focusable(10) + showing(22)
        let word = (1u32 << 7) | (1u32 << 10) | (1u32 << 22);
        let states = decode_states(&[word, 0]);
        assert!(states.contains(&"enabled".to_string()));
        assert!(states.contains(&"focusable".to_string()));
        assert!(states.contains(&"showing".to_string()));
        assert!(!states.contains(&"focused".to_string()));
    }
}
