use super::{nginx_conf, regenerate, WebsiteManager};
use crate::models::website::{Site, WebsiteList};
use std::fs;
use crate::models::software::InstalledSoftware;
use std::io::{Cursor, Write};
use std::path::Path;

fn setup(base: &Path) -> (WebsiteManager, InstalledSoftware) {
    let wm = WebsiteManager {
        websites: Default::default(),
        store: base.join("websites.json"),
    };
    let nginx = serde_json::from_value(serde_json::json!({
        "id":"nginx", "key":"nginx", "name":"Nginx", "version":"1.0", "install_path":base,
        "install_time":"2026-01-01T00:00:00", "status":"Stopped", "port":80, "config":{},
        "is_custom":false, "auto_start_on_app_start":false, "startup_order":0,
        "source":{"Builtin":{"version":"1.0"}}
    })).unwrap();
    (wm, nginx)
}

fn package(base: &Path, site: &str, contents: &str) -> String {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer.start_file("dist/index.html", zip::write::FileOptions::default()).unwrap();
    writer.write_all(contents.as_bytes()).unwrap();
    super::stage_site_bundle(base, site, &writer.finish().unwrap().into_inner()).unwrap()
}

/// 回归（整机还原）：websites.json 被还原包替换后，reload 必须换成磁盘快照；
/// 坏文件则保留旧内存，绝不能把站点列表抹空。
#[test]
fn reload_swaps_sites_and_keeps_old_on_corrupt_store() {
    let temp = tempfile::tempdir().unwrap();
    let (wm, _) = setup(temp.path());
    let store = temp.path().join("websites.json");

    fs::write(&store, serde_json::to_string(&WebsiteList {
        websites: vec![site("s2", "restored")],
    }).unwrap()).unwrap();
    wm.reload().unwrap();
    let got = wm.list();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, "s2");

    fs::write(&store, b"not json").unwrap();
    assert!(wm.reload().is_err());
    assert_eq!(wm.list()[0].id, "s2", "reload 失败必须保留旧内存");
}

#[test]
fn similar_names_and_routes_have_independent_uploads() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (wm, nginx) = setup(base);
    let mut a = site("1", "app-a");
    a.locations.push(a.locations[0].clone());
    a.locations[0].path = "/a-b".into();
    a.locations[1].path = "/a_b".into();
    a.locations[0].root = Some(package(base, "1", "first"));
    a.locations[1].root = Some(package(base, "1", "second"));
    let a = wm.save_site(&nginx, a).unwrap();
    let mut b = site("2", "app_a");
    b.locations[0].path = "/a-b".into();
    b.locations[0].root = Some(package(base, "2", "third"));
    let b = wm.save_site(&nginx, b).unwrap();
    let file = |s: &Site, i: usize| base.join(s.locations[i].root.as_ref().unwrap()).join("index.html");
    assert_eq!(fs::read_to_string(file(&a, 0)).unwrap(), "first");
    assert_eq!(fs::read_to_string(file(&a, 1)).unwrap(), "second");
    assert_eq!(fs::read_to_string(file(&b, 0)).unwrap(), "third");
    wm.delete_site(&nginx, &a.id).unwrap();
    assert!(!file(&a, 0).exists());
    assert_eq!(fs::read_to_string(file(&b, 0)).unwrap(), "third");
}

#[test]
fn deletion_preserves_legacy_shared_and_certificate_directories() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (wm, nginx) = setup(base);
    let cert = base.join("sites-data/certs");
    fs::create_dir_all(cert.join("root")).unwrap();
    fs::write(cert.join("example.crt"), "sample").unwrap();
    let mut a = site("1", "certs");
    a.locations[0].root = Some("sites-data/certs/root".into());
    wm.save_site(&nginx, a).unwrap();
    wm.delete_site(&nginx, "1").unwrap();
    assert!(cert.join("root").is_dir());
    assert!(cert.join("example.crt").is_file());
}

#[test]
fn corrupt_second_upload_preserves_first_site_and_both_staged_files_for_retry() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (wm, nginx) = setup(base);
    let mut s = site("1", "sample");
    s.locations[0].root = Some(package(base, "1", "first"));
    let mut s = wm.save_site(&nginx, s).unwrap();
    let prev = base.join(s.locations[0].root.as_deref().unwrap());
    let first = package(base, "1", "updated");
    let bad = super::stage_site_bundle(base, "1", b"invalid").unwrap();
    s.locations[0].root = Some(first.clone());
    s.locations.push(s.locations[0].clone());
    s.locations[1].path = "/next".into();
    s.locations[1].root = Some(bad.clone());
    let persisted = fs::read(&wm.store).unwrap();
    assert!(wm.save_site(&nginx, s.clone()).is_err());
    assert_eq!(fs::read(&wm.store).unwrap(), persisted);
    assert_eq!(fs::read_to_string(prev.join("index.html")).unwrap(), "first");
    assert_eq!(base.join("sites-data/.pending").read_dir().unwrap().count(), 2);
    assert_eq!(prev.parent().unwrap().read_dir().unwrap().count(), 1);
    s.locations.pop();
    let saved = wm.save_site(&nginx, s.clone()).unwrap();
    assert!(!prev.exists());
    assert!(wm.save_site(&nginx, s).is_err(), "已消费的暂存文件不得写入站点");
    wm.save_site(&nginx, saved).unwrap();
    assert!(!fs::read_to_string(&wm.store).unwrap().contains("_pending_"));
}

#[test]
fn stale_site_form_cannot_remove_new_release() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (wm, nginx) = setup(base);
    let mut first = site("id", "first");
    first.locations[0].root = Some(package(base, "id", "first"));
    let mut stale = wm.save_site(&nginx, first).unwrap();
    let old = base.join(stale.locations[0].root.as_ref().unwrap());
    let mut replacement = stale.clone();
    replacement.locations[0].root = Some(package(base, "id", "second"));
    let saved = wm.save_site(&nginx, replacement).unwrap();
    let live = base.join(saved.locations[0].root.as_ref().unwrap());
    assert!(!old.exists());
    let store = fs::read(&wm.store).unwrap();
    stale.name = "renamed".into();
    let result = wm.save_site(&nginx, stale);
    assert!(live.join("index.html").exists(), "旧表单误删了新版本");
    assert!(result.is_err());
    assert_eq!(fs::read(&wm.store).unwrap(), store);
    assert_eq!(wm.get("id").unwrap().locations[0].root, saved.locations[0].root);
    wm.save_site(&nginx, saved).unwrap();
}

#[test]
fn stale_site_form_rejected_even_if_shared_or_legacy_directory_remains() {
    for legacy in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        let (wm, nginx) = setup(base);
        let mut first = site("id", "first");
        first.locations[0].root = Some(if legacy {
            fs::create_dir_all(base.join("sites-data/first/root")).unwrap();
            fs::write(base.join("sites-data/first/root/index.html"), "first").unwrap();
            "sites-data/first/root".into()
        } else {
            package(base, "id", "first")
        });
        let stale = wm.save_site(&nginx, first).unwrap();
        let old = base.join(stale.locations[0].root.as_ref().unwrap());
        let mut shared = site("two", "shared");
        shared.locations[0].source = Some(crate::models::website::StaticSource::Dir);
        shared.locations[0].root = stale.locations[0].root.clone();
        wm.save_site(&nginx, shared).unwrap();
        let mut replacement = stale.clone();
        replacement.locations[0].root = Some(package(base, "id", "second"));
        let saved = wm.save_site(&nginx, replacement).unwrap();
        let live = base.join(saved.locations[0].root.as_ref().unwrap());
        assert!(wm.save_site(&nginx, stale).is_err());
        assert_eq!(fs::read_to_string(old.join("index.html")).unwrap(), "first");
        assert_eq!(fs::read_to_string(live.join("index.html")).unwrap(), "second");
    }
}

#[test]
fn shared_route_does_not_authorize_stale_package_after_rename() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (wm, nginx) = setup(base);
    let mut first = site("id", "first");
    first.locations[0].root = Some(package(base, "id", "first"));
    let mut first = wm.save_site(&nginx, first).unwrap();
    first.locations[0].path = "/renamed".into();
    let mut shared = first.locations[0].clone();
    shared.path = "/shared".into();
    shared.source = Some(crate::models::website::StaticSource::Dir);
    first.locations.push(shared);
    let stale = wm.save_site(&nginx, first).unwrap();
    let mut replacement = stale.clone();
    replacement.locations[0].root = Some(package(base, "id", "second"));
    let saved = wm.save_site(&nginx, replacement).unwrap();
    assert!(wm.save_site(&nginx, stale).is_err());
    for (loc, expected) in saved.locations.iter().zip(["second", "first"]) {
        let file = base.join(loc.root.as_ref().unwrap()).join("index.html");
        assert_eq!(fs::read_to_string(file).unwrap(), expected);
    }
}

#[test]
fn failed_enable_or_reload_restores_all_config_files_and_store() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (wm, nginx) = setup(base);
    let s = site("id", "site");
    wm.save_site(&nginx, s.clone()).unwrap();
    let old = WebsiteList { websites: wm.list() };
    let mut next = old.clone();
    next.websites[0].enabled = true;
    let main = base.join("conf/nginx.conf");
    let foreign = base.join("conf/sites/manual.conf");
    fs::write(&main, "http {}").unwrap();
    fs::write(&foreign, "# custom").unwrap();
    let active = base.join("conf/sites").join(nginx_conf::site_conf_filename(&s));
    let disabled = active.with_extension("conf.disabled");
    let before = fs::read(&disabled).unwrap();
    let persisted = fs::read(&wm.store).unwrap();
    for fail_at in ["-t", "-s"] {
        let result = regenerate::commit_with(base, &old, &next, &wm.store, None, |args, error| {
            assert!(active.exists());
            assert!(!disabled.exists());
            if args[0] == fail_at { Err(error.to_owned()) } else { Ok(()) }
        });
        assert!(result.is_err());
        assert!(!active.exists());
        assert_eq!(fs::read(&disabled).unwrap(), before);
        assert_eq!(fs::read(&wm.store).unwrap(), persisted);
        assert_eq!(fs::read_to_string(&main).unwrap(), "http {}");
        assert_eq!(fs::read_to_string(&foreign).unwrap(), "# custom");
    }
}

#[test]
fn failed_persist_keeps_previous_state_and_manual_source() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (mut wm, nginx) = setup(base);
    let s = wm.save_site(&nginx, site("one", "one")).unwrap();
    wm.set_source(&nginx, &s.id, Some("# manual")).unwrap();
    wm.store = base.join("missing/websites.json");
    assert!(wm.update_site(&nginx, &s.id, |s| { s.enabled = true; Ok(()) }).is_err());
    assert!(!wm.get(&s.id).unwrap().enabled);
    assert!(wm.set_source(&nginx, &s.id, None).is_err());
    assert!(wm.get(&s.id).unwrap().custom_conf);
    let disabled = base.join("conf/sites").join(format!("{}.disabled", nginx_conf::site_conf_filename(&s)));
    assert_eq!(fs::read_to_string(disabled).unwrap(), "# manual");
}

fn site(id: &str, name: &str) -> Site {
    serde_json::from_value(serde_json::json!({
        "id":id, "name":name, "listen":8080, "enabled":false,
        "locations":[{"kind":"Static", "path":"/", "source":"Upload"}]
    })).unwrap()
}

/// 回归（M-1）：手写模式站点首次保存时 `.conf` 与 `.conf.disabled` 都不存在，
/// 不能因为读不到「另一份」文件就报错阻断保存。
#[test]
fn new_custom_conf_site_saves_without_any_existing_file() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (wm, nginx) = setup(base);
    let mut s = site("hand", "handwritten");
    s.custom_conf = true;
    s.enabled = true;
    let saved = wm.save_site(&nginx, s).unwrap();
    assert!(saved.custom_conf);
    let conf = base.join("conf/sites").join(nginx_conf::site_conf_filename(&saved));
    assert!(conf.is_file(), "首次保存应落一份可用配置");
    assert!(!fs::read_to_string(&conf).unwrap().is_empty());

    // 已经存在的手写配置不得被表单生成内容覆盖
    fs::write(&conf, "server { listen 80; }").unwrap();
    wm.save_site(&nginx, saved).unwrap();
    assert_eq!(fs::read_to_string(&conf).unwrap(), "server { listen 80; }");
}

/// 回归（H-3）：取消编辑/保存失败留下的暂存包按保留期回收，仍可能被编辑窗口使用的包不动。
#[test]
fn abandoned_pending_uploads_expire_and_fresh_ones_survive() {
    use super::bundles::{gc_pending, PENDING_MAX_AGE, PENDING_MAX_BYTES};
    use std::time::{Duration, SystemTime};

    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let pending = base.join("sites-data/.pending");
    let first = package(base, "1", "first");
    let second = package(base, "1", "second");
    let name = |r: &str| r.rsplit('/').next().unwrap().to_string();
    let keep = name(&second);
    let now = SystemTime::now();

    // 保留期内：两个都还在（可能还有编辑窗口正在使用）
    gc_pending(&pending, Some(&keep), now, PENDING_MAX_AGE, PENDING_MAX_BYTES);
    assert_eq!(fs::read_dir(&pending).unwrap().count(), 2);

    // 超过保留期：除本次保留的那个外全部回收
    let later = now + PENDING_MAX_AGE + Duration::from_secs(60);
    gc_pending(&pending, Some(&keep), later, PENDING_MAX_AGE, PENDING_MAX_BYTES);
    let left: Vec<String> = fs::read_dir(&pending)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, vec![keep.clone()]);
    assert!(!pending.join(name(&first)).exists());

    // 容量超限：只淘汰「已经静置」的最旧包，刚上传的那份必须留住
    let third = package(base, "1", "third");
    let fresh = name(&third);
    let kept_path = pending.join(&keep);
    let old = now - Duration::from_secs(3 * 60 * 60);
    let handle = fs::OpenOptions::new().write(true).open(&kept_path).unwrap();
    handle
        .set_times(fs::FileTimes::new().set_modified(old))
        .unwrap();
    drop(handle);
    let one_file = fs::metadata(pending.join(&fresh)).unwrap().len();
    // 3 小时前的包已静置超过 PENDING_MIN_AGE(1h)，会参与容量淘汰；刚上传的那份不会
    gc_pending(&pending, Some(&fresh), now, PENDING_MAX_AGE, one_file);
    assert!(!kept_path.exists(), "静置超过阈值的最旧包应被容量淘汰");
    assert!(pending.join(&fresh).exists(), "刚上传的包不得被淘汰");
}

/// 回归（F-6）：全是刚上传（<1h，软上限一趟全跳过）的包时，硬上限趟仍须把总量压到
/// `max_bytes` 以内，且不删本次 `keep` 的包。
#[test]
fn fresh_pending_uploads_still_capped_by_hard_limit() {
    use super::bundles::{gc_pending, PENDING_MAX_AGE};
    use std::time::{Duration, SystemTime};

    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let pending = base.join("sites-data/.pending");
    let first = package(base, "1", "first-package");
    let second = package(base, "1", "second-package");
    let third = package(base, "1", "third-package");
    let name = |r: &str| r.rsplit('/').next().unwrap().to_string();
    let (n1, n2, n3) = (name(&first), name(&second), name(&third));
    let size = fs::metadata(pending.join(&n1)).unwrap().len();
    let now = SystemTime::now();
    // 三个包都在 PENDING_MIN_AGE 内（10 分钟 / 5 分钟 / 刚刚），但 mtime 有先后
    for (file, age_secs) in [(&n1, 600u64), (&n2, 300), (&n3, 0)] {
        let handle = fs::OpenOptions::new()
            .write(true)
            .open(pending.join(file))
            .unwrap();
        handle
            .set_times(
                fs::FileTimes::new().set_modified(now - Duration::from_secs(age_secs)),
            )
            .unwrap();
    }
    let total: u64 = [&n1, &n2, &n3]
        .iter()
        .map(|n| fs::metadata(pending.join(n)).unwrap().len())
        .sum();

    // 上限设为「去掉最旧的一个就够」：软上限趟全部跳过（都是新包），硬上限趟删掉最旧的那个
    let max_bytes = total - size;
    gc_pending(&pending, Some(&n3), now, PENDING_MAX_AGE, max_bytes);

    assert!(
        !pending.join(&n1).exists(),
        "硬上限趟应淘汰最旧的新包，否则暂存区会被刚上传的包打满"
    );
    assert!(pending.join(&n2).exists(), "总量已 ≤ 上限，不应继续淘汰");
    assert!(pending.join(&n3).exists(), "本次 keep 的包不得被淘汰");
    let left: u64 = fs::read_dir(&pending)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum();
    assert!(left <= max_bytes, "总量应压回上限内，实际 {left} > {max_bytes}");
}

/// 回归（A1）：第一趟（保留期）删除失败的文件必须
/// ①照常计入总量（否则容量淘汰失去依据、硬上限形同虚设）；
/// ②本轮后续趟次不重复尝试删除（避免同一文件反复重试、反复 warn）；
/// ③`keep` 永不删。
#[test]
fn expired_pending_that_fails_to_delete_still_counts_and_is_not_retried() {
    use super::bundles::{gc_pending_with, PENDING_MAX_AGE};
    use std::time::{Duration, SystemTime};

    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let pending = base.join("sites-data/.pending");
    fs::create_dir_all(&pending).unwrap();
    // 直接写文件（不经 stage_site_bundle）：大小可控，便于把 max_bytes 卡在临界值上。
    let write = |name: &str, len: usize| fs::write(pending.join(name), vec![b'x'; len]).unwrap();
    write("expired.zip", 3000);
    write("aged.zip", 1000);
    write("keep.zip", 500);
    let now = SystemTime::now();
    // expired 超保留期(24h) → 第一趟候选；aged 静置 3h（> PENDING_MIN_AGE 1h）→ 容量趟候选
    for (name, age_secs) in [("expired.zip", 25 * 3600u64), ("aged.zip", 3 * 3600)] {
        let handle = fs::OpenOptions::new().write(true).open(pending.join(name)).unwrap();
        handle
            .set_times(fs::FileTimes::new().set_modified(now - Duration::from_secs(age_secs)))
            .unwrap();
    }

    // 记录每次删除尝试：(文件名, 趟次原因)
    let mut calls: Vec<(String, String)> = Vec::new();
    // 上限 = expired(3000) + keep(500)：只有把「第一趟删不掉的 expired」也计入总量(4500)
    // 才会触发容量趟去淘汰 aged(1000)；漏计则总量 1500 ≤ 3500 直接返回、aged 不会被删。
    gc_pending_with(&pending, Some("keep.zip"), now, PENDING_MAX_AGE, 3500, |path, reason| {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        calls.push((name.clone(), reason.to_owned()));
        if name == "expired.zip" {
            false // 模拟删除失败（如文件仍被外部进程占用）
        } else {
            fs::remove_file(path).is_ok()
        }
    });

    // ① 第一趟删不掉的文件仍计入总量：容量趟因此淘汰了 aged
    assert!(
        calls.iter().any(|(n, r)| n.as_str() == "aged.zip" && r.contains("容量")),
        "删不掉的包必须计入总量，否则 aged 不会被容量趟淘汰: {calls:?}"
    );
    assert!(!pending.join("aged.zip").exists(), "总量已超上限，aged 应被容量趟淘汰");
    // ② 同一文件本轮不重复尝试
    let attempts: Vec<&(String, String)> =
        calls.iter().filter(|(n, _)| n.as_str() == "expired.zip").collect();
    assert_eq!(attempts.len(), 1, "第一趟失败的文件不应在本轮后续趟次重复尝试: {calls:?}");
    assert!(attempts[0].1.contains("保留期"), "唯一一次尝试应来自保留期趟: {calls:?}");
    assert!(pending.join("expired.zip").exists(), "删除失败的文件应仍在磁盘上");
    // ③ keep 永不被删
    assert!(!calls.iter().any(|(n, _)| n.as_str() == "keep.zip"), "keep 不得被尝试删除: {calls:?}");
    assert!(pending.join("keep.zip").exists(), "keep 的文件必须保留");
}

#[test]
fn disabled_proxy_has_real_config_before_first_enable() {
    let d = tempfile::tempdir().unwrap();
    let mut s = site("proxy", "proxy");
    s.locations = serde_json::from_str(r#"[{"kind":"Proxy","path":"/api","target":"http://127.0.0.1:3000"}]"#).unwrap();
    regenerate::sync_site_files(d.path(), std::slice::from_ref(&s)).unwrap();
    let disabled = d.path().join(format!("{}.disabled", nginx_conf::site_conf_filename(&s)));
    assert_eq!(fs::read_to_string(&disabled).unwrap(), nginx_conf::generate_server_block(&s));
    s.enabled = true;
    regenerate::sync_site_files(d.path(), std::slice::from_ref(&s)).unwrap();
    assert!(!disabled.exists());
    let active = d.path().join(nginx_conf::site_conf_filename(&s));
    assert!(fs::read_to_string(active).unwrap().contains("proxy_pass http://127.0.0.1:3000;"));
}
