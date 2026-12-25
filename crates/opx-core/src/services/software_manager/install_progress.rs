//! 下载/解压事件不是可靠队列。按命令返回的任务 ID 保留最后一帧，供前端补查；
//! 不能用已安装列表或目录占位推断结果（升级前旧实例就已存在）。
use super::SoftwareManager;
use crate::event::EventSink;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

const MAX_FINISHED: usize = 256;
const RETENTION: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Default)]
pub(super) struct InstallProgress {
    latest: HashMap<String, Value>,
    finished: VecDeque<(Instant, String)>,
}

fn terminal(payload: &Value) -> bool {
    matches!(payload["phase"].as_str(), Some("completed" | "failed"))
}

impl InstallProgress {
    fn prune(&mut self) {
        // 只回收终态；长时间没有进度的解压或编译仍在运行。
        while let Some((at, id)) = self.finished.front() {
            if self.finished.len() <= MAX_FINISHED && at.elapsed() < RETENTION {
                break;
            }
            self.latest.remove(id);
            self.finished.pop_front();
        }
    }

    fn record(&mut self, id: &str, payload: &mut Value) -> bool {
        let Some(previous) = self.latest.get_mut(id) else {
            return false;
        };
        if terminal(previous) {
            return false;
        }
        // 事件和查询共用序号，允许换源重试回到 downloading，但不能回放旧帧。
        payload["revision"] = (previous["revision"].as_u64().unwrap_or(0) + 1).into();
        *previous = payload.clone();
        if terminal(payload) {
            self.finished.push_back((Instant::now(), id.to_owned()));
            self.prune();
        }
        true
    }
}

impl SoftwareManager {
    fn progress(&self) -> MutexGuard<'_, InstallProgress> {
        self.install_progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// 先登记再 spawn：即使尚未开始下载，已拿到任务 ID 的客户端也能查到它。
    pub fn track_install(
        self: &Arc<Self>,
        id: &str,
        sink: Arc<dyn EventSink>,
    ) -> Arc<dyn EventSink> {
        self.progress().latest.insert(
            id.to_owned(),
            json!({"install_id": id, "phase": "downloading", "revision": 0}),
        );
        Arc::new(InstallSink {
            manager: self.clone(),
            id: id.to_owned(),
            sink,
        })
    }

    pub fn get_install_progress(&self, id: &str) -> Option<Value> {
        let mut progress = self.progress();
        progress.prune();
        progress.latest.get(id).cloned()
    }
}

struct InstallSink {
    manager: Arc<SoftwareManager>,
    id: String,
    sink: Arc<dyn EventSink>,
}

impl EventSink for InstallSink {
    fn emit(&self, event: &str, mut payload: Value) {
        if event == "install-progress" && payload["install_id"].as_str() == Some(&self.id) {
            if !self.manager.progress().record(&self.id, &mut payload) {
                return;
            }
        }
        // 先保存，释放锁后再交给桌面/WS，即使没有订阅者也能查到结果。
        self.sink.emit(event, payload);
    }

    fn resource_dir(&self) -> Option<PathBuf> {
        self.sink.resource_dir()
    }
}

impl Drop for InstallSink {
    fn drop(&mut self) {
        // 工作任务异常退出、未上报结果时不能留下永久运行的记录，也不能虚报成功。
        let mut progress = self.manager.progress();
        if progress.latest.get(&self.id).is_some_and(|p| !terminal(p)) {
            progress.latest.remove(&self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::software::CustomInstallParams;
    use crate::services::software_manager::{installer, tests::test_manager};
    use std::sync::Mutex;

    struct Receiver {
        manager: Arc<SoftwareManager>,
        frames: Mutex<Vec<Value>>,
    }

    impl EventSink for Receiver {
        fn emit(&self, event: &str, payload: Value) {
            assert_eq!(event, "install-progress");
            let id = payload["install_id"].as_str().unwrap();
            // 查询在转发前已经可见，且转发时没有持有进度锁。
            assert_eq!(
                self.manager.get_install_progress(id).as_ref(),
                Some(&payload)
            );
            self.frames.lock().unwrap().push(payload);
        }

        fn resource_dir(&self) -> Option<PathBuf> {
            Some("resources".into())
        }
    }

    fn setup() -> (Arc<SoftwareManager>, Arc<Receiver>) {
        let manager = Arc::new(test_manager(vec![]));
        let receiver = Arc::new(Receiver {
            manager: manager.clone(),
            frames: Mutex::new(vec![]),
        });
        (manager, receiver)
    }

    #[test]
    fn terminal_snapshot_survives_lost_delivery_and_rejects_late_progress() {
        let (manager, receiver) = setup();
        let sink = manager.track_install("a", receiver.clone());
        assert_eq!(sink.resource_dir(), Some("resources".into()));
        assert_eq!(manager.get_install_progress("a").unwrap()["revision"], 0);
        assert!(manager.get_install_progress("different").is_none());
        for phase in ["extracting", "downloading", "building"] {
            sink.emit("install-progress", json!({"install_id":"a", "phase":phase}));
        }
        sink.emit("install-progress", json!({"install_id":"a", "phase":"completed", "installed_id":"app", "leftover_path":"old"}));
        for phase in ["extracting", "failed", "completed"] {
            sink.emit("install-progress", json!({"install_id":"a", "phase":phase}));
        }
        drop(sink);
        let result = manager.get_install_progress("a").unwrap();
        assert_eq!(receiver.frames.lock().unwrap().len(), 4);
        assert_eq!(result["revision"], 4);
        assert_eq!(result["phase"], "completed");
        assert_eq!(result["installed_id"], "app");
        assert_eq!(result["leftover_path"], "old");
    }

    #[tokio::test]
    async fn early_failure_is_queryable_before_directory_reservation() {
        let (manager, receiver) = setup();
        let tmp = tempfile::tempdir().unwrap();
        let params = CustomInstallParams {
            name: "demo".into(),
            archive_path: tmp.path().join("missing.zip").display().to_string(),
        };
        let sink = manager.track_install("custom", receiver);
        installer::install_custom(sink.clone(), manager.clone(), params, "custom".into()).await;
        sink.emit(
            "install-progress",
            json!({"install_id":"custom", "phase":"completed"}),
        );
        drop(sink);
        let result = manager.get_install_progress("custom").unwrap();
        assert_eq!(result["phase"], "failed");
        assert_eq!(result["stage"], "extract");
        assert!(result["error"].as_str().unwrap().contains("不存在"));
    }

    #[test]
    fn pruning_preserves_live_tasks_but_not_abandoned_tasks() {
        let (manager, receiver) = setup();
        let active = manager.track_install("active", receiver.clone());
        let worker = active.clone();
        drop(active);
        for i in 0..=MAX_FINISHED {
            let id = i.to_string();
            let sink = manager.track_install(&id, receiver.clone());
            sink.emit(
                "install-progress",
                json!({"install_id":id,"phase":"completed"}),
            );
        }
        assert!(manager.get_install_progress("0").is_none());
        assert!(manager.get_install_progress("1").is_some());
        manager.progress().finished.front_mut().unwrap().0 -= RETENTION;
        assert!(manager.get_install_progress("1").is_none());
        assert!(manager.get_install_progress("active").is_some());
        drop(worker);
        assert!(manager.get_install_progress("active").is_none());
    }
}
