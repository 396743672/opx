//! 隔离进程里模拟入口、旧版共享目录及清单写入失败。不执行导入的程序。
use opx_core::models::{node_app::CreateNodeAppParams, springboot::CreateAppParams};
use opx_core::services::{node_app_manager::NodeAppManager, springboot_manager::SpringBootManager};
use opx_core::utils::paths;
use serde_json::{from_value, json};
use std::{fs, path::Path, process::Command};
fn node_params(name: &str, file: &Path) -> CreateNodeAppParams {
    from_value(json!({"name":name,"entry_path":file})).unwrap()
}
fn spring_params(name: &str, file: &Path, port: u16) -> CreateAppParams {
    from_value(json!({"name":name,"jar_path":file,"jdk_installed_id":"test","jvm_opts":[],"program_args":[],"profile":"","env_vars":[],"port":port,"log_path":"","dependencies":[],"auto_start":false,"startup_order":0,"auto_restart":false,"group":"group1","jdk_type":"jdk"})).unwrap()
}
fn generate_jar(path: &Path, v: &str) {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    w.start_file("META-INF/MANIFEST.MF", zip::write::FileOptions::default())
        .unwrap();
    w.write_all(format!("Manifest-Version: 1.0\r\nImplementation-Version: {v}\r\n\r\n").as_bytes())
        .unwrap();
    w.finish().unwrap();
}
#[test]
fn isolated_app_directories_module_types_and_transactional_config() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::env::set_var("OPX_APP_ROOT", root.join("apps-test"));
    let js1 = root.join("test_a.js");
    let js2 = root.join("test_b.js");
    let esm = root.join("example.mjs");
    fs::write(&js1, b"// A").unwrap();
    fs::write(&js2, b"// B").unwrap();
    fs::write(&esm, b"export const label = 'hello';\n").unwrap();
    let nm = NodeAppManager::new();
    let n1 = nm.create(node_params("Sample", &js1)).unwrap();
    let n2 = nm.create(node_params("sample", &js2));
    let first = paths::resolve_data_path(&n1.entry_path);
    assert!(n2.is_err());
    assert_eq!(fs::read(&first).unwrap(), b"// A");
    let n3 = nm.create(node_params("module_app", &esm)).unwrap();
    let module_path = paths::resolve_data_path(&n3.entry_path);
    assert_eq!(module_path.extension().unwrap(), "mjs");
    assert_eq!(fs::read(&module_path).unwrap(), fs::read(&esm).unwrap());
    // 纯 Rust 环境没有 Node 时仍校验扩展名及文件内容。
    if let Ok(check) = Command::new("node")
        .arg("--check")
        .arg(&module_path)
        .output()
    {
        assert!(
            check.status.success(),
            "{}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
    assert!(nm
        .update(&n3.id, from_value(json!({"name":"SAMPLE"})).unwrap())
        .is_err());
    let renamed = nm
        .update(&n3.id, from_value(json!({"name":"renamed"})).unwrap())
        .unwrap();
    assert_eq!(renamed.entry_path, n3.entry_path);
    for ext in ["cjs", "ts", "js", "mjs"] {
        let src = root.join(format!("new.{ext}"));
        fs::write(&src, b"// updated").unwrap();
        let app = nm
            .update(&n3.id, from_value(json!({"entry_path":src})).unwrap())
            .unwrap();
        let changed = paths::resolve_data_path(&app.entry_path);
        assert_eq!(changed.extension().unwrap(), ext);
        assert_eq!(fs::read(changed).unwrap(), b"// updated");
    }
    assert!(nm.delete(&n3.id).unwrap());
    assert!(first.is_file());
    let list = paths::data_dir().join("node-apps.json");
    let old = fs::metadata(&list).unwrap().permissions();
    let mut locked = old.clone();
    locked.set_readonly(true);
    fs::set_permissions(&list, locked).unwrap();
    assert!(nm.delete(&n1.id).is_err());
    assert!(first.is_file() && nm.get(&n1.id).is_some());
    fs::set_permissions(&list, old).unwrap();
    let mut alias = n1.clone();
    alias.id = "legacy-alias".into();
    alias.name = "sample".into();
    fs::write(&list, serde_json::to_vec(&[&n1, &alias]).unwrap()).unwrap();
    nm.reload().unwrap();
    assert!(nm.delete(&alias.id).is_err());
    assert!(nm
        .update(&alias.id, from_value(json!({"entry_path":js2})).unwrap())
        .is_err());
    assert_eq!(fs::read(&first).unwrap(), b"// A");
    let a = root.join("first.jar");
    let b = root.join("second.jar");
    generate_jar(&a, "1.0.0");
    generate_jar(&b, "2.0.0");
    let sm = SpringBootManager::new();
    let app = sm.create_app(spring_params("Reports", &a, 18080)).unwrap();
    let second = sm.create_app(spring_params("reports", &b, 18081));
    let path = paths::resolve_data_path(&app.jar_path);
    assert!(second.is_err());
    assert_eq!(sm.snapshot_apps().len(), 1);
    assert_eq!(fs::read(&path).unwrap(), fs::read(&a).unwrap());
    let same = sm
        .update_app(&app.id, from_value(json!({"name":"Revenue"})).unwrap())
        .unwrap();
    assert_eq!(same.port, Some(18080));
    assert_eq!(same.group.as_deref(), Some("group1"));
    assert_eq!(same.jar_path, app.jar_path);
    let edit = sm
        .update_app(
            &app.id,
            from_value(json!({"group":null,"port":null})).unwrap(),
        )
        .unwrap();
    assert_eq!((edit.port, edit.group), (None, None));
    let set = sm
        .update_app(
            &app.id,
            from_value(json!({"port":18081,"group":"restored"})).unwrap(),
        )
        .unwrap();
    assert_eq!(set.port, Some(18081));
    assert_eq!(set.group.as_deref(), Some("restored"));
    let store = paths::data_dir().join("springboot/apps.json");
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
    let mut duplicate = value["applications"][0].clone();
    duplicate["id"] = json!("duplicate");
    value["applications"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    fs::write(&store, value.to_string()).unwrap();
    sm.reload().unwrap();
    assert!(sm.delete_app("duplicate").is_err());
    assert!(sm.exclusive_directory(&app.id).is_err());
    assert_eq!(fs::read(&path).unwrap(), fs::read(&a).unwrap());
    std::env::set_var("OPX_APP_ROOT", root.join("save-test"));
    let nm = NodeAppManager::new();
    fs::create_dir_all(paths::data_dir().join("node-apps.json")).unwrap();
    let save = nm.create(node_params("example", &js1));
    assert!(save.is_err());
    assert!(nm.list().is_empty() && NodeAppManager::new().list().is_empty());
    assert!(fs::read_dir(paths::data_dir().join("node-apps"))
        .unwrap()
        .next()
        .is_none());
    let sm = SpringBootManager::new();
    fs::create_dir_all(paths::data_dir().join("springboot/apps.json")).unwrap();
    assert!(sm.create_app(spring_params("Reports", &a, 18080)).is_err());
    assert!(sm.snapshot_apps().is_empty());
    assert_eq!(
        fs::read_dir(paths::data_dir().join("springboot"))
            .unwrap()
            .count(),
        1
    );
}
