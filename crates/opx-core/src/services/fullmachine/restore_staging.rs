//! 整机还原 staging 落点与并发保护（纯路径 + RAII 守卫，便于单测）。
//!
//! 落点固定在 `<app_root>/tmp/fullmachine-restore/<snapshot_id>/`：安全软件对
//! 同一路径加白一次即可永久生效，不再因随机 uuid 每次重新拦截。tmp 是临时目录，
//! 不占用 data/（软件运行数据），且 land_assets 整体替换 data/ 时不会误删 staging。
//!
//! 打包/还原共享同一组目标目录，不能只按 snapshot_id 互斥。未完成回滚的备份不能作为临时文件清理。

use std::path::{Path, PathBuf};
use tokio::sync::{Mutex, MutexGuard};

use crate::services::backup_transfer::restore_support::cleanup_staging;
use crate::utils::paths;

use super::error::FullMachineError;

/// 纯函数：`<base>/tmp/fullmachine-restore/<snapshot_id>`。
///
/// snapshot_id 参与路径拼接（文件系统边界），先确认它是单个路径段，归一化后
/// 再确认仍在根目录内——不可信输入不得越出 OPX 自有目录。
pub(super) fn staging_dir_in(base: &Path, snapshot_id: &str) -> Result<PathBuf, FullMachineError> {
    validate_segment(snapshot_id)?;
    let root = base.join("tmp").join("fullmachine-restore");
    let staging = root.join(snapshot_id);
    if !staging.starts_with(&root) {
        return Err(FullMachineError::InvalidPath("staging escape".into()));
    }
    Ok(staging)
}

pub(super) fn staging_dir(snapshot_id: &str) -> Result<PathBuf, FullMachineError> {
    // staging_dir_in 自己拼 `tmp/`，这里必须传 app_root；传 tmp_dir() 会拼出 tmp/tmp/。
    staging_dir_in(&paths::app_root(), snapshot_id)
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

static INFLIGHT: Mutex<()> = Mutex::const_new(());

/// 创建和还原互斥；只尝试一次，不让已过期的请求排队重放。
pub fn try_acquire(operation: &str) -> Result<MutexGuard<'static, ()>, FullMachineError> {
    INFLIGHT.try_lock().map_err(|_| FullMachineError::InUse(operation.to_owned()))
}

/// 建 tmp 父目录 → 清崩溃残留 → 建 staging。清理只在守卫持有者内进行，
/// 不会误删在途任务；`cleanup_staging` 先 `symlink_metadata`，不跟随符号链接。
pub(super) fn prepare_staging(staging: &Path) -> Result<(), FullMachineError> {
    let parent = staging
        .parent()
        .ok_or_else(|| FullMachineError::InvalidPath("staging parent".into()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| FullMachineError::Io(format!("create staging parent: {e}")))?;
    if staging.join("seed-backup").try_exists().unwrap_or(true) {
        tracing::error!(path = %staging.display(), "还原目录仍有原数据备份，请先检查上次还原结果");
        return Err(FullMachineError::Io("unresolved restore backup".into()));
    }
    cleanup_staging(staging);
    std::fs::create_dir(staging)
        .map_err(|e| FullMachineError::Io(format!("create staging: {e}")))?;
    Ok(())
}

/// 成功与失败统一的终态清理：清掉 staging（zip / sidecar / expand / seed-backup
/// 一并删除），保留 `tmp/fullmachine-restore/` 空目录，便于下次还原复用加白路径。
pub(super) fn cleanup_after_restore(staging: &Path) {
    cleanup_staging(staging);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "20261221_090000";

    fn base(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("opx_fm_staging_{tag}_{}", std::process::id()))
    }

    #[test]
    fn staging_path_is_fixed_under_tmp() {
        let root = Path::new("/opx-root");
        let p = staging_dir_in(root, ID).unwrap();
        assert_eq!(p, PathBuf::from("/opx-root/tmp/fullmachine-restore/20261221_090000"));
        assert_eq!(p.parent().unwrap(), root.join("tmp").join("fullmachine-restore"));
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

    /// 回归：staging_dir 必须只拼一层 tmp。曾误传 paths::tmp_dir()（已是 app_root/tmp），
    /// 实际落点变成 app_root/tmp/tmp/...，集成实测才发现。
    #[test]
    fn staging_dir_joins_tmp_only_once() {
        let actual = staging_dir(ID).unwrap();
        let expected_root = paths::app_root().join("tmp").join("fullmachine-restore");
        assert_eq!(actual.parent().unwrap(), expected_root);
        assert_eq!(actual, expected_root.join(ID));
        assert!(!actual.starts_with(paths::app_root().join("data")), "staging 不得在 data/ 内");
    }

    #[test]
    fn guard_rejects_duplicate_snapshot_then_releases() {
        let id = "guard-dup-20261221_090000";
        let first = try_acquire(id).unwrap();
        let err = try_acquire(id).unwrap_err();
        assert!(try_acquire("another-snapshot").is_err());
        // 复用既有错误码/词条，不新增 i18n（契约不变）
        assert_eq!(err, FullMachineError::InUse(id.to_string()));
        assert_eq!(err.i18n_name(), "fullmachineInUse");
        assert!(!err.is_retryable(), "并发冲突不可自动重试");
        drop(first);
        assert!(try_acquire(id).is_ok(), "守卫释放后应可再次还原");
    }

    #[test]
    fn prepare_staging_preserves_unresolved_backup() {
        let root = tempfile::tempdir().unwrap();
        let staging = staging_dir_in(root.path(), ID).unwrap();
        let seed = staging.join("seed-backup");
        std::fs::create_dir_all(&seed).unwrap();
        std::fs::write(seed.join("old"), b"original").unwrap();
        assert!(prepare_staging(&staging).is_err());
        assert_eq!(std::fs::read(seed.join("old")).unwrap(), b"original");
    }

    #[test]
    fn prepare_staging_clears_crash_residue_and_keeps_parent() {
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
        assert!(staging.parent().unwrap().is_dir(), "tmp 父目录必须存在");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 成功与失败走同一终态清理：zip/expand/seed-backup 全部消失，tmp 父目录保留且为空。
    #[test]
    fn cleanup_after_restore_removes_artifacts_in_both_outcomes() {
        for landed in [true, false] {
            let root = base(if landed { "ok" } else { "err" });
            let _ = std::fs::remove_dir_all(&root);
            let staging = staging_dir_in(&root, ID).unwrap();
            let parent = staging.parent().unwrap().to_path_buf();
            std::fs::create_dir_all(staging.join("expand/apps/jdk/bin")).unwrap();
            std::fs::write(staging.join("expand/apps/jdk/bin/msvcp140.dll"), b"dll").unwrap();
            std::fs::create_dir_all(staging.join("seed-backup")).unwrap();
            std::fs::write(staging.join(format!("{ID}.zip")), b"zip").unwrap();
            std::fs::write(staging.join(format!("{ID}.zip.sha256")), b"abc").unwrap();

            cleanup_after_restore(&staging);
            assert!(!staging.exists(), "landed={landed}: staging 必须清空");
            assert!(parent.is_dir(), "landed={landed}: tmp 父目录必须保留");
            assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0, "父目录必须为空");
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
