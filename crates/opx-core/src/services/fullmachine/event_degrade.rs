//! 整机事件契约（§4.5）：两条事件名常量 + `emit_ser` 转发。
//!
//! 契约旧稿中的 restore 专用进度事件名系笔误，不实现；只保留
//! `fullmachine-progress` / `fullmachine-completed` 两条权威事件。事件 payload
//! 不经过 ipc.ts 转译，错误串前端用 translateError 兜底。事件失败不影响命令结果。

use crate::event::{EventSink, EventSinkExt};

use super::model::{FullMachineCompleted, FullMachineProgress};

pub const EV_FULLMACHINE_PROGRESS: &str = "fullmachine-progress";
pub const EV_FULLMACHINE_COMPLETED: &str = "fullmachine-completed";

pub fn emit_progress(sink: &dyn EventSink, payload: &FullMachineProgress) {
    sink.emit_ser(EV_FULLMACHINE_PROGRESS, payload);
}

pub fn emit_completed(sink: &dyn EventSink, payload: &FullMachineCompleted) {
    sink.emit_ser(EV_FULLMACHINE_COMPLETED, payload);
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
    fn event_names_and_shape() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = Recorder(log.clone());
        emit_progress(
            &sink,
            &FullMachineProgress {
                phase: super::super::model::FullMachinePhase::Extracting,
                bytes_done: 50,
                bytes_total: 100,
                percent: 50,
                snapshot_id: Some("s1".into()),
            },
        );
        emit_completed(
            &sink,
            &FullMachineCompleted {
                status: "Succeeded".into(),
                operation: "Create".into(),
                snapshot_id: Some("s1".into()),
                error_code: None,
            },
        );
        let got = log.lock().unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].0, EV_FULLMACHINE_PROGRESS);
        assert_eq!(got[0].1["phase"], "extracting");
        assert_eq!(got[1].0, EV_FULLMACHINE_COMPLETED);
        assert_eq!(got[1].1["status"], "Succeeded");
        assert!(got[1].1.get("needs_refill").is_none());
    }

    #[test]
    fn no_restore_progress_event_constant() {
        // 笔误事件名不得出现在本模块源码中（编译期常量集合即权威）。
        let names = [EV_FULLMACHINE_PROGRESS, EV_FULLMACHINE_COMPLETED];
        assert!(!names.iter().any(|n| n.contains("restore-progress")));
    }
}
