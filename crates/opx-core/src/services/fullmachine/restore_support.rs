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

/// 资产落地日志（逆序回滚用）。
#[derive(Debug, Default)]
pub struct LandingJournal {
    moved_dirs: Vec<(PathBuf, PathBuf)>, // (expand_src, app_root_dst)
    config_files: Vec<PathBuf>,          // 已移入 config/ 的目标路径
    config_backups: Vec<(PathBuf, PathBuf)>, // (config 中的原路径, seed_backup_dir 中的备份路径)
    settings_backup: Option<PathBuf>,    // 原 settings.json 的种子备份
    settings_existed: bool,
}

/// 原子落地 apps → data → config → settings.json；失败逆序回滚到空态。
///
/// - apps/data：目标已确认空，删空目录后同盘 rename（§4.4 步骤 5）
/// - config：目标仅允许 web-token；删旧 token → 逐个移入包内条目（不 rename 整目录）
///   `allow_runtime_config=true` 时额外删旧 dns-accounts.json（先备份原内容供回滚）
/// - settings.json：种子覆盖（先备份现存 → persist 覆盖），失败从备份恢复
pub fn land_assets(
    app_root: &Path,
    expand: &Path,
    seed_backup_dir: &Path,
    allow_runtime_config: bool,
) -> Result<(Vec<String>, LandingJournal), FullMachineError> {
    let mut journal = LandingJournal::default();
    let result = land_inner(app_root, expand, seed_backup_dir, allow_runtime_config, &mut journal);
    if result.is_err() {
        rollback_landing(app_root, &mut journal);
        // 回滚后仍需返回原始错误（可能已记录回滚告警，不伪装成功）
        return Err(result.err().unwrap());
    }
    Ok((result.unwrap(), journal))
}

fn land_inner(
    app_root: &Path,
    expand: &Path,
    seed_backup_dir: &Path,
    allow_runtime_config: bool,
    journal: &mut LandingJournal,
) -> Result<Vec<String>, FullMachineError> {
    let mut landed = Vec::new();

    // 1) apps / data：同盘 rename
    for root in ["apps", "data"] {
        let src = expand.join(root);
        if !src.exists() {
            continue;
        }
        let dst = app_root.join(root);
        if dst.exists() {
            std::fs::remove_dir_all(&dst)
                .map_err(|e| FullMachineError::Io(format!("clear target {root}: {e}")))?;
        }
        std::fs::rename(&src, &dst)
            .map_err(|e| FullMachineError::Io(format!("land {root}: {e}")))?;
        journal.moved_dirs.push((src, dst));
        landed.push(root.to_string());
    }

    // 2) config：删旧 web-token → 移入包内条目（不 rename 整目录）
    let cfg_src = expand.join("config");
    let cfg_dst = app_root.join("config");
    if cfg_src.exists() {
        std::fs::create_dir_all(&cfg_dst)
            .map_err(|e| FullMachineError::Io(format!("mkdir config: {e}")))?;
        let token = cfg_dst.join("web-token");
        if token.exists() {
            std::fs::remove_file(&token)
                .map_err(|e| FullMachineError::Io(format!("remove old web-token: {e}")))?;
        }
        // 显式放行时删旧 dns-accounts.json：原内容先备份进 seed_backup_dir 供回滚。
        // 只处理普通文件；目录/符号链接不删也不跟随，留给下面的 leftover 检查拒绝。
        // allow=false 时不碰它，leftover 检查照旧拒绝（既有行为）。
        if allow_runtime_config {
            let dns = cfg_dst.join("dns-accounts.json");
            if let Ok(meta) = std::fs::symlink_metadata(&dns) {
                if meta.is_file() {
                    std::fs::create_dir_all(seed_backup_dir).map_err(|e| {
                        FullMachineError::Io(format!("mkdir seed-backup for dns: {e}"))
                    })?;
                    let backup = seed_backup_dir.join("dns-accounts.json");
                    let bytes = std::fs::read(&dns)
                        .map_err(|e| FullMachineError::Io(format!("read old dns-accounts: {e}")))?;
                    paths::write_file_restricted(&backup, &bytes)
                        .map_err(|e| FullMachineError::Io(format!("backup dns-accounts: {e}")))?;
                    journal.config_backups.push((dns.clone(), backup));
                    std::fs::remove_file(&dns)
                        .map_err(|e| FullMachineError::Io(format!("remove old dns-accounts: {e}")))?;
                }
            }
        }
        // 防御：删除 token（及放行时的 dns-accounts.json）后 config 必须为空（正常已被 check_target_empty 保证）
        let leftover = std::fs::read_dir(&cfg_dst)
            .map_err(|e| FullMachineError::Io(format!("read config: {e}")))?
            .next()
            .is_some();
        if leftover {
            return Err(FullMachineError::TargetNotEmpty("config".into()));
        }
        for entry in std::fs::read_dir(&cfg_src)
            .map_err(|e| FullMachineError::Io(format!("read config src: {e}")))?
        {
            let entry = entry.map_err(|e| FullMachineError::Io(format!("config entry: {e}")))?;
            let dst = cfg_dst.join(entry.file_name());
            std::fs::rename(entry.path(), &dst)
                .map_err(|e| FullMachineError::Io(format!("land config entry: {e}")))?;
            journal.config_files.push(dst);
        }
        landed.push("config".to_string());
    }

    // 3) settings.json：种子覆盖（原文件备份 → persist 覆盖）
    let settings_src = expand.join("settings.json");
    let settings_dst = app_root.join("settings.json");
    if settings_src.exists() {
        std::fs::create_dir_all(seed_backup_dir)
            .map_err(|e| FullMachineError::Io(format!("mkdir seed-backup: {e}")))?;
        let backup = seed_backup_dir.join("settings.json");
        if settings_dst.exists() {
            let bytes = std::fs::read(&settings_dst)
                .map_err(|e| FullMachineError::Io(format!("read old settings: {e}")))?;
            paths::write_file_restricted(&backup, &bytes)
                .map_err(|e| FullMachineError::Io(format!("backup settings: {e}")))?;
            journal.settings_backup = Some(backup);
            journal.settings_existed = true;
        }
        let bytes = std::fs::read(&settings_src)
            .map_err(|e| FullMachineError::Io(format!("read new settings: {e}")))?;
        overwrite_file_atomic(&settings_dst, &bytes)?;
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

/// 逆序回滚：settings → config → data → apps。回滚失败仅记告警，不伪装成功。
pub fn rollback_landing(app_root: &Path, journal: &mut LandingJournal) {
    // settings
    let settings_dst = app_root.join("settings.json");
    if journal.settings_existed {
        if let Some(backup) = &journal.settings_backup {
            match std::fs::read(backup) {
                Ok(bytes) => {
                    if let Err(e) = overwrite_file_atomic(&settings_dst, &bytes) {
                        tracing::warn!(error = %e, "回滚 settings.json 失败");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "读取 settings 备份失败"),
            }
        }
    } else if settings_dst.exists() {
        let _ = std::fs::remove_file(&settings_dst);
    }
    // config：删除已移入条目（旧 web-token 不恢复，重启时重生）
    for p in journal.config_files.drain(..).rev() {
        if p.exists() {
            let _ = if p.is_dir() {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            };
        }
    }
    // config：恢复显式放行时被删除的运行时配置原内容（先于 settings 之后、资产根之前）
    for (target, backup) in journal.config_backups.drain(..).rev() {
        match std::fs::read(&backup) {
            Ok(bytes) => {
                if let Err(e) = overwrite_file_atomic(&target, &bytes) {
                    tracing::warn!(error = %e, path = %target.display(), "回滚 dns-accounts.json 失败");
                }
            }
            Err(e) => tracing::warn!(error = %e, "读取 dns-accounts 备份失败"),
        }
    }
    // data / apps：反向 rename 回 staging
    for (src, dst) in journal.moved_dirs.drain(..).rev() {
        if dst.exists() {
            if let Err(e) = std::fs::rename(&dst, &src) {
                tracing::warn!(error = %e, path = %dst.display(), "回滚资产根失败（已保留现场）");
            }
        }
    }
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
        assert!(matches!(err, FullMachineError::TargetNotEmpty(_)));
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
}
