//! 还原支撑能力（从 restore.rs 拆出，保持单文件 ≤300 行）：
//! zip slip / CRC / 符号链接校验、解压、资产根原子落地与逆序回滚、settings 种子覆盖。

use std::path::{Component, Path, PathBuf};

use super::error::FullMachineError;
use super::model::EMBEDDED_META_ENTRY;
use crate::utils::paths;

/// 校验 zip entry 名：拒绝 `..`、绝对路径、反斜杠、控制字符、Windows 盘符（§8.1）。
pub fn validate_entry_name(name: &str) -> Result<(), FullMachineError> {
    if name.is_empty() || name.chars().any(|c| c.is_control()) {
        return Err(FullMachineError::ZipInvalid("entry name control/empty".into()));
    }
    if name.contains('\\') {
        return Err(FullMachineError::ZipInvalid(format!("entry backslash: {name}")));
    }
    if name.starts_with('/') || name.starts_with("//") {
        return Err(FullMachineError::ZipInvalid(format!("entry absolute: {name}")));
    }
    let p = Path::new(name);
    if p.is_absolute() {
        return Err(FullMachineError::ZipInvalid(format!("entry absolute: {name}")));
    }
    for comp in p.components() {
        match comp {
            Component::ParentDir => {
                return Err(FullMachineError::ZipInvalid(format!("entry traversal: {name}")))
            }
            Component::Prefix(_) => {
                return Err(FullMachineError::ZipInvalid(format!("entry drive: {name}")))
            }
            _ => {}
        }
    }
    Ok(())
}

/// 解压到 `expand_root`，逐 entry 校验路径 + 符号链接 + CRC（zip 0.6 读至 EOF 校验 CRC）。
pub fn extract_zip(zip_path: &Path, expand_root: &Path) -> Result<(), FullMachineError> {
    let file = std::fs::File::open(zip_path)
        .map_err(|e| FullMachineError::ZipInvalid(format!("open zip: {e}")))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| FullMachineError::ZipInvalid(format!("archive header: {e}")))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| FullMachineError::ZipInvalid(format!("entry {i}: {e}")))?;
        let name = entry.name().to_string();
        validate_entry_name(&name)?;

        // 符号链接：整机包不应含符号链接
        if let Some(mode) = entry.unix_mode() {
            const S_IFMT: u32 = 0o170000;
            const S_IFLNK: u32 = 0o120000;
            if mode & S_IFMT == S_IFLNK {
                return Err(FullMachineError::ZipInvalid(format!("symlink entry: {name}")));
            }
        }

        let target = expand_root.join(&name);
        if !target.starts_with(expand_root) {
            return Err(FullMachineError::ZipInvalid(format!("entry escape: {name}")));
        }
        if entry.is_dir() {
            std::fs::create_dir_all(&target)
                .map_err(|e| FullMachineError::Io(format!("mkdir entry: {e}")))?;
        } else {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| FullMachineError::Io(format!("mkdir entry parent: {e}")))?;
            }
            let mut out = std::fs::File::create(&target)
                .map_err(|e| FullMachineError::Io(format!("create entry: {e}")))?;
            // io::copy 读至 EOF → zip 的 Crc32Reader 校验 CRC，坏包在此报错
            std::io::copy(&mut entry, &mut out)
                .map_err(|e| FullMachineError::ZipInvalid(format!("crc/read {name}: {e}")))?;
        }
    }
    Ok(())
}

/// 读取内嵌 meta 并校验 schema/ id（§3.1）。
pub fn read_embedded_meta(expand: &Path, expected_id: &str) -> Result<super::model::EmbeddedMeta, FullMachineError> {
    let p = expand.join(EMBEDDED_META_ENTRY);
    let bytes = std::fs::read(&p)
        .map_err(|e| FullMachineError::ZipInvalid(format!("embedded meta missing: {e}")))?;
    let meta: super::model::EmbeddedMeta = serde_json::from_slice(&bytes)
        .map_err(|e| FullMachineError::ZipInvalid(format!("embedded meta parse: {e}")))?;
    if meta.schema_version != super::model::EMBEDDED_META_SCHEMA_VERSION {
        return Err(FullMachineError::ZipInvalid(format!(
            "embedded meta version {}",
            meta.schema_version
        )));
    }
    if meta.snapshot.id != expected_id {
        return Err(FullMachineError::ZipInvalid("embedded meta id mismatch".into()));
    }
    Ok(meta)
}

/// sha256 比对：大小写不敏感，不符 → 不可重试 IntegrityMismatch。
pub fn verify_expected(computed: &str, expected: &str, snapshot_id: &str) -> Result<(), FullMachineError> {
    if computed.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(FullMachineError::IntegrityMismatch {
            snapshot_id: snapshot_id.to_string(),
        })
    }
}

/// 版本检查：基线版本 > 当前版本（按大版本）→ VersionMismatch；无法解析则跳过（不阻断）。
pub fn check_version(baseline: &str, current: &str) -> Result<(), FullMachineError> {
    use crate::services::software_manager::backup::parse_major_version;
    if let (Some(b), Some(c)) = (parse_major_version(baseline), parse_major_version(current)) {
        if b > c {
            return Err(FullMachineError::VersionMismatch {
                expected: baseline.to_string(),
                actual: current.to_string(),
            });
        }
    }
    Ok(())
}

/// 只记录成功的移动；按相反顺序既能撤销换入，也能恢复原目录和运行时配置。
#[derive(Debug, Default)]
pub struct LandingJournal {
    moves: Vec<(PathBuf, PathBuf)>,
    settings_backup: Option<PathBuf>,
    settings_changed: bool,
}

impl LandingJournal {
    fn move_entry(&mut self, from: &Path, to: &Path) -> Result<(), FullMachineError> {
        // Windows/Unix 的 rename 覆盖语义不同，不能依赖操作系统替我们拒绝冲突。
        if to.try_exists().map_err(|e| FullMachineError::Io(format!("stat target: {e}")))? {
            return Err(FullMachineError::TargetNotEmpty(to.display().to_string()));
        }
        std::fs::rename(from, to)
            .map_err(|e| FullMachineError::Io(format!("move {}: {e}", from.display())))?;
        self.moves.push((from.to_owned(), to.to_owned()));
        Ok(())
    }
}

/// 下载和解压可能耗时很久，落地必须使用当前的目录状态，而不是下载前的快照。
pub fn land_assets(
    app_root: &Path,
    expand: &Path,
    seed_backup_dir: &Path,
    allow_runtime_config: bool,
) -> Result<(Vec<String>, LandingJournal), FullMachineError> {
    super::target::check_target_empty(app_root, allow_runtime_config)?;
    std::fs::create_dir(seed_backup_dir)
        .map_err(|e| FullMachineError::Io(format!("create seed-backup: {e}")))?;
    let mut journal = LandingJournal::default();
    match land_inner(app_root, expand, seed_backup_dir, allow_runtime_config, &mut journal) {
        Ok(landed) => Ok((landed, journal)),
        Err(e) => {
            if let Err(rollback) = rollback_landing(app_root, &mut journal) {
                tracing::error!(error = %rollback, backup = %seed_backup_dir.display(), "还原回滚未完成，已保留原数据");
                return Err(FullMachineError::Io(format!("{e}; rollback: {rollback}")));
            }
            crate::services::backup_transfer::restore_support::cleanup_staging(seed_backup_dir);
            Err(e)
        }
    }
}

fn land_inner(
    app_root: &Path,
    expand: &Path,
    seed_backup_dir: &Path,
    allow_runtime_config: bool,
    journal: &mut LandingJournal,
) -> Result<Vec<String>, FullMachineError> {
    let mut landed = Vec::new();
    for root in ["apps", "data"] {
        let src = expand.join(root);
        if !src.exists() {
            continue;
        }
        let dst = app_root.join(root);
        if dst.exists() {
            let old = seed_backup_dir.join(root);
            journal.move_entry(&dst, &old)?;
            super::target::check_required_dir(&old, root, allow_runtime_config)?;
        }
        journal.move_entry(&src, &dst)?;
        landed.push(root.to_string());
    }

    // config 不整体替换。保留原 token 和明确允许覆盖的 DNS 配置，回滚时连同只读位一起恢复。
    let cfg_src = expand.join("config");
    let cfg_dst = app_root.join("config");
    if cfg_src.exists() {
        std::fs::create_dir_all(&cfg_dst)
            .map_err(|e| FullMachineError::Io(format!("mkdir config: {e}")))?;
        super::target::check_required_dir(&cfg_dst, "config", allow_runtime_config)?;
        for file in ["web-token", "dns-accounts.json"] {
            if file == "dns-accounts.json" && !allow_runtime_config {
                continue;
            }
            let old = cfg_dst.join(file);
            if old.is_file() {
                journal.move_entry(&old, &seed_backup_dir.join(file))?;
            }
        }
        if std::fs::read_dir(&cfg_dst)
            .map_err(|e| FullMachineError::Io(format!("read config: {e}")))?
            .next().is_some()
        {
            return Err(FullMachineError::TargetNotEmpty("config".into()));
        }
        for entry in std::fs::read_dir(&cfg_src)
            .map_err(|e| FullMachineError::Io(format!("read config src: {e}")))?
        {
            let entry = entry.map_err(|e| FullMachineError::Io(format!("config entry: {e}")))?;
            journal.move_entry(&entry.path(), &cfg_dst.join(entry.file_name()))?;
        }
        landed.push("config".to_string());
    }

    let settings_src = expand.join("settings.json");
    let settings_dst = app_root.join("settings.json");
    if settings_src.exists() {
        if settings_dst.try_exists().map_err(|e| FullMachineError::Io(format!("stat settings: {e}")))? {
            let backup = seed_backup_dir.join("settings.json");
            let bytes = std::fs::read(&settings_dst)
                .map_err(|e| FullMachineError::Io(format!("read old settings: {e}")))?;
            paths::write_file_restricted(&backup, &bytes)
                .map_err(|e| FullMachineError::Io(format!("backup settings: {e}")))?;
            journal.settings_backup = Some(backup);
        }
        let bytes = std::fs::read(&settings_src)
            .map_err(|e| FullMachineError::Io(format!("read new settings: {e}")))?;
        overwrite_file_atomic(&settings_dst, &bytes)?;
        journal.settings_changed = true;
        landed.push("settings.json".to_string());
    }
    Ok(landed)
}

/// 用同目录 tempfile + persist_keeping_readonly 原子覆盖（Windows 只读位坑）。
fn overwrite_file_atomic(dst: &Path, bytes: &[u8]) -> Result<(), FullMachineError> {
    let dir = dst.parent().unwrap_or_else(|| Path::new("."));
    let mut candidate = tempfile::NamedTempFile::new_in(dir)
        .map_err(|e| FullMachineError::Io(format!("settings temp: {e}")))?;
    {
        use std::io::Write;
        candidate
            .write_all(bytes)
            .and_then(|_| candidate.flush())
            .and_then(|_| candidate.as_file().sync_all())
            .map_err(|e| FullMachineError::Io(format!("write settings temp: {e}")))?;
    }
    paths::persist_keeping_readonly(candidate, dst)
        .map_err(|e| FullMachineError::Io(format!("persist settings: {e}")))
}

/// 未执行到 settings 步骤时绝不碰已有设置。回滚不覆盖期间新建的文件；失败则保留现场。
pub fn rollback_landing(app_root: &Path, journal: &mut LandingJournal) -> Result<(), FullMachineError> {
    let mut errors = Vec::new();
    if journal.settings_changed {
        let dst = app_root.join("settings.json");
        let result = if let Some(backup) = &journal.settings_backup {
            std::fs::read(backup)
                .map_err(|e| FullMachineError::Io(format!("read settings backup: {e}")))
                .and_then(|bytes| overwrite_file_atomic(&dst, &bytes))
        } else {
            std::fs::remove_file(&dst).map_err(|e| FullMachineError::Io(format!("undo settings: {e}")))
        };
        if let Err(e) = result { errors.push(e.to_string()); }
    }
    for (original, current) in journal.moves.drain(..).rev() {
        if original.try_exists().unwrap_or(true) {
            errors.push(format!("rollback target occupied: {}", original.display()));
        } else if let Err(e) = std::fs::rename(&current, &original) {
            errors.push(format!("restore {}: {e}", original.display()));
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(FullMachineError::Io(errors.join("; "))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_entry_rejects_traversal_and_absolute() {
        for bad in ["../escape.txt", "apps/../../x", "/abs/x", "C:\\x\\y", "a\\b", "a\u{0000}b"] {
            assert!(validate_entry_name(bad).is_err(), "应拒绝: {bad}");
        }
        assert!(validate_entry_name("apps/nginx/1.0/conf/nginx.conf").is_ok());
        assert!(validate_entry_name(".opx-fullmachine/meta.json").is_ok());
    }

    #[test]
    fn extract_rejects_zip_slip_and_keeps_target_clean() {
        let base = std::env::temp_dir().join(format!("opx_fm_slip_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let zip_path = base.join("bad.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
            use std::io::Write;
            zw.start_file("../escape.txt", opts).unwrap();
            zw.write_all(b"pwned").unwrap();
            zw.finish().unwrap();
        }
        let expand = base.join("expand");
        std::fs::create_dir_all(&expand).unwrap();
        assert!(extract_zip(&zip_path, &expand).is_err());
        assert!(!base.join("escape.txt").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn extract_detects_crc_corruption() {
        let base = std::env::temp_dir().join(format!("opx_fm_crc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let zip_path = base.join("crc.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
            use std::io::Write;
            zw.start_file("settings.json", opts).unwrap();
            zw.write_all(b"correct body content").unwrap();
            zw.finish().unwrap();
        }
        let mut bytes = std::fs::read(&zip_path).unwrap();
        let offset = bytes.windows(7).position(|w| w == b"correct").unwrap();
        bytes[offset] ^= 0x01;
        std::fs::write(&zip_path, bytes).unwrap();
        let expand = base.join("expand");
        std::fs::create_dir_all(&expand).unwrap();
        assert!(extract_zip(&zip_path, &expand).is_err(), "CRC 破坏必须被检出");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn verify_expected_is_case_insensitive() {
        assert!(verify_expected("ABCD", "abcd", "s").is_ok());
        assert_eq!(
            verify_expected("dead", "abcd", "s").unwrap_err(),
            FullMachineError::IntegrityMismatch { snapshot_id: "s".into() }
        );
    }

    #[test]
    fn land_assets_lands_all_roots() {
        let base = std::env::temp_dir().join(format!("opx_fm_land_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let app = base.join("app_root");
        let expand = base.join("expand");
        std::fs::create_dir_all(app.join("config")).unwrap();
        std::fs::write(app.join("config/web-token"), b"OLDTOKEN").unwrap();
        std::fs::write(app.join("settings.json"), b"{\"theme\":\"old\"}").unwrap();
        std::fs::create_dir_all(expand.join("apps/nginx")).unwrap();
        std::fs::write(expand.join("apps/nginx/a.conf"), b"conf").unwrap();
        std::fs::create_dir_all(expand.join("data/springboot")).unwrap();
        std::fs::write(expand.join("data/springboot/app.jar"), b"jar").unwrap();
        std::fs::create_dir_all(expand.join("config")).unwrap();
        std::fs::write(expand.join("config/installed.json"), b"[]").unwrap();
        std::fs::write(expand.join("settings.json"), b"{\"theme\":\"new\"}").unwrap();

        let (roots, _journal) = land_assets(&app, &expand, &base.join("seed-backup"), false).unwrap();
        assert_eq!(roots, vec!["apps", "data", "config", "settings.json"]);
        assert!(app.join("apps/nginx/a.conf").exists());
        assert!(app.join("data/springboot/app.jar").exists());
        assert!(app.join("config/installed.json").exists());
        assert!(!app.join("config/web-token").exists());
        assert_eq!(std::fs::read_to_string(app.join("settings.json")).unwrap(), "{\"theme\":\"new\"}");
        assert_eq!(
            std::fs::read_to_string(base.join("seed-backup/settings.json")).unwrap(),
            "{\"theme\":\"old\"}"
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn land_asset_failure_rolls_back_in_reverse() {
        let base = std::env::temp_dir().join(format!("opx_fm_rollback_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let app = base.join("app_root");
        let expand = base.join("expand");
        std::fs::create_dir_all(app.join("config")).unwrap();
        // 制造 config 落地失败：config 目标有非 web-token 的残留文件
        std::fs::write(app.join("config/installed.json"), b"occupied").unwrap();
        std::fs::create_dir_all(expand.join("apps/nginx")).unwrap();
        std::fs::write(expand.join("apps/nginx/a.conf"), b"conf").unwrap();
        std::fs::create_dir_all(expand.join("data/springboot")).unwrap();
        std::fs::write(expand.join("data/springboot/app.jar"), b"jar").unwrap();
        std::fs::create_dir_all(expand.join("config")).unwrap();
        std::fs::write(expand.join("config/dns-accounts.json"), b"[]").unwrap();

        let err = land_assets(&app, &expand, &base.join("seed-backup"), false).unwrap_err();
        assert!(matches!(err, FullMachineError::TargetNotEmpty(_)));
        // apps/data 已 revert 回 expand
        assert!(expand.join("apps/nginx/a.conf").exists());
        assert!(expand.join("data/springboot/app.jar").exists());
        assert!(!app.join("apps").exists());
        assert!(!app.join("data").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn land_assets_allow_true_deletes_and_backs_up_dns_accounts() {
        let base = std::env::temp_dir().join(format!("opx_fm_dns_allow_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let app = base.join("app_root");
        let expand = base.join("expand");
        let original = b"[{\"id\":\"keep\",\"token\":\"t\"}]".to_vec();
        std::fs::create_dir_all(app.join("config")).unwrap();
        std::fs::write(app.join("config/web-token"), b"OLDTOKEN").unwrap();
        std::fs::write(app.join("config/dns-accounts.json"), &original).unwrap();
        std::fs::create_dir_all(expand.join("config")).unwrap();
        std::fs::write(expand.join("config/dns-accounts.json"), b"[]").unwrap();
        std::fs::write(expand.join("settings.json"), b"{\"theme\":\"new\"}").unwrap();

        let (roots, _journal) =
            land_assets(&app, &expand, &base.join("seed-backup"), true).unwrap();
        assert!(roots.contains(&"config".to_string()));
        assert!(!app.join("config/web-token").exists());
        assert_eq!(std::fs::read_to_string(app.join("config/dns-accounts.json")).unwrap(), "[]");
        assert_eq!(std::fs::read(base.join("seed-backup/dns-accounts.json")).unwrap(), original);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn land_assets_allow_false_still_rejects_dns_accounts() {
        let base = std::env::temp_dir().join(format!("opx_fm_dns_deny_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let app = base.join("app_root");
        let expand = base.join("expand");
        std::fs::create_dir_all(app.join("config")).unwrap();
        std::fs::write(app.join("config/dns-accounts.json"), b"[]").unwrap();
        std::fs::create_dir_all(expand.join("config")).unwrap();
        std::fs::write(expand.join("config/dns-accounts.json"), b"[]").unwrap();

        let err = land_assets(&app, &expand, &base.join("seed-backup"), false).unwrap_err();
        assert!(matches!(err, FullMachineError::TargetRuntimeConfig(_)));
        assert_eq!(std::fs::read_to_string(app.join("config/dns-accounts.json")).unwrap(), "[]");
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// 失败回滚必须把原 dns-accounts.json 内容完整写回（含敏感字段原样，不给用户造成数据丢失）。
    #[test]
    fn land_assets_allow_true_failure_rolls_back_dns_accounts() {
        let base = std::env::temp_dir().join(format!("opx_fm_dns_rollback_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let app = base.join("app_root");
        let expand = base.join("expand");
        let original = b"[{\"id\":\"keep\",\"token\":\"original\"}]".to_vec();
        std::fs::create_dir_all(app.join("config")).unwrap();
        std::fs::write(app.join("config/dns-accounts.json"), &original).unwrap();
        // 制造 config 落地失败：另一个残留文件触发 leftover 检查
        std::fs::write(app.join("config/installed.json"), b"occupied").unwrap();
        std::fs::create_dir_all(expand.join("apps/nginx")).unwrap();
        std::fs::write(expand.join("apps/nginx/a.conf"), b"conf").unwrap();
        std::fs::create_dir_all(expand.join("config")).unwrap();
        std::fs::write(expand.join("config/dns-accounts.json"), b"[]").unwrap();

        let err = land_assets(&app, &expand, &base.join("seed-backup"), true).unwrap_err();
        assert!(matches!(err, FullMachineError::TargetNotEmpty(_)));
        assert_eq!(std::fs::read(app.join("config/dns-accounts.json")).unwrap(), original);
        // leftover 检查先于移入，包内条目从未移动，无需回滚
        assert!(expand.join("config/dns-accounts.json").exists());
        // apps 逆序回滚
        assert!(expand.join("apps/nginx/a.conf").exists());
        assert!(!app.join("apps").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn landing_preserves_data_written_during_download() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("app");
        let expand = temp.path().join("expand");
        std::fs::create_dir_all(app.join("data")).unwrap();
        super::super::target::check_target_empty(&app, false).unwrap();
        std::fs::write(app.join("data/new-user-file"), b"late write").unwrap();
        std::fs::create_dir_all(expand.join("data")).unwrap();
        assert!(land_assets(&app, &expand, &temp.path().join("seed"), true).is_err());
        assert_eq!(std::fs::read(app.join("data/new-user-file")).unwrap(), b"late write");
    }

    #[test]
    fn late_failure_restores_destinations_dns_token_and_untouched_settings() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("app");
        let expand = temp.path().join("expand");
        std::fs::create_dir_all(app.join("data/backup_transfer")).unwrap();
        std::fs::create_dir_all(app.join("config")).unwrap();
        let originals = ["data/backup_transfer/destinations.json", "settings.json", "config/web-token", "config/dns-accounts.json"];
        for file in originals { std::fs::write(app.join(file), file).unwrap(); }
        std::fs::create_dir_all(expand.join("data")).unwrap();
        std::fs::create_dir_all(expand.join("config")).unwrap();
        std::fs::write(expand.join("config/dns-accounts.json"), b"new").unwrap();
        // 目录不能作为 settings 文件读取：此时 data 和 config 均已换入。
        std::fs::create_dir_all(expand.join("settings.json")).unwrap();
        let seed = temp.path().join("seed");
        let err = land_assets(&app, &expand, &seed, true).unwrap_err();
        assert!(matches!(err, FullMachineError::Io(ref s) if s.contains("read new settings")));
        for file in originals { assert_eq!(std::fs::read_to_string(app.join(file)).unwrap(), file); }
        assert!(expand.join("data").is_dir());
        assert!(!seed.exists());
    }
}
