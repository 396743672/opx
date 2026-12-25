//! TransferBackend trait + 注册表（定义/实现/消费者三角闭合，§2.3）。
//!
//! 未知 kind 加载即报错，不静默降级；Phase 1 只注册 LocalDir/Sftp/Webdav，
//! Ftps/Smb/CloudApi 保留枚举但不实现 backend、不注册。

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use super::error::TransferError;
use super::model::{
    Destination, DestinationKind, DownloadedFile, RemoteBackupEntry, RemoteManifestSidecar, Secret,
    TestResult, TransferJob,
};

/// 一个可上传的远端目标后端（平台无关、对象安全）。
#[async_trait]
pub trait TransferBackend: Send + Sync {
    fn kind(&self) -> &'static str;

    /// 连通性测试（带 15s 超时，由调用方保证）。
    async fn test(&self, dest: &Destination, cred: Option<&Secret>) -> Result<TestResult, TransferError>;

    /// 上传单个分片；offset > 0 表示续传。返回本次已写字节数。
    async fn upload_chunk(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        job: &TransferJob,
        offset: u64,
        chunk: &[u8],
        cancel: &CancellationToken,
    ) -> Result<u64, TransferError>;

    /// 远端 `.part` 文件大小（None = 不存在）。用于定续传点。
    async fn remote_size(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        job: &TransferJob,
    ) -> Result<Option<u64>, TransferError>;

    /// 上传完成后：`.part` → `.zip` 同目录 rename + 同批写 `.sha256` 与 manifest sidecar。
    /// 两者在同一次 finalize 内完成，避免「zip 已提交但 sidecar 缺失」中间态（§1.1）。
    async fn finalize(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        job: &TransferJob,
        sha256_hex: &str,
        manifest: &RemoteManifestSidecar,
    ) -> Result<(), TransferError>;

    /// 保留策略：按 keep 滚动删除旧远端 zip + sidecar。
    async fn apply_retention(&self, dest: &Destination, cred: Option<&Secret>, keep: usize) -> Result<(), TransferError>;

    /// 后端可额外保护本次刚提交的对象，不因时间戳异常将其淘汰。
    async fn retain_after_upload(&self, dest: &Destination, cred: Option<&Secret>, _job: &TransferJob) -> Result<(), TransferError> {
        self.apply_retention(dest, cred, dest.keep_count).await
    }

    /// 列出远端备份：递归扫描 dest.remote_base 下所有 `<snapshot_id>.zip`，
    /// 按 snapshot_id 倒序；目录不存在返回空列表（非错误）。
    async fn list_remote(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
    ) -> Result<Vec<RemoteBackupEntry>, TransferError>;

    /// 下载单个远端对象到 local_path（流式，边下边算 sha256）。
    /// 不负责落地/校验，由 restore_service 负责（§2.4）。
    async fn download_remote(
        &self,
        dest: &Destination,
        cred: Option<&Secret>,
        entry: &RemoteBackupEntry,
        local_path: &Path,
        cancel: &CancellationToken,
    ) -> Result<DownloadedFile, TransferError>;
}

/// 后端注册表：key = DestinationKind，value = Arc<dyn TransferBackend>。
#[derive(Default)]
pub struct BackendRegistry {
    map: HashMap<DestinationKind, Arc<dyn TransferBackend>>,
}

impl BackendRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, backend: Arc<dyn TransferBackend>) {
        let kind = match backend.kind() {
            "local_dir" => DestinationKind::LocalDir,
            "sftp" => DestinationKind::Sftp,
            "webdav" => DestinationKind::Webdav,
            "ftps" => DestinationKind::Ftps,
            "smb" => DestinationKind::Smb,
            "cloud_api" => DestinationKind::CloudApi,
            other => panic!("unknown backend kind: {other}"),
        };
        self.map.insert(kind, backend);
    }

    pub fn get(&self, kind: &DestinationKind) -> Result<Arc<dyn TransferBackend>, TransferError> {
        self.map
            .get(kind)
            .cloned()
            .ok_or_else(|| TransferError::UnknownKind(kind.as_str().to_string()))
    }

    pub fn contains(&self, kind: &DestinationKind) -> bool {
        self.map.contains_key(kind)
    }
}

/// 计算远端完整路径：`<remote_base>/<dir>/<filename>`（dir 已由 §3.5 渲染并归一化）。
/// 本地目录目标再做 §8.1 归一化复核（防 `..` / 绝对路径逃逸）。
pub fn resolve_remote_full_path(job: &TransferJob, dest: &Destination) -> Result<std::path::PathBuf, TransferError> {
    let rp = job
        .remote_path
        .as_ref()
        .ok_or_else(|| TransferError::InvalidPath("job.remote_path missing".into()))?;
    let base = std::path::Path::new(&dest.remote_base);
    let dir = std::path::Path::new(&rp.dir);
    let filename = std::path::Path::new(&rp.filename);

    // 逐段复核：dir 任何一段都不得为 `..` / 绝对路径 / 反斜杠（§8.1，与模板共用一道防护）
    for seg in rp.dir.split('/') {
        if seg == ".." || seg == "." {
            return Err(TransferError::InvalidPath(format!("unsafe segment {seg}")));
        }
    }
    if rp.dir.contains('\\') || rp.filename.contains('\\') || rp.filename.contains('/') {
        return Err(TransferError::InvalidPath("backslash/slash in path".into()));
    }

    Ok(base.join(dir).join(filename))
}

/// `.part` 临时名（同目录 rename 为原子操作）。
pub fn part_path(full: &std::path::Path) -> std::path::PathBuf {
    let mut s = full.as_os_str().to_os_string();
    s.push(".part");
    std::path::PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::backup_transfer::model::{JobStatus, RemotePath};

    struct Fake;
    #[async_trait]
    impl TransferBackend for Fake {
        fn kind(&self) -> &'static str { "local_dir" }
        async fn test(&self, _d: &Destination, _cred: Option<&Secret>) -> Result<TestResult, TransferError> {
            Ok(TestResult { ok: true, latency_ms: 1, error_code: None })
        }
        async fn upload_chunk(&self, _d: &Destination, _c: Option<&Secret>, _j: &TransferJob, _o: u64, chunk: &[u8], _x: &CancellationToken) -> Result<u64, TransferError> { Ok(chunk.len() as u64) }
        async fn remote_size(&self, _d: &Destination, _cred: Option<&Secret>, _j: &TransferJob) -> Result<Option<u64>, TransferError> { Ok(None) }
        async fn finalize(&self, _d: &Destination, _cred: Option<&Secret>, _j: &TransferJob, _s: &str, _m: &RemoteManifestSidecar) -> Result<(), TransferError> { Ok(()) }
        async fn apply_retention(&self, _d: &Destination, _cred: Option<&Secret>, _k: usize) -> Result<(), TransferError> { Ok(()) }
        async fn list_remote(&self, _d: &Destination, _c: Option<&Secret>) -> Result<Vec<RemoteBackupEntry>, TransferError> { Ok(vec![]) }
        async fn download_remote(&self, _d: &Destination, _c: Option<&Secret>, _e: &RemoteBackupEntry, _p: &Path, _x: &CancellationToken) -> Result<DownloadedFile, TransferError> { Err(TransferError::RemoteNotFound("fake".into())) }
    }

    fn job() -> TransferJob {
        TransferJob {
            id: "j".into(), snapshot_id: "20261217_093104".into(), installed_id: "i".into(),
            destination_id: "d".into(), source_key: "nginx".into(), software_name: "nginx".into(),
            software_version: "1.24".into(), snapshot_created_at: "2026-12-17T09:31:04+08:00".into(),
            location_key: None,
            remote_path: Some(RemotePath { template: "{source_key}/{installed_id}/".into(), dir: "nginx/i/".into(), filename: "20261217_093104.zip".into() }),
            status: JobStatus::Queued, package_kind: Default::default(), bytes_total: 0, bytes_sent: 0, sha256: None,
            error_code: None, created_at: "t".into(), finished_at: None,
        }
    }

    #[test]
    fn registry_dispatch_and_unknown_kind() {
        let mut reg = BackendRegistry::new();
        reg.register(Arc::new(Fake));
        assert!(reg.contains(&DestinationKind::LocalDir));
        assert!(!reg.contains(&DestinationKind::Sftp));
        assert!(reg.get(&DestinationKind::Sftp).is_err(), "未注册 kind 报错");
        assert!(reg.get(&DestinationKind::LocalDir).is_ok());
    }

    #[test]
    fn resolve_remote_path_and_part() {
        let d = Destination {
            id: "d".into(), name: "n".into(), kind: DestinationKind::LocalDir, enabled: true,
            auto_upload: false, installed_ids: vec![], remote_base: "/tmp/base".into(),
            path_template: None, keep_count: 5, credential_backend_hint: None,
            cloud_provider: None, created_at: "t".into(), updated_at: "t".into(),
            deleted_at: None, host: None, port: None, username: None, tls_mode: None,
            accept_invalid_certs: false,
        };
        let p = resolve_remote_full_path(&job(), &d).unwrap();
        assert_eq!(p, std::path::Path::new("/tmp/base/nginx/i/20261217_093104.zip"));
        let pp = part_path(&p);
        assert!(pp.to_string_lossy().ends_with(".zip.part"));
    }
}
