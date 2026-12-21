use std::collections::HashMap;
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

/// 动作自带的快捷键（来自 AT-SPI GetActions 的 keybinding 字段，已归一化为 key 工具语法）。
#[derive(Debug, Clone, Serialize)]
pub struct Shortcut {
    pub action: String,
    pub key: String,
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
    pub shortcuts: Vec<Shortcut>,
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

fn app_label(name: &str) -> String {
    if name.is_empty() {
        "(未命名)".to_string()
    } else {
        name.to_string()
    }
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
        let start = std::time::Instant::now();
        let res = timeout(Duration::from_millis(1500), fut).await;
        let elapsed = start.elapsed();
        if elapsed > Duration::from_millis(400) {
            debug(format!(
                "慢调用 {}ms: {iface}.{method} @ {dest}{path}",
                elapsed.as_millis()
            ));
        }
        res.map_err(|_| anyhow!("AT-SPI 调用超时: {iface}.{method} @ {path}"))?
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
        let start = std::time::Instant::now();
        let fut = async {
            let proxy = zbus::Proxy::new(&self.conn, dest, path, I_ACCESSIBLE)
                .await
                .ok()?;
            proxy.get_property::<String>("Name").await.ok()
        };
        let out = match timeout(Duration::from_millis(1500), fut).await {
            Ok(Some(name)) => name,
            _ => String::new(),
        };
        let elapsed = start.elapsed();
        if elapsed > Duration::from_millis(400) {
            debug(format!(
                "慢调用 {}ms: Accessible.Name @ {dest}{path}",
                elapsed.as_millis()
            ));
        }
        out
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

    /// 并发抓取一层节点（同层任务共享一条连接，上限 NODE_CONCURRENCY 个在途）。
    /// 返回与入参同序、同长的结果（抓失败的槽位为 None）。
    async fn fetch_level(
        &self,
        level: &[(String, String, u32, String)],
        max_depth: u32,
    ) -> Vec<Option<NodeData>> {
        let mut results: Vec<Option<NodeData>> = (0..level.len()).map(|_| None).collect();
        let mut set = tokio::task::JoinSet::new();
        for (idx, (bus, path, depth, idpath)) in level.iter().enumerate() {
            while set.len() >= NODE_CONCURRENCY {
                if let Some(Ok((i, d))) = set.join_next().await {
                    results[i] = d;
                }
            }
            let conn = self.conn.clone();
            let bus = bus.clone();
            let path = path.clone();
            let idpath = idpath.clone();
            let depth = *depth;
            set.spawn(async move {
                (
                    idx,
                    fetch_node(conn, bus, path, depth, idpath, max_depth).await,
                )
            });
        }
        while let Some(Ok((i, d))) = set.join_next().await {
            results[i] = d;
        }
        results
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
            let mut level: Vec<(String, String, u32, String)> = app_children
                .into_iter()
                .enumerate()
                .map(|(i, (cb, cp))| (cb, cp, 1, format!("a{aidx}/{i}")))
                .collect();
            while !level.is_empty() {
                if map.len() >= opts.max_nodes {
                    truncated = true;
                    if nodes.len() > nodes_before {
                        apps_matched.push(app_label(&aname));
                    }
                    break 'apps;
                }
                let fetched = self.fetch_level(&level, opts.max_depth).await;
                let mut next: Vec<(String, String, u32, String)> = Vec::new();
                for nd in fetched.into_iter().flatten() {
                    if nd.depth == 1
                        && let Some(f) = &win_filter
                        && !nd.name.to_ascii_lowercase().contains(f)
                    {
                        continue;
                    }
                    scanned += 1;
                    let actions: Vec<String> =
                        nd.actions.iter().map(|(n, _, _)| n.clone()).collect();
                    let shortcuts = extract_shortcuts(&nd.actions);
                    let named = !nd.name.trim().is_empty();
                    let keep = opts.include_unnamed
                        || named
                        || !actions.is_empty()
                        || nd.value.as_deref().is_some_and(|v| !v.is_empty())
                        || nd.states.iter().any(|s| s == "focused")
                        || matches!(
                            nd.role.as_str(),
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
                        if map.len() >= opts.max_nodes {
                            truncated = true;
                            if nodes.len() > nodes_before {
                                apps_matched.push(app_label(&aname));
                            }
                            break 'apps;
                        }
                        let el_id = format!("{snap_id}:{}", nd.idpath);
                        let qmatch = match &query {
                            None => true,
                            Some(q) => {
                                nd.name.to_ascii_lowercase().contains(q)
                                    || nd.role.to_ascii_lowercase().contains(q)
                                    || nd
                                        .value
                                        .as_deref()
                                        .map(|v| v.to_ascii_lowercase().contains(q))
                                        .unwrap_or(false)
                            }
                        };
                        if qmatch {
                            nodes.push(Element {
                                id: el_id,
                                role: nd.role.clone(),
                                name: nd.name.clone(),
                                value: nd.value.clone(),
                                bbox: nd.bbox,
                                actions,
                                shortcuts,
                                states: compact_states(&nd.states),
                                depth: nd.depth,
                            });
                        }
                        map.insert(
                            nd.idpath.clone(),
                            StoreEntry {
                                bus: nd.bus.clone(),
                                path: nd.path.clone(),
                                role: nd.role.clone(),
                                name: nd.name.clone(),
                            },
                        );
                    }
                    for (i, (cb, cp)) in nd.children.into_iter().enumerate() {
                        next.push((cb, cp, nd.depth + 1, format!("{}/{i}", nd.idpath)));
                    }
                }
                level = next;
            }
            if nodes.len() > nodes_before {
                apps_matched.push(app_label(&aname));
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

/// 单个节点的抓取结果（fetch_node 产出，快照按层并发时使用）。
struct NodeData {
    bus: String,
    path: String,
    depth: u32,
    idpath: String,
    role: String,
    name: String,
    states: Vec<String>,
    actions: Vec<(String, String, String)>,
    bbox: Option<BBox>,
    value: Option<String>,
    children: Vec<(String, String)>,
}

/// 同一层内并发在途的节点抓取任务数。
const NODE_CONCURRENCY: usize = 16;

/// 并发抓取单个节点：五个属性同时发 D-Bus 调用，随后按角色补文本值与子节点。
/// 节点不可访问（role 为空）或已 defunct 时返回 None。
async fn fetch_node(
    conn: zbus::Connection,
    bus: String,
    path: String,
    depth: u32,
    idpath: String,
    max_depth: u32,
) -> Option<NodeData> {
    let c = A11yClient { conn };
    // 第一阶段：只并发拿 role/name/state。死节点（role 为空或 defunct）常见于
    // Chromium 内部占位节点，对它发后续调用可能吃满 1500ms 超时，必须先挡掉。
    let (role, name, raw_states) = tokio::join!(
        c.get_role(&bus, &path),
        c.get_name(&bus, &path),
        c.get_state_raw(&bus, &path),
    );
    if role.is_empty() {
        return None;
    }
    let states = decode_states(&raw_states);
    if states.iter().any(|s| s == "defunct") {
        return None;
    }
    // 第二阶段：存活节点并发拿动作/坐标/文本/子节点。
    let need_text = role_has_text(&role) || states.iter().any(|s| s == "editable");
    let (actions, bbox, text, children) = tokio::join!(
        c.get_actions_raw(&bus, &path),
        c.get_extents(&bus, &path),
        async {
            if need_text {
                c.get_text_value(&bus, &path).await
            } else {
                None
            }
        },
        async {
            if depth < max_depth {
                c.get_children(&bus, &path).await.unwrap_or_default()
            } else {
                Vec::new()
            }
        },
    );
    Some(NodeData {
        bus,
        path,
        depth,
        idpath,
        role,
        name,
        states,
        actions,
        bbox,
        value: text,
        children,
    })
}

/// 从 GetActions 三元组 (name, description, keybinding) 中提取有效快捷键。
/// GTK 对无快捷键的动作会返回 ";;" 之类占位符，按「至少含一个字母数字」过滤。
fn extract_shortcuts(actions: &[(String, String, String)]) -> Vec<Shortcut> {
    actions
        .iter()
        .filter(|(_, _, k)| k.chars().any(|c| c.is_ascii_alphanumeric()))
        .map(|(n, _, k)| Shortcut {
            action: n.clone(),
            key: normalize_keybinding(k),
        })
        .collect()
}

/// 把 GTK 风格加速键（如 "<Control><Shift>t"）归一化为 key 工具语法（"ctrl+shift+t"）；
/// 已是加号形式的原样透传（转小写）。ATK 惯用分号作分隔（如 "<Alt>F;"），先剥掉。
fn normalize_keybinding(kb: &str) -> String {
    let kb = kb.trim().trim_matches(';').trim();
    if !kb.starts_with('<') {
        return kb.to_ascii_lowercase();
    }
    let mut mods = Vec::new();
    let mut rest = kb;
    while rest.starts_with('<') {
        let Some(end) = rest.find('>') else { break };
        let m = &rest[1..end];
        let m = m.to_ascii_lowercase();
        let norm = match m.as_str() {
            "control" | "ctrl" => "ctrl",
            "shift" => "shift",
            "alt" | "meta" | "mod1" => "alt",
            "super" | "mod4" => "super",
            _ => m.as_str(),
        };
        mods.push(norm.to_string());
        rest = rest[end + 1..].trim_start();
    }
    let key = rest.to_ascii_lowercase();
    if key.is_empty() {
        return kb.to_ascii_lowercase();
    }
    mods.push(key);
    mods.join("+")
}

/// 快照的紧凑 DSL 输出：首行头部 + 每节点一行，体积约为 JSON 的 1/5。
///
/// 行格式：`<短id> <role> "<name>"[ ="<value>"][states][ act:…][ key:…][ @x,y,w,h]`
/// 短 id 去掉了 `<snapshot_id>:` 前缀（如 `a1/0/2`），可直接回传给 ui_click 等
/// （store::resolve_element 会用最近一次落盘快照补全前缀）。
/// 完全无信息的节点（无名、无值、无有效动作、无快捷键、无状态）不输出，
/// 但仍在落盘映射里，不影响解析。
pub fn format_snapshot_dsl(out: &SnapshotOut, include_bounds: bool) -> String {
    let (header, nodes) = dsl_parts(out, include_bounds, None);
    assemble_dsl(&header, &nodes)
}

/// DSL 的拆分形式：头部行 + 实际输出给模型的有效节点列表（供落盘与增量 diff 复用）。
/// `scope_note` 附在头行（如 "scope: focused"）；有效节点 ≤3 时头行追加 a11y_sparse 提示。
pub fn dsl_parts(
    out: &SnapshotOut,
    include_bounds: bool,
    scope_note: Option<&str>,
) -> (String, Vec<crate::store::DslNode>) {
    use std::fmt::Write as _;
    let mut header = format!(
        "#s {} | apps: {} | scanned: {}",
        out.snapshot_id,
        out.apps.join(", "),
        out.scanned
    );
    if out.truncated {
        header.push_str(" | trunc: true");
    }
    if let Some(sn) = scope_note {
        let _ = write!(header, " | {sn}");
    }
    let prefix = format!("{}:", out.snapshot_id);
    let mut nodes = Vec::new();
    for (i, el) in out.nodes.iter().enumerate() {
        let short = el.id.strip_prefix(&prefix).unwrap_or(&el.id);
        let acts: Vec<&str> = el
            .actions
            .iter()
            .map(|a| a.as_str())
            .filter(|a| is_meaningful_action(a))
            .collect();
        let named = !el.name.trim().is_empty();
        let has_value = el.value.as_deref().is_some_and(|v| !v.trim().is_empty());
        if !named
            && !has_value
            && acts.is_empty()
            && el.shortcuts.is_empty()
            && el.states.is_empty()
        {
            continue;
        }
        let mut line = format!("{short} {} \"{}\"", el.role, escape_dsl(&el.name));
        if !named
            && needs_label(&el.role)
            && let Some(label) = sibling_label(&out.nodes, i)
        {
            let _ = write!(line, " label:\"{}\"", escape_dsl(&label));
        }
        if let Some(v) = &el.value {
            let _ = write!(line, " =\"{}\"", escape_dsl(v));
        }
        if !el.states.is_empty() {
            let _ = write!(line, " [{}]", el.states.join(","));
        }
        if !acts.is_empty() {
            let _ = write!(line, " act:{}", acts.join(","));
        }
        if !el.shortcuts.is_empty() {
            let keys: Vec<&str> = el.shortcuts.iter().map(|sc| sc.key.as_str()).collect();
            let _ = write!(line, " key:{}", keys.join(","));
        }
        if include_bounds && let Some(b) = el.bbox {
            let _ = write!(line, " @{},{},{},{}", b.x, b.y, b.width, b.height);
        }
        nodes.push(crate::store::DslNode {
            short_id: short.to_string(),
            line,
            role: el.role.clone(),
            name: el.name.clone(),
        });
    }
    if nodes.len() <= 3 {
        header.push_str(" | a11y_sparse: true hint: use screenshot");
    }
    (header, nodes)
}

/// 无名时值得关联紧邻 label 的输入类角色。
fn needs_label(role: &str) -> bool {
    matches!(role, "entry" | "text" | "combo box" | "password text")
}

/// 为无名输入类节点找同父兄弟中最近的 label/static 文本（先前向、后后向）。
/// 只用于渲染提示，不改写节点 name（观测绑定校验仍按原始 name 比对）。
fn sibling_label(nodes: &[Element], idx: usize) -> Option<String> {
    let parent = nodes[idx].id.rsplit_once('/')?.0;
    let candidate =
        |e: &Element| matches!(e.role.as_str(), "label" | "static") && !e.name.trim().is_empty();
    let sibling = |e: &Element| e.id.rsplit_once('/').is_some_and(|(p, _)| p == parent);
    let hit = (0..idx)
        .rev()
        .find(|&j| sibling(&nodes[j]) && candidate(&nodes[j]))
        .or_else(|| (idx + 1..nodes.len()).find(|&j| sibling(&nodes[j]) && candidate(&nodes[j])))?;
    Some(nodes[hit].name.chars().take(80).collect())
}

/// 头部 + 节点行拼成完整 DSL 文本。
pub fn assemble_dsl(header: &str, nodes: &[crate::store::DslNode]) -> String {
    let mut s = String::with_capacity(header.len() + nodes.len() * 48 + 1);
    s.push_str(header);
    for n in nodes {
        s.push('\n');
        s.push_str(&n.line);
    }
    s
}

/// 增量 diff：以短 id 为键对比前后两次 DSL 有效节点。
/// `+` 新增、`-` 删除（只留 id/role/name）、`~` 渲染行有变化；无变化时单行说明。
/// 变更行数超过当前节点数的 70% 视为界面大改（切窗口/标签页），回退输出全量 DSL。
pub fn format_snapshot_diff(
    prev: &[crate::store::DslNode],
    curr: &[crate::store::DslNode],
    prev_id: &str,
    curr_id: &str,
    full_dsl: &str,
) -> String {
    let prev_map: HashMap<&str, &crate::store::DslNode> =
        prev.iter().map(|n| (n.short_id.as_str(), n)).collect();
    let curr_map: HashMap<&str, &crate::store::DslNode> =
        curr.iter().map(|n| (n.short_id.as_str(), n)).collect();
    let (mut added, mut removed, mut changed) = (0usize, 0usize, 0usize);
    let mut lines: Vec<String> = Vec::new();
    for n in curr {
        match prev_map.get(n.short_id.as_str()) {
            None => {
                added += 1;
                lines.push(format!("+ {}", n.line));
            }
            Some(p) if p.line != n.line => {
                changed += 1;
                lines.push(format!("~ {}", n.line));
            }
            Some(_) => {}
        }
    }
    for p in prev {
        if !curr_map.contains_key(p.short_id.as_str()) {
            removed += 1;
            lines.push(format!(
                "- {} {} \"{}\"",
                p.short_id,
                p.role,
                escape_dsl(&p.name)
            ));
        }
    }
    let total = added + removed + changed;
    if total == 0 {
        return format!("#diff {prev_id} -> {curr_id} | no change");
    }
    if total * 10 > curr.len() * 7 {
        return mark_fallback(full_dsl, "full");
    }
    let mut s = format!("#diff {prev_id} -> {curr_id} | +{added} -{removed} ~{changed}");
    for l in &lines {
        s.push('\n');
        s.push_str(l);
    }
    s
}

/// 在全量 DSL 的首行追加 `| fallback: <tag>` 标记。
pub fn mark_fallback(dsl: &str, tag: &str) -> String {
    match dsl.split_once('\n') {
        Some((h, rest)) => format!("{h} | fallback: {tag}\n{rest}"),
        None => format!("{dsl} | fallback: {tag}"),
    }
}

/// 执行类工具（ui_click/ui_set_text/key/type_text）成功后的自动 diff。
/// `wait_stable=true`（默认）时做轻量稳定轮询：初始等 40ms，之后每 60ms 采样一次
/// 目标应用（基准快照仅含单应用时限定该应用）的 DSL 行集合，「相比基准已变化且
/// 连续两次采样一致」即提前停止；`expect_text` 传入时改为「快照包含该文本」即停。
/// `max_wait_ms` 为等待上限（钳 ≤1000），超时用最后一次采样正常出 diff（可能 no change）。
/// `wait_stable=false` 走固定 sleep(max_wait_ms) 后单次采样。
/// 无基准（prev_id 为 None）时什么都不做；任何失败只返回 `diff_error: …` 附注，
/// 绝不让已成功的动作变成工具报错。
pub async fn post_action_diff(
    prev_id: Option<String>,
    max_wait_ms: u64,
    wait_stable: bool,
    expect_text: Option<&str>,
) -> Option<String> {
    let pid = prev_id?;
    let prev = match crate::store::load_dsl(&pid) {
        Ok(p) => p,
        Err(e) => return Some(format!("diff_error: {e:#}")),
    };
    let max_wait = max_wait_ms.min(1000);
    let opts = SnapshotOpts {
        app: if prev.apps.len() == 1 {
            Some(prev.apps[0].clone())
        } else {
            None
        },
        ..Default::default()
    };
    let prev_sig = lines_signature(&prev.nodes);
    let pulled = async {
        let c = A11yClient::connect().await?;
        crate::util::sleep_ms(if wait_stable { 40 } else { max_wait }).await;
        let start = std::time::Instant::now();
        let mut last_sig: Option<String> = None;
        let (mut out, mut map) = c.snapshot(&opts).await?;
        loop {
            let (_, nodes) = dsl_parts(&out, false, None);
            let sig = lines_signature(&nodes);
            let elapsed = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            if stable_stop(
                expect_text,
                &sig,
                &prev_sig,
                last_sig.as_deref(),
                elapsed,
                max_wait,
            ) {
                break;
            }
            last_sig = Some(sig);
            crate::util::sleep_ms(60).await;
            (out, map) = c.snapshot(&opts).await?;
        }
        crate::store::save_snapshot(&out.snapshot_id, &map)?;
        let (header, nodes) = dsl_parts(&out, false, None);
        let full = assemble_dsl(&header, &nodes);
        let curr = crate::store::DslSnapshot {
            apps: out.apps.clone(),
            nodes,
        };
        crate::store::save_dsl(&out.snapshot_id, &curr)?;
        Ok::<_, anyhow::Error>(format_snapshot_diff(
            &prev.nodes,
            &curr.nodes,
            &pid,
            &out.snapshot_id,
            &full,
        ))
    }
    .await;
    match pulled {
        Ok(text) => Some(text),
        Err(e) => Some(format!("diff_error: {e:#}")),
    }
}

/// 节点行集合的对比签名（稳定轮询用）。
fn lines_signature(nodes: &[crate::store::DslNode]) -> String {
    nodes
        .iter()
        .map(|n| n.line.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 轮询停止判定（纯函数，供单测）：
/// - 有 expect_text：当前快照文本包含它即停，否则等到超时；
/// - 无：相比基准已变化且与上一次采样一致即停，或超时停。
pub fn stable_stop(
    expect_text: Option<&str>,
    curr: &str,
    prev: &str,
    last: Option<&str>,
    elapsed_ms: u64,
    max_wait_ms: u64,
) -> bool {
    if let Some(e) = expect_text {
        return curr.contains(e) || elapsed_ms >= max_wait_ms;
    }
    (curr != prev && Some(curr) == last) || elapsed_ms >= max_wait_ms
}

/// 合并执行摘要与 diff：正常 diff 空一行拼接；diff_error 直接在末尾附一行；无 diff 原样返回。
pub fn merge_action_output(summary: &str, diff: Option<&str>) -> String {
    match diff {
        None => summary.to_string(),
        Some(d) if d.starts_with("diff_error") => format!("{summary}\n{d}"),
        Some(d) => format!("{summary}\n\n{d}"),
    }
}

/// 动作名是否有效：过滤空串与 GTK 占位垃圾（如 ";;"），只认含字母数字的。
fn is_meaningful_action(a: &str) -> bool {
    a.chars().any(|c| c.is_ascii_alphanumeric())
}

/// DSL 单行结构内的字符串转义：换行/回车/引号/反斜杠。
fn escape_dsl(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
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

    #[test]
    fn keybinding_normalize() {
        assert_eq!(normalize_keybinding("<Control>q"), "ctrl+q");
        assert_eq!(normalize_keybinding("<Alt>F4"), "alt+f4");
        assert_eq!(normalize_keybinding("<Control><Shift>z"), "ctrl+shift+z");
        assert_eq!(normalize_keybinding("<Super>a"), "super+a");
        assert_eq!(normalize_keybinding("ctrl+shift+t"), "ctrl+shift+t");
        assert_eq!(normalize_keybinding("F10"), "f10");
        assert_eq!(normalize_keybinding("<Alt>F;"), "alt+f");
        assert_eq!(normalize_keybinding("<Control>"), "<control>");
    }

    #[test]
    fn shortcuts_extracted() {
        let acts = vec![
            ("click".to_string(), String::new(), String::new()),
            ("open".to_string(), String::new(), "<Control>o".to_string()),
            ("click".to_string(), String::new(), ";;".to_string()),
        ];
        let sc = extract_shortcuts(&acts);
        assert_eq!(sc.len(), 1);
        assert_eq!(sc[0].action, "open");
        assert_eq!(sc[0].key, "ctrl+o");
    }

    fn el(id: &str, role: &str, name: &str) -> Element {
        Element {
            id: id.to_string(),
            role: role.to_string(),
            name: name.to_string(),
            value: None,
            bbox: None,
            actions: Vec::new(),
            shortcuts: Vec::new(),
            states: Vec::new(),
            depth: 1,
        }
    }

    #[test]
    fn dsl_format() {
        let mut frame = el("s1-1:a1/0", "frame", "Clash Verge");
        frame.bbox = Some(BBox {
            x: 0,
            y: 0,
            width: 940,
            height: 576,
        });
        // 无名、无值、动作全是空串/占位垃圾、无状态 → 应被跳过
        let mut junk = el("s1-1:a2/0/0", "panel", "");
        junk.actions = vec!["".to_string(), ";;".to_string()];
        let mut entry = el("s1-1:a2/1", "entry", "地址栏");
        entry.value = Some("第一行\n\"引号\"".to_string());
        entry.states = vec!["enabled".to_string(), "focused".to_string()];
        let mut menu = el("s1-1:a5/0", "menu", "文件");
        menu.actions = vec!["<Alt>F;".to_string()];
        menu.shortcuts = vec![Shortcut {
            action: "<Alt>F;".to_string(),
            key: "alt+f".to_string(),
        }];
        let button = el("s1-1:a5/1", "push button", "确定");
        let out = SnapshotOut {
            snapshot_id: "s1-1".to_string(),
            apps: vec!["clash-verge".to_string(), "firefox".to_string()],
            scanned: 5,
            truncated: true,
            nodes: vec![frame, junk, entry, menu, button],
        };
        assert_eq!(
            format_snapshot_dsl(&out, false),
            "#s s1-1 | apps: clash-verge, firefox | scanned: 5 | trunc: true\n\
             a1/0 frame \"Clash Verge\"\n\
             a2/1 entry \"地址栏\" =\"第一行\\n\\\"引号\\\"\" [enabled,focused]\n\
             a5/0 menu \"文件\" act:<Alt>F; key:alt+f\n\
             a5/1 push button \"确定\""
        );
        let with_bounds = format_snapshot_dsl(&out, true);
        assert!(with_bounds.contains("a1/0 frame \"Clash Verge\" @0,0,940,576"));
        assert!(!with_bounds.contains("a2/0/0"));
    }

    #[test]
    fn app_label_fallback() {
        assert_eq!(app_label(""), "(未命名)");
        assert_eq!(app_label("firefox"), "firefox");
    }

    fn dn(id: &str, role: &str, name: &str) -> crate::store::DslNode {
        crate::store::DslNode {
            short_id: id.to_string(),
            line: format!("{id} {role} \"{}\"", escape_dsl(name)),
            role: role.to_string(),
            name: name.to_string(),
        }
    }

    #[test]
    fn diff_no_change() {
        let a = vec![dn("a1/0", "frame", "W")];
        assert_eq!(
            format_snapshot_diff(&a, &a, "s1", "s2", "FULL"),
            "#diff s1 -> s2 | no change"
        );
    }

    #[test]
    fn diff_add_remove_change() {
        // 10 个稳定节点垫底，保证变更占比不触发 70% 回退
        let stable: Vec<_> = (0..10)
            .map(|i| dn(&format!("a1/{i}"), "panel", "p"))
            .collect();
        let mut prev = stable.clone();
        prev.push(dn("a1/del", "button", "旧按钮"));
        let mut curr = stable;
        curr[5].line.push_str(" [focused]"); // 渲染行变化 → ~
        curr.push(dn("a1/new", "button", "新按钮")); // → +
        let out = format_snapshot_diff(&prev, &curr, "s1", "s2", "FULL");
        let head = out.lines().next().unwrap();
        assert_eq!(head, "#diff s1 -> s2 | +1 -1 ~1");
        assert!(out.contains("+ a1/new button \"新按钮\""));
        assert!(out.contains("- a1/del button \"旧按钮\""));
        assert!(out.contains("~ a1/5 panel \"p\" [focused]"));
        assert_eq!(out.lines().count(), 4);
    }

    #[test]
    fn diff_fallback_full_on_big_change() {
        let prev = vec![dn("a9/0", "frame", "别的窗口")];
        let curr: Vec<_> = (0..10)
            .map(|i| dn(&format!("a1/{i}"), "panel", "p"))
            .collect();
        let full = "#s s2 | apps: x | scanned: 10\na1/0 panel \"p\"";
        let out = format_snapshot_diff(&prev, &curr, "s1", "s2", full);
        assert_eq!(
            out,
            "#s s2 | apps: x | scanned: 10 | fallback: full\na1/0 panel \"p\""
        );
    }

    #[test]
    fn fallback_marker() {
        assert_eq!(
            mark_fallback("#s x | scanned: 1\nline", "missing_prev"),
            "#s x | scanned: 1 | fallback: missing_prev\nline"
        );
        assert_eq!(mark_fallback("#s x", "full"), "#s x | fallback: full");
    }

    #[test]
    fn merge_output() {
        assert_eq!(merge_action_output("{\"ok\":true}", None), "{\"ok\":true}");
        assert_eq!(
            merge_action_output("{\"ok\":true}", Some("#diff a -> b | no change")),
            "{\"ok\":true}\n\n#diff a -> b | no change"
        );
        assert_eq!(
            merge_action_output("{\"ok\":true}", Some("diff_error: 快照过期")),
            "{\"ok\":true}\ndiff_error: 快照过期"
        );
    }

    /// return_diff=false（prev_id=None）时不触发任何快照/总线访问
    #[tokio::test]
    async fn post_diff_none_is_noop() {
        assert!(post_action_diff(None, 0, true, None).await.is_none());
    }

    /// 基准快照不存在/过期时只附 diff_error，不报错（CI 无总线也能跑：load 先失败）
    #[tokio::test]
    async fn post_diff_missing_prev_notes_error() {
        let out = post_action_diff(Some("s1-2-3".to_string()), 0, true, None).await;
        let out = out.expect("应有 diff_error 附注");
        assert!(out.starts_with("diff_error:"), "实际: {out}");
    }

    #[test]
    fn label_association() {
        let label = el("s1-1:a1/0/0", "label", "用户名");
        let mut entry = el("s1-1:a1/0/1", "entry", "");
        entry.states = vec!["focused".to_string()];
        // 不相邻的 label（不同父）不应被关联
        let far_label = el("s1-1:a1/9/0", "label", "别的");
        let out = SnapshotOut {
            snapshot_id: "s1-1".to_string(),
            apps: vec!["app".to_string()],
            scanned: 3,
            truncated: false,
            nodes: vec![label, entry, far_label, el("s1-1:a1/9/1", "panel", "凑数")],
        };
        let (_, nodes) = dsl_parts(&out, false, None);
        let entry_line = nodes.iter().find(|n| n.short_id == "a1/0/1").unwrap();
        assert_eq!(
            entry_line.line,
            "a1/0/1 entry \"\" label:\"用户名\" [focused]"
        );
        assert_eq!(entry_line.name, "", "原始 name 不应被改写");
        assert!(!entry_line.line.contains("别的"));
    }

    #[test]
    fn sparse_marker() {
        let few = SnapshotOut {
            snapshot_id: "s1-1".to_string(),
            apps: vec!["app".to_string()],
            scanned: 40,
            truncated: false,
            nodes: vec![el("s1-1:a1/0", "frame", "W"), el("s1-1:a1/1", "panel", "P")],
        };
        let (header, _) = dsl_parts(&few, false, None);
        assert!(
            header.ends_with("| a11y_sparse: true hint: use screenshot"),
            "{header}"
        );
        let (header, nodes) = dsl_parts(&few, false, Some("scope: focused"));
        assert!(
            header.contains("| scope: focused | a11y_sparse"),
            "{header}"
        );
        assert_eq!(nodes.len(), 2);
        // >3 个有效节点不触发
        let many = SnapshotOut {
            nodes: vec![
                el("s1-1:a1/0", "frame", "W"),
                el("s1-1:a1/1", "panel", "P"),
                el("s1-1:a1/2", "button", "B"),
                el("s1-1:a1/3", "button", "C"),
            ],
            ..few
        };
        let (header, _) = dsl_parts(&many, false, None);
        assert!(!header.contains("a11y_sparse"), "{header}");
    }

    #[test]
    fn stable_stop_machine() {
        // 与基准一致 → 不停（未超时）
        assert!(!stable_stop(None, "a", "a", Some("a"), 100, 500));
        // 变了但只采样一次 → 不停
        assert!(!stable_stop(None, "b", "a", None, 100, 500));
        // 变了且连续两次一致 → 提前停
        assert!(stable_stop(None, "b", "a", Some("b"), 160, 500));
        // 还在变 → 不停
        assert!(!stable_stop(None, "c", "a", Some("b"), 220, 500));
        // 超时兜底 → 停
        assert!(stable_stop(None, "c", "a", Some("b"), 500, 500));
        assert!(stable_stop(None, "a", "a", Some("a"), 500, 500));
        // expect_text：命中即停，未命中到超时才停
        assert!(stable_stop(
            Some("对话框"),
            "含对话框的树",
            "旧树",
            None,
            40,
            500
        ));
        assert!(!stable_stop(
            Some("对话框"),
            "还没出现",
            "还没出现",
            Some("还没出现"),
            100,
            500
        ));
        assert!(stable_stop(
            Some("对话框"),
            "还没出现",
            "还没出现",
            None,
            500,
            500
        ));
    }

    /// 回归：max_nodes 截断时 apps 列表曾为空（break 'apps 跳过了推送）。
    /// 无无障碍总线的环境（如 CI）静默跳过。
    #[tokio::test]
    async fn truncated_snapshot_still_lists_apps() {
        let Ok(c) = A11yClient::connect().await else {
            return;
        };
        let opts = SnapshotOpts {
            max_nodes: 5,
            ..Default::default()
        };
        let Ok((out, _)) = c.snapshot(&opts).await else {
            return;
        };
        if out.truncated {
            assert!(!out.apps.is_empty(), "截断时 apps 不应为空");
        }
    }
}
