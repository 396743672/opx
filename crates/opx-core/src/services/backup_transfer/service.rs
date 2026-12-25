//! TransferService：编排 / 队列 / 去重 / 并发 / 取消 / 重试（§2.4 / §5）。
//!
//! 手动（命令层）与自动（scheduler hook）两条触发最终都进同一个 `enqueue()`，
//! 去重 / 并发 / 幂等只有这一个实现点。渲染上下文在 enqueue 一次性解析冻结
//! （§5.5），Job Runner 只读 job 字段，不重查 manager、不取 now()。
//!
//! 本文件只放公共 API 与入队逻辑；job runner 在 `runner.rs`（单文件 ≤300 行）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::event::EventSink;
use crate::models::software::SnapshotMeta;
use crate::services::software_manager::SoftwareManager;
use crate::utils::paths;

use super::backend::BackendRegistry;
use super::config::{load_config, new_id, now_rfc3339};
use super::credential::{cred_error, CredentialStore, ResolvingCredentialStore};
use super::error::TransferError;
use super::model::{
    BaiduAuthPoll, BaiduDeviceCode, BackendKind, CredentialStatus, Destination, DestinationsConfig,
    JobStatus, PackageKind, Page, PathRenderContext, Secret, TransferJob, TransferPolicy,
    TransferRecord,
};
use super::path_template::render_remote_path;
use super::state::TransferState;

/// 本地快照 zip 路径 `<app_data>/backups/<installed_id>/<snapshot_id>.zip`（只读消费，不改打包）。
pub fn snapshot_zip_path(installed_id: &str, snapshot_id: &str) -> PathBuf {
    paths::data_dir()
        .join("backups")
        .join(installed_id)
        .join(format!("{snapshot_id}.zip"))
}

/// 整机基线 zip 路径 `data/fullmachine/<id>.zip`（§5.1，与实例快照隔离）。
pub fn fullmachine_zip_path(snapshot_id: &str) -> PathBuf {
    paths::data_dir()
        .join("fullmachine")
        .join(format!("{snapshot_id}.zip"))
}

/// 所有后端都按包类型取同一个本地源，避免整机任务误读实例备份目录。
pub(crate) fn job_zip_path(job: &TransferJob) -> PathBuf {
    match job.package_kind {
        PackageKind::Instance => snapshot_zip_path(&job.installed_id, &job.snapshot_id),
        PackageKind::FullMachine => fullmachine_zip_path(&job.snapshot_id),
    }
}

pub(crate) struct JobHandle {
    pub(crate) cancel: CancellationToken,
}

pub(crate) struct ServiceInner {
    pub(crate) sink: Arc<dyn EventSink>,
    pub(crate) manager: Arc<SoftwareManager>,
    pub(crate) backends: BackendRegistry,
    pub(crate) credentials: Arc<ResolvingCredentialStore>,
    pub(crate) state: Arc<tokio::sync::Mutex<TransferState>>,
    pub(crate) config: Arc<tokio::sync::Mutex<DestinationsConfig>>,
    pub(crate) semaphore: Arc<Semaphore>,
    pub(crate) handles: Arc<tokio::sync::Mutex<HashMap<String, JobHandle>>>,
    pub(crate) policy: Arc<RwLock<TransferPolicy>>,
    /// 百度设备码授权：dest_id → device_code（仅内存，轮询期间有效）
    pub(crate) pending_device: Arc<tokio::sync::Mutex<HashMap<String, String>>>,
}

/// 传输服务（Clone = 共享同一份 ServiceInner；供每个后台 job clone 持有）。
#[derive(Clone)]
pub struct TransferService {
    pub(crate) inner: Arc<ServiceInner>,
}

impl TransferService {
    /// 构造服务。桌面应用不容忍启动崩溃：config/state 损坏时大声记录日志并重建为空，
    /// 但命令层对新输入仍严格校验（未知 kind / 非法模板 / 越界策略返回 i18n 错误）。
    pub fn new(sink: Arc<dyn EventSink>, manager: Arc<SoftwareManager>) -> Self {
        let credentials = Arc::new(ResolvingCredentialStore::new(sink.clone()));
        let mut backends = BackendRegistry::new();
        backends.register(Arc::new(super::backends::local_dir::LocalDirBackend));
        backends.register(Arc::new(super::backends::webdav::WebdavBackend::with_sink(sink.clone())));
        backends.register(Arc::new(super::backends::sftp::SftpBackend));
        backends.register(Arc::new(super::backends::ftps::FtpsBackend::new()));
        // 百度网盘后端直接持有凭据库句柄（OAuth token 刷新后写回）
        let cred_store: Arc<dyn CredentialStore> = credentials.clone();
        backends.register(Arc::new(super::backends::baidu::BaiduBackend::new(cred_store)));

        let policy = super::policy::resolve_policy().unwrap_or_else(|e| {
            tracing::error!(error = %e.detail(), "传输策略非法，回退默认值");
            TransferPolicy::default()
        });
        let semaphore = Arc::new(Semaphore::new(policy.concurrency));

        let mut state = TransferState::load().unwrap_or_else(|e| {
            tracing::error!(error = %e.detail(), "传输 state 损坏，重建为空");
            TransferState::default()
        });
        if state.cancel_interrupted() {
            if let Err(e) = state.persist() {
                tracing::warn!(error = %e.detail(), "重启后更新中断任务失败");
            }
        }
        if let Err(e) = state.backfill_history_if_empty() {
            tracing::warn!(error = %e.detail(), "回填传输历史失败（已跳过）");
        }
        let config = load_config().unwrap_or_else(|e| {
            tracing::error!(error = %e.detail(), "destinations.json 损坏，重建为空");
            DestinationsConfig::empty()
        });

        TransferService {
            inner: Arc::new(ServiceInner {
                sink,
                manager,
                backends,
                credentials,
                state: Arc::new(tokio::sync::Mutex::new(state)),
                config: Arc::new(tokio::sync::Mutex::new(config)),
                semaphore,
                handles: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
                policy: Arc::new(RwLock::new(policy)),
                pending_device: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            }),
        }
    }

    // ---------------- 配置 / 策略 ----------------

    pub async fn list_destinations(&self) -> Vec<Destination> {
        // 软删除项（deleted_at 非空）不对外暴露：与 resolve_dest / 调度筛选的 deleted_at.is_none() 口径一致
        self.inner
            .config
            .lock()
            .await
            .items
            .iter()
            .filter(|d| d.deleted_at.is_none())
            .cloned()
            .collect()
    }

    pub async fn save_destination(&self, mut dest: Destination) -> Result<Destination, TransferError> {
        if !self.inner.backends.contains(&dest.kind)
            && !matches!(
                dest.kind,
                super::model::DestinationKind::Ftps
                    | super::model::DestinationKind::Smb
                    | super::model::DestinationKind::CloudApi
            )
        {
            return Err(TransferError::UnknownKind(dest.kind.as_str().to_string()));
        }
        super::validate_keep(dest.keep_count)?;
        super::validate_remote_base(&dest)?;
        super::validate_template(&dest.path_template)?;
        dest.updated_at = now_rfc3339();
        if dest.created_at.is_empty() {
            dest.created_at = dest.updated_at.clone();
        }
        let mut current = self.inner.config.lock().await;
        let mut cfg = current.clone();
        if let Some(slot) = cfg.items.iter_mut().find(|d| d.id == dest.id) {
            *slot = dest.clone();
        } else {
            cfg.items.push(dest.clone());
        }
        super::config::save_config(&cfg)?;
        *current = cfg;
        Ok(dest)
    }

    /// 连通性测试（15s 超时在 backend 内 + 此处外层再兜一层）。
    pub async fn test_destination(&self, id: &str) -> Result<super::model::TestResult, TransferError> {
        let dest = self
            .inner
            .config
            .lock()
            .await
            .items
            .iter()
            .find(|d| d.id == id && d.deleted_at.is_none())
            .cloned()
            .ok_or_else(|| TransferError::NoDestination)?;
        let backend = self.inner.backends.get(&dest.kind)?;
        let cred = super::restore_support::resolve_cred(self, &dest)?;
        tokio::time::timeout(std::time::Duration::from_secs(15), backend.test(&dest, cred.as_ref()))
            .await
            .map_err(|_| TransferError::Timeout)?
    }

    pub async fn delete_destination(&self, id: &str) -> Result<(), TransferError> {
        let mut current = self.inner.config.lock().await;
        let mut cfg = current.clone();
        if let Some(d) = cfg.items.iter_mut().find(|d| d.id == id) {
            d.deleted_at = Some(now_rfc3339()); // 软删，永不物理删
            d.enabled = false;
        }
        super::config::save_config(&cfg)?;
        *current = cfg;
        Ok(())
    }

    pub async fn is_feature_enabled(&self) -> bool {
        self.inner.config.lock().await.backup_transfer_enabled
    }

    /// 按 installed_id 设置自动上传。前端按 `(installed_id, [dest_id], enabled)` 逐个实例调用，
    /// 故用 `installed_ids` 成员关系承载每个实例的开关，job 匹配才有意义（§5.2）。
    /// - enabled=true：dest.auto_upload=true；若该 dest 已限定实例集，则把 installed_id 纳入。
    /// - enabled=false：从实例集移除 installed_id；集合清空则关掉 auto_upload。
    pub async fn set_auto_upload(
        &self,
        installed_id: &str,
        dest_ids: &[String],
        enabled: bool,
    ) -> Result<(), TransferError> {
        let mut current = self.inner.config.lock().await;
        let mut cfg = current.clone();
        for d in cfg.items.iter_mut().filter(|d| dest_ids.contains(&d.id)) {
            if enabled {
                d.auto_upload = true;
                // installed_ids 非空 = 已限定实例集，补入本实例；空集保持空（=全部实例）
                if !d.installed_ids.is_empty() && !d.installed_ids.iter().any(|x| x == installed_id) {
                    d.installed_ids.push(installed_id.to_string());
                }
            } else {
                d.installed_ids.retain(|x| x != installed_id);
                // 原本限定实例集、且移除后为空 → 没有实例可传，关掉开关
                if d.installed_ids.is_empty() {
                    d.auto_upload = false;
                }
            }
            d.updated_at = now_rfc3339();
        }
        super::config::save_config(&cfg)?;
        *current = cfg;
        Ok(())
    }

    pub fn policy(&self) -> TransferPolicy {
        self.inner.policy.read().unwrap().clone()
    }

    pub fn set_policy(&self, p: TransferPolicy) -> Result<TransferPolicy, TransferError> {
        p.validate()?;
        super::policy::write_policy(&p)?;
        *self.inner.policy.write().unwrap() = p.clone();
        Ok(p)
    }

    // ---------------- 凭证 ----------------

    pub fn set_credential(&self, dest_id: &str, secret: &str) -> Result<BackendKind, TransferError> {
        let mut s = super::model::Secret::new(secret);
        let result = self.inner.credentials.set(dest_id, &s);
        s.zeroize();
        let backend = result.map_err(|e| cred_error(dest_id, e))?;
        if let Ok(mut current) = self.inner.config.try_lock() {
            let mut cfg = current.clone();
            if let Some(d) = cfg.items.iter_mut().find(|d| d.id == dest_id) {
                d.credential_backend_hint = Some(backend);
                super::config::save_config(&cfg)?;
                *current = cfg;
            }
        }
        Ok(backend)
    }

    pub fn credential_status(&self, dest_id: &str) -> Result<CredentialStatus, TransferError> {
        let backend = self.inner.credentials.backend();
        let has = self
            .inner
            .credentials
            .get(dest_id)
            .map_err(|e| cred_error(dest_id, e))?
            .is_some();
        Ok(CredentialStatus { backend, has_secret: has })
    }

    // ---------------- 百度网盘 OAuth 设备码授权 ----------------

    /// 发起设备码授权：保存 AppKey/SecretKey 到凭据库，返回用户码/验证链接（device_code 仅留内存）。
    pub async fn baidu_auth_start(
        &self,
        dest_id: &str,
        app_key: &str,
        secret_key: &str,
    ) -> Result<BaiduDeviceCode, TransferError> {
        let app_key = app_key.trim();
        let secret_key = secret_key.trim();
        if app_key.is_empty() || secret_key.is_empty() {
            return Err(TransferError::AuthFailed("app_key/secret_key empty".into()));
        }
        let http = super::backends::baidu::http_client();
        let raw = super::backends::baidu::device_code_start(&http, app_key).await?;
        // 先落 AppKey/SecretKey（token 留空，轮询成功后回填）
        let cred = super::backends::baidu::BaiduCred {
            app_key: app_key.to_string(),
            secret_key: secret_key.to_string(),
            ..Default::default()
        };
        let backend = self.baidu_store_cred(dest_id, &cred)?;
        {
            let mut current = self.inner.config.lock().await;
            let mut cfg = current.clone();
            if let Some(d) = cfg.items.iter_mut().find(|d| d.id == dest_id) {
                d.credential_backend_hint = Some(backend);
                super::config::save_config(&cfg)?;
                *current = cfg;
            }
        }
        self.inner
            .pending_device
            .lock()
            .await
            .insert(dest_id.to_string(), raw.device_code);
        Ok(raw.info)
    }

    /// 轮询设备码授权状态；成功时写回 access_token / refresh_token 并清 pending。
    pub async fn baidu_auth_poll(&self, dest_id: &str) -> Result<BaiduAuthPoll, TransferError> {
        let device_code = self
            .inner
            .pending_device
            .lock()
            .await
            .get(dest_id)
            .cloned()
            .ok_or_else(|| TransferError::AuthFailed("no pending device code".into()))?;
        let mut cred = self.baidu_load_cred(dest_id)?;
        let http = super::backends::baidu::http_client();
        match super::backends::baidu::device_token_poll(
            &http,
            &cred.app_key,
            &cred.secret_key,
            &device_code,
        )
        .await?
        {
            super::backends::baidu::DevicePoll::Pending => {
                Ok(BaiduAuthPoll { status: "pending".into(), error_code: None })
            }
            super::backends::baidu::DevicePoll::SlowDown => {
                Ok(BaiduAuthPoll { status: "slow_down".into(), error_code: None })
            }
            super::backends::baidu::DevicePoll::Expired => {
                self.inner.pending_device.lock().await.remove(dest_id);
                Ok(BaiduAuthPoll { status: "expired".into(), error_code: None })
            }
            super::backends::baidu::DevicePoll::Token { access_token, refresh_token, expires_in } => {
                cred.access_token = access_token;
                cred.refresh_token = refresh_token;
                cred.expires_at = chrono::Utc::now().timestamp() + expires_in;
                self.baidu_store_cred(dest_id, &cred)?;
                self.inner.pending_device.lock().await.remove(dest_id);
                Ok(BaiduAuthPoll { status: "ok".into(), error_code: None })
            }
        }
    }

    fn baidu_load_cred(&self, dest_id: &str) -> Result<super::backends::baidu::BaiduCred, TransferError> {
        let secret = self
            .inner
            .credentials
            .get(dest_id)
            .map_err(|e| cred_error(dest_id, e))?
            .ok_or(TransferError::AuthRequired)?;
        serde_json::from_str::<super::backends::baidu::BaiduCred>(secret.as_str())
            .map_err(|_| TransferError::AuthFailed("credential blob corrupt".into()))
    }

    fn baidu_store_cred(
        &self,
        dest_id: &str,
        cred: &super::backends::baidu::BaiduCred,
    ) -> Result<BackendKind, TransferError> {
        let json = serde_json::to_string(cred)
            .map_err(|e| TransferError::Io(format!("serialize baidu cred: {e}")))?;
        let mut secret = Secret::new(json);
        let res = self.inner.credentials.set(dest_id, &secret);
        secret.zeroize();
        res.map_err(|e| cred_error(dest_id, e))
    }

    // ---------------- 触发入口（手动 / 自动汇流） ----------------

    /// 手动触发。全局 flag 关闭 → 返回空（便于回滚，§11.2）。
    pub async fn enqueue(
        &self,
        installed_id: &str,
        snapshot_id: &str,
        dest_ids: &[String],
    ) -> Result<Vec<TransferJob>, TransferError> {
        if !self.is_feature_enabled().await {
            return Err(TransferError::FeatureDisabled);
        }
        let meta = crate::services::software_manager::backup::list_snapshots(installed_id)?
            .into_iter()
            .find(|m| m.id == snapshot_id)
            .ok_or_else(|| TransferError::SnapshotNotFound(snapshot_id.to_string()))?;
        if dest_ids.is_empty() {
            return Err(TransferError::NoDestination);
        }
        let sw = self
            .inner
            .manager
            .find_installed(installed_id)
            .ok_or_else(|| TransferError::SoftwareNotFound(installed_id.to_string()))?;
        let cfg = self.inner.config.lock().await.clone();
        let targets: Vec<Destination> = cfg
            .items
            .iter()
            .filter(|d| dest_ids.contains(&d.id))
            .filter(|d| d.enabled && d.deleted_at.is_none())
            .filter(|d| d.installed_ids.is_empty() || d.installed_ids.iter().any(|x| x == installed_id))
            .cloned()
            .collect();
        if targets.is_empty() {
            return Err(TransferError::NoDestination);
        }

        let mut result = Vec::new();
        for dest in targets {
            match self
                .enqueue_one(&meta, installed_id, &sw.name, &sw.version, &dest)
                .await
            {
                Ok(job) => result.push(job),
                Err(e) => {
                    tracing::warn!(dest_id = %dest.id, error = %e.detail(), "enqueue 失败");
                    let job = failed_job(&meta, installed_id, &sw.name, &sw.version, &dest, &e);
                    self.inner.state.lock().await.upsert(&job)?;
                    result.push(job);
                }
            }
        }
        Ok(result)
    }

    /// 自动触发（scheduler hook）。三级开关：全局 flag → enabled → auto_upload。
    pub async fn enqueue_after_snapshot(
        &self,
        meta: &SnapshotMeta,
        installed_id: &str,
    ) -> Result<Vec<TransferJob>, TransferError> {
        if !self.is_feature_enabled().await {
            return Ok(vec![]);
        }
        let cfg = self.inner.config.lock().await.clone();
        let targets: Vec<Destination> = cfg
            .items
            .iter()
            .filter(|d| d.enabled && d.auto_upload && d.deleted_at.is_none())
            .filter(|d| d.installed_ids.is_empty() || d.installed_ids.iter().any(|x| x == installed_id))
            .cloned()
            .collect();
        if targets.is_empty() {
            return Ok(vec![]);
        }
        let sw = match self.inner.manager.find_installed(installed_id) {
            Some(s) => s,
            None => {
                tracing::warn!(installed_id, "自动上传找不到已装实例，跳过");
                return Ok(vec![]);
            }
        };
        let mut result = Vec::new();
        for dest in targets {
            match self
                .enqueue_one(meta, installed_id, &sw.name, &sw.version, &dest)
                .await
            {
                Ok(job) => result.push(job),
                Err(e) => {
                    tracing::warn!(dest_id = %dest.id, error = %e.detail(), "自动上传 enqueue 失败")
                }
            }
        }
        Ok(result)
    }

    /// 单一目标入队：渲染上下文解析一次冻结进 job（§5.5），幂等/并发去重一处实现。
    async fn enqueue_one(
        &self,
        meta: &SnapshotMeta,
        installed_id: &str,
        name: &str,
        version: &str,
        dest: &Destination,
    ) -> Result<TransferJob, TransferError> {
        super::validate_keep(dest.keep_count)?;
        super::validate_remote_base(dest)?;
        let location = dest.location_key()?;
        // 同一临界区内完成去重和登记，避免两个调用同时通过检查。
        let mut state = self.inner.state.lock().await;
        if let Some(existing) = state.find_finished(installed_id, &meta.id, &dest.id, &location) {
            let mut skipped = existing.clone();
            skipped.status = JobStatus::Skipped;
            return Ok(skipped); // 幂等：Succeeded/Skipped 命中
        }
        if let Some(existing) = state.find_inflight(installed_id, &meta.id, &dest.id, &location) {
            return Ok(existing.clone()); // 并发去重
        }

        let ctx = PathRenderContext {
            source_key: &meta.source_key,
            installed_id,
            software_name: name,
            software_version: version,
            snapshot_created_at: &meta.created_at,
            snapshot_id: &meta.id,
            source_version: &meta.source_version,
        };
        let remote = render_remote_path(&ctx, dest.path_template.as_deref())?;

        let now = now_rfc3339();
        let job = TransferJob {
            id: new_id(),
            snapshot_id: meta.id.clone(),
            installed_id: installed_id.to_string(),
            destination_id: dest.id.clone(),
            source_key: meta.source_key.clone(),
            software_name: name.to_string(),
            software_version: version.to_string(),
            snapshot_created_at: meta.created_at.clone(),
            location_key: Some(location),
            remote_path: Some(remote),
            status: JobStatus::Queued,
            package_kind: PackageKind::Instance,
            bytes_total: meta.size_bytes,
            bytes_sent: 0,
            sha256: None,
            error_code: None,
            created_at: now,
            finished_at: None,
        };
        let pin = crate::services::software_manager::backup::pin_snapshot(installed_id, &meta.id)?;
        state.upsert(&job)?;

        let cancel = CancellationToken::new();
        self.inner.handles.lock().await.insert(
            job.id.clone(),
            JobHandle { cancel: cancel.clone() },
        );

        let svc = self.clone();
        let job_id = job.id.clone();
        let dest_clone = dest.clone();
        tokio::spawn(async move {
            let _pin = pin;
            super::runner::run_job(&svc, &job_id, &dest_clone, cancel).await;
        });

        Ok(job)
    }

    // ---------------- job 查询 / 控制 ----------------

    pub async fn get_job(&self, job_id: &str) -> Result<TransferJob, TransferError> {
        self.inner
            .state
            .lock()
            .await
            .get(job_id)
            .cloned()
            .ok_or_else(|| TransferError::JobNotFound(job_id.to_string()))
    }

    pub async fn list_jobs(&self, installed_id: Option<&str>) -> Vec<TransferJob> {
        self.inner.state.lock().await.list(installed_id)
    }

    pub async fn list_history(
        &self,
        installed_id: &str,
        page: usize,
        limit: usize,
    ) -> Result<Page<TransferRecord>, TransferError> {
        self.inner.state.lock().await.list_history(installed_id, page, limit)
    }

    pub async fn cancel_job(&self, job_id: &str) -> Result<(), TransferError> {
        let mut state = self.inner.state.lock().await;
        let job = state
            .get_mut(job_id)
            .ok_or_else(|| TransferError::JobNotFound(job_id.to_string()))?;
        if !matches!(job.status, JobStatus::Queued | JobStatus::Running) {
            return Err(TransferError::InvalidState("cancel".into()));
        }
        if let Some(h) = self.inner.handles.lock().await.get(job_id) {
            h.cancel.cancel();
        }
        Ok(())
    }

    /// 显式重试：仅 Failed/Cancelled 可重试；复用 job 里冻结的渲染输入，不重查 manager/now。
    pub async fn retry_job(&self, job_id: &str) -> Result<TransferJob, TransferError> {
        if !self.is_feature_enabled().await {
            return Err(TransferError::FeatureDisabled);
        }
        let old = self.get_job(job_id).await?;
        if !matches!(old.status, JobStatus::Failed | JobStatus::Cancelled) {
            return Err(TransferError::InvalidState("retry".into()));
        }
        let dest = self
            .inner
            .config
            .lock()
            .await
            .items
            .iter()
            .find(|d| d.id == old.destination_id && d.enabled && d.deleted_at.is_none())
            .cloned()
            .ok_or(TransferError::NoDestination)?;

        let now = now_rfc3339();
        super::validate_keep(dest.keep_count)?;
        super::validate_remote_base(&dest)?;
        let location = dest.location_key()?;
        if old.location_key.as_ref().is_some_and(|key| key != &location) {
            return Err(TransferError::InvalidState("destination changed; enqueue a new upload".into()));
        }
        let new_job = TransferJob {
            id: new_id(),
            snapshot_id: old.snapshot_id.clone(),
            installed_id: old.installed_id.clone(),
            destination_id: dest.id.clone(),
            source_key: old.source_key.clone(),
            software_name: old.software_name.clone(),
            software_version: old.software_version.clone(),
            snapshot_created_at: old.snapshot_created_at.clone(),
            location_key: Some(location.clone()),
            remote_path: old.remote_path.clone(),
            status: JobStatus::Queued,
            package_kind: old.package_kind, // 整机 job 重试保持类型
            bytes_total: old.bytes_total,
            bytes_sent: old.bytes_sent, // 保留断点
            sha256: old.sha256.clone(),
            error_code: None,
            created_at: now,
            finished_at: None,
        };
        let pin = if new_job.package_kind == PackageKind::Instance {
            Some(crate::services::software_manager::backup::pin_snapshot(&new_job.installed_id, &new_job.snapshot_id)?)
        } else { None };
        {
            let mut state = self.inner.state.lock().await;
            if new_job.package_kind == PackageKind::FullMachine && state.fullmachine_in_use(&new_job.snapshot_id) {
                return Err(TransferError::InvalidState("upload in progress".into()));
            }
            if let Some(active) = state.find_inflight(&new_job.installed_id, &new_job.snapshot_id, &dest.id, &location) {
                return Ok(active.clone());
            }
            state.upsert(&new_job)?;
        }
        let cancel = CancellationToken::new();
        self.inner
            .handles
            .lock()
            .await
            .insert(new_job.id.clone(), JobHandle { cancel: cancel.clone() });
        let svc = self.clone();
        let jid = new_job.id.clone();
        let d = dest.clone();
        tokio::spawn(async move {
            let _pin = pin;
            super::runner::run_job(&svc, &jid, &d, cancel).await;
        });
        Ok(new_job)
    }

    // ---------------- 远程恢复（下载方向，编排在 restore_service.rs） ----------------

    pub async fn list_remote_backups(
        &self,
        dest_id: &str,
    ) -> Result<Vec<super::model::RemoteBackupEntry>, TransferError> {
        super::restore_service::list_remote_backups(self, dest_id).await
    }

    pub async fn download_remote_backup(
        &self,
        dest_id: &str,
        remote_key: &str,
        target_installed_id: &str,
    ) -> Result<super::model::DownloadResult, TransferError> {
        super::restore_service::download_verified(self, dest_id, remote_key, target_installed_id)
            .await
    }

    pub async fn import_remote_manifest(
        &self,
        dest_id: &str,
        remote_key: &str,
        target_installed_id: &str,
        manual: super::model::ManualSnapshotMeta,
    ) -> Result<SnapshotMeta, TransferError> {
        super::restore_service::import_remote_manifest(
            self,
            dest_id,
            remote_key,
            target_installed_id,
            manual,
        )
        .await
    }
}

/// 生成 enqueue 失败的 job 记录（如模板非法 / 软件找不到），供前端显示错误码。
pub(crate) fn failed_job(
    meta: &SnapshotMeta,
    installed_id: &str,
    name: &str,
    version: &str,
    dest: &Destination,
    err: &TransferError,
) -> TransferJob {
    let now = now_rfc3339();
    TransferJob {
        id: new_id(),
        snapshot_id: meta.id.clone(),
        installed_id: installed_id.to_string(),
        destination_id: dest.id.clone(),
        source_key: meta.source_key.clone(),
        software_name: name.to_string(),
        software_version: version.to_string(),
        snapshot_created_at: meta.created_at.clone(),
        location_key: None,
        remote_path: None,
        status: JobStatus::Failed,
        package_kind: PackageKind::Instance,
        bytes_total: meta.size_bytes,
        bytes_sent: 0,
        sha256: None,
        error_code: Some(err.to_i18n_key()),
        created_at: now.clone(),
        finished_at: Some(now),
    }
}
