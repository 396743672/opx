//! 整机基线 manifest 读写（§3.2）：`data/fullmachine/manifest.json`。
//!
//! 原子写：tempfile + fsync + `persist_keeping_readonly`（Windows 只读位坑）。
//! 滚动保留最近的基线以及仍在上传的旧包。提交清单后才清理被淘汰的 zip。
//!
//! 坏文件不静默当空——记录 warn（区别于 backup.rs 既有口径）。

use std::path::{Path, PathBuf};

use super::error::FullMachineError;
use super::model::FullMachineSnapshotMeta;
use crate::utils::paths;

/// 整机包命名空间根目录：`<data_dir>/fullmachine/`。
pub fn fullmachine_dir() -> PathBuf {
    paths::data_dir().join("fullmachine")
}

fn manifest_path_in(dir: &Path) -> PathBuf {
    dir.join("manifest.json")
}

pub fn zip_path(id: &str) -> PathBuf {
    fullmachine_dir().join(format!("{id}.zip"))
}

fn zip_path_in(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.zip"))
}

/// 读 manifest（可注入目录，便于单测）。缺失 → 空；损坏 → 空 + warn。
fn read_in(dir: &Path) -> Vec<FullMachineSnapshotMeta> {
    let p = manifest_path_in(dir);
    if !p.exists() {
        return Vec::new();
    }
    let content = match std::fs::read_to_string(&p) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(path = %p.display(), error = %e, "整机 manifest 读取失败，按空列表处理");
            return Vec::new();
        }
    };
    match serde_json::from_str::<Vec<FullMachineSnapshotMeta>>(&content) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(path = %p.display(), error = %e, "整机 manifest 损坏，按空列表处理");
            Vec::new()
        }
    }
}

pub fn read_manifest() -> Vec<FullMachineSnapshotMeta> {
    read_in(&fullmachine_dir())
}

pub fn find_by_id(id: &str) -> Option<FullMachineSnapshotMeta> {
    read_manifest().into_iter().find(|m| m.id == id)
}

/// 原子写 manifest（可注入目录）。
fn write_in(
    dir: &Path,
    metas: &[FullMachineSnapshotMeta],
) -> Result<(), FullMachineError> {
    std::fs::create_dir_all(dir)
        .map_err(|e| FullMachineError::Io(format!("mkdir fullmachine dir: {e}")))?;
    let p = manifest_path_in(dir);
    let mut candidate = tempfile::NamedTempFile::new_in(dir)
        .map_err(|e| FullMachineError::Io(format!("create manifest temp: {e}")))?;
    serde_json::to_writer_pretty(candidate.as_file_mut(), metas)
        .map_err(|e| FullMachineError::Io(format!("serialize manifest: {e}")))?;
    candidate
        .as_file()
        .sync_all()
        .map_err(|e| FullMachineError::Io(format!("sync manifest: {e}")))?;
    paths::persist_keeping_readonly(candidate, &p)
        .map_err(|e| FullMachineError::Io(format!("persist manifest: {e}")))?;
    Ok(())
}

/// 追加/更新一条基线元数据，滚动保留最近 `keep` 条，先删被淘汰的 zip 再写 manifest。
pub fn upsert(meta: FullMachineSnapshotMeta, keep: usize) -> Result<(), FullMachineError> {
    upsert_in(&fullmachine_dir(), meta, keep)
}

fn upsert_in(
    dir: &Path,
    meta: FullMachineSnapshotMeta,
    keep: usize,
) -> Result<(), FullMachineError> {
    upsert_protected(dir, meta, keep, |_| false)
}

pub(super) fn upsert_protected(
    dir: &Path,
    meta: FullMachineSnapshotMeta,
    keep: usize,
    in_use: impl Fn(&str) -> bool,
) -> Result<(), FullMachineError> {
    let keep = keep.max(1);
    let mut metas = read_in(dir);
    if let Some(slot) = metas.iter_mut().find(|m| m.id == meta.id) {
        *slot = meta;
    } else {
        metas.push(meta);
    }
    let mut dropped = Vec::new();
    if metas.len() > keep {
        let latest = metas.split_off(metas.len() - keep);
        metas.retain(|m| {
            if in_use(&m.id) {
                return true;
            }
            dropped.push(m.id.clone());
            false
        });
        metas.extend(latest);
    }
    write_in(dir, &metas)?;
    for id in dropped {
        let old = zip_path_in(dir, &id);
        if old.exists() {
            if let Err(e) = std::fs::remove_file(&old) {
                tracing::warn!(path = %old.display(), error = %e, "旧整机基线 zip 删除失败（已从清单淘汰）");
            }
        }
    }
    Ok(())
}

/// 删除一条整机基线：先删 zip（删不掉就整条失败、清单保持原样，用户可重试），
/// 再从清单移除（沿用 backup.rs delete_snapshot 的顺序，避免孤立文件）。
/// 清单里不存在 → SnapshotNotFound。
pub fn delete(id: &str) -> Result<(), FullMachineError> {
    delete_in(&fullmachine_dir(), id)
}

fn delete_in(dir: &Path, id: &str) -> Result<(), FullMachineError> {
    let mut metas = read_in(dir);
    let before = metas.len();
    metas.retain(|m| m.id != id);
    if metas.len() == before {
        return Err(FullMachineError::SnapshotNotFound(id.to_string()));
    }
    let zp = zip_path_in(dir, id);
    match std::fs::remove_file(&zp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            crate::utils::paths::relax_file_permissions(&zp);
            std::fs::remove_file(&zp)
                .map_err(|e2| FullMachineError::Io(format!("delete baseline zip: {e2} / {e}")))?;
        }
    }
    write_in(dir, &metas)
}

/// 生成不与既有 zip 冲突的 snapshot id（`resolve_snapshot_id` 同款逻辑）。
pub fn resolve_id(dir: &Path, ts: &str) -> (String, PathBuf) {
    resolve_unused_id(dir, ts, |_| false)
}

pub(crate) fn resolve_unused_id(dir: &Path, ts: &str, seen: impl Fn(&str) -> bool) -> (String, PathBuf) {
    let mut id = ts.to_string();
    let mut path = zip_path_in(dir, &id);
    let mut seq = 1u32;
    while path.exists() || seen(&id) {
        id = format!("{ts}-{seq}");
        path = zip_path_in(dir, &id);
        seq += 1;
    }
    (id, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("opx_fm_manifest_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn meta(id: &str) -> FullMachineSnapshotMeta {
        FullMachineSnapshotMeta {
            id: id.into(),
            created_at: "2026-12-21T09:00:00+08:00".into(),
            opx_version: "0.5.12".into(),
            size_bytes: 1024,
            sha256_hex: "ab".repeat(32),
            included_roots: vec!["apps".into()],
            redacted_fields: vec![],
            name: None,
            note: None,
        }
    }

    #[test]
    fn upsert_and_read_roundtrip() {
        let d = dir("roundtrip");
        upsert_in(&d, meta("a"), 5).unwrap();
        let got = read_in(&d);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "a");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn upsert_by_id_is_idempotent() {
        let d = dir("idem");
        let mut m = meta("a");
        m.note = Some("first".into());
        upsert_in(&d, m, 5).unwrap();
        let mut m2 = meta("a");
        m2.note = Some("second".into());
        upsert_in(&d, m2, 5).unwrap();
        let got = read_in(&d);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].note.as_deref(), Some("second"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn retention_keeps_uploads_in_addition_to_latest_baseline() {
        let d = tempfile::tempdir().unwrap();
        for id in ["uploading", "old", "latest"] {
            std::fs::write(zip_path_in(d.path(), id), b"zip").unwrap();
            upsert_protected(d.path(), meta(id), 1, |id| id == "uploading").unwrap();
        }
        assert_eq!(read_in(d.path()), vec![meta("uploading"), meta("latest")]);
        assert!(zip_path_in(d.path(), "uploading").exists());
        assert!(!zip_path_in(d.path(), "old").exists());
        upsert_in(d.path(), meta("next"), 1).unwrap();
        assert!(!zip_path_in(d.path(), "uploading").exists());
    }

    #[test]
    fn retention_drops_old_zips_after_manifest() {
        let d = dir("retention");
        for i in 0..6 {
            let m = meta(&format!("s{i}"));
            std::fs::write(zip_path_in(&d, &m.id), b"zip").unwrap();
            upsert_in(&d, m, 3).unwrap();
        }
        let got = read_in(&d);
        assert_eq!(got.len(), 3);
        assert!(!zip_path_in(&d, "s0").exists());
        assert!(zip_path_in(&d, "s5").exists());
        let entries: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(entries.iter().all(|n| !n.starts_with(".tmp")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn corrupt_manifest_returns_empty_with_warn() {
        let d = dir("corrupt");
        std::fs::write(manifest_path_in(&d), b"not json").unwrap();
        assert!(read_in(&d).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn resolve_id_avoids_collision() {
        let d = dir("resolve");
        let (id1, p1) = resolve_id(&d, "20261221_090000");
        assert_eq!(id1, "20261221_090000");
        std::fs::write(p1, b"x").unwrap();
        let (id2, _) = resolve_id(&d, "20261221_090000");
        assert_eq!(id2, "20261221_090000-1");
        // 固定时钟，模拟上传成功且本地清理后，同秒生成新基线。
        std::fs::remove_file(zip_path_in(&d, &id1)).unwrap();
        let (next, _) = resolve_unused_id(&d, "20261221_090000", |id| id == id1 || id == id2);
        assert_eq!(next, "20261221_090000-2");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn delete_removes_manifest_entry_and_zip() {
        let d = dir("delete");
        upsert_in(&d, meta("a"), 5).unwrap();
        upsert_in(&d, meta("b"), 5).unwrap();
        std::fs::write(zip_path_in(&d, "a"), b"zip-a").unwrap();
        std::fs::write(zip_path_in(&d, "b"), b"zip-b").unwrap();

        delete_in(&d, "a").unwrap();
        let got = read_in(&d);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "b");
        assert!(!zip_path_in(&d, "a").exists(), "删除后 zip 必须消失");
        assert!(zip_path_in(&d, "b").exists(), "其它基线不受影响");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn delete_unknown_id_is_snapshot_not_found() {
        let d = dir("delete-missing");
        upsert_in(&d, meta("a"), 5).unwrap();
        let err = delete_in(&d, "nope").unwrap_err();
        assert!(matches!(err, FullMachineError::SnapshotNotFound(_)));
        assert_eq!(read_in(&d).len(), 1, "失败不改清单");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
