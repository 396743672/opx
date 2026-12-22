//! 整机还原 staging 落点与并发保护（纯路径 + RAII 守卫，便于单测）。
//!
//! 落点固定在 `<data_dir>/fullmachine/inbox/<snapshot_id>/`：安全软件对同一路径
//! 加白一次即可永久生效，不再因随机 uuid 每次重新拦截。
//!
//! 并发策略选「拒绝」：同一 snapshot_id 进程内只允许一个在途还原，第二个复用
//! 既有 `InUse` 错误码/i18n 拒绝；不复用、不共享 staging，杜绝两个任务互相删文件。
//! 上次崩溃残留的目录在守卫内先清后建，不会被误认为在途任务。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::services::backup_transfer::restore_support::cleanup_staging;
use crate::utils::paths;

use super::error::FullMachineError;

/// `<data_dir>/fullmachine/inbox`（还原产物唯一落点，成功后保留空目录）。
pub(super) fn inbox_dir() -> PathBuf {
    paths::data_dir().join("fullmachine").join("inbox")
}

/// 纯函数：`<base>/fullmachine/inbox/<snapshot_id>`。
///
/// snapshot_id 参与路径拼接（文件系统边界），先确认它是单个路径段，归一化后
/// 再确认仍在 inbox 内——不可信输入不得越出 OPX 自有目录。
pub(super) fn staging_dir_in(base: &Path, snapshot_id: &str) -> Result<PathBuf, FullMachineError> {
    validate_segment(snapshot_id)?;
    let inbox = base.join("fullmachine").join("inbox");
    let staging = inbox.join(snapshot_id);
    if !staging.starts_with(&inbox) {
        return Err(FullMachineError::InvalidPath("staging escape".into()));
    }
    Ok(staging)
}

/// 纯函数：`<base>/tmp/fullmachine-restore-handoff/<snapshot_id>`。
///
/// `land_assets` 会整体替换 `app_root/data`；staging 留在 data 下会被一并删除
/// （连 `expand/data` 源也一起没掉）。落地前把 staging 整体移到 tmp，落地后删除。
/// 外部可见终态不变：inbox 空目录 + 无 zip/expand 残留。
pub(super) fn handoff_dir_in(base: &Path, snapshot_id: &str) -> Result<PathBuf, FullMachineError> {
    validate_segment(snapshot_id)?;
    let root = base.join("tmp").join("fullmachine-restore-handoff");
    let handoff = root.join(snapshot_id);
    if !handoff.starts_with(&root) {
        return Err(FullMachineError::InvalidPath("handoff escape".into()));
    }
    Ok(handoff)
}

pub(super) fn staging_dir(snapshot_id: &str) -> Result<PathBuf, FullMachineError> {
    staging_dir_in(&paths::data_dir(), snapshot_id)
}

pub(super) fn handoff_dir(snapshot_id: &str) -> Result<PathBuf, FullMachineError> {
    // handoff_dir_in 自己拼 `tmp/`，这里必须传 app_root；传 tmp_dir() 会拼出 tmp/tmp/。
    handoff_dir_in(&paths::app_root(), snapshot_id)
}

fn validate_segment(snapshot_id: &str) -> Result<(), FullMachineError> {
    let p = Path::new(snapshot_id);
    if snapshot_id.is_empty()
        || snapshot_id == "."
        || snapshot_id == ".."
        || snapshot_id.contains('/')
        || snapshot_id.contains('\\')
        || snapshot_id.contains(':')
        || snapshot_id.chars().any(|c| c.is_control())
        || p.components().count() != 1
        || p.file_name().and_then(|s| s.to_str()) != Some(snapshot_id)
    {
        return Err(FullMachineError::InvalidPath("snapshot id segment".into()));
    }
    Ok(())
}

static INFLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn inflight() -> &'static Mutex<HashSet<String>> {
    INFLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
}

/// 守卫 Drop 即释放名额（提前返回 / panic 也不残留）。
#[derive(Debug)]
pub(super) struct RestoreGuard {
    snapshot_id: String,
}

impl Drop for RestoreGuard {
    fn drop(&mut self) {
        // 只操作内存集合、不做 IO；锁中毒时取回内部值，不让释放把主流程二次搞崩。
        let mut set = inflight().lock().unwrap_or_else(|e| e.into_inner());
        set.remove(&self.snapshot_id);
    }
}

/// 同一 snapshot_id 只允许一个在途还原；第二个直接拒绝（错误码 i18n 不变）。
pub(super) fn try_acquire(snapshot_id: &str) -> Result<RestoreGuard, FullMachineError> {
    let mut set = inflight().lock().unwrap_or_else(|e| e.into_inner());
    if !set.insert(snapshot_id.to_string()) {
        return Err(FullMachineError::InUse(snapshot_id.to_string()));
    }
    Ok(RestoreGuard {
        snapshot_id: snapshot_id.to_string(),
    })
}

/// 建 inbox 父目录 → 清崩溃残留 → 建 staging。清理只在守卫持有者内进行，
/// 不会误删在途任务；`cleanup_staging` 先 `symlink_metadata`，不跟随符号链接。
pub(super) fn prepare_staging(staging: &Path) -> Result<(), FullMachineError> {
    let parent = staging
        .parent()
        .ok_or_else(|| FullMachineError::InvalidPath("staging parent".into()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| FullMachineError::Io(format!("create inbox: {e}")))?;
    cleanup_staging(staging);
    std::fs::create_dir_all(staging)
        .map_err(|e| FullMachineError::Io(format!("create staging: {e}")))?;
    Ok(())
}

/// 落地前准备交接目录：建父目录 + 清残留。破坏性操作零自动重试。
pub(super) fn prepare_handoff(handoff: &Path) -> Result<(), FullMachineError> {
    if let Some(parent) = handoff.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| FullMachineError::Io(format!("create handoff parent: {e}")))?;
    }
    cleanup_staging(handoff);
    Ok(())
}

/// 成功与失败统一的终态清理：清掉 staging 与 handoff 两处可能的落点
/// （zip / sidecar / expand / seed-backup 一并删除），保留 inbox 空目录。
pub(super) fn cleanup_after_restore(inbox: &Path, staging: &Path, handoff: &Path) {
    cleanup_staging(staging);
    cleanup_staging(handoff);
    // land_assets 替换了 data/，inbox 需重建；失败路径本就存在，create_dir_all 幂等。
    let _ = std::fs::create_dir_all(inbox);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "20261221_090000";

    fn base(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("opx_fm_staging_{tag}_{}", std::process::id()))
    }

    #[test]
    fn staging_path_is_fixed_under_inbox() {
        let root = Path::new("/opx-root");
        let p = staging_dir_in(root, ID).unwrap();
        assert_eq!(p, PathBuf::from("/opx-root/fullmachine/inbox/20261221_090000"));
        assert_eq!(p.parent().unwrap(), root.join("fullmachine").join("inbox"));
        // 同一 snapshot_id 重复还原路径完全一致（安全软件加白一次即生效）
        assert_eq!(p, staging_dir_in(root, ID).unwrap());
    }

    #[test]
    fn staging_path_rejects_escape_segments() {
        for bad in ["", ".", "..", "a/b", "../x", "C:\\x", "a\0b", "2026/../x"] {
            assert!(
                staging_dir_in(Path::new("/opx-root"), bad).is_err(),
                "应拒绝非法 snapshot_id 段: {bad:?}"
            );
        }
    }

    #[test]
    fn handoff_path_is_fixed_and_outside_data() {
        let root = Path::new("/opx-root");
        let h = handoff_dir_in(root, ID).unwrap();
        assert_eq!(
            h,
            PathBuf::from("/opx-root/tmp/fullmachine-restore-handoff/20261221_090000")
        );
        assert!(!h.starts_with(root.join("data")), "交接目录不得在 data/ 内");
    }

    /// 回归：handoff_dir 必须只拼一层 tmp。曾误传 paths::tmp_dir()（已是 app_root/tmp），
    /// 实际落点变成 app_root/tmp/tmp/fullmachine-restore-handoff/<id>，集成实测才发现。
    #[test]
    fn handoff_dir_joins_tmp_only_once() {
        let actual = handoff_dir(ID).unwrap();
        let expected_root = paths::app_root().join("tmp").join("fullmachine-restore-handoff");
        assert_eq!(actual.parent().unwrap(), expected_root);
        assert_eq!(actual, expected_root.join(ID));
    }

    #[test]
    fn guard_rejects_duplicate_snapshot_then_releases() {
        let id = "guard-dup-20261221_090000";
        let first = try_acquire(id).unwrap();
        let err = try_acquire(id).unwrap_err();
        // 复用既有错误码/词条，不新增 i18n（契约不变）
        assert_eq!(err, FullMachineError::InUse(id.to_string()));
        assert_eq!(err.i18n_name(), "fullmachineInUse");
        assert!(!err.is_retryable(), "并发冲突不可自动重试");
        drop(first);
        assert!(try_acquire(id).is_ok(), "守卫释放后应可再次还原");
    }

    #[test]
    fn prepare_staging_clears_crash_residue_and_keeps_inbox() {
        let root = base("prepare");
        let _ = std::fs::remove_dir_all(&root);
        let staging = staging_dir_in(&root, ID).unwrap();
        std::fs::create_dir_all(staging.join("expand/apps/jdk/bin")).unwrap();
        std::fs::write(staging.join("expand/apps/jdk/bin/msvcp140.dll"), b"stale").unwrap();
        std::fs::write(staging.join(format!("{ID}.zip")), b"stalezip").unwrap();

        prepare_staging(&staging).unwrap();
        assert!(!staging.join("expand").exists(), "上次崩溃的 expand 必须清理");
        assert!(!staging.join(format!("{ID}.zip")).exists(), "上次残留的 zip 必须清理");
        assert!(staging.is_dir());
        assert!(staging.parent().unwrap().is_dir(), "inbox 父目录必须存在");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 成功与失败走同一终态清理：zip/expand/seed-backup 全部消失，inbox 保留且为空。
    #[test]
    fn cleanup_after_restore_removes_artifacts_in_both_outcomes() {
        for landed in [true, false] {
            let root = base(if landed { "ok" } else { "err" });
            let _ = std::fs::remove_dir_all(&root);
            let staging = staging_dir_in(&root, ID).unwrap();
            let inbox = staging.parent().unwrap().to_path_buf();
            let handoff = handoff_dir_in(&root, ID).unwrap();
            for dir in [&staging, &handoff] {
                std::fs::create_dir_all(dir.join("expand/apps/jdk/bin")).unwrap();
                std::fs::write(dir.join("expand/apps/jdk/bin/msvcp140.dll"), b"dll").unwrap();
                std::fs::create_dir_all(dir.join("seed-backup")).unwrap();
                std::fs::write(dir.join(format!("{ID}.zip")), b"zip").unwrap();
                std::fs::write(dir.join(format!("{ID}.zip.sha256")), b"abc").unwrap();
            }

            cleanup_after_restore(&inbox, &staging, &handoff);
            assert!(!staging.exists(), "landed={landed}: staging 必须清空");
            assert!(!handoff.exists(), "landed={landed}: handoff 必须清空");
            assert!(inbox.is_dir(), "landed={landed}: inbox 父目录必须保留");
            assert_eq!(std::fs::read_dir(&inbox).unwrap().count(), 0, "inbox 必须为空");
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
