//! 备份传输事件契约（§5.4）与凭证降级事件。
//!
//! 用 `EventSinkExt::emit_ser` 推结构化负载：结构体→对象，形状与 Tauri emit 一致。
//! 事件 payload 不经过 ipc.ts 转译，错误串前端用 translateError 兜底。

use serde::Serialize;

use super::model::{BackendKind, ManifestSource};
use crate::event::{EventSink, EventSinkExt};

pub const EV_PROGRESS: &str = "backup-transfer-progress";
pub const EV_COMPLETED: &str = "backup-transfer-completed";
pub const EV_DEGRADED: &str = "backup-credential-degraded";
/// 远程恢复（下载方向）事件；与上传事件分开，前端按契约 §3.4 订阅。
pub const EV_RESTORE_PROGRESS: &str = "backup-restore-progress";
pub const EV_RESTORE_COMPLETED: &str = "backup-restore-completed";

/// 进度事件负载。phase: hashing | connecting | uploading | verifying | done。
#[derive(Debug, Clone, Serialize)]
pub struct ProgressPayload {
    pub job_id: String,
    pub snapshot_id: String,
    pub destination_id: String,
    pub bytes_sent: u64,
    pub bytes_total: u64,
    pub percent: u8,
    pub phase: String,
}

/// 终态事件负载。
#[derive(Debug, Clone, Serialize)]
pub struct CompletedPayload {
    pub job_id: String,
    pub status: String,
    pub destination_id: String,
    pub snapshot_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

/// 远程恢复进度负载。phase: listing | downloading | verifying | landing | done。
#[derive(Debug, Clone, Serialize)]
pub struct DownloadProgress {
    pub dest_id: String,
    pub snapshot_id: String,
    pub bytes_downloaded: u64,
    pub bytes_total: u64,
    pub percent: u8,
    pub phase: String,
}

/// 远程恢复终态负载。status: Succeeded | Failed。
#[derive(Debug, Clone, Serialize)]
pub struct DownloadCompleted {
    pub dest_id: String,
    pub snapshot_id: String,
    pub status: String,
    pub manifest_source: ManifestSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

/// 凭证降级事件负载。
#[derive(Debug, Clone, Serialize)]
pub struct DegradedPayload {
    pub destination_id: String,
    pub reason: String,
    pub backend: String,
}

pub fn emit_progress(sink: &dyn EventSink, p: &ProgressPayload) {
    sink.emit_ser(EV_PROGRESS, p);
}

pub fn emit_completed(sink: &dyn EventSink, p: &CompletedPayload) {
    sink.emit_ser(EV_COMPLETED, p);
}

pub fn emit_restore_progress(sink: &dyn EventSink, p: &DownloadProgress) {
    sink.emit_ser(EV_RESTORE_PROGRESS, p);
}

pub fn emit_restore_completed(sink: &dyn EventSink, p: &DownloadCompleted) {
    sink.emit_ser(EV_RESTORE_COMPLETED, p);
}

/// 凭证降级：OS 库不可用时 emit，不静默。
pub fn emit_credential_degraded(
    sink: &dyn EventSink,
    dest_id: &str,
    reason: &str,
    backend: BackendKind,
) {
    let backend_s = match backend {
        BackendKind::OsKeyring => "OsKeyring",
        BackendKind::LocalEncrypted => "LocalEncrypted",
    };
    sink.emit_ser(
        EV_DEGRADED,
        DegradedPayload {
            destination_id: dest_id.to_string(),
            reason: reason.to_string(),
            backend: backend_s.to_string(),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::EventSink;
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    struct Recorder(Arc<Mutex<Vec<(String, Value)>>>);
    impl EventSink for Recorder {
        fn emit(&self, event: &str, payload: Value) {
            self.0.lock().unwrap().push((event.to_string(), payload));
        }
    }

    #[test]
    fn degraded_event_shape() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = Recorder(log.clone());
        emit_credential_degraded(&sink, "d1", "os_keyring_unavailable", BackendKind::LocalEncrypted);
        let got = log.lock().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, EV_DEGRADED);
        assert_eq!(got[0].1["destination_id"], "d1");
        assert_eq!(got[0].1["backend"], "LocalEncrypted");
        assert_eq!(got[0].1["reason"], "os_keyring_unavailable");
    }

    #[test]
    fn restore_event_shape() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = Recorder(log.clone());
        emit_restore_progress(
            &sink,
            &DownloadProgress {
                dest_id: "d1".into(),
                snapshot_id: "s1".into(),
                bytes_downloaded: 10,
                bytes_total: 20,
                percent: 50,
                phase: "downloading".into(),
            },
        );
        emit_restore_completed(
            &sink,
            &DownloadCompleted {
                dest_id: "d1".into(),
                snapshot_id: "s1".into(),
                status: "Succeeded".into(),
                manifest_source: ManifestSource::Sidecar,
                error_code: None,
            },
        );
        let got = log.lock().unwrap();
        assert_eq!(got[0].0, EV_RESTORE_PROGRESS);
        assert_eq!(got[0].1["phase"], "downloading");
        assert_eq!(got[1].0, EV_RESTORE_COMPLETED);
        assert_eq!(got[1].1["manifest_source"], "sidecar");
    }

    #[test]
    fn progress_event_shape() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = Recorder(log.clone());
        emit_progress(
            &sink,
            &ProgressPayload {
                job_id: "j1".into(),
                snapshot_id: "s1".into(),
                destination_id: "d1".into(),
                bytes_sent: 50,
                bytes_total: 100,
                percent: 50,
                phase: "uploading".into(),
            },
        );
        let got = log.lock().unwrap();
        assert_eq!(got[0].0, EV_PROGRESS);
        assert_eq!(got[0].1["percent"], 50);
        assert_eq!(got[0].1["phase"], "uploading");
    }
}
