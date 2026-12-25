//! 同一进程内串行切换临时应用根目录；不读写用户的应用数据。
use opx_core::{
    event::EventSink,
    services::{
        backup_transfer::{
            backend::part_path,
            config,
            integrity::sha256_file,
            model::{Destination, JobStatus, PackageKind, RemotePath, TransferJob},
            state::TransferState,
            TransferService,
        },
        fullmachine::{manifest, model::*, pack, restore, schedule, upload},
        software_manager::{backup_scheduler, SoftwareManager},
    },
    utils::{paths, settings},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
struct Sink;
impl EventSink for Sink {
    fn emit(&self, _: &str, _: Value) {}
}
fn service() -> TransferService {
    TransferService::new(Arc::new(Sink), Arc::new(SoftwareManager::new()))
}
fn fresh(base: &Path, case: &str) -> (TransferService, PathBuf) {
    let root = base.join(case).join("app");
    std::env::set_var("OPX_APP_ROOT", &root);
    settings::seed_settings_if_absent_at(&paths::settings_path(), |s| s.theme = "dark".into())
        .unwrap();
    fs::write(
        paths::apps_dir().join("example.dat"),
        b"example application content",
    )
    .unwrap();
    let dest = base.join(case).join("dest");
    fs::create_dir_all(&dest).unwrap();
    (service(), dest)
}
fn dest(path: &Path, keep: usize) -> Destination {
    serde_json::from_value(json!({"id":"local", "name":"local", "kind":"local_dir", "remote_base":path,"keep_count":keep,"enabled":true, "auto_upload":false, "installed_ids":[], "created_at":"t", "updated_at":"t"})).unwrap()
}
async fn packit(s: &TransferService) -> FullMachineSnapshotMeta {
    let s = s.clone();
    tokio::task::spawn_blocking(move || {
        pack::create_snapshot(&s, "0.5.12", None, None, false, None)
    })
    .await
    .unwrap()
    .unwrap()
}
async fn wait(s: &TransferService, j: &TransferJob) -> JobStatus {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let job = s.get_job(&j.id).await.unwrap();
            if !matches!(job.status, JobStatus::Running | JobStatus::Queued) {
                tokio::time::sleep(Duration::from_millis(100)).await;
                return job.status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}
async fn up(s: &TransferService, m: &FullMachineSnapshotMeta) -> JobStatus {
    let jobs = upload::enqueue_upload(s, &m.id, &["local".to_string()])
        .await
        .unwrap();
    wait(s, &jobs[0]).await
}

static ROOT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test(flavor = "current_thread")]
async fn local_destination_must_be_independent_and_persist_before_publish() {
    let _guard = ROOT.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let (s, r) = fresh(base, "config");
    for invalid in [
        Path::new("mirror").to_owned(),
        paths::data_dir(),
        paths::data_dir().join("new/mirror"),
        base.to_owned(),
    ] {
        assert!(
            s.save_destination(dest(&invalid, 5)).await.is_err(),
            "{}",
            invalid.display()
        );
    }
    #[cfg(windows)]
    assert!(s
        .save_destination(dest(
            Path::new(&paths::data_dir().to_string_lossy().to_uppercase()),
            5
        ))
        .await
        .is_err());
    for k in [0, 101] {
        assert!(s.save_destination(dest(&r, k)).await.is_err());
    }
    assert!(s.list_destinations().await.is_empty());
    s.save_destination(dest(&r, 5)).await.unwrap();
    let path = config::transfer_dir().join("destinations.json");
    let old = fs::metadata(&path).unwrap().permissions();
    let mut perm = old.clone();
    perm.set_readonly(true);
    fs::set_permissions(&path, perm).unwrap();
    let mut edited = dest(&r, 5);
    edited.name = "not_saved".into();
    assert!(s.save_destination(edited).await.is_err());
    assert!(s.delete_destination("local").await.is_err());
    assert!(s
        .set_auto_upload("i", &["local".into()], true)
        .await
        .is_err());
    fs::set_permissions(&path, old).unwrap();
    for svc in [s, service()] {
        let live = svc.list_destinations().await;
        assert_eq!(live[0].name, "local");
        assert!(!live[0].auto_upload);
    }
    let mut cfg = config::load_config().unwrap();
    cfg.items.push(Destination {
        id: "bad".into(),
        ..dest(&r, 0)
    });
    config::save_config(&cfg).unwrap();
    for invalid in [json!(0), json!(-1), json!(0.5), json!(101)] {
        let mut raw = serde_json::to_value(&cfg).unwrap();
        raw["items"][1]["keep_count"] = invalid;
        fs::write(&path, raw.to_string()).unwrap();
        let loaded = service().list_destinations().await;
        assert!(loaded[0].enabled && !loaded[1].enabled);
    }
    cfg.items[0].remote_base = paths::data_dir().to_string_lossy().into_owned();
    config::save_config(&cfg).unwrap();
    let legacy = service();
    let local = packit(&legacy).await;
    assert!(
        upload::enqueue_upload(&legacy, &local.id, &["local".into()])
            .await
            .is_err()
    );
    assert!(manifest::zip_path(&local.id).is_file());
}

#[tokio::test(flavor = "current_thread")]
async fn rotation_removes_only_managed_groups_and_keeps_distinct_baselines() {
    let _guard = ROOT.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let (s, r) = fresh(base, "keep");
    s.save_destination(dest(&r, 1)).await.unwrap();
    fs::create_dir_all(r.join("photos")).unwrap();
    let unrelated = [
        r.join("photos/20240101_family.zip"),
        r.join("photos/20240101_123456.zip"),
    ];
    for p in &unrelated {
        fs::write(p, b"unrelated").unwrap();
    }
    let first = packit(&s).await;
    assert_eq!(up(&s, &first).await, JobStatus::Succeeded);
    let original = r.join(format!("fullmachine/{}.zip", first.id));
    assert_eq!(sha256_file(&original).unwrap().0, first.sha256_hex);
    assert!(!manifest::zip_path(&first.id).exists());
    fs::write(paths::apps_dir().join("example.dat"), b"second").unwrap();
    let second = packit(&s).await;
    assert_ne!(first.id, second.id);
    assert_eq!(up(&s, &second).await, JobStatus::Succeeded);
    let last = r.join(format!("fullmachine/{}.zip", second.id));
    assert_eq!(sha256_file(&last).unwrap().0, second.sha256_hex);
    for p in [
        &original,
        &original.with_extension("zip.sha256"),
        &original.with_extension("manifest.json"),
    ] {
        assert!(!p.exists(), "{}", p.display());
    }
    for p in unrelated {
        assert_eq!(fs::read(p).unwrap(), b"unrelated");
    }
    let third = packit(&s).await;
    let collision = r.join(format!("fullmachine/{}.zip", third.id));
    fs::write(&collision, b"preexisting").unwrap();
    assert_eq!(up(&s, &third).await, JobStatus::Failed);
    assert_eq!(fs::read(collision).unwrap(), b"preexisting");
    assert!(manifest::zip_path(&third.id).exists());
}

#[tokio::test(flavor = "current_thread")]
async fn corrupt_resume_preserves_source_then_clean_retry_really_restores() {
    let _guard = ROOT.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let (s, r) = fresh(base, "resume");
    s.save_destination(dest(&r, 5)).await.unwrap();
    let mut c = config::load_config().unwrap();
    c.backup_transfer_enabled = true;
    config::save_config(&c).unwrap();
    let m = packit(&s).await;
    let filename = format!("{}.zip", m.id);
    let out = r.join("fullmachine").join(&filename);
    fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut prefix = fs::read(manifest::zip_path(&m.id)).unwrap();
    prefix.truncate(prefix.len() / 2);
    prefix[20] ^= 1;
    fs::write(part_path(&out), &prefix).unwrap();
    let j = TransferJob {
        id: "paused".into(),
        snapshot_id: m.id.clone(),
        installed_id: FULLMACHINE_SENTINEL_ID.into(),
        destination_id: "local".into(),
        source_key: FULLMACHINE_SOURCE_KEY.into(),
        software_name: FULLMACHINE_SOFTWARE_NAME.into(),
        software_version: m.opx_version.clone(),
        snapshot_created_at: m.created_at.clone(),
        location_key: None,
        remote_path: Some(RemotePath {
            template: "fullmachine/".into(),
            dir: "fullmachine/".into(),
            filename: filename.clone(),
        }),
        status: JobStatus::Running,
        package_kind: PackageKind::FullMachine,
        bytes_total: m.size_bytes,
        bytes_sent: prefix.len() as u64,
        sha256: Some(m.sha256_hex.clone()),
        error_code: None,
        created_at: "2025-01-01T00:00:00+00:00".into(),
        finished_at: None,
    };
    TransferState::load().unwrap().upsert(&j).unwrap();
    drop(s);
    let s = service();
    let retry = s.retry_job("paused").await.unwrap();
    assert_eq!(wait(&s, &retry).await, JobStatus::Failed);
    assert!(manifest::zip_path(&m.id).exists());
    assert!(!out.exists() && !part_path(&out).exists());
    let clean = s.retry_job(&retry.id).await.unwrap();
    assert_eq!(wait(&s, &clean).await, JobStatus::Succeeded);
    assert_eq!(sha256_file(&out).unwrap().0, m.sha256_hex);
    std::env::set_var("OPX_APP_ROOT", base.join("restore-test"));
    let dst = service();
    dst.save_destination(dest(&r, 5)).await.unwrap();
    let res = restore::download_and_restore(
        &dst,
        "local",
        &format!("fullmachine/{filename}"),
        "0.5.12",
        true,
        Ok,
    )
    .await;
    assert_eq!(res.unwrap().snapshot_id, m.id);
    assert_eq!(
        fs::read(paths::apps_dir().join("example.dat")).unwrap(),
        b"example application content"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn scheduled_baseline_is_requeued_after_restart_without_repacking() {
    let _guard = ROOT.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let (s, r) = fresh(base, "schedule");
    schedule::save(&FullMachineSchedule {
        enabled: true,
        interval_hours: 24,
        dest_ids: vec!["local".into()],
        ..Default::default()
    })
    .unwrap();
    assert!(schedule::run_due(&s, "0.5.12").await.is_err());
    let id = manifest::read_manifest()[0].id.clone();
    let s = service();
    s.save_destination(dest(&r, 5)).await.unwrap();
    schedule::run_due(&s, "0.5.12").await.unwrap();
    let jobs = s.list_jobs(None).await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].snapshot_id, id);
    assert_eq!(wait(&s, &jobs[0]).await, JobStatus::Succeeded);
    schedule::run_due(&s, "0.5.12").await.unwrap();
    assert_eq!(s.list_jobs(None).await.len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn truncated_schedule_is_not_a_blank_schedule() {
    let _guard = ROOT.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let (_, _) = fresh(base, "instance");
    let schedules = paths::data_dir().join("backup_schedules.json");
    fs::write(&schedules, br#"{"first":30,"second":"#).unwrap();
    let before = fs::read(&schedules).unwrap();
    assert!(backup_scheduler::get_schedule("first").is_err());
    assert!(backup_scheduler::set_schedule("third", 60).is_err());
    assert_eq!(fs::read(schedules).unwrap(), before);
}

fn redis(base: &Path) -> PathBuf {
    let (_, r) = fresh(base, "instance_collision");
    let config = paths::config_dir().join("installed.json");
    let sw = json!({"software":[{"id":"instance","key":"redis","version":"7.2","name":"redis-test","install_path":"redis-test","install_time":"2026-11-01T00:00:00","status":"Stopped","port":6379,"config":{},"is_custom":false,"auto_start_on_app_start":false,"startup_order":0,"source":{"Builtin":{"version":"7.2"}}}]});
    fs::write(config, sw.to_string()).unwrap();
    r
}

#[tokio::test(flavor = "current_thread")]
async fn queued_instance_survives_rotation_and_new_location_is_not_skipped() {
    let _guard = ROOT.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let r = redis(base);
    use opx_core::models::software::BackupMode;
    use opx_core::services::{software_manager::backup, website_manager::WebsiteManager};
    let sm = Arc::new(SoftwareManager::new());
    let site = WebsiteManager::new();
    let sink: Arc<dyn EventSink> = Arc::new(Sink);
    let install = PathBuf::from(sm.find_installed("instance").unwrap().install_path);
    assert!(install.starts_with(base));
    fs::create_dir_all(install.join("data")).unwrap();
    assert!(install
        .canonicalize()
        .unwrap()
        .starts_with(base.canonicalize().unwrap()));
    fs::write(install.join("data/dump.rdb"), b"isolated redis data").unwrap();
    let mut cfg = config::load_config().unwrap();
    cfg.backup_transfer_enabled = true;
    config::save_config(&cfg).unwrap();
    let s = TransferService::new(sink.clone(), sm.clone());
    s.save_destination(dest(&r, 5)).await.unwrap();
    let make = || {
        backup::create_snapshot(
            &sm,
            &site,
            &sink,
            "instance",
            BackupMode::Hot,
            None,
            None,
            1,
        )
        .unwrap()
    };
    let one = make();
    let j1 = s
        .enqueue("instance", &one.id, &["local".into()])
        .await
        .unwrap()
        .remove(0);
    assert_eq!(j1.status, JobStatus::Queued);
    let original =
        opx_core::services::backup_transfer::service::snapshot_zip_path("instance", &one.id);
    assert!(backup::delete_snapshot("instance", &one.id, 1).is_err());
    let two = make();
    assert!(original.is_file());
    assert_eq!(backup::list_snapshots("instance").unwrap().len(), 2);
    assert_eq!(wait(&s, &j1).await, JobStatus::Succeeded);
    assert!(!original.exists());
    assert_eq!(backup::list_snapshots("instance").unwrap().len(), 1);
    let j2 = s
        .enqueue("instance", &two.id, &["local".into()])
        .await
        .unwrap()
        .remove(0);
    assert_eq!(wait(&s, &j2).await, JobStatus::Succeeded);
    let s = service();
    let skipped = s
        .enqueue("instance", &two.id, &["local".into()])
        .await
        .unwrap();
    assert_eq!(skipped[0].status, JobStatus::Skipped);
    let r2 = base.join("new-dest");
    fs::create_dir_all(&r2).unwrap();
    s.save_destination(dest(&r2, 5)).await.unwrap();
    let again = s
        .enqueue("instance", &two.id, &["local".into()])
        .await
        .unwrap();
    assert_eq!(again[0].status, JobStatus::Queued);
    assert_eq!(wait(&s, &again[0]).await, JobStatus::Succeeded);
    let remote = again[0].remote_path.as_ref().unwrap();
    assert!(r2.join(&remote.dir).join(&remote.filename).is_file());
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let p = paths::config_dir().join("installed.json");
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&p)
            .unwrap();
        let removal = sm.remove_installed("instance");
        drop(file);
        assert!(removal.is_err());
        assert!(sm.find_installed("instance").is_some());
        assert!(SoftwareManager::new().find_installed("instance").is_some());
        assert!(install.is_dir());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn failed_instance_download_never_replaces_local_zip_or_manifest() {
    let _guard = ROOT.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let r = redis(base);
    let s = service();
    s.save_destination(dest(&r, 5)).await.unwrap();
    let id = "20261001_110000";
    let key = format!("redis/instance/{id}.zip");
    let local = paths::data_dir()
        .join("backups")
        .join("instance")
        .join(format!("{id}.zip"));
    let remote = r.join(&key);
    fs::create_dir_all(local.parent().unwrap()).unwrap();
    fs::create_dir_all(remote.parent().unwrap()).unwrap();
    for (path, bytes) in [(&local, b"old"), (&remote, b"new")] {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
        w.start_file("data/dump.rdb", zip::write::FileOptions::default())
            .unwrap();
        w.write_all(bytes).unwrap();
        w.finish().unwrap();
    }
    let old = sha256_file(&local).unwrap();
    let new = sha256_file(&remote).unwrap();
    let meta = json!({"id":id,"created_at":"2026-10-01T11:00:00+08:00","source_key":"redis","source_version":"7.2","major_version":7,"size_bytes":old.1,"name":"local-original","format":"zip"});
    opx_core::services::software_manager::backup::upsert_snapshot_meta(
        "instance",
        serde_json::from_value(meta.clone()).unwrap(),
        5,
    )
    .unwrap();
    fs::write(remote.with_extension("zip.sha256"), &new.0).unwrap();
    fs::write(
        remote.with_extension("manifest.json"),
        br#"{"schema_version":"#,
    )
    .unwrap();
    let manifest = local.parent().unwrap().join("manifest.json");
    let before = fs::read(&manifest).unwrap();
    for valid in [false, true] {
        if valid {
            let sidecar = json!({"snapshot":meta,"installed_id":"instance","schema_version":1});
            fs::write(remote.with_extension("manifest.json"), sidecar.to_string()).unwrap();
        }
        assert!(s
            .download_remote_backup("local", &key, "instance")
            .await
            .is_err());
        assert_eq!(sha256_file(&local).unwrap(), old);
        assert_eq!(fs::read(&manifest).unwrap(), before);
    }
    // 新文件落地后清单不可写，不能留下未登记的 ZIP。
    fs::remove_file(&local).unwrap();
    fs::remove_file(&manifest).unwrap();
    fs::create_dir(&manifest).unwrap();
    assert!(s
        .download_remote_backup("local", &key, "instance")
        .await
        .is_err());
    assert!(!local.exists());
    fs::remove_dir(&manifest).unwrap();
    s.download_remote_backup("local", &key, "instance")
        .await
        .unwrap();
    assert_eq!(sha256_file(&local).unwrap(), new);
}
