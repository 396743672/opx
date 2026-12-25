//! 独立进程隔离 OPX_APP_ROOT，不访问真实云盘或用户数据。
use opx_core::event::EventSink;
use opx_core::services::backup_transfer::{model::Destination, TransferService};
use opx_core::services::fullmachine::{
    manifest, model::FullMachineSnapshotMeta, upload, FullMachineError,
};
use opx_core::services::software_manager::SoftwareManager;
use serde_json::{json, Value};
use std::sync::Arc;

struct Sink;
impl EventSink for Sink {
    fn emit(&self, _: &str, _: Value) {}
}

#[tokio::test]
async fn whole_batch_is_validated_and_persisted_before_any_upload_starts() {
    let temp = tempfile::tempdir().unwrap();
    std::env::set_var("OPX_APP_ROOT", temp.path().join("source"));
    let svc = TransferService::new(Arc::new(Sink), Arc::new(SoftwareManager::new()));
    let remote = temp.path().join("remote");
    let local: Destination = serde_json::from_value(json!({
        "id":"disk", "name":"local", "kind":"local_dir", "remote_base":remote,
        "enabled":true, "auto_upload":false, "installed_ids":[], "created_at":"t", "updated_at":"t"
    }))
    .unwrap();
    svc.save_destination(local.clone()).await.unwrap();
    let cloud: Destination = serde_json::from_value(json!({
        "id":"cloud", "name":"cloud", "kind":"cloud_api", "cloud_provider":"baidu",
        "remote_base":"/apps/opx", "enabled":true, "auto_upload":false,
        "installed_ids":[], "created_at":"t", "updated_at":"t"
    }))
    .unwrap();
    svc.save_destination(cloud).await.unwrap();
    let id = "20261225_010000";
    manifest::upsert(
        FullMachineSnapshotMeta {
            id: id.into(),
            created_at: "2026-12-25T01:00:00Z".into(),
            opx_version: "0.5.12".into(),
            size_bytes: 4 * 1024 * 1024 * 1024 + 1,
            sha256_hex: "ab".repeat(32),
            included_roots: vec![],
            redacted_fields: vec![],
            name: None,
            note: None,
        },
        1,
    )
    .unwrap();
    std::fs::write(manifest::zip_path(id), b"sample").unwrap();

    let result = upload::enqueue_upload(&svc, id, &["disk".into(), "cloud".into()]).await;
    assert!(matches!(result, Err(FullMachineError::PackageTooLarge)));
    assert!(
        svc.list_jobs(None).await.is_empty(),
        "不应只启动排在前面的目的地"
    );
    let result = upload::enqueue_upload(&svc, id, &["disk".into(), "deleted".into()]).await;
    assert!(matches!(result, Err(FullMachineError::NoDestination)));
    assert!(svc.list_jobs(None).await.is_empty());

    let second = Destination {
        id: "other".into(),
        remote_base: temp.path().join("other").to_string_lossy().into(),
        ..local
    };
    svc.save_destination(second).await.unwrap();
    let destinations = ["disk".into(), "other".into()];
    let state = temp.path().join("source/data/backup_transfer/state.json");
    std::fs::create_dir_all(&state).unwrap(); // 令本次落盘失败
    assert!(upload::enqueue_upload(&svc, id, &destinations)
        .await
        .is_err());
    assert!(
        svc.list_jobs(None).await.is_empty(),
        "落盘失败不能留下幽灵任务"
    );
    assert!(manifest::zip_path(id).is_file());
    assert!(!remote.exists());
    opx_core::utils::paths::relax_file_permissions(&state);
    std::fs::remove_dir(state).unwrap();

    let mut meta = manifest::find_by_id(id).unwrap();
    (meta.sha256_hex, meta.size_bytes) =
        opx_core::services::backup_transfer::integrity::sha256_file(&manifest::zip_path(id))
            .unwrap();
    manifest::upsert(meta, 1).unwrap();

    let jobs = upload::enqueue_upload(&svc, id, &destinations)
        .await
        .unwrap();
    assert_eq!(jobs.len(), 2);
    assert_eq!(svc.list_jobs(None).await.len(), 2);
    assert!(matches!(
        upload::delete_snapshot(&svc, id).await,
        Err(FullMachineError::InUse(_))
    ));
    assert!(matches!(
        upload::enqueue_upload(&svc, id, &destinations).await,
        Err(FullMachineError::InUse(_))
    ));
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while manifest::zip_path(id).exists() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("所有目的地都完成后应自动清理");
    for dir in [remote, temp.path().join("other")] {
        assert_eq!(
            std::fs::read(dir.join(format!("fullmachine/{id}.zip"))).unwrap(),
            b"sample"
        );
    }
    assert!(manifest::read_manifest().is_empty());
}
