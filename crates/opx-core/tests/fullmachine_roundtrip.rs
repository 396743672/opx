//! 独立测试进程只有这一项测试。OPX_APP_ROOT 始终指向临时目录，不使用桌面应用的数据。
use opx_core::event::EventSink;
use opx_core::services::backup_transfer::{model::{Destination, JobStatus}, TransferService};
use opx_core::services::fullmachine::{manifest, model::FullMachineSchedule, restore, schedule, FullMachineError};
use opx_core::services::software_manager::SoftwareManager;
use opx_core::utils::{paths, settings};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Events(Mutex<Vec<String>>);
impl EventSink for Events {
    fn emit(&self, event: &str, payload: Value) {
        let entry = match event {
            "fullmachine-completed" => format!("{}:{}", payload["operation"].as_str().unwrap(), payload["status"].as_str().unwrap()),
            "backup-transfer-completed" => format!("upload:{}", payload["status"].as_str().unwrap()),
            "fullmachine-progress" if payload["phase"] == "downloading" => "download".into(),
            _ => return,
        };
        self.0.lock().unwrap().push(entry);
    }
}

#[tokio::test]
async fn scheduled_upload_cleanup_and_transactional_restore() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let remote = temp.path().join("remote");
    let target = temp.path().join("target");
    std::env::set_var("OPX_APP_ROOT", &source);
    let events = Arc::new(Events::default());
    let service = || TransferService::new(events.clone(), Arc::new(SoftwareManager::new()));
    let destination = |name: &str| -> Destination {
        serde_json::from_value(json!({
            "id":"local", "name":name, "kind":"local_dir", "remote_base":remote,
            "enabled":true, "auto_upload":false, "installed_ids":[], "created_at":"t", "updated_at":"t"
        })).unwrap()
    };
    let src = service();
    settings::seed_settings_if_absent_at(&paths::settings_path(), |s| s.theme = "dark".into()).unwrap();
    std::fs::write(paths::apps_dir().join("sample.bin"), b"original bytes").unwrap();
    std::fs::write(paths::config_dir().join("example.json"), b"{}").unwrap();
    src.save_destination(destination("restored name")).await.unwrap();
    schedule::run_due(&src, "0.5.12").await.unwrap();
    assert!(manifest::read_manifest().is_empty());
    schedule::save(&FullMachineSchedule {
        enabled: true, dest_ids: vec!["local".into()], ..Default::default()
    }).unwrap();
    schedule::run_due(&src, "0.5.12").await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if events.0.lock().unwrap().iter().any(|s| s.starts_with("upload:")) { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.unwrap();
    let jobs = src.list_jobs(None).await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].status, JobStatus::Succeeded, "{:?}", jobs[0].error_code);
    let id = &jobs[0].snapshot_id;
    assert!(manifest::read_manifest().is_empty());
    assert!(!manifest::zip_path(id).exists());
    // 上传自动清理之后，即使重启也不能每分钟再生成一份。
    let restarted = service();
    schedule::run_due(&restarted, "0.5.12").await.unwrap();
    assert_eq!(restarted.list_jobs(None).await.len(), 1);
    let key = format!("fullmachine/{id}.zip");
    assert!(remote.join(&key).is_file());

    std::env::set_var("OPX_APP_ROOT", &target);
    let dst = service();
    settings::seed_settings_if_absent_at(&paths::settings_path(), |s| s.theme = "light".into()).unwrap();
    dst.save_destination(destination("prior name")).await.unwrap();
    std::fs::write(paths::config_dir().join("web-token"), b"old").unwrap();
    events.0.lock().unwrap().clear();
    let first = restore::download_and_restore(&dst, "local", &key, "0.5.12", false, Ok).await;
    assert!(matches!(first, Err(FullMachineError::TargetRuntimeConfig(_))));
    assert!(events.0.lock().unwrap().is_empty(), "确认覆盖之前不应下载");
    let err = restore::download_and_restore(&dst, "local", &key, "0.5.12", true, |_| {
        Err(FullMachineError::Io("injected finish failure".into()))
    }).await.unwrap_err();
    assert_eq!(err, FullMachineError::Io("injected finish failure".into()));
    assert_eq!(settings::read_settings().unwrap().theme, "light");
    assert_eq!(std::fs::read(paths::config_dir().join("web-token")).unwrap(), b"old");
    assert_eq!(service().list_destinations().await[0].name, "prior name");
    assert!(!target.join("apps/sample.bin").exists());
    assert_eq!(events.0.lock().unwrap().last().unwrap(), "Restore:Failed");

    let recorder = events.clone();
    let result = restore::download_and_restore(&dst, "local", &key, "0.5.12", true, move |result| {
        recorder.0.lock().unwrap().push("finish".into());
        Ok(result)
    }).await.unwrap();
    assert_eq!(result.snapshot_id, *id);
    assert_eq!(std::fs::read(target.join("apps/sample.bin")).unwrap(), b"original bytes");
    assert_eq!(settings::read_settings().unwrap().theme, "dark");
    assert_eq!(dst.list_destinations().await[0].name, "restored name");
    assert!(events.0.lock().unwrap().ends_with(&["finish".into(), "Restore:Succeeded".into()]));
    assert!(!target.join("tmp/fullmachine-restore").join(id).exists());
}
