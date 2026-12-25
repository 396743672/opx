//! 远端备份列表的 sidecar 补读（IA-fix spec §1.4）。
//!
//! **语义边界**：本模块只产出 `Option`，永不返回 `Err` —— 补读失败必须降级为
//! 「这一行没有软件元数据」，绝不能让整条列表失败（P3）；`list_remote` 的错误
//! 仍在 `restore_service::list_remote_backups` 照旧上抛。
//!
//! 成本边界（§1.5）：只对 `has_manifest == true` 的 zip 发请求，按列表顺序取前
//! `SIDECAR_ENRICH_MAX` 条，并发 `SIDECAR_ENRICH_CONCURRENCY`，单条 4s，整段 12s。

use std::time::Duration;

use futures::StreamExt;
use tokio_util::sync::CancellationToken;

use crate::services::fullmachine::model::{FULLMACHINE_SENTINEL_ID, FULLMACHINE_SOURCE_KEY};
use crate::utils::paths;

use super::backend::TransferBackend;
use super::model::{
    Destination, RemoteBackupEntry, RemoteEntryKind, RemoteManifestSidecar, RemoteManifestSummary,
    Secret,
};
use super::restore_support::parse_manifest_sidecar;

/// 补读候选上限：按 `list_remote` 返回顺序（snapshot_id 倒序，旧的在后）取前 40 条。
/// 超出部分保持 `manifest: None`（AC-12）。
pub(crate) const SIDECAR_ENRICH_MAX: usize = 40;
/// 并发度：百度 xpan 单用户并发建议 ≤5，弱网/网盘限流下取 4。
pub(crate) const SIDECAR_ENRICH_CONCURRENCY: usize = 4;
/// 单条补读超时（小于段 1 的 15s，保证「列表先回来」）。
const SIDECAR_ITEM_TIMEOUT_SECS: u64 = 4;
/// 整段补读总预算。
const SIDECAR_BUDGET_SECS: u64 = 12;
/// sidecar 单文件上限：远端内容是**不可信输入**（sidecar 实际 ~500B，P5）。
pub(crate) const SIDECAR_MAX_BYTES: usize = 64 * 1024;

/// 补读 `has_manifest == true` 的 zip 条目的 sidecar，回填 `manifest`。
///
/// 失败语义：超时 / 坏 JSON / schema 不符 / 超大文件 / 下载报错 → 该行 `manifest = None`，
/// 其余字段（`key` / `size_bytes` / `modified_at` / `has_manifest` …）一律不动。
pub(crate) async fn enrich_manifests(
    backend: &dyn TransferBackend,
    dest: &Destination,
    cred: Option<&Secret>,
    entries: &mut [RemoteBackupEntry],
) {
    enrich_with(
        backend,
        dest,
        cred,
        entries,
        Duration::from_secs(SIDECAR_BUDGET_SECS),
        Duration::from_secs(SIDECAR_ITEM_TIMEOUT_SECS),
    )
    .await;
}

/// 预算参数化的内层实现（便于单测用毫秒级预算验证「超时保留已完成」）。
async fn enrich_with(
    backend: &dyn TransferBackend,
    dest: &Destination,
    cred: Option<&Secret>,
    entries: &mut [RemoteBackupEntry],
    budget: Duration,
    item_timeout: Duration,
) {
    // §1.4-1/2：候选仅「zip 且声称有 sidecar」的前 N 条；`has_manifest == false`
    // 的条目一次请求都不发（旧备份零开销）。
    let cands: Vec<(usize, RemoteBackupEntry)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == RemoteEntryKind::SnapshotZip && e.has_manifest)
        .take(SIDECAR_ENRICH_MAX)
        .map(|(i, e)| (i, e.clone()))
        .collect();
    if cands.is_empty() {
        return;
    }

    // §1.4-4：整段超时后**已完成的写入保留、未完成的留 None**，不返回 Err。
    let _ = tokio::time::timeout(budget, async {
        let mut stream = futures::stream::iter(cands)
            .map(|(i, e)| async move { (i, probe_sidecar(backend, dest, cred, &e, item_timeout).await) })
            .buffer_unordered(SIDECAR_ENRICH_CONCURRENCY);
        while let Some((i, summary)) = stream.next().await {
            entries[i].manifest = summary;
        }
    })
    .await;
}

/// 单条补读：4s 超时 + 一切失败降级为 `None`。
async fn probe_sidecar(
    backend: &dyn TransferBackend,
    dest: &Destination,
    cred: Option<&Secret>,
    entry: &RemoteBackupEntry,
    item_timeout: Duration,
) -> Option<RemoteManifestSummary> {
    tokio::time::timeout(
        item_timeout,
        probe_inner(backend, dest, cred, entry),
    )
    .await
    .ok()
    .flatten()
}

async fn probe_inner(
    backend: &dyn TransferBackend,
    dest: &Destination,
    cred: Option<&Secret>,
    entry: &RemoteBackupEntry,
) -> Option<RemoteManifestSummary> {
    if !safe_snapshot_id(&entry.snapshot_id) {
        return None; // 落盘文件名只由 snapshot_id 拼，先挡掉路径分隔符
    }
    let root = paths::data_dir().join("backup_transfer");
    std::fs::create_dir_all(&root).ok()?;
    // 落地在 tempdir（析构即删），只读不写业务目录（P2）。
    let tmp = tempfile::Builder::new()
        .prefix("sidecar-probe")
        .tempdir_in(&root)
        .ok()?;
    let path = tmp.path().join(format!("{}.manifest.json", entry.snapshot_id));
    let cancel = CancellationToken::new();
    backend
        .download_remote(dest, cred, &entry.manifest_entry(), &path, &cancel)
        .await
        .ok()?;
    let bytes = std::fs::read(&path).ok()?;
    if bytes.len() > SIDECAR_MAX_BYTES {
        return None; // P5：远端不可信内容，超上限直接判无效
    }
    // schema_version == 1 且 snapshot.id == snapshot_id 由 parse_manifest_sidecar 校验
    let sidecar = parse_manifest_sidecar(&bytes, &entry.snapshot_id).ok()?;
    Some(summarize(&sidecar))
}

/// sidecar → 列表摘要（§1.4-8，字段逐一对应契约）。
fn summarize(sidecar: &RemoteManifestSidecar) -> RemoteManifestSummary {
    let snap = &sidecar.snapshot;
    RemoteManifestSummary {
        schema_version: sidecar.schema_version,
        installed_id: sidecar.installed_id.clone(),
        source_key: snap.source_key.clone(),
        source_version: snap.source_version.clone(),
        major_version: snap.major_version,
        created_at: snap.created_at.clone(),
        name: snap.name.clone(),
        note: snap.note.clone(),
        is_fullmachine: is_fullmachine(&sidecar.installed_id, &snap.source_key),
    }
}

/// 派生分类：整机包的哨兵 installed_id 或 source_key（不写字面量两遍）。
fn is_fullmachine(installed_id: &str, source_key: &str) -> bool {
    installed_id == FULLMACHINE_SENTINEL_ID || source_key == FULLMACHINE_SOURCE_KEY
}

/// snapshot_id 只允许 `[0-9_-]`（与 `snapshot_id_from_filename` 的形状一致），
/// 避免不可信 backend 用 `../` 之类拼进本地临时文件名。
fn safe_snapshot_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::Mutex;

    use async_trait::async_trait;

    use crate::services::backup_transfer::error::TransferError;
    use crate::services::backup_transfer::model::{
        DestinationKind, DownloadedFile, TestResult, TransferJob,
    };

    type Calls = Mutex<Vec<String>>;

    /// 只实现 `download_remote` 的假后端：按 manifest key 吐预置字节，并记录请求过的 key。
    struct FakeBackend {
        files: HashMap<String, Vec<u8>>,
        slow: Vec<String>,
        calls: Calls,
    }

    impl FakeBackend {
        fn new() -> Self {
            FakeBackend {
                files: HashMap::new(),
                slow: Vec::new(),
                calls: Mutex::new(Vec::new()),
            }
        }
        fn with_file(mut self, key: String, bytes: Vec<u8>) -> Self {
            self.files.insert(key, bytes);
            self
        }
        fn with_slow(mut self, key: String) -> Self {
            self.slow.push(key);
            self
        }
        fn call_count(&self) -> usize {
            self.calls.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl TransferBackend for FakeBackend {
        fn kind(&self) -> &'static str {
            "local_dir"
        }
        async fn test(&self, _d: &Destination, _cred: Option<&Secret>) -> Result<TestResult, TransferError> {
            Ok(TestResult { ok: true, latency_ms: 0, error_code: None })
        }
        async fn upload_chunk(
            &self,
            _d: &Destination,
            _c: Option<&Secret>,
            _j: &TransferJob,
            _o: u64,
            chunk: &[u8],
            _x: &CancellationToken,
        ) -> Result<u64, TransferError> {
            Ok(chunk.len() as u64)
        }
        async fn remote_size(
            &self,
            _d: &Destination,
            _cred: Option<&Secret>,
            _j: &TransferJob,
        ) -> Result<Option<u64>, TransferError> {
            Ok(None)
        }
        async fn finalize(
            &self,
            _d: &Destination,
            _cred: Option<&Secret>,
            _j: &TransferJob,
            _s: &str,
            _m: &RemoteManifestSidecar,
        ) -> Result<(), TransferError> {
            Ok(())
        }
        async fn apply_retention(&self, _d: &Destination, _cred: Option<&Secret>, _k: usize) -> Result<(), TransferError> {
            Ok(())
        }
        async fn list_remote(
            &self,
            _d: &Destination,
            _c: Option<&Secret>,
        ) -> Result<Vec<RemoteBackupEntry>, TransferError> {
            Ok(vec![])
        }
        async fn download_remote(
            &self,
            _d: &Destination,
            _c: Option<&Secret>,
            e: &RemoteBackupEntry,
            local_path: &Path,
            _x: &CancellationToken,
        ) -> Result<DownloadedFile, TransferError> {
            self.calls.lock().unwrap().push(e.key.clone());
            if self.slow.iter().any(|k| k == &e.key) {
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
            let Some(bytes) = self.files.get(&e.key) else {
                return Err(TransferError::RemoteNotFound(e.key.clone()));
            };
            std::fs::write(local_path, bytes).map_err(|err| TransferError::Io(format!("{err}")))?;
            Ok(DownloadedFile {
                local_path: local_path.to_path_buf(),
                bytes_written: bytes.len() as u64,
                sha256_hex: String::new(),
            })
        }
    }

    fn dest() -> Destination {
        Destination {
            id: "d1".into(),
            name: "local".into(),
            kind: DestinationKind::LocalDir,
            enabled: true,
            auto_upload: false,
            installed_ids: vec![],
            remote_base: "/tmp/opx-enrich-test".into(),
            path_template: None,
            keep_count: 5,
            credential_backend_hint: None,
            cloud_provider: None,
            created_at: "t".into(),
            updated_at: "t".into(),
            deleted_at: None,
            host: None,
            port: None,
            username: None,
            tls_mode: None,
            accept_invalid_certs: false,
        }
    }

    fn entry(id: &str, has_manifest: bool) -> RemoteBackupEntry {
        RemoteBackupEntry {
            key: format!("nginx/i/{id}.zip"),
            snapshot_id: id.into(),
            filename: format!("{id}.zip"),
            kind: RemoteEntryKind::SnapshotZip,
            size_bytes: 123,
            modified_at: Some("2026-12-01T00:00:00+08:00".into()),
            has_manifest,
            has_checksum: true,
            manifest: None,
        }
    }

    fn manifest_key(id: &str) -> String {
        format!("nginx/i/{id}.manifest.json")
    }

    fn sidecar_bytes(id: &str, installed_id: &str, source_key: &str, version: &str, schema: u32) -> Vec<u8> {
        serde_json::json!({
            "schema_version": schema,
            "installed_id": installed_id,
            "snapshot": {
                "id": id,
                "created_at": "2026-12-17T09:31:04+08:00",
                "source_key": source_key,
                "source_version": version,
                "major_version": 1,
                "size_bytes": 10,
                "format": "zip",
                "name": null,
                "note": null
            }
        })
        .to_string()
        .into_bytes()
    }

    const ID: &str = "20261217_093104";

    #[tokio::test]
    async fn enrich_fills_summary_and_keeps_other_fields() {
        let b = FakeBackend::new()
            .with_file(manifest_key(ID), sidecar_bytes(ID, "inst-1", "nginx", "1.24", 1));
        let mut entries = vec![entry(ID, true)];
        enrich_manifests(&b, &dest(), None, &mut entries).await;

        let m = entries[0].manifest.clone().expect("sidecar 有效 → Some");
        assert_eq!(m.schema_version, 1);
        assert_eq!(m.installed_id, "inst-1");
        assert_eq!(m.source_key, "nginx");
        assert_eq!(m.source_version, "1.24");
        assert_eq!(m.major_version, Some(1));
        assert_eq!(m.created_at, "2026-12-17T09:31:04+08:00");
        assert_eq!(m.name, None);
        assert_eq!(m.note, None);
        assert!(!m.is_fullmachine, "普通软件备份不是整机包");

        // 段 1 决定的其他字段一律不被覆写（§1.4-10）
        assert_eq!(entries[0].key, format!("nginx/i/{ID}.zip"));
        assert_eq!(entries[0].size_bytes, 123);
        assert_eq!(
            entries[0].modified_at.as_deref(),
            Some("2026-12-01T00:00:00+08:00")
        );
        assert!(entries[0].has_manifest && entries[0].has_checksum);
        assert_eq!(b.call_count(), 1, "每条目只发 1 个请求");
    }

    #[tokio::test]
    async fn enrich_never_requests_entries_without_manifest() {
        let b = FakeBackend::new();
        let mut entries = vec![entry("20261201_010101", false), entry(ID, false)];
        enrich_manifests(&b, &dest(), None, &mut entries).await;
        assert_eq!(b.call_count(), 0, "has_manifest=false 一次请求都不发");
        assert!(entries.iter().all(|e| e.manifest.is_none()));
    }

    #[tokio::test]
    async fn enrich_download_failure_degrades_to_none_not_err() {
        let b = FakeBackend::new(); // 没有任何 sidecar → RemoteNotFound
        let mut entries = vec![entry(ID, true)];
        enrich_manifests(&b, &dest(), None, &mut entries).await;
        assert!(entries[0].manifest.is_none(), "读不到只降级，不失败列表");
        assert!(entries[0].has_manifest, "has_manifest 是段 1 的事实，补读不改变");
    }

    #[tokio::test]
    async fn enrich_rejects_invalid_sidecars() {
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("非法 JSON", b"{not json".to_vec()),
            (
                "缺 snapshot 字段",
                br#"{"schema_version":1,"installed_id":"i"}"#.to_vec(),
            ),
            ("schema_version 不符", sidecar_bytes(ID, "i", "nginx", "1.24", 99)),
            (
                "snapshot.id 不匹配",
                sidecar_bytes("20261217_999999", "i", "nginx", "1.24", 1),
            ),
        ];
        for (label, bytes) in cases {
            let b = FakeBackend::new().with_file(manifest_key(ID), bytes);
            let mut entries = vec![entry(ID, true)];
            enrich_manifests(&b, &dest(), None, &mut entries).await;
            assert!(entries[0].manifest.is_none(), "{label} 必须判无效");
            assert!(entries[0].has_manifest, "{label}: has_manifest 语义不变");
        }
    }

    #[tokio::test]
    async fn enrich_rejects_oversized_sidecar_but_accepts_exact_limit() {
        // 边界：> 64 KiB 判无效（合法 JSON + 尾随空白，只靠大小拦下）
        let mut too_big = sidecar_bytes(ID, "i", "nginx", "1.24", 1);
        too_big.resize(SIDECAR_MAX_BYTES + 1, b' ');
        let b = FakeBackend::new().with_file(manifest_key(ID), too_big);
        let mut entries = vec![entry(ID, true)];
        enrich_manifests(&b, &dest(), None, &mut entries).await;
        assert!(entries[0].manifest.is_none(), "超 64 KiB 判无效（P5）");

        // 恰好等于上限仍接受（拦截条件是严格大于）
        let mut exact = sidecar_bytes(ID, "i", "nginx", "1.24", 1);
        exact.resize(SIDECAR_MAX_BYTES, b' ');
        let b = FakeBackend::new().with_file(manifest_key(ID), exact);
        let mut entries = vec![entry(ID, true)];
        enrich_manifests(&b, &dest(), None, &mut entries).await;
        assert!(entries[0].manifest.is_some(), "等于上限应通过");
    }

    #[tokio::test]
    async fn enrich_caps_candidates_at_40_in_list_order() {
        let mut b = FakeBackend::new();
        let mut entries = Vec::new();
        for i in 0..45 {
            let id = format!("20261217_0931{i:02}");
            b = b.with_file(
                manifest_key(&id),
                sidecar_bytes(&id, "i", "nginx", "1.24", 1),
            );
            entries.push(entry(&id, true));
        }
        enrich_manifests(&b, &dest(), None, &mut entries).await;
        assert_eq!(b.call_count(), SIDECAR_ENRICH_MAX, "只补读前 40 条");
        assert!(entries[..40].iter().all(|e| e.manifest.is_some()));
        assert!(
            entries[40..].iter().all(|e| e.manifest.is_none()),
            "超出上限保持 None（AC-12）"
        );
    }

    #[tokio::test]
    async fn enrich_marks_fullmachine_by_sentinel_id_or_source_key() {
        let cases = [
            ("20261217_093104", "__fullmachine__", "nginx", true),
            ("20261217_093105", "inst-1", "fullmachine", true),
            ("20261217_093106", "inst-2", "mysql", false),
        ];
        for (id, installed_id, source_key, expect) in cases {
            let b = FakeBackend::new().with_file(
                manifest_key(id),
                sidecar_bytes(id, installed_id, source_key, "0.5.12", 1),
            );
            let mut entries = vec![entry(id, true)];
            enrich_manifests(&b, &dest(), None, &mut entries).await;
            let m = entries[0].manifest.clone().expect("应解析成功");
            assert_eq!(m.is_fullmachine, expect, "{installed_id}/{source_key}");
        }
    }

    #[tokio::test]
    async fn enrich_keeps_completed_items_when_budget_runs_out() {
        // 预算 200ms：快的落盘生效，慢的留在 None，函数本身不返回 Err。
        let fast = "20261217_093104";
        let slow = "20261217_093105";
        let b = FakeBackend::new()
            .with_file(manifest_key(fast), sidecar_bytes(fast, "i", "nginx", "1.24", 1))
            .with_slow(manifest_key(slow));
        let mut entries = vec![entry(fast, true), entry(slow, true)];
        let started = std::time::Instant::now();
        enrich_with(
            &b,
            &dest(),
            None,
            &mut entries,
            Duration::from_millis(200),
            Duration::from_secs(30),
        )
        .await;
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "预算到点必须返回，不能等慢条目"
        );
        assert!(entries[0].manifest.is_some(), "已完成的写入保留");
        assert!(entries[1].manifest.is_none(), "未完成的留 None");
    }

    #[tokio::test]
    async fn enrich_skips_non_zip_entries() {
        let b = FakeBackend::new()
            .with_file(manifest_key(ID), sidecar_bytes(ID, "i", "nginx", "1.24", 1));
        let mut side = entry(ID, true);
        side.kind = RemoteEntryKind::ManifestSidecar;
        let mut entries = vec![side];
        enrich_manifests(&b, &dest(), None, &mut entries).await;
        assert_eq!(b.call_count(), 0, "只补读 SnapshotZip");
    }

    #[test]
    fn unsafe_snapshot_id_is_rejected() {
        assert!(safe_snapshot_id("20261217_093104"));
        assert!(safe_snapshot_id("20261217_093104-1"));
        assert!(!safe_snapshot_id("../../etc/passwd"));
        assert!(!safe_snapshot_id(""));
        assert!(!safe_snapshot_id("a/b"));
    }
}
