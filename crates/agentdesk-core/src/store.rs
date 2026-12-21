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

pub type SnapshotMap = HashMap<String, StoreEntry>;

#[derive(Serialize, Deserialize)]
struct SnapshotFile {
    created_ms: u128,
    nodes: SnapshotMap,
}

fn snap_dir() -> Result<PathBuf> {
    let dir = cache_dir()?.join("snapshots");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn new_snapshot_id() -> String {
    format!("s{}-{}", now_ms(), std::process::id())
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

/// 最近一次落盘的快照 id（按文件名里的毫秒时间戳取最大）。
fn latest_snapshot_id() -> Option<String> {
    let dir = snap_dir().ok()?;
    std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let stem = name.to_str()?.strip_suffix(".json")?;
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
}
