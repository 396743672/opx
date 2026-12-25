//! 整机基线流式打包（§1）：walkdir 遍历 `app_root`，按 §1.1/§1.2 规则过滤，
//! settings.json 写脱敏副本，config/dns-accounts.json 条件脱敏，内嵌 meta 供还原
//! 反推 needs_refill。整包流式写（禁 `fs::read` 整包），大文件 `large_file`。
//!
//! 点名文件：`crates/opx-core/src/services/fullmachine/pack.rs`。

use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use chrono::Local;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::event::EventSink;
use crate::services::backup_transfer::integrity::sha256_file;
use crate::services::backup_transfer::TransferService;
use crate::services::software_manager::backup::parse_major_version;
use crate::utils::paths;

use super::error::{completed_payload, progress_payload, FullMachineError};
use super::event_degrade::emit_completed;
use super::manifest::{fullmachine_dir, resolve_unused_id};
use super::model::{
    EmbeddedMeta, FullMachinePhase, FullMachineSnapshotMeta,
    EMBEDDED_META_ENTRY, EMBEDDED_META_SCHEMA_VERSION,
};
use super::{redact, event_degrade as events};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PackAction {
    Include,
    Skip,
    RedactSettings,
    RedactDns,
}

/// 顶层判定：只打包 apps/data/config/settings.json，其余顶层条目（exe/resources/
/// dll/portable.mode/uninstall.exe/cache/tmp/logs/fullmachine）一律排除（§1.1）。
///
/// `include_logs=false`（默认）时排除 apps/data 下的应用日志：`logs` 目录与 `*.log`
/// 文件；apps 还额外排除 `cache`/`tmp`。数据库一致性文件（#innodb_redo / undo_* /
/// ibdata1 / *.db-wal / *.db-shm）不在此列，始终保留。纯函数，便于单测。
fn classify(rel: &str, include_logs: bool) -> PackAction {
    let top = rel.split('/').next().unwrap_or("");
    match top {
        "apps" => classify_apps(rel, include_logs),
        "data" => classify_data(rel, include_logs),
        "config" => classify_config(rel),
        "settings.json" => {
            if rel == "settings.json" {
                PackAction::RedactSettings
            } else {
                PackAction::Skip
            }
        }
        _ => PackAction::Skip,
    }
}

/// 路径任一段是否命中应用日志（大小写不敏感）。
/// - `logs` 目录名 与 `*.log` 文件：apps、data 下都排除（SpringBoot 的
///   `data/<app>/logs/console.log` 就落在这里）。
/// - `cache`/`tmp`：仅 apps 下排除（由 `with_cache_tmp` 控制），data 下不动。
///
/// 用 `ends_with(".log")` 而非 `contains(".log")`：JDK 自带的
/// `apps/jdk/.../legal/java.logging/` 不得被误伤。逐段判断才能在 filter_entry
/// 阶段剪掉二三级目录（如 `data/springboot/demo/logs/`）。
fn has_log_segment(rest: &str, with_cache_tmp: bool) -> bool {
    rest.split('/').any(|seg| {
        let lower = seg.to_ascii_lowercase();
        lower == "logs"
            || lower.ends_with(".log")
            || (with_cache_tmp && (lower == "cache" || lower == "tmp"))
    })
}

/// apps 日志策略。默认排除 `apps/**/logs/**`、`apps/**/cache/**`、`apps/**/tmp/**`
/// 以及 apps 下任意层级的 `*.log` 文件；`include_logs=true` 时 apps 全部照常打包。
fn classify_apps(rel: &str, include_logs: bool) -> PackAction {
    if include_logs {
        return PackAction::Include;
    }
    let rest = rel.strip_prefix("apps/").unwrap_or("");
    if has_log_segment(rest, true) {
        PackAction::Skip
    } else {
        PackAction::Include
    }
}

fn classify_data(rel: &str, include_logs: bool) -> PackAction {
    let rest = rel.strip_prefix("data/").unwrap_or("");
    // 实例快照 zip + manifest：与整机基线重复且套娃，排除（§1.2）
    if rest == "backups" || rest.starts_with("backups/") {
        return PackAction::Skip;
    }
    // 整机包自身落点，排除避免套娃
    if rest == "fullmachine" || rest.starts_with("fullmachine/") {
        return PackAction::Skip;
    }
    // 凭证密文 / 主密钥 / 传输运行态：跨机不可解密且属 secret（ADR-F02）
    if rest == "backup_transfer/inbox" || rest.starts_with("backup_transfer/inbox/") {
        return PackAction::Skip;
    }
    for secret in [
        "backup_transfer/master.key",
        "backup_transfer/credentials.enc.json",
        "backup_transfer/state.json",
        "backup_transfer/history.jsonl",
    ] {
        if rest == secret {
            return PackAction::Skip;
        }
    }
    // SpringBoot 等应用日志落在 data/<app>/logs/console.log，默认同样排除；
    // 数据库一致性文件（#innodb_redo / undo_* / ibdata1 / *.db-wal / *.db-shm）
    // 既不在 logs 目录也不带 .log 后缀，不受影响。
    if !include_logs && has_log_segment(rest, false) {
        return PackAction::Skip;
    }
    // destinations.json / policy.json 包含（免重录 5 目的地）；其它 backup_transfer 条目按上方排除
    PackAction::Include
}

fn classify_config(rel: &str) -> PackAction {
    let rest = rel.strip_prefix("config/").unwrap_or("");
    if rest == "web-token" {
        return PackAction::Skip; // F1：排除，还原后 load_or_generate 自动生成
    }
    if rest == "dns-accounts.json" {
        return PackAction::RedactDns; // §1.2 条件脱敏
    }
    PackAction::Include
}

fn rel_string(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// 打包压缩等级：速度优先（等级 1 比默认 6 快 2~4 倍，2.2GB 基线体积仅增约 3~8%）。
/// 灾备还原对包体大小不敏感，但对创建耗时敏感。
const PACK_FAST_LEVEL: i32 = 1;
/// 大文件读写缓冲（替代 std::io::copy 默认 8KiB，显著减少编码器调用开销）。
const COPY_CHUNK: usize = 1024 * 1024;
/// 进度节流：大文件内部也按时间推进，避免整个打包过程卡在一个百分比上不动。
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

/// 已压缩格式：直接 Stored 存储，避免对不可压缩数据白耗 CPU（jar/zip/png/jpg 等）。
fn is_precompressed(rel: &str) -> bool {
    let ext = rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "zip" | "jar" | "war" | "ear" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "zst"
            | "png" | "jpg" | "jpeg" | "webp" | "gif" | "mp4" | "mov" | "mkv"
            | "mp3" | "aac" | "ogg" | "woff" | "woff2" | "apk" | "iso"
    )
}

/// 按条目选择压缩策略：预压缩格式 Stored，其余 Deflate 等级 1。
fn entry_options(rel: &str, large: bool) -> FileOptions {
    let opts = if is_precompressed(rel) {
        FileOptions::default().compression_method(CompressionMethod::Stored)
    } else {
        FileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(PACK_FAST_LEVEL))
    };
    opts.unix_permissions(0o755).large_file(large)
}

/// 预扫描：统计将被打包的文件总字节数（进度分母，元数据遍历，不读内容）。
fn total_bytes(app_root: &Path, include_logs: bool) -> u64 {
    let mut total = 0u64;
    for entry in walkdir::WalkDir::new(app_root)
        .follow_links(false)
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| classify(&rel_string(e.path(), app_root), include_logs) != PackAction::Skip)
        .filter_map(Result::ok)
    {
        if entry.file_type().is_file()
            && classify(&rel_string(entry.path(), app_root), include_logs) != PackAction::Skip
        {
            total += entry.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    total
}

/// 把 app_root 打包进 `dest`（调用方保证 dest 是同目录 tempfile）。
/// 返回实际写入的文件数（0 = 空快照，调用方应拒绝落地）。
#[allow(clippy::too_many_arguments)]
fn pack_into(
    app_root: &Path,
    dest: &mut tempfile::NamedTempFile,
    redacted_settings: &Path,
    redacted_dns: Option<&Path>,
    meta: &EmbeddedMeta,
    sink: &dyn EventSink,
    include_logs: bool,
) -> Result<usize, FullMachineError> {
    let opts = FileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o755);
    let mut zip = ZipWriter::new(dest.as_file_mut());
    let total = total_bytes(app_root, include_logs);
    let mut written: u64 = 0;
    let mut last_percent = 0u8;
    let mut has_files = 0usize;
    let mut buf = vec![0u8; COPY_CHUNK];
    let mut last_emit = Instant::now();

    for entry in walkdir::WalkDir::new(app_root)
        .follow_links(false)
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| classify(&rel_string(e.path(), app_root), include_logs) != PackAction::Skip)
    {
        let entry = entry.map_err(|e| FullMachineError::PackFailed(format!("walk: {e}")))?;
        let rel = rel_string(entry.path(), app_root);
        let action = classify(&rel, include_logs);
        if action == PackAction::Skip {
            continue;
        }
        if entry.file_type().is_dir() {
            zip.add_directory(&rel, opts)
                .map_err(|e| FullMachineError::PackFailed(format!("add dir: {e}")))?;
            continue;
        }

        let src = match action {
            PackAction::RedactSettings => redacted_settings.to_path_buf(),
            PackAction::RedactDns => redacted_dns
                .map(Path::to_path_buf)
                .unwrap_or_else(|| entry.path().to_path_buf()),
            _ => entry.path().to_path_buf(),
        };
        let mut input = std::fs::File::open(&src)
            .map_err(|e| FullMachineError::PackFailed(format!("open {rel}: {e}")))?;
        let len = input
            .metadata()
            .map_err(|e| FullMachineError::PackFailed(format!("stat {rel}: {e}")))?
            .len();
        let options = entry_options(&rel, len >= u32::MAX as u64);
        zip.start_file(&rel, options)
            .map_err(|e| FullMachineError::PackFailed(format!("start {rel}: {e}")))?;
        // 分块拷贝：大文件内部按 200ms 节流推进进度，同时避免 8KiB 小缓冲的编码器调用开销
        loop {
            let n = input
                .read(&mut buf)
                .map_err(|e| FullMachineError::PackFailed(format!("read {rel}: {e}")))?;
            if n == 0 {
                break;
            }
            zip.write_all(&buf[..n])
                .map_err(|e| FullMachineError::PackFailed(format!("copy {rel}: {e}")))?;
            written += n as u64;
            let percent = if total == 0 {
                0
            } else {
                ((written * 100 / total).min(100)) as u8
            };
            if percent > last_percent && last_emit.elapsed() >= PROGRESS_INTERVAL {
                last_percent = percent;
                last_emit = Instant::now();
                events::emit_progress(
                    sink,
                    &progress_payload(FullMachinePhase::Packing, written, total, Some(meta.snapshot.id.clone())),
                );
            }
        }
        has_files += 1;
    }

    if has_files == 0 {
        return Err(FullMachineError::EmptySnapshot);
    }

    // 内嵌 meta：还原读 redacted_fields / opx_version，反推 needs_refill。
    let meta_bytes = serde_json::to_vec(meta)
        .map_err(|e| FullMachineError::PackFailed(format!("serialize embedded meta: {e}")))?;
    zip.start_file(EMBEDDED_META_ENTRY, opts)
        .map_err(|e| FullMachineError::PackFailed(format!("start embedded meta: {e}")))?;
    zip.write_all(&meta_bytes)
        .map_err(|e| FullMachineError::PackFailed(format!("write embedded meta: {e}")))?;

    zip.finish()
        .map_err(|e| FullMachineError::PackFailed(format!("finish zip: {e}")))?
        .sync_all()
        .map_err(|e| FullMachineError::PackFailed(format!("sync zip: {e}")))?;
    Ok(has_files)
}

/// 创建整机基线：`create_fullmachine_snapshot(name, note, include_logs)` 的 core 实现。
/// `include_logs=false` 时排除 apps 下日志/缓存/临时目录与 `*.log`（data 不受影响）。
pub fn create_snapshot(
    transfer: &TransferService,
    version: &str,
    name: Option<String>,
    note: Option<String>,
    include_logs: bool,
    keep_count: Option<usize>,
) -> Result<FullMachineSnapshotMeta, FullMachineError> {
    let sink = transfer.inner.sink.as_ref();
    let result = create_snapshot_inner(transfer, version, name, note, include_logs, keep_count);
    match &result {
        Ok(meta) => emit_completed(
            sink,
            &completed_payload("Succeeded", "Create", Some(meta.id.clone()), None),
        ),
        Err(e) => emit_completed(
            sink,
            &completed_payload("Failed", "Create", None, Some(e.to_i18n_key())),
        ),
    }
    result
}

fn create_snapshot_inner(
    transfer: &TransferService,
    version: &str,
    name: Option<String>,
    note: Option<String>,
    include_logs: bool,
    keep_count: Option<usize>,
) -> Result<FullMachineSnapshotMeta, FullMachineError> {
    let sink = transfer.inner.sink.as_ref();
    let app_root = paths::app_root();
    let dir = fullmachine_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| FullMachineError::Io(format!("mkdir fullmachine dir: {e}")))?;

    events::emit_progress(sink, &progress_payload(FullMachinePhase::Packing, 0, 0, None));

    // 1. 脱敏 settings.json（内存副本 → tempfile，原文件逐字节不变）
    let settings_path = paths::settings_path();
    let original = std::fs::read(&settings_path)
        .map_err(|e| FullMachineError::PackFailed(format!("read settings: {e}")))?;
    let redacted = redact::redact_settings_value(&original)?;
    let settings_temp = redact::write_redacted_temp(&redacted.bytes)?;

    // 2. dns-accounts.json 条件脱敏（文件不存在则跳过）
    let dns_path = paths::config_dir().join("dns-accounts.json");
    let dns_temp = if dns_path.exists() {
        let bytes = std::fs::read(&dns_path)
            .map_err(|e| FullMachineError::PackFailed(format!("read dns-accounts: {e}")))?;
        let clean = redact::redact_dns_accounts(&bytes)?;
        Some(redact::write_redacted_temp(&clean)?)
    } else {
        None
    };

    // 3. 分配 id + 临时 zip（同目录 tempfile，persist 原子落点）
    let ts = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let (id, zip_path) = {
        let state = transfer.inner.state.blocking_lock();
        resolve_unused_id(&dir, &ts, |id| state.baseline_seen(id))
    };
    let mut candidate = tempfile::NamedTempFile::new_in(&dir)
        .map_err(|e| FullMachineError::PackFailed(format!("create zip temp: {e}")))?;

    let has_apps = app_root.join("apps").exists();
    let has_data = app_root.join("data").exists();
    let has_config = app_root.join("config").exists();
    let mut included_roots = Vec::new();
    if has_apps {
        included_roots.push("apps".to_string());
    }
    if has_data {
        included_roots.push("data".to_string());
    }
    if has_config {
        included_roots.push("config".to_string());
    }
    included_roots.push("settings.json".to_string());

    let embedded = EmbeddedMeta {
        schema_version: EMBEDDED_META_SCHEMA_VERSION,
        snapshot: FullMachineSnapshotMeta {
            id: id.clone(),
            created_at: Local::now().to_rfc3339(),
            opx_version: version.to_string(),
            size_bytes: 0, // 打包时未知，还原不依赖
            sha256_hex: String::new(),
            included_roots: included_roots.clone(),
            redacted_fields: redacted.cleared_fields.clone(),
            name: name.clone(),
            note: note.clone(),
        },
    };

    let created_at = embedded.snapshot.created_at.clone();
    pack_into(
        &app_root,
        &mut candidate,
        settings_temp.path(),
        dns_temp.as_ref().map(|t| t.path()),
        &embedded,
        sink,
        include_logs,
    )?;

    // 4. 流式 sha256 + 持久化（Windows 只读位坑）
    let (sha256_hex, size_bytes) = sha256_file(candidate.path())
        .map_err(|e| super::error::from_transfer(&e))?;
    candidate.persist_noclobber(&zip_path)
        .map_err(|e| FullMachineError::PackFailed(format!("persist zip: {e}")))?;

    // 5. 写 manifest（滚动保留）
    let keep = keep_count.unwrap_or_else(|| {
        crate::utils::settings::read_settings().map(|s| s.snapshot_keep.max(1) as usize).unwrap_or(5)
    });
    let meta = FullMachineSnapshotMeta {
        id,
        created_at,
        opx_version: version.to_string(),
        size_bytes,
        sha256_hex,
        included_roots,
        redacted_fields: redacted.cleared_fields,
        name,
        note,
    };
    // parse_major_version 在此不参与校验，仅确保版本串可被下游解析时无需 panic；
    // 实际跨版本提示由 restore 的 VersionMismatch 负责。
    let _ = parse_major_version(version);
    // 只在提交清单时与上传入队、清理共用状态锁，压缩过程不阻塞上传。
    {
        let state = transfer.inner.state.blocking_lock();
        super::manifest::upsert_protected(&dir, meta.clone(), keep, |id| state.fullmachine_in_use(id))?;
    }

    events::emit_progress(
        sink,
        &progress_payload(FullMachinePhase::Done, size_bytes, size_bytes, Some(meta.id.clone())),
    );
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(path: &str) -> String {
        path.replace('\\', "/")
    }

    #[test]
    fn classify_includes_required_roots() {
        assert_eq!(classify("apps/nginx/1.0/conf/nginx.conf", false), PackAction::Include);
        assert_eq!(classify("data", false), PackAction::Include);
        assert_eq!(classify("config", false), PackAction::Include);
    }

    #[test]
    fn classify_excludes_cache_tmp_logs_and_exe() {
        for p in ["cache", "tmp", "logs", "opx.exe", "resources", "portable.mode", "uninstall.exe", "opx.dll"] {
            assert_eq!(classify(&rel(p), false), PackAction::Skip, "path={p}");
        }
    }

    #[test]
    fn classify_settings_and_dns_are_redacted() {
        assert_eq!(classify("settings.json", false), PackAction::RedactSettings);
        assert_eq!(classify("config/dns-accounts.json", false), PackAction::RedactDns);
    }

    #[test]
    fn classify_excludes_web_token_and_secrets() {
        for p in [
            "config/web-token",
            "data/backups/nginx/snap.zip",
            "data/backup_transfer/master.key",
            "data/backup_transfer/credentials.enc.json",
            "data/backup_transfer/state.json",
            "data/backup_transfer/history.jsonl",
            "data/backup_transfer/inbox/tmp",
            "data/fullmachine/old.zip",
        ] {
            assert_eq!(classify(&rel(p), false), PackAction::Skip, "path={p}");
        }
    }

    /// 整机还原 staging 与基线自身落点都不得进入新基线，否则自包含套娃
    /// （zip / sidecar / expand / seed-backup 全算）。顶层 tmp 与 data/fullmachine 均排除。
    #[test]
    fn classify_excludes_restore_staging_and_fullmachine_dir() {
        let id = "20261221_090000";
        let paths = [
            "tmp/fullmachine-restore".to_string(),
            format!("tmp/fullmachine-restore/{id}"),
            format!("tmp/fullmachine-restore/{id}/{id}.zip"),
            format!("tmp/fullmachine-restore/{id}/{id}.zip.sha256"),
            format!("tmp/fullmachine-restore/{id}/expand/apps/jdk/bin/msvcp140.dll"),
            format!("tmp/fullmachine-restore/{id}/seed-backup/settings.json"),
            "data/fullmachine".to_string(),
            "data/fullmachine/inbox".to_string(),
            format!("data/fullmachine/inbox/{id}"),
        ];
        for p in paths {
            assert_eq!(classify(&rel(&p), false), PackAction::Skip, "path={p}");
            assert_eq!(classify(&rel(&p), true), PackAction::Skip, "path={p}");
        }
    }

    #[test]
    fn classify_includes_destination_config() {
        assert_eq!(classify("data/backup_transfer/destinations.json", false), PackAction::Include);
        assert_eq!(classify("data/backup_transfer/policy.json", false), PackAction::Include);
        assert_eq!(classify("data/springboot/app/app.jar", false), PackAction::Include);
        assert_eq!(classify("data/sites-data/site/index.html", false), PackAction::Include);
        assert_eq!(classify("config/installed.json", false), PackAction::Include);
    }

    /// 默认策略：排除 apps 下 logs/cache/tmp 与 *.log；data 下应用日志亦排除，
    /// 但数据库一致性文件（#innodb_redo / undo_* / ibdata1、SQLite wal/shm）必须原样保留。
    #[test]
    fn classify_default_excludes_app_logs_but_keeps_data_db_files() {
        for p in [
            "apps/nginx/1.0/logs",
            "apps/nginx/1.0/logs/access.log",
            "apps/nginx/1.0/cache/page",
            "apps/nginx/1.0/tmp/lock",
            "apps/mysql/8.0/data/mysql.log",
            "apps/boot.log",
            "logs/opx.log",
            "cache/a",
            "tmp/b",
        ] {
            assert_eq!(classify(&rel(p), false), PackAction::Skip, "path={p}");
        }
        for p in [
            "apps/nginx/1.0/conf/nginx.conf",
            "data/mysql/data/#innodb_redo/ibdata1",
            "data/mysql/data/undo_001",
            "data/mysql/data/ibdata1",
            "data/mysql/data/mysql-bin.000001",
            "data/sqlite/app.db-wal",
            "data/sqlite/app.db-shm",
            "data/sqlite/app.db",
        ] {
            assert_eq!(classify(&rel(p), false), PackAction::Include, "path={p}");
        }
    }

    /// 集成实测回归（20261221_145149.zip）：6 个漏出的应用日志条目全部来自
    /// data/springboot/demo-*/logs/console.log。默认必须 Skip，include_logs=true 恢复；
    /// 同一 data 树下的数据库一致性文件两种模式都不得误伤。
    #[test]
    fn classify_data_springboot_logs_toggle_without_touching_db_consistency_files() {
        let app_logs = [
            "data/springboot/demo/logs/console.log",
            "data/springboot/demo-jdk17/logs/console.log",
            "data/springboot/demo-jdk21/logs/console.log",
            "data/springboot/demo-jdk8/logs/console.log",
            "data/springboot/demo/logs",
            "data/springboot/demo/console.LOG",
            "data/sites-data/site/logs/access.log",
        ];
        for p in app_logs {
            assert_eq!(classify(&rel(p), false), PackAction::Skip, "默认应排除: {p}");
            assert_eq!(classify(&rel(p), true), PackAction::Include, "include_logs 应保留: {p}");
        }

        // MySQL redo 目录名是 #innodb_redo（不是 logs），绝不能被新规则误伤；
        // undo_* / ibdata1 / SQLite wal-shm 同样两种模式都保留。
        let db_files = [
            "apps/mysql/8.4.11/data/#innodb_redo/ib_redo0",
            "apps/mysql/8.4.11/data/#innodb_redo/ib_redo1",
            "apps/mysql/8.4.11/data/undo_001",
            "apps/mysql/8.4.11/data/undo_002",
            "apps/mysql/8.4.11/data/ibdata1",
            "data/mysql/data/#innodb_redo/ib_redo0",
            "data/mysql/data/undo_001",
            "data/mysql/data/ibdata1",
            "data/sqlite/app.db-wal",
            "data/sqlite/app.db-shm",
            "data/springboot/demo-jdk17/app.jar",
            "data/springboot/apps.json",
        ];
        for p in db_files {
            assert_eq!(classify(&rel(p), false), PackAction::Include, "默认不得误伤: {p}");
            assert_eq!(classify(&rel(p), true), PackAction::Include, "不得误伤: {p}");
        }

        // 既有排除规则不因日志策略变化而放松
        for p in [
            "data/backups/nginx/snap.zip",
            "data/fullmachine/old.zip",
            "data/backup_transfer/master.key",
            "data/backup_transfer/credentials.enc.json",
            "data/backup_transfer/inbox/tmp",
        ] {
            assert_eq!(classify(&rel(p), false), PackAction::Skip, "path={p}");
            assert_eq!(classify(&rel(p), true), PackAction::Skip, "path={p}");
        }

        // JDK 自带 legal/java.logging/ 不能被 .log 后缀规则误伤
        assert_eq!(
            classify("apps/jdk/25.0.5.1+2/legal/java.logging/LICENSE", false),
            PackAction::Include
        );
    }

    /// include_logs=true 保留 apps/data 日志；顶层排除与 data 既有规则不随之放松。
    #[test]
    fn classify_include_logs_keeps_app_logs_but_top_level_rules_hold() {
        for p in [
            "apps/nginx/1.0/logs/access.log",
            "apps/nginx/1.0/cache/page",
            "apps/nginx/1.0/tmp/lock",
            "apps/mysql/8.0/logs/opx-mysql.log",
            "apps/boot.log",
        ] {
            assert_eq!(classify(&rel(p), true), PackAction::Include, "path={p}");
        }
        for p in [
            "logs/opx.log",
            "cache/a",
            "tmp/b",
            "data/backups/nginx/snap.zip",
            "data/fullmachine/old.zip",
            "data/backup_transfer/master.key",
        ] {
            assert_eq!(classify(&rel(p), true), PackAction::Skip, "path={p}");
        }
        assert_eq!(classify("settings.json", true), PackAction::RedactSettings);
        assert_eq!(classify("config/dns-accounts.json", true), PackAction::RedactDns);
    }

    /// 端到端（zip 条目级）：默认排除应用日志/缓存、保留 data 数据库一致性文件；
    /// include_logs=true 时应用日志/缓存回到包内，data 规则不变。
    #[test]
    fn pack_into_log_policy_toggles_app_logs_only() {
        use crate::event::sinks::FanOutSink;
        use std::sync::Arc;

        let base = std::env::temp_dir().join(format!("opx_fm_logs_{}", uuid::Uuid::new_v4()));
        let app = base.join("app_root");
        std::fs::create_dir_all(app.join("apps/nginx/1.0/logs")).unwrap();
        std::fs::create_dir_all(app.join("apps/nginx/1.0/cache")).unwrap();
        std::fs::create_dir_all(app.join("data/mysql/data/#innodb_redo")).unwrap();
        std::fs::create_dir_all(app.join("data/sqlite")).unwrap();
        std::fs::create_dir_all(app.join("data/springboot/demo-jdk17/logs")).unwrap();
        std::fs::write(app.join("apps/nginx/1.0/nginx.conf"), b"server{}").unwrap();
        std::fs::write(app.join("apps/nginx/1.0/logs/access.log"), b"GET /").unwrap();
        std::fs::write(app.join("apps/nginx/1.0/cache/page"), b"cached").unwrap();
        std::fs::write(app.join("apps/boot.log"), b"boot").unwrap();
        std::fs::write(app.join("data/mysql/data/#innodb_redo/ibdata1"), vec![3u8; 32]).unwrap();
        std::fs::write(app.join("data/mysql/data/undo_001"), vec![4u8; 32]).unwrap();
        std::fs::write(app.join("data/sqlite/app.db-wal"), vec![5u8; 32]).unwrap();
        std::fs::write(app.join("data/sqlite/app.db-shm"), vec![6u8; 32]).unwrap();
        std::fs::write(app.join("data/springboot/demo-jdk17/app.jar"), vec![7u8; 32]).unwrap();
        std::fs::write(app.join("data/springboot/demo-jdk17/logs/console.log"), b"Spring Boot started").unwrap();
        std::fs::write(app.join("settings.json"), b"{\"theme\":\"auto\"}").unwrap();

        let redacted = redact::redact_settings_value(br#"{"theme":"auto","smtp_pass":"secret"}"#).unwrap();
        let settings_temp = redact::write_redacted_temp(&redacted.bytes).unwrap();
        let meta = EmbeddedMeta {
            schema_version: EMBEDDED_META_SCHEMA_VERSION,
            snapshot: FullMachineSnapshotMeta {
                id: "20261221_090000".into(),
                created_at: "2026-12-21T09:00:00+08:00".into(),
                opx_version: "0.5.12".into(),
                size_bytes: 0,
                sha256_hex: String::new(),
                included_roots: vec!["apps".into(), "data".into(), "settings.json".into()],
                redacted_fields: vec!["smtp_pass".into()],
                name: None,
                note: None,
            },
        };
        let sink: Arc<dyn EventSink> = Arc::new(FanOutSink::new(vec![]));
        let out_dir = base.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();

        let names_for = |include_logs: bool| -> Vec<String> {
            let mut candidate = tempfile::NamedTempFile::new_in(&out_dir).unwrap();
            pack_into(
                &app,
                &mut candidate,
                settings_temp.path(),
                None,
                &meta,
                sink.as_ref(),
                include_logs,
            )
            .unwrap();
            let archive = std::fs::File::open(candidate.path()).unwrap();
            let mut zip = zip::ZipArchive::new(archive).unwrap();
            (0..zip.len())
                .map(|i| zip.by_index(i).unwrap().name().to_string())
                .collect()
        };

        let default_names = names_for(false);
        assert!(default_names.contains(&"apps/nginx/1.0/nginx.conf".to_string()));
        assert!(
            !default_names.iter().any(|n| n.contains("/logs/")
                || n.contains("/cache/")
                || n.ends_with(".log")),
            "默认包内不得含应用日志/缓存: {default_names:?}"
        );
        assert!(
            !default_names.contains(&"data/springboot/demo-jdk17/logs/console.log".to_string()),
            "默认包内不得含 SpringBoot 应用日志: {default_names:?}"
        );
        for p in [
            "data/mysql/data/#innodb_redo/ibdata1",
            "data/mysql/data/undo_001",
            "data/sqlite/app.db-wal",
            "data/sqlite/app.db-shm",
            "data/springboot/demo-jdk17/app.jar",
        ] {
            assert!(default_names.contains(&p.to_string()), "data 文件必须保留: {p}");
        }

        let with_logs = names_for(true);
        for p in [
            "apps/nginx/1.0/logs/access.log",
            "apps/nginx/1.0/cache/page",
            "apps/boot.log",
            "data/springboot/demo-jdk17/logs/console.log",
            "data/mysql/data/#innodb_redo/ibdata1",
        ] {
            assert!(with_logs.contains(&p.to_string()), "include_logs 应包含: {p}");
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn precompressed_formats_bypass_deflate() {
        for p in [
            "apps/nacos/target/nacos-server.jar",
            "apps/jdk/25.0.5.1+2/lib/src.zip",
            "data/logo.PNG",
            "data/demo.mp4",
        ] {
            assert!(is_precompressed(p), "应直接 Stored: {p}");
        }
        for p in ["apps/mysql/bin/mysqld.pdb", "data/springboot/app/common.js", "apps/jdk/lib/modules", "settings.json"] {
            assert!(!is_precompressed(p), "应走 Deflate: {p}");
        }
    }

    #[test]
    fn pack_into_writes_streaming_zip_and_meta() {
        let base = std::env::temp_dir().join(format!("opx_fm_pack_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let app = base.join("app_root");
        std::fs::create_dir_all(app.join("apps/nginx/1.0")).unwrap();
        std::fs::create_dir_all(app.join("data/springboot/demo")).unwrap();
        std::fs::create_dir_all(app.join("cache")).unwrap();
        std::fs::write(app.join("apps/nginx/1.0/nginx.conf"), b"server{}").unwrap();
        std::fs::write(app.join("data/springboot/demo/app.jar"), vec![7u8; 4096]).unwrap();
        std::fs::write(app.join("settings.json"), b"{\"theme\":\"auto\"}").unwrap();
        std::fs::write(app.join("cache/download.zip"), b"big").unwrap();

        let settings = br#"{"theme":"auto","smtp_pass":"secret"}"#;
        let redacted = redact::redact_settings_value(settings).unwrap();
        let settings_temp = redact::write_redacted_temp(&redacted.bytes).unwrap();
        let meta = EmbeddedMeta {
            schema_version: EMBEDDED_META_SCHEMA_VERSION,
            snapshot: FullMachineSnapshotMeta {
                id: "20261221_090000".into(),
                created_at: "2026-12-21T09:00:00+08:00".into(),
                opx_version: "0.5.12".into(),
                size_bytes: 0,
                sha256_hex: String::new(),
                included_roots: vec!["apps".into(), "data".into(), "settings.json".into()],
                redacted_fields: vec!["smtp_pass".into()],
                name: None,
                note: None,
            },
        };
        use crate::event::sinks::FanOutSink;
        use std::sync::Arc;
        let sink: Arc<dyn EventSink> = Arc::new(FanOutSink::new(vec![]));
        let out_dir = base.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();
        let mut candidate = tempfile::NamedTempFile::new_in(&out_dir).unwrap();
        let n = pack_into(&app, &mut candidate, settings_temp.path(), None, &meta, sink.as_ref(), false).unwrap();
        assert!(n >= 2, "至少 settings + 两个应用文件");

        let archive = std::fs::File::open(candidate.path()).unwrap();
        let mut zip = zip::ZipArchive::new(archive).unwrap();
        let names: Vec<String> = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().to_string()).collect();
        assert!(names.contains(&"apps/nginx/1.0/nginx.conf".to_string()));
        assert!(names.contains(&"data/springboot/demo/app.jar".to_string()));
        assert!(names.contains(&"settings.json".to_string()));
        assert!(names.contains(&EMBEDDED_META_ENTRY.to_string()));
        assert!(!names.iter().any(|n| n.starts_with("cache/")));
        {
            let jar = zip.by_name("data/springboot/demo/app.jar").unwrap();
            assert_eq!(jar.compression(), CompressionMethod::Stored, "已压缩格式直接存储");
        }
        {
            let conf = zip.by_name("apps/nginx/1.0/nginx.conf").unwrap();
            assert_eq!(conf.compression(), CompressionMethod::Deflated, "文本仍走 Deflate");
        }
        // settings.json 条目是脱敏副本
        let mut entry = zip.by_name("settings.json").unwrap();
        let mut body = String::new();
        std::io::Read::read_to_string(&mut entry, &mut body).unwrap();
        assert!(!body.contains("secret"), "包内 settings 不得含敏感值");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
