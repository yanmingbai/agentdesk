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

/// 从 "s<id>:0/1/2" 形式的 element_id 解析出快照与元素。
pub fn resolve_element(element_id: &str) -> Result<StoreEntry> {
    let (sid, path) = element_id.split_once(':').with_context(|| {
        format!(
            "element_id 格式应为 <snapshot_id>:<路径>，例如 s1234-56:0/1/2（收到 {element_id}）"
        )
    })?;
    let map = load_snapshot(sid)?;
    map.get(path)
        .cloned()
        .with_context(|| format!("快照 {sid} 中找不到元素路径 {path}"))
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
