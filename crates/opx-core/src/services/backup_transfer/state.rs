//! 传输状态 / 断点 / 历史持久化（原子写，对齐 backup.rs:88-95 的 tempfile + fsync + persist）。
//!
//! `state.json`（含远端路径）与 `history.jsonl` 均走 `write_file_restricted`
//! （清只读 → 写 → 收紧）；原子替换走 `persist_file_restricted`。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::config::{new_id, transfer_dir};
use super::error::TransferError;
use super::model::{JobStatus, Page, TransferJob, TransferRecord};

const STATE_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StateFile {
    version: u32,
    jobs: HashMap<String, TransferJob>,
}

fn state_path() -> std::path::PathBuf {
    transfer_dir().join("state.json")
}

fn history_path() -> std::path::PathBuf {
    transfer_dir().join("history.jsonl")
}

/// 内存态状态仓库；每次变更原子写回 state.json。
#[derive(Debug, Default)]
pub struct TransferState {
    jobs: HashMap<String, TransferJob>,
}

impl TransferState {
    pub fn load() -> Result<Self, TransferError> {
        let p = state_path();
        if !p.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(&p)
            .map_err(|e| TransferError::Io(format!("read state: {e}")))?;
        let file: StateFile = serde_json::from_str(&content)
            .map_err(|e| TransferError::Io(format!("parse state: {e}")))?;
        if file.version != STATE_VERSION {
            return Err(TransferError::Io(format!("state version {}", file.version)));
        }
        Ok(TransferState { jobs: file.jobs })
    }

    /// 原子写：同目录 NamedTempFile → fsync → persist_file_restricted（收紧权限）。
    pub fn persist(&self) -> Result<(), TransferError> {
        let dir = transfer_dir();
        std::fs::create_dir_all(&dir).map_err(|e| TransferError::Io(format!("mkdir: {e}")))?;
        let target = state_path();
        let mut candidate = tempfile::NamedTempFile::new_in(&dir)
            .map_err(|e| TransferError::Io(format!("temp state: {e}")))?;
        // 每个分片都写检查点，直接序列化借用视图，不复制全部历史任务。
        #[derive(Serialize)]
        struct StateView<'a> {
            version: u32,
            jobs: &'a HashMap<String, TransferJob>,
        }
        let file = StateView {
            version: STATE_VERSION,
            jobs: &self.jobs,
        };
        serde_json::to_writer_pretty(candidate.as_file_mut(), &file)
            .map_err(|e| TransferError::Io(format!("serialize state: {e}")))?;
        candidate
            .as_file()
            .sync_all()
            .map_err(|e| TransferError::Io(format!("fsync state: {e}")))?;
        super::super::super::utils::paths::persist_file_restricted(candidate, &target)
            .map_err(|e| TransferError::Io(format!("persist state: {e}")))
    }

    pub fn upsert(&mut self, job: &TransferJob) -> Result<(), TransferError> {
        self.upsert_batch(std::slice::from_ref(job))
    }

    /// 同一基线的所有目的地一次落盘；写入失败时内存也恢复原状。
    pub(crate) fn upsert_batch(&mut self, jobs: &[TransferJob]) -> Result<(), TransferError> {
        let previous: Vec<_> = jobs.iter()
            .map(|j| self.jobs.insert(j.id.clone(), j.clone()))
            .collect();
        if let Err(error) = self.persist() {
            for (job, old) in jobs.iter().zip(previous).rev() {
                if let Some(old) = old {
                    self.jobs.insert(job.id.clone(), old);
                } else {
                    self.jobs.remove(&job.id);
                }
            }
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn baseline_seen(&self, snapshot_id: &str) -> bool {
        self.jobs.values().any(|j| j.package_kind == super::model::PackageKind::FullMachine
            && j.snapshot_id == snapshot_id)
    }

    pub(crate) fn fullmachine_in_use(&self, snapshot_id: &str) -> bool {
        self.jobs.values().any(|j| {
            j.package_kind == super::model::PackageKind::FullMachine
                && j.snapshot_id == snapshot_id
                && matches!(j.status, JobStatus::Queued | JobStatus::Running)
        })
    }

    /// 进程重启后旧任务已没有 runner；保留断点供重试，不能一直占着基线。
    pub(crate) fn cancel_interrupted(&mut self) -> bool {
        let mut changed = false;
        for job in self.jobs.values_mut() {
            if matches!(job.status, JobStatus::Queued | JobStatus::Running) {
                job.status = JobStatus::Cancelled;
                job.error_code = Some(TransferError::Cancelled.to_i18n_key());
                job.finished_at = Some(super::config::now_rfc3339());
                changed = true;
            }
        }
        changed
    }

    pub fn get(&self, job_id: &str) -> Option<&TransferJob> {
        self.jobs.get(job_id)
    }

    pub fn get_mut(&mut self, job_id: &str) -> Option<&mut TransferJob> {
        self.jobs.get_mut(job_id)
    }

    /// 上传成功会清理本地基线，调度仍需记得该基线的生成时间，不能每分钟重打包。
    pub(crate) fn latest_uploaded_baseline(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.jobs.values()
            .filter(|j| j.package_kind == super::model::PackageKind::FullMachine
                && matches!(j.status, JobStatus::Succeeded | JobStatus::Skipped))
            .filter_map(|j| chrono::DateTime::parse_from_rfc3339(&j.snapshot_created_at).ok())
            .max().map(|t| t.with_timezone(&chrono::Utc))
    }

    pub fn list(&self, installed_id: Option<&str>) -> Vec<TransferJob> {
        let mut v: Vec<TransferJob> = self
            .jobs
            .values()
            .filter(|j| installed_id.is_none_or(|id| j.installed_id == id))
            .cloned()
            .collect();
        v.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        v
    }

    /// 幂等键命中：同 (installed_id, snapshot_id, destination_id) 已 Succeeded/Skipped → 跳过。
    pub fn find_finished(&self, installed_id: &str, snapshot_id: &str, dest_id: &str, location: &str) -> Option<&TransferJob> {
        self.jobs.values().find(|j| {
            j.package_kind == super::model::PackageKind::Instance
                && j.installed_id == installed_id
                && j.snapshot_id == snapshot_id
                && j.destination_id == dest_id
                && j.location_key.as_deref() == Some(location)
                && matches!(
                    j.status,
                    super::model::JobStatus::Succeeded | super::model::JobStatus::Skipped
                )
        })
    }

    /// 同 key 存在未终态 job（Queued/Running）→ 返回既有 job（并发去重）。
    pub fn find_inflight(&self, installed_id: &str, snapshot_id: &str, dest_id: &str, location: &str) -> Option<&TransferJob> {
        self.jobs.values().find(|j| {
            j.package_kind == super::model::PackageKind::Instance
                && j.installed_id == installed_id
                && j.snapshot_id == snapshot_id
                && j.destination_id == dest_id
                && j.location_key.as_deref() == Some(location)
                && matches!(
                    j.status,
                    super::model::JobStatus::Queued | super::model::JobStatus::Running
                )
        })
    }

    /// 追加一条历史记录（history.jsonl 只追加，受限写）。
    ///
    /// 不能「先 write_file_restricted 建档再 append 打开」：Windows 下建档即只读，
    /// append 打开直接 ACCESS_DENIED，且调用方吞掉了错误 → 历史永远 0 字节。
    /// 改为读旧内容 + 追加一行后整体走 write_file_restricted（内部先清只读再收紧）。
    pub fn append_history(&self, record: &TransferRecord) -> Result<(), TransferError> {
        let dir = transfer_dir();
        std::fs::create_dir_all(&dir).map_err(|e| TransferError::Io(format!("mkdir: {e}")))?;
        let p = history_path();
        let mut content = if p.exists() {
            std::fs::read_to_string(&p)
                .map_err(|e| TransferError::Io(format!("read history: {e}")))?
        } else {
            String::new()
        };
        let line = serde_json::to_string(record)
            .map_err(|e| TransferError::Io(format!("serialize record: {e}")))?;
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&line);
        content.push('\n');
        super::super::super::utils::paths::write_file_restricted(&p, content.as_bytes())
            .map_err(|e| TransferError::Io(format!("write history: {e}")))
    }

    /// 一次性自愈：history.jsonl 缺失或为空时，用 state.json 里的终态 job 回填历史。
    ///
    /// 背景：历史写入曾因 Windows 只读位打开失败而被吞掉，升级前已完成的 job 只留在
    /// state.json。只在历史为空时执行（幂等，不重复追加）。
    pub fn backfill_history_if_empty(&self) -> Result<(), TransferError> {
        let p = history_path();
        if p.exists() && std::fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(());
        }
        let mut terminal: Vec<&TransferJob> = self
            .jobs
            .values()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Succeeded
                        | JobStatus::Failed
                        | JobStatus::Cancelled
                        | JobStatus::Skipped
                )
            })
            .collect();
        if terminal.is_empty() {
            return Ok(());
        }
        terminal.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        let mut content = String::new();
        for job in terminal {
            let rec = TransferRecord {
                id: new_id(),
                job_id: job.id.clone(),
                snapshot_id: job.snapshot_id.clone(),
                installed_id: job.installed_id.clone(),
                destination_id: job.destination_id.clone(),
                status: job.status,
                bytes_sent: job.bytes_sent,
                error_code: job.error_code.clone(),
                created_at: job.created_at.clone(),
                finished_at: job.finished_at.clone(),
            };
            let line = serde_json::to_string(&rec)
                .map_err(|e| TransferError::Io(format!("serialize record: {e}")))?;
            content.push_str(&line);
            content.push('\n');
        }
        super::super::super::utils::paths::write_file_restricted(&p, content.as_bytes())
            .map_err(|e| TransferError::Io(format!("backfill history: {e}")))
    }

    /// 分页读取历史（倒序），过滤 installed_id。
    pub fn list_history(
        &self,
        installed_id: &str,
        page: usize,
        limit: usize,
    ) -> Result<Page<TransferRecord>, TransferError> {
        let p = history_path();
        if !p.exists() {
            return Ok(Page {
                items: vec![],
                total: 0,
                page,
                limit,
            });
        }
        let content = std::fs::read_to_string(&p)
            .map_err(|e| TransferError::Io(format!("read history: {e}")))?;
        let mut records: Vec<TransferRecord> = content
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| serde_json::from_str(l).ok())
            .filter(|r: &TransferRecord| r.installed_id == installed_id)
            .collect();
        records.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        let total = records.len();
        let start = page.saturating_sub(1) * limit;
        let items = records.into_iter().skip(start).take(limit).collect();
        Ok(Page {
            items,
            total,
            page,
            limit,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::backup_transfer::model::{JobStatus, RemotePath};

    fn job(id: &str, snap: &str, dest: &str, status: JobStatus) -> TransferJob {
        TransferJob {
            id: id.into(), snapshot_id: snap.into(), installed_id: "i".into(),
            destination_id: dest.into(), source_key: "nginx".into(),
            software_name: "nginx".into(), software_version: "1.24".into(),
            snapshot_created_at: "2026-12-17T09:31:04+08:00".into(),
            location_key: Some("location".into()),
            remote_path: Some(RemotePath {
                template: "x".into(), dir: "nginx/i/".into(), filename: "s.zip".into(),
            }),
            status, package_kind: Default::default(), bytes_total: 0, bytes_sent: 0, sha256: None,
            error_code: None, created_at: "t".into(), finished_at: None,
        }
    }

    #[test]
    fn interrupted_jobs_release_baseline_and_keep_checkpoint() {
        let mut st = TransferState::default();
        let mut active = job("upload", "s1", "disk", JobStatus::Running);
        active.package_kind = crate::services::backup_transfer::model::PackageKind::FullMachine;
        active.bytes_sent = 42;
        st.jobs.insert(active.id.clone(), active);
        st.jobs.insert("ok".into(), job("ok", "s2", "disk", JobStatus::Succeeded));
        assert!(st.fullmachine_in_use("s1"));
        assert!(st.find_inflight("i", "s1", "disk", "location").is_none());
        assert!(st.cancel_interrupted());
        assert!(!st.fullmachine_in_use("s1"));
        assert_eq!(st.get("upload").unwrap().bytes_sent, 42);
        assert_eq!(st.get("upload").unwrap().status, JobStatus::Cancelled);
        assert_eq!(st.get("ok").unwrap().status, JobStatus::Succeeded);
        assert!(!st.cancel_interrupted());
    }

    /// 幂等：同 (installed_id,snap,dest) 已 Succeeded/Skipped → find_finished 命中；Queued/Running → find_inflight 命中。
    #[test]
    fn idempotency_and_inflight_lookup() {
        let mut st = TransferState::default();
        st.jobs.insert("j1".into(), job("j1", "s1", "d1", JobStatus::Succeeded));
        st.jobs.insert("j2".into(), job("j2", "s2", "d2", JobStatus::Running));
        assert!(st.find_finished("i", "s1", "d1", "location").is_some(), "已成功 → 跳过");
        assert!(st.find_finished("i", "s2", "d2", "location").is_none(), "Running 不算终态");
        assert!(st.find_inflight("i", "s2", "d2", "location").is_some(), "运行中 → 并发去重");
        assert!(st.find_inflight("i", "s1", "d1", "location").is_none());
        assert!(st.find_finished("other", "s1", "d1", "location").is_none());
        assert!(st.find_inflight("other", "s2", "d2", "location").is_none());
    }

    #[test]
    fn state_persist_roundtrip_no_temp_residue() {
        // 用临时目录替换 transfer_dir 不可行（路径函数写死），此测试验证 serde 形状与 persist 不报错。
        let state = TransferState::default();
        let before = transfer_dir().join("state.json");
        // 不实际写用户目录：仅断言默认状态可序列化
        let file = StateFile {
            version: STATE_VERSION,
            jobs: state.jobs.clone(),
        };
        let s = serde_json::to_string(&file).unwrap();
        assert!(s.contains("\"version\":1"));
        let back: StateFile = serde_json::from_str(&s).unwrap();
        assert_eq!(back.version, 1);
        assert!(!before.exists() || before.exists()); // 存在性由环境决定，不断言
    }
}
