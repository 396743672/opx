use super::*;
use crate::models::software::SoftwareStatus;
use serde_json::json;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("opx-repair-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("config")).unwrap();
        Self(root)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap();
        p
    }
    fn binary(&self, dir: &str, name: &str) {
        self.write(
            &format!(
                "apps/{dir}/{}",
                if cfg!(windows) {
                    format!("{name}.exe")
                } else {
                    name.into()
                }
            ),
            b"fixture",
        );
    }
    fn registry(&self, list: &InstalledSoftwareList) {
        self.write(
            "config/installed.json",
            &serde_json::to_vec_pretty(list).unwrap(),
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        #[cfg(windows)]
        for e in walkdir::WalkDir::new(&self.0).into_iter().flatten() {
            if let Ok(m) = e.metadata() {
                let mut p = m.permissions();
                p.set_readonly(false);
                let _ = std::fs::set_permissions(e.path(), p);
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn software(key: &str, version: &str, install_path: &str) -> InstalledSoftware {
    serde_json::from_value(json!({
        "id": "original-id", "key": key, "version": version, "name": key,
        "install_path": install_path, "install_time": "2026-01-01T00:00:00",
        "status": "Stopped", "port": 0, "config": {"secret":"keep-me"}, "is_custom": false,
        "auto_start_on_app_start": true, "startup_order": 7,
        "source": {"Mirror":{"mirror_name":"official","url":"https://example.invalid/archive"}},
        "depends_on": ["dependency-id"], "auto_restart": true
    }))
    .unwrap()
}
fn selected(plan: &RepairPlan) -> Vec<String> {
    plan.report
        .items
        .iter()
        .filter(|i| i.repairable)
        .map(|i| i.id.clone())
        .collect()
}

#[test]
fn repair_relocates_installation_preserving_identity_and_settings() {
    let f = Fixture::new();
    f.binary("jdk/17/bin", "java");
    let old = f.0.join("gone/apps/jdk/17").display().to_string();
    let original = software("jdk", "17", &old);
    let mut list = InstalledSoftwareList {
        software: vec![original.clone()],
    };
    f.registry(&list);
    let before = std::fs::read(f.0.join("config/installed.json")).unwrap();
    let plan = scan_at(&f.0, &list, false).unwrap();
    assert_eq!(selected(&plan).len(), 1);
    assert_eq!(
        std::fs::read(f.0.join("config/installed.json")).unwrap(),
        before,
        "扫描必须只读"
    );
    let result = apply_at(&f.0, &mut list, &selected(&plan), false).unwrap();
    assert_eq!(result.repaired_count, 1);
    let repaired = &list.software[0];
    assert_eq!(repaired.id, original.id);
    assert_eq!(repaired.install_path, "jdk/17");
    assert_eq!(repaired.config, original.config);
    assert_eq!(repaired.depends_on, original.depends_on);
    assert_eq!(repaired.startup_order, 7);
    assert!(repaired.auto_restart && repaired.auto_start_on_app_start);
    assert_eq!(
        std::fs::read(Path::new(&result.backup_path).join("config/installed.json")).unwrap(),
        before
    );
    assert!(selected(&scan_at(&f.0, &list, false).unwrap()).is_empty());
}

#[test]
fn repair_recovers_missing_records_and_ignores_backup_or_incomplete_dirs() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    f.write(
        "apps/redis/7/redis.conf",
        b"port 6388\nrequirepass my-secret\ndir ./data\n",
    );
    f.binary("redis/7.bak", "redis-server");
    f.write("apps/jdk/21/README", b"incomplete");
    let mut list = InstalledSoftwareList::default();
    let plan = scan_at(&f.0, &list, false).unwrap();
    assert_eq!(selected(&plan).len(), 1);
    let again = scan_at(&f.0, &list, false).unwrap();
    assert_eq!(
        plan.actions[0].replacement.config,
        again.actions[0].replacement.config
    );
    assert_eq!(selected(&plan), selected(&again));
    apply_at(&f.0, &mut list, &selected(&plan), false).unwrap();
    assert_eq!(list.software.len(), 1);
    let sw = &list.software[0];
    assert_eq!(sw.install_path, "redis/7");
    assert_eq!(sw.config["port"], 6388);
    assert_eq!(sw.config["requirepass"], "my-secret");
    assert!(!sw.auto_start_on_app_start);
}

#[test]
fn repair_restores_config_backup_without_resetting_password_or_custom_settings() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    let content = b"port 6388\nrequirepass my-secret\nrename-command FLUSHALL disabled\n";
    f.write("apps/redis/7/backups/20260101_000000_redis.conf", content);
    let mut list = InstalledSoftwareList {
        software: vec![software("redis", "7", "redis/7")],
    };
    f.registry(&list);
    let plan = scan_at(&f.0, &list, false).unwrap();
    assert_eq!(selected(&plan).len(), 1);
    assert!(!f.0.join("apps/redis/7/redis.conf").exists());
    apply_at(&f.0, &mut list, &selected(&plan), false).unwrap();
    assert_eq!(
        std::fs::read(f.0.join("apps/redis/7/redis.conf")).unwrap(),
        content
    );
}

#[test]
fn repair_running_software_and_valid_external_installations_are_not_rewritten() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    let old = f.0.join("gone/apps/redis/7").display().to_string();
    let mut sw = software("redis", "7", &old);
    sw.status = SoftwareStatus::Running;
    let list = InstalledSoftwareList { software: vec![sw] };
    assert!(selected(&scan_at(&f.0, &list, false).unwrap()).is_empty());
    let f = Fixture::new();
    let external = Fixture::new();
    external.binary("jdk/17/bin", "java");
    f.binary("jdk/17/bin", "java");
    let ext_path = external.0.join("apps/jdk/17").display().to_string();
    let list = InstalledSoftwareList {
        software: vec![software("jdk", "17", &ext_path)],
    };
    assert!(selected(&scan_at(&f.0, &list, false).unwrap()).is_empty());
}

#[test]
fn repair_rejects_stale_selection_before_writing_anything() {
    let f = Fixture::new();
    f.binary("jdk/17/bin", "java");
    let old = f.0.join("gone/apps/jdk/17").display().to_string();
    let mut list = InstalledSoftwareList {
        software: vec![software("jdk", "17", &old)],
    };
    f.registry(&list);
    let ids = selected(&scan_at(&f.0, &list, false).unwrap());
    list.software[0].config["secret"] = json!("changed-after-scan");
    f.registry(&list);
    let before = std::fs::read(f.0.join("config/installed.json")).unwrap();
    assert!(apply_at(&f.0, &mut list, &ids, false).is_err());
    assert_eq!(
        std::fs::read(f.0.join("config/installed.json")).unwrap(),
        before
    );
}

#[test]
fn repair_rebases_config_paths_but_keeps_credentials_comments_and_options() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    let old =
        f.0.join("gone/apps/redis/7")
            .to_string_lossy()
            .replace('\\', "/");
    let content = format!("# dir {old}/ignored\nport 6389\ndir \"{old}/data\" # keep this comment\nrequirepass \"{old}/secret\"\nrename-command FLUSHALL disabled\n");
    let conf = f.write("apps/redis/7/redis.conf", content.as_bytes());
    let mut sw = software("redis", "7", &old);
    sw.config["dir"] = json!(format!("{old}/data"));
    let mut list = InstalledSoftwareList { software: vec![sw] };
    f.registry(&list);
    let ids = selected(&scan_at(&f.0, &list, false).unwrap());
    assert_eq!(ids.len(), 1);
    apply_at(&f.0, &mut list, &ids, false).unwrap();
    let current = std::fs::read_to_string(conf).unwrap();
    let new =
        f.0.join("apps/redis/7/data")
            .to_string_lossy()
            .replace('\\', "/");
    assert!(current.contains(&format!("dir {new} # keep this comment")));
    assert!(current.contains(&format!("# dir {old}/ignored")));
    assert!(current.contains(&format!("requirepass \"{old}/secret\"")));
    assert!(current.contains("rename-command FLUSHALL disabled"));
    assert_eq!(list.software[0].config["dir"], new);
    assert!(selected(&scan_at(&f.0, &list, false).unwrap()).is_empty());
}

#[test]
fn repair_does_not_generate_default_config_over_existing_data() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    f.write("apps/redis/7/dump.rdb", b"existing database");
    let list = InstalledSoftwareList {
        software: vec![software("redis", "7", "redis/7")],
    };
    let plan = scan_at(&f.0, &list, false).unwrap();
    assert!(selected(&plan).is_empty());
    assert!(!plan.report.items[0].problems.is_empty());
    assert!(!f.0.join("apps/redis/7/redis.conf").exists());
}

#[test]
fn repair_config_edited_after_preview_requires_new_scan() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    let old =
        f.0.join("gone/apps/redis/7")
            .to_string_lossy()
            .replace('\\', "/");
    let conf = f.write(
        "apps/redis/7/redis.conf",
        format!("dir {old}/data\n").as_bytes(),
    );
    let mut list = InstalledSoftwareList {
        software: vec![software("redis", "7", &old)],
    };
    f.registry(&list);
    let ids = selected(&scan_at(&f.0, &list, false).unwrap());
    let newer = format!("dir {old}/data\n# external edit\n");
    std::fs::write(&conf, &newer).unwrap();
    assert!(apply_at(&f.0, &mut list, &ids, false).is_err());
    assert_eq!(std::fs::read_to_string(conf).unwrap(), newer);
}

#[test]
fn repair_transaction_rolls_back_existing_and_created_files() {
    let f = Fixture::new();
    let original = f.write("apps/redis/7/redis.conf", b"requirepass keep\n");
    let created = f.0.join("apps/redis/7/new.conf");
    let registry = f.write("config/installed.json", b"original registry");
    let changes = vec![
        FileChange {
            path: original.clone(),
            before: Some(b"requirepass keep\n".to_vec()),
            after: b"changed\n".to_vec(),
        },
        FileChange {
            path: created.clone(),
            before: None,
            after: b"created\n".to_vec(),
        },
        FileChange {
            path: registry.clone(),
            before: Some(b"original registry".to_vec()),
            after: b"changed registry".to_vec(),
        },
    ];
    let mut writes = 0;
    let result = commit_changes(&f.0, &changes, |p, bytes| {
        writes += 1;
        if writes == 3 {
            bail!("simulated disk write failure");
        }
        atomic_write(p, bytes)
    });
    assert!(result.is_err());
    assert_eq!(std::fs::read(original).unwrap(), b"requirepass keep\n");
    assert!(!created.exists());
    assert_eq!(std::fs::read(registry).unwrap(), b"original registry");
}

#[test]
fn repair_preserves_corrupt_registry_before_recovery() {
    let f = Fixture::new();
    f.binary("jre/17/bin", "java");
    let corrupt = b"{\"software\": [ interrupted write";
    f.write("config/installed.json", corrupt);
    let mut list = InstalledSoftwareList::default();
    let plan = scan_at(&f.0, &list, false).unwrap();
    assert!(!plan.report.warnings.is_empty());
    let result = apply_at(&f.0, &mut list, &selected(&plan), false).unwrap();
    assert_eq!(
        std::fs::read(Path::new(&result.backup_path).join("config/installed.json")).unwrap(),
        corrupt
    );
    assert_eq!(list.software.len(), 1);
    let persisted: InstalledSoftwareList =
        serde_json::from_slice(&std::fs::read(f.0.join("config/installed.json")).unwrap()).unwrap();
    assert_eq!(persisted.software[0].id, list.software[0].id);
}

#[test]
fn repair_reports_invalid_application_reference_without_rebinding() {
    let f = Fixture::new();
    f.binary("jdk/17/bin", "java");
    let apps = br#"{"applications":[{"name":"demo","jdk_installed_id":"lost-id"}],"groups":[]}"#;
    let p = f.write("data/springboot/apps.json", apps);
    let list = InstalledSoftwareList {
        software: vec![software("jdk", "17", "jdk/17")],
    };
    let plan = scan_at(&f.0, &list, false).unwrap();
    assert!(plan
        .report
        .warnings
        .iter()
        .any(|w| w.contains("demo") && w.contains("JDK/JRE")));
    assert_eq!(std::fs::read(p).unwrap(), apps);
}

#[test]
fn repair_rejects_paths_escaping_current_root() {
    let f = Fixture::new();
    f.write("apps/valid/file", b"safe");
    assert!(!contained_path(
        &f.0.join("apps"),
        &f.0.join("apps/../outside")
    ));
    let external = Fixture::new();
    let outside = external.write("outside", b"keep");
    let changes = vec![FileChange {
        path: outside.clone(),
        before: Some(b"keep".to_vec()),
        after: b"overwrite".to_vec(),
    }];
    assert!(commit_changes(&f.0, &changes, atomic_write).is_err());
    assert_eq!(std::fs::read(outside).unwrap(), b"keep");
}

#[test]
fn repair_relocates_when_old_directory_remains_without_its_binary() {
    let f = Fixture::new();
    f.write("gone/apps/jdk/17/README", b"partial old copy");
    f.binary("jdk/17/bin", "java");
    let old = f.0.join("gone/apps/jdk/17").display().to_string();
    let mut list = InstalledSoftwareList {
        software: vec![software("jdk", "17", &old)],
    };
    f.registry(&list);
    let plan = scan_at(&f.0, &list, false).unwrap();
    assert_eq!(selected(&plan).len(), 1);
    assert!(plan.report.items[0]
        .problems
        .iter()
        .any(|p| p.contains("程序入口")));
    apply_at(&f.0, &mut list, &selected(&plan), false).unwrap();
    assert_eq!(list.software[0].install_path, "jdk/17");
}

#[test]
fn repair_replaces_readonly_config_without_changing_its_access_policy() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    let old =
        f.0.join("gone/apps/redis/7")
            .to_string_lossy()
            .replace('\\', "/");
    let conf = f.write(
        "apps/redis/7/redis.conf",
        format!("dir {old}/data\n").as_bytes(),
    );
    let mut permissions = std::fs::metadata(&conf).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&conf, permissions).unwrap();
    let list = InstalledSoftwareList {
        software: vec![software("redis", "7", &old)],
    };
    let ids = selected(&scan_at(&f.0, &list, false).unwrap());
    assert_eq!(ids.len(), 1);
    let mut list = list;
    let result = apply_at(&f.0, &mut list, &ids, false);
    assert!(
        result.is_ok(),
        "readonly config should be safely replaceable: {result:?}"
    );
    assert!(std::fs::metadata(conf).unwrap().permissions().readonly());
}

#[test]
fn repair_rebuilds_safe_mysql_and_redis_config_from_recorded_settings() {
    for (key, port_key, port, data) in [
        ("redis", "port", 6389_u64, "redis/7"),
        ("mysql", "port", 3307_u64, "mysql/8.4.11"),
    ] {
        let f = Fixture::new();
        let binary = if key == "redis" {
            "redis-server"
        } else {
            "mysqld"
        };
        let ver = if key == "redis" { "7" } else { "8.4.11" };
        f.binary(data, binary);
        let mut sw = software(key, ver, data);
        sw.port = port as u16;
        sw.config[port_key] = json!(port);
        if key == "redis" {
            sw.config["requirepass"] = json!("preserved-secret");
        }
        let mut list = InstalledSoftwareList { software: vec![sw] };
        f.registry(&list);
        let ids = selected(&scan_at(&f.0, &list, false).unwrap());
        assert_eq!(ids.len(), 1);
        apply_at(&f.0, &mut list, &ids, false).unwrap();
        let filename = if key == "redis" {
            "redis.conf"
        } else if cfg!(windows) {
            "my.ini"
        } else {
            "my.cnf"
        };
        let conf = std::fs::read_to_string(f.0.join("apps").join(data).join(filename)).unwrap();
        assert!(conf.contains(&port.to_string()));
        if key == "redis" {
            assert!(conf.contains("preserved-secret"));
        }
    }
}

#[test]
fn repair_does_not_rebuild_when_custom_data_directory_is_nonempty() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    f.write(
        "apps/redis/7/store/dump.rdb",
        b"existing custom-path database",
    );
    let mut sw = software("redis", "7", "redis/7");
    sw.config["dir"] = json!("./store");
    let list = InstalledSoftwareList { software: vec![sw] };
    let report = scan_at(&f.0, &list, false).unwrap();
    assert!(selected(&report).is_empty());
    assert!(!f.0.join("apps/redis/7/redis.conf").exists());
}

#[test]
fn probe_java_reads_real_runtime_version_when_test_home_is_set() {
    let Ok(home) = std::env::var("OPX_TEST_JAVA_HOME") else {
        return;
    };
    let bin = entry_point("jdk", Path::new(&home)).expect("JAVA_HOME must contain java");
    let version = probe_java(&bin, Duration::from_secs(3)).unwrap();
    assert!(version.contains("version"), "{version}");
}

#[test]
#[ignore = "实机：OPX_TEST_JAVA_HOME 指定完整运行时，复制并迁移隔离目录后验证修复"]
fn repair_moved_real_java_home_keeps_its_original_application_binding() {
    let _guard = super::super::PROCESS_SPAWN_TEST_LOCK.lock().unwrap();
    let source =
        PathBuf::from(std::env::var("OPX_TEST_JAVA_HOME").expect("set OPX_TEST_JAVA_HOME"));
    let mut f = Fixture::new();
    let install = f.0.join("apps/jre/real-java");
    for e in walkdir::WalkDir::new(&source) {
        let e = e.unwrap();
        let target = install.join(e.path().strip_prefix(&source).unwrap());
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&target).unwrap();
        } else if e.file_type().is_file() {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
    let original = software("jre", "real-java", &install.display().to_string());
    let mut list = InstalledSoftwareList {
        software: vec![original.clone()],
    };
    f.registry(&list);
    let apps = br#"{"apps":[{"name":"demo","jdk_installed_id":"original-id"}]}"#;
    f.write("data/springboot/apps.json", apps);
    let destination =
        f.0.with_file_name(format!("opx-moved-repair-{}", uuid::Uuid::new_v4()));
    std::fs::rename(&f.0, &destination).unwrap();
    f.0 = destination;
    assert!(!install.exists());
    let plan = scan_at(&f.0, &list, true).unwrap();
    assert_eq!(selected(&plan).len(), 1);
    assert!(plan.report.items[0].java_version.is_some());
    let result = apply_at(&f.0, &mut list, &selected(&plan), true).unwrap();
    assert_eq!(list.software[0].id, original.id);
    assert_eq!(list.software[0].install_path, "jre/real-java");
    assert!(result.report.items[0]
        .java_version
        .as_ref()
        .unwrap()
        .contains("version"));
    assert_eq!(
        std::fs::read(f.0.join("data/springboot/apps.json")).unwrap(),
        apps
    );
    assert!(selected(&scan_at(&f.0, &list, true).unwrap()).is_empty());
    println!(
        "实际迁移目录验证通过：{}",
        result.report.items[0].java_version.as_ref().unwrap()
    );
}

#[test]
fn repair_backup_conflict_preserves_recorded_credentials_and_port() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    let install = f.0.join("apps/redis/7");
    let conf = install.join("redis.conf");
    let backup_bytes = b"port 6379\nrequirepass old-secret\n";
    let backup = f.write(
        "apps/redis/7/backups/20260101_000000_redis.conf",
        backup_bytes,
    );
    let mut sw = software("redis", "7", "redis/7");
    sw.port = 6389;
    sw.config["port"] = json!(6389);
    sw.config["requirepass"] = json!("current-secret");
    let mut list = InstalledSoftwareList { software: vec![sw] };
    f.registry(&list);
    let recorded = serde_json::to_value(&list).unwrap();
    let registry = f.0.join("config/installed.json");
    let registry_before = std::fs::read(&registry).unwrap();

    let plan = scan_at(&f.0, &list, false).unwrap();
    assert!(
        !conf.exists(),
        "scanning must not restore a conflicting backup"
    );
    let result = apply_at(&f.0, &mut list, &selected(&plan), false);

    assert_eq!(std::fs::read(&backup).unwrap(), backup_bytes);
    assert_eq!(serde_json::to_value(&list).unwrap(), recorded);
    assert_eq!(std::fs::read(&registry).unwrap(), registry_before);
    if result.is_ok() {
        // A safe merge may restore a new file, but the recorded credentials win.
        let restored = std::fs::read_to_string(&conf).unwrap();
        assert!(restored.lines().any(|line| line.trim() == "port 6389"));
        assert!(restored.lines().any(|line| matches!(
            line.trim(),
            "requirepass current-secret" | "requirepass \"current-secret\""
        )));
        assert!(!restored.contains("old-secret"));
    } else {
        assert!(
            !conf.exists(),
            "refusing recovery must leave the config absent"
        );
    }
}

#[test]
fn repair_does_not_generate_defaults_over_migrated_absolute_custom_data() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    let old_install = f.0.join("gone/apps/redis/7");
    let old_data = old_install.join("store");
    let data_bytes = b"existing migrated custom-path database";
    let data = f.write("apps/redis/7/store/dump.rdb", data_bytes);
    let conf = f.0.join("apps/redis/7/redis.conf");
    let mut sw = software("redis", "7", &old_install.display().to_string());
    sw.port = 6389;
    sw.config["port"] = json!(6389);
    sw.config["requirepass"] = json!("preserved-secret");
    sw.config["dir"] = json!(old_data.to_string_lossy().replace('\\', "/"));
    let mut list = InstalledSoftwareList { software: vec![sw] };
    f.registry(&list);
    let recorded = serde_json::to_value(&list).unwrap();
    let registry = f.0.join("config/installed.json");
    let registry_before = std::fs::read(&registry).unwrap();
    assert!(!old_data.exists());
    assert!(data.is_file());
    assert!(list.software[0].last_started_at.is_none());

    let plan = scan_at(&f.0, &list, false).unwrap();
    assert!(!conf.exists(), "scanning must not create a default config");
    let result = apply_at(&f.0, &mut list, &selected(&plan), false);

    assert!(
        !conf.exists(),
        "missing config without a backup must not be synthesized over migrated data"
    );
    assert_eq!(std::fs::read(&data).unwrap(), data_bytes);
    assert!(
        !old_data.exists(),
        "repair must not recreate the old data directory"
    );
    if result.is_err() {
        assert_eq!(serde_json::to_value(&list).unwrap(), recorded);
        assert_eq!(std::fs::read(&registry).unwrap(), registry_before);
    } else {
        assert_eq!(list.software[0].id, "original-id");
        assert_eq!(list.software[0].config["port"], 6389);
        assert_eq!(list.software[0].config["requirepass"], "preserved-secret");
    }
}

#[test]
fn repair_does_not_rebind_external_datadir_outside_known_old_installation() {
    let f = Fixture::new();
    f.binary("mysql/8", "mysqld");
    let old_install = f.0.join("gone/apps/mysql/8");
    let external_data = f.0.join("offline/apps/mysql/8/data");
    let external_path = external_data.to_string_lossy().replace('\\', "/");
    let local_data_bytes = b"different local database that must not be selected";
    let local_data = f.write("apps/mysql/8/data/important.db", local_data_bytes);
    let filename = if cfg!(windows) { "my.ini" } else { "my.cnf" };
    let content = format!("[mysqld]\nport=3307\ndatadir=\"{external_path}\"\n");
    let conf = f.write(&format!("apps/mysql/8/{filename}"), content.as_bytes());
    let mut sw = software("mysql", "8", &old_install.display().to_string());
    sw.port = 3307;
    sw.config["port"] = json!(3307);
    sw.config["datadir"] = json!(external_path);
    let mut list = InstalledSoftwareList { software: vec![sw] };
    f.registry(&list);
    assert!(!old_install.exists());
    assert!(!external_data.exists());
    assert!(local_data.is_file());

    let plan = scan_at(&f.0, &list, false).unwrap();
    let ids = selected(&plan);
    assert_eq!(ids.len(), 1, "the installation path can still be repaired");
    apply_at(&f.0, &mut list, &ids, false).unwrap();

    assert_eq!(list.software[0].install_path, "mysql/8");
    assert_eq!(list.software[0].config["datadir"], external_path);
    assert_eq!(std::fs::read(&conf).unwrap(), content.as_bytes());
    assert_eq!(std::fs::read(&local_data).unwrap(), local_data_bytes);
    assert!(!external_data.exists());
}

#[cfg(windows)]
#[test]
fn repair_refuses_config_writes_for_running_orphan_installation() {
    let _guard = super::super::PROCESS_SPAWN_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let f = Fixture::new();
    let binary = f.write("apps/redis/7/redis-server.exe", b"");
    let windows = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:/Windows"));
    std::fs::copy(windows.join("System32/ping.exe"), &binary).unwrap();
    let backup_bytes = b"port 6389\nrequirepass orphan-secret\ndir ./data\n";
    let backup = f.write(
        "apps/redis/7/backups/20260101_000000_redis.conf",
        backup_bytes,
    );
    let conf = f.0.join("apps/redis/7/redis.conf");
    let mut list = InstalledSoftwareList::default();
    f.registry(&list);
    let registry = f.0.join("config/installed.json");
    let registry_before = std::fs::read(&registry).unwrap();
    let recorded = serde_json::to_value(&list).unwrap();
    let plan = scan_at(&f.0, &list, false).unwrap();
    let ids = selected(&plan);
    assert_eq!(ids.len(), 1, "the stopped orphan must be recoverable first");

    struct RunningChild(std::process::Child);
    impl Drop for RunningChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut command = Command::new(&binary);
    command
        .args(["-t", "127.0.0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x08000000);
    // Declared after Fixture so kill/wait runs before its directory is removed, even on panic.
    let mut child = RunningChild(command.spawn().expect("start the orphan process fixture"));
    assert!(child.0.try_wait().unwrap().is_none());

    let result = apply_at(&f.0, &mut list, &ids, false);

    assert!(
        result.is_err(),
        "a newly running orphan must invalidate the repair"
    );
    assert!(
        !conf.exists(),
        "repair must not restore config while the process runs"
    );
    assert_eq!(std::fs::read(&backup).unwrap(), backup_bytes);
    assert_eq!(std::fs::read(&registry).unwrap(), registry_before);
    assert_eq!(serde_json::to_value(&list).unwrap(), recorded);
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "repair must not stop the process"
    );
}

#[test]
fn repair_rejects_registry_changes_after_plan_without_overwriting_external_edits() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    let old_install = f.0.join("gone/apps/redis/7");
    let old_data = old_install
        .join("data")
        .to_string_lossy()
        .replace('\\', "/");
    let conf_bytes = format!("port 6389\nrequirepass preserved-secret\ndir \"{old_data}\"\n");
    let conf = f.write("apps/redis/7/redis.conf", conf_bytes.as_bytes());
    let data_bytes = b"existing database";
    let data = f.write("apps/redis/7/data/dump.rdb", data_bytes);
    let mut sw = software("redis", "7", &old_install.display().to_string());
    sw.port = 6389;
    sw.config["port"] = json!(6389);
    sw.config["requirepass"] = json!("preserved-secret");
    sw.config["dir"] = json!(old_data);
    let mut list = InstalledSoftwareList { software: vec![sw] };
    f.registry(&list);
    let recorded = serde_json::to_value(&list).unwrap();
    let registry = f.0.join("config/installed.json");
    let registry_before = std::fs::read(&registry).unwrap();
    let plan = scan_at(&f.0, &list, false).unwrap();
    let ids = selected(&plan);
    assert_eq!(ids.len(), 1);
    assert_eq!(plan.registry.as_deref(), Some(registry_before.as_slice()));

    let mut external = list.clone();
    external.software[0].config["secret"] = json!("external-secret");
    let mut added = software("jdk", "21", "jdk/21");
    added.id = "external-installation-id".into();
    external.software.push(added);
    f.registry(&external);
    let external_bytes = std::fs::read(&registry).unwrap();
    assert_ne!(external_bytes, registry_before);

    let result = apply_plan_at(&f.0, &mut list, &ids, false, plan);

    assert!(
        result.is_err(),
        "registry changes after scanning must reject the plan"
    );
    assert_eq!(std::fs::read(&registry).unwrap(), external_bytes);
    assert_eq!(serde_json::to_value(&list).unwrap(), recorded);
    assert_eq!(std::fs::read(&conf).unwrap(), conf_bytes.as_bytes());
    assert_eq!(std::fs::read(&data).unwrap(), data_bytes);
}

#[test]
fn repair_reports_unproven_stale_absolute_path_without_rebinding() {
    let f = Fixture::new();
    f.binary("redis/7", "redis-server");
    let old_data = f.0.join("offline/apps/redis/7/data").display().to_string();
    let conf_bytes = format!("dir \"{old_data}\"\n");
    let conf = f.write("apps/redis/7/redis.conf", conf_bytes.as_bytes());
    let mut sw = software("redis", "7", "redis/7");
    sw.config["dir"] = json!(old_data);
    let list = InstalledSoftwareList { software: vec![sw] };
    f.registry(&list);
    let plan = scan_at(&f.0, &list, false).unwrap();
    assert!(selected(&plan).is_empty());
    assert!(plan.report.items[0]
        .problems
        .iter()
        .any(|p| p.contains("需人工检查")));
    assert_eq!(std::fs::read(conf).unwrap(), conf_bytes.as_bytes());
}
