use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::util::{cache_dir, now_ms};

const SNAPSHOT_TTL_MS: u128 = 10 * 60 * 1000;
const MAX_SNAPSHOTS: usize = 40;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreEntry {
    pub bus: String,
    pub path: String,
    pub role: String,
    pub name: String,
}

/// DSL 实际输出给模型的有效节点（供增量 diff 对比）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DslNode {
    pub short_id: String,
    /// 渲染后的整行（不含换行）
    pub line: String,
    pub role: String,
    pub name: String,
}

/// 一次 DSL 快照的落盘内容：命中应用 + 有效节点。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DslSnapshot {
    pub apps: Vec<String>,
    pub nodes: Vec<DslNode>,
}

pub type SnapshotMap = HashMap<String, StoreEntry>;

#[derive(Serialize, Deserialize)]
struct SnapshotFile {
    created_ms: u128,
    nodes: SnapshotMap,
}

#[derive(Serialize, Deserialize)]
struct DslFile {
    created_ms: u128,
    apps: Vec<String>,
    nodes: Vec<DslNode>,
}

fn snap_dir() -> Result<PathBuf> {
    let dir = cache_dir()?.join("snapshots");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn new_snapshot_id() -> String {
    // 进程内序号防同毫秒并发调用撞 id（MCP 主循环并发处理请求）
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("s{}-{}-{}", now_ms(), std::process::id(), seq)
}

pub fn save_snapshot(id: &str, nodes: &SnapshotMap) -> Result<()> {
    let dir = snap_dir()?;
    let file = dir.join(format!("{id}.json"));
    let data = SnapshotFile {
        created_ms: now_ms(),
        nodes: nodes.clone(),
    };
    let tmp = dir.join(format!("{id}.json.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(&data)?)?;
    std::fs::rename(&tmp, &file)?;
    prune_snapshots(&dir);
    Ok(())
}

pub fn load_snapshot(id: &str) -> Result<SnapshotMap> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        bail!("非法快照 id: {id}");
    }
    let file = snap_dir()?.join(format!("{id}.json"));
    let raw = std::fs::read(&file)
        .with_context(|| format!("快照 {id} 不存在（可能已过期，请重新 ui_snapshot）"))?;
    let data: SnapshotFile = serde_json::from_slice(&raw)?;
    if now_ms().saturating_sub(data.created_ms) > SNAPSHOT_TTL_MS {
        bail!("快照 {id} 已过期（超过 10 分钟），请重新 ui_snapshot");
    }
    Ok(data.nodes)
}

/// 从 "s<id>:a1/0/2" 形式的 element_id 解析出快照与元素。
/// 兼容短路径（不含 ':'，如 "a2/0/0"）：回退用最近一次落盘的快照补全前缀。
pub fn resolve_element(element_id: &str) -> Result<StoreEntry> {
    let (sid, path) = match element_id.split_once(':') {
        Some((sid, path)) => (sid.to_string(), path),
        None => {
            let sid = latest_snapshot_id().with_context(|| {
                format!(
                    "element_id「{element_id}」不含 ':'，且没有可配对的近期快照（请先 ui_snapshot）"
                )
            })?;
            (sid, element_id)
        }
    };
    let map = load_snapshot(&sid)?;
    map.get(path)
        .cloned()
        .with_context(|| format!("快照 {sid} 中找不到元素路径 {path}"))
}

/// 最近一次落盘的快照 id（按文件名里的毫秒时间戳取最大；不含 .dsl.json 附属文件）。
pub fn latest_snapshot_id() -> Option<String> {
    let dir = snap_dir().ok()?;
    std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let name = name.to_str()?;
            if !name.ends_with(".json") || name.ends_with(".dsl.json") {
                return None;
            }
            let stem = name.strip_suffix(".json")?;
            let millis = stem
                .strip_prefix('s')?
                .split('-')
                .next()?
                .parse::<u128>()
                .ok()?;
            Some((millis, stem.to_string()))
        })
        .max_by_key(|(millis, _)| *millis)
        .map(|(_, id)| id)
}

/// 保存某次快照实际输出给模型的 DSL 有效节点列表（`<id>.dsl.json`，随快照目录统一清理）。
pub fn save_dsl(id: &str, snap: &DslSnapshot) -> Result<()> {
    let dir = snap_dir()?;
    let file = dir.join(format!("{id}.dsl.json"));
    let data = DslFile {
        created_ms: now_ms(),
        apps: snap.apps.clone(),
        nodes: snap.nodes.clone(),
    };
    let tmp = dir.join(format!("{id}.dsl.json.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(&data)?)?;
    std::fs::rename(&tmp, &file)?;
    prune_snapshots(&dir);
    Ok(())
}

/// 读取指定快照的 DSL 内容；不存在或超过 TTL 时报错（调用方据此回退全量）。
pub fn load_dsl(id: &str) -> Result<DslSnapshot> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        bail!("非法快照 id: {id}");
    }
    let file = snap_dir()?.join(format!("{id}.dsl.json"));
    let raw = std::fs::read(&file)
        .with_context(|| format!("DSL 快照 {id} 不存在（该次可能输出的是 JSON 格式）"))?;
    let data: DslFile = serde_json::from_slice(&raw)?;
    if now_ms().saturating_sub(data.created_ms) > SNAPSHOT_TTL_MS {
        bail!("DSL 快照 {id} 已过期（超过 10 分钟）");
    }
    Ok(DslSnapshot {
        apps: data.apps,
        nodes: data.nodes,
    })
}

/// 最近一次带 DSL 落盘的快照 id（供执行类工具的自动 diff 取基准；无则 None）。
pub fn latest_dsl_id() -> Option<String> {
    let dir = snap_dir().ok()?;
    std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let stem = name.to_str()?.strip_suffix(".dsl.json")?;
            let millis = stem
                .strip_prefix('s')?
                .split('-')
                .next()?
                .parse::<u128>()
                .ok()?;
            Some((millis, stem.to_string()))
        })
        .max_by_key(|(millis, _)| *millis)
        .map(|(_, id)| id)
}

fn prune_snapshots(dir: &std::path::Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.extension().map(|x| x == "json").unwrap_or(false) {
                return None;
            }
            let modified = e.metadata().ok()?.modified().ok()?;
            Some((modified, p))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (i, (t, p)) in files.iter().enumerate() {
        let expired = std::time::SystemTime::now()
            .duration_since(*t)
            .map(|d| d.as_millis() > SNAPSHOT_TTL_MS)
            .unwrap_or(false);
        if i >= MAX_SNAPSHOTS || expired {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_id_falls_back_to_latest() {
        // 远未来时间戳确保测试期间它就是「最近一次」快照；用后即删，避免污染真实解析
        let id = "s99999999999999-999999";
        let file = snap_dir().unwrap().join(format!("{id}.json"));
        let mut map = SnapshotMap::new();
        map.insert(
            "a7/0/1".to_string(),
            StoreEntry {
                bus: ":1.9".to_string(),
                path: "/org/x".to_string(),
                role: "button".to_string(),
                name: "ok".to_string(),
            },
        );
        save_snapshot(id, &map).unwrap();
        let short = resolve_element("a7/0/1");
        let full = resolve_element(&format!("{id}:a7/0/1"));
        let missing = resolve_element("a7/9/9");
        let _ = std::fs::remove_file(&file);
        assert_eq!(short.unwrap().name, "ok");
        assert_eq!(full.unwrap().bus, ":1.9");
        assert!(missing.is_err());
    }

    #[test]
    fn dsl_roundtrip_and_latest_exclusion() {
        let id = "s99999999999998-999999";
        let dir = snap_dir().unwrap();
        let main_file = dir.join(format!("{id}.json"));
        let dsl_file = dir.join(format!("{id}.dsl.json"));
        save_snapshot(id, &SnapshotMap::new()).unwrap();
        let snap = DslSnapshot {
            apps: vec!["evince".to_string()],
            nodes: vec![DslNode {
                short_id: "a1/0".to_string(),
                line: "a1/0 frame \"测试\"".to_string(),
                role: "frame".to_string(),
                name: "测试".to_string(),
            }],
        };
        save_dsl(id, &snap).unwrap();
        let loaded = load_dsl(id);
        // latest 必须返回主快照 id，而不是 ".dsl" 后缀的附属文件
        let latest = latest_snapshot_id();
        let latest_dsl = latest_dsl_id();
        let missing = load_dsl("s0-0");
        let _ = std::fs::remove_file(&main_file);
        let _ = std::fs::remove_file(&dsl_file);
        let loaded = loaded.unwrap();
        assert_eq!(loaded.nodes[0].short_id, "a1/0");
        assert_eq!(loaded.apps, ["evince"]);
        // 与并行测试共享快照目录，不断言具体 id，只验证两类 latest 互不串扰
        assert!(latest.is_none_or(|l| !l.ends_with(".dsl")));
        assert!(latest_dsl.is_none_or(|l| !l.contains(".dsl")));
        assert!(missing.is_err());
    }
}
