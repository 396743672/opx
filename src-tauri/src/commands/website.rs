use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::State;

use opx_http::AppContext;
use opx_core::models::website::Site;
use crate::services::software_manager::SoftwareManager;
use opx_core::services::website_manager::{nginx_conf, stage_site_bundle, WebsiteManager};
use opx_core::{audited, audited_async};

/// 解析目标 nginx（软件管理里已安装的第一个 nginx 实例）
/// ponytail: 单 nginx 假设；多实例选择留待后续（Site 加 nginx_id）
///
/// 实现已下沉到 `opx_core::utils::website::resolve_nginx`。core 版收
/// `&[InstalledSoftware]` 切片而非 `&SoftwareManager`（只用 `key` 与
/// `install_path` 两字段），从而与 `SoftwareManager` 解耦 —— 它现在还在壳层，
/// 但不必等它搬进 core，`acme` 就能引用本函数。
///
/// 本薄封装维持原签名，`regenerate` 与 `acme` 续期的调用点零改动。
pub fn resolve_nginx(
    sm: &SoftwareManager,
) -> Result<opx_core::models::software::InstalledSoftware, String> {
    opx_core::utils::website::resolve_nginx(&sm.get_installed())
}

/// 站点需要对外放行的端口：`listen`，以及启用 SSL 时的 443。
///
/// 未启用的站点不生成 conf、nginx 不会监听，故不放行 —— 与端口页的展示口径一致。
fn site_ports(site: &Site) -> Vec<u16> {
    if !site.enabled {
        return Vec::new();
    }
    let mut ports = vec![site.listen];
    if site.ssl.enabled && site.listen != 443 {
        ports.push(443);
    }
    ports
}

/// 放行端口（失败只记日志，绝不影响站点保存/启用的结果）。
fn allow_ports_quietly(ports: &[u16], what: &str) {
    if ports.is_empty() {
        return;
    }
    let (allowed, errors) = opx_core::services::firewall::allow_tcp(ports);
    if !allowed.is_empty() {
        tracing::info!(?allowed, what, "已放行端口");
    }
    for e in errors {
        tracing::warn!(what, error = %e, "端口放行失败（不影响操作）");
    }
}

#[tauri::command]
pub fn list_websites(wm: State<'_, Arc<WebsiteManager>>) -> Vec<Site> {
    wm.list()
}

#[tauri::command]
pub fn save_website(
    sm: State<'_, Arc<SoftwareManager>>,
    wm: State<'_, Arc<WebsiteManager>>,
    site: Site,
) -> Result<Site, String> {
    let target = format!("{} ({})", site.name, site.id);
    audited!("website_save", target, "", {
        let saved = wm.save_site(&resolve_nginx(&sm)?, site)?;
        allow_ports_quietly(&site_ports(&saved), "site");
        Ok(saved)
    })
}

#[tauri::command]
pub fn delete_website(
    sm: State<'_, Arc<SoftwareManager>>,
    wm: State<'_, Arc<WebsiteManager>>,
    id: String,
) -> Result<(), String> {
    let site = wm.get(&id);
    let target = site
        .as_ref()
        .map(|s| s.name.clone())
        .unwrap_or_else(|| id.clone());
    audited!("website_delete", target, "", {
        wm.delete_site(&resolve_nginx(&sm)?, &id)
    })
}

#[tauri::command]
pub fn set_website_enabled(
    sm: State<'_, Arc<SoftwareManager>>,
    wm: State<'_, Arc<WebsiteManager>>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    let name = wm.get(&id).map(|s| s.name).unwrap_or_default();
    let action = if enabled { "enable" } else { "disable" };
    let target = format!("{} ({})", name, action);
    audited!("website_toggle", target, "", {
        wm.update_site(&resolve_nginx(&sm)?, &id, |s| {
            s.enabled = enabled;
            Ok(())
        })?;
        // 启用时放行该站点的端口（关闭时**不撤销**：同一端口可能还被其它站点
        // 或用户自建服务使用，撤销会造成别人断服；需要精确收回请到端口页操作）
        if enabled {
            if let Some(site) = wm.get(&id) {
                allow_ports_quietly(&site_ports(&site), "site");
            }
        }
        Ok(())
    })
}

/// 静态包单包上限（桌面端读文件前与 Web 端解码后同一口径）。
const MAX_SITE_BUNDLE_BYTES: u64 = 200 * 1024 * 1024;

/// 上传静态包（桌面端）：把本机 zip 暂存到 `<nginx>/sites-data/.pending/`，
/// 返回标记路径供保存站点时解压。
///
/// 读入内存前先按元数据拦上限：Web 入口早已有 200 MB 上限，桌面端此前直接
/// `fs::read` 整个文件，选到一个超大 zip 会把进程内存打满。
#[tauri::command]
pub fn upload_site_bundle(
    sm: State<'_, Arc<SoftwareManager>>,
    id: String,
    loc_path: String,
    zip_path: String,
) -> Result<String, String> {
    let nginx = resolve_nginx(&sm)?;
    // 前端 translateError 只替换 `i18n:<key>` 片段、保留后面的细节，故译文写在语言包里、
    // 系统错误细节用 `: {e}` 拼在后面。
    let size = std::fs::metadata(&zip_path)
        .map_err(|e| format!("i18n:siteZipReadFailed: {e}"))?
        .len();
    if size > MAX_SITE_BUNDLE_BYTES {
        return Err(format!(
            "i18n:siteBundleTooLarge: {} MB",
            MAX_SITE_BUNDLE_BYTES / 1024 / 1024
        ));
    }
    let bytes = std::fs::read(&zip_path).map_err(|e| format!("i18n:siteZipReadFailed: {e}"))?;
    let _ = loc_path; // 保留旧版 IPC 参数。暂存包按上传分配唯一标识。
    stage_site_bundle(Path::new(&nginx.install_path), &id, &bytes)
}

/// 上传静态包（Web 端）：浏览器把文件读成 base64 传过来，落点与桌面端完全一致。
///
/// 为什么需要单独一条：`upload_site_bundle` 收的是**本机路径**，浏览器给不出路径，
/// 于是 Web 模式下「上传 zip」按钮点了没反应（按钮被 `isDesktop` 隐藏）。
/// 这里只负责「字节 → 暂存文件 → 同一个 `_pending_/` 标记」，后续解压/换 root/
/// 静态包由核心的 save_site 统一解压并在提交之后清理。
#[tauri::command]
pub fn upload_site_bundle_data(
    sm: State<'_, Arc<SoftwareManager>>,
    id: String,
    loc_path: String,
    file_name: String,
    data_base64: String,
) -> Result<String, String> {
    use base64::Engine as _;

    if !file_name.to_ascii_lowercase().ends_with(".zip") {
        return Err("i18n:siteBundleZipOnly".to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|e| format!("i18n:siteBundleDecodeFailed: {e}"))?;
    // 与 JAR 上传同一量级上限（前端一次读入内存，再大没有意义）
    if bytes.len() as u64 > MAX_SITE_BUNDLE_BYTES {
        return Err(format!(
            "i18n:siteBundleTooLarge: {} MB",
            MAX_SITE_BUNDLE_BYTES / 1024 / 1024
        ));
    }
    let nginx = resolve_nginx(&sm)?;
    let _ = loc_path;
    stage_site_bundle(Path::new(&nginx.install_path), &id, &bytes)
}

/// 读取已有配置，历史站点没有文件时从已保存的完整表单生成。
#[tauri::command]
pub fn get_site_conf(
    manager: State<'_, Arc<SoftwareManager>>,
    website_manager: State<'_, Arc<WebsiteManager>>,
    id: String,
) -> Result<String, String> {
    let nginx = resolve_nginx(&manager)?;

    let site = website_manager.get(&id);

    // 站点已落库且配置文件已存在 → 读取实际内容（含停用态 .conf.disabled）
    if let Some(s) = &site {
        let sites_dir = PathBuf::from(&nginx.install_path)
            .join("conf")
            .join("sites");
        let fname = nginx_conf::site_conf_filename(s);
        for candidate in [
            sites_dir.join(&fname),
            sites_dir.join(format!("{}.disabled", fname)),
        ] {
            if candidate.exists() {
                return std::fs::read_to_string(&candidate).map_err(|e| e.to_string());
            }
        }
        return Ok(nginx_conf::generate_server_block(s));
    }
    Err("i18n:siteNotSaved".into())
}

/// 写入站点 nginx 配置文件，保存后自动 reload
#[tauri::command]
pub fn set_site_conf(
    manager: State<'_, Arc<SoftwareManager>>,
    website_manager: State<'_, Arc<WebsiteManager>>,
    id: String,
    content: String,
) -> Result<(), String> {
    let nginx = resolve_nginx(&manager)?;
    website_manager.set_source(&nginx, &id, Some(&content))
}

/// 解除手写模式：清除 custom_conf 标记、删除该站点手写 conf，再由表单重新生成并 reload
#[tauri::command]
pub fn unlock_site_conf(
    sm: State<'_, Arc<SoftwareManager>>,
    wm: State<'_, Arc<WebsiteManager>>,
    id: String,
) -> Result<(), String> {
    wm.set_source(&resolve_nginx(&sm)?, &id, None)
}

/// 生成自签 HTTPS 证书（纯 Rust rcgen，规避 Windows nginx 包无 openssl CLI）
/// 写入 <nginx>/sites-data/certs/<domain>.crt / .key，返回相对路径供 ssl 配置使用
#[tauri::command]
pub fn generate_self_signed_cert(
    sm: State<'_, Arc<SoftwareManager>>,
    domain: String,
) -> Result<(String, String), String> {
    let d = domain.trim().to_string();
    if d.is_empty() || d.contains('/') || d.contains('\\') || d.contains(char::is_whitespace) {
        tracing::warn!(domain = %domain, "自签证书：域名不合法");
        return Err("i18n:certDomainInvalid".to_string());
    }

    let nginx = resolve_nginx(&sm)?;
    let certs_dir = PathBuf::from(&nginx.install_path)
        .join("sites-data")
        .join("certs");
    std::fs::create_dir_all(&certs_dir).map_err(|e| format!("i18n:certDirCreateFailed: {e}"))?;

    // rcgen 生成自签 X.509：SAN=domain，CN=domain
    let mut params = rcgen::CertificateParams::new(vec![d.clone()])
        .map_err(|e| format!("i18n:certParamsInvalid: {e}"))?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, &d);
    let key_pair = rcgen::KeyPair::generate().map_err(|e| format!("i18n:certKeyGenerateFailed: {e}"))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|e| format!("i18n:certGenerateFailed: {e}"))?;

    let file_base = sanitize_cert_name(&d);
    let rel = |ext: &str| format!("sites-data/certs/{file_base}.{ext}");
    std::fs::write(certs_dir.join(format!("{file_base}.crt")), cert.pem())
        .map_err(|e| format!("i18n:certWriteFailed: {e}"))?;
    std::fs::write(
        certs_dir.join(format!("{file_base}.key")),
        key_pair.serialize_pem(),
    )
    .map_err(|e| format!("i18n:certKeyWriteFailed: {e}"))?;

    Ok((rel("crt"), rel("key")))
}

/// 为站点申请/重新申请 Let's Encrypt 证书（DNS-01）。
#[tauri::command]
pub async fn issue_site_certificate(
    ctx: State<'_, AppContext>,
    wm: State<'_, Arc<WebsiteManager>>,
    sm: State<'_, Arc<SoftwareManager>>,
    dns_accounts: State<'_, Arc<crate::services::dns_account::DnsAccountManager>>,
    site_id: String,
) -> Result<(), String> {
    let site = wm
        .get(&site_id)
        .ok_or_else(|| format!("i18n:siteNotFound: {}", site_id))?;
    let raw = site
        .server_name
        .clone()
        .ok_or_else(|| "i18n:siteServerNameRequired".to_string())?;
    let domain = sanitize_domain(&raw)?;
    let target = format!("{} ({})", site.name, domain);

    audited_async!("acme_issue", target, "", {
        let accounts = dns_accounts.list();
        let account = site
            .ssl
            .dns_account_id
            .as_deref()
            .and_then(|id| accounts.iter().find(|a| a.id == id))
            .cloned()
            .ok_or_else(|| "i18n:siteDnsAccountRequired".to_string())?;
        let acme_settings = crate::services::acme::AcmeSettings {
            account,
            use_staging: crate::commands::config::read_settings()?.acme_use_staging,
        };

        let nginx = resolve_nginx(&sm)?;
        let cert_dir = PathBuf::from(&nginx.install_path)
            .join("sites-data")
            .join("certs");

        // 批次 4.1：进度事件改走 ctx.sink（AppContext 统一事件出口）。
        // 桌面装配下 sink 即 TauriEventSink，emit 行为与原先直接 app.emit 一致
        // （投递失败静默忽略），事件名/负载形状不变，前端无感。
        let sink_for_progress = ctx.sink.clone();
        let domain_for_progress = domain.clone();
        let on_progress = move |phase: &str, msg: &str| {
            sink_for_progress.emit(
                "acme-progress",
                serde_json::json!({ "domain": domain_for_progress, "phase": phase, "message": msg }),
            );
        };

        crate::services::acme::issue_certificate(&domain, &acme_settings, &cert_dir, on_progress)
            .await
            // {:#} 展开 anyhow 的 error chain，否则前端只看到最外层 context
            // （如「创建 DNS 挑战记录失败」）而看不到真实原因（如 Cloudflare 权限不足）
            .map_err(|e| format!("{:#}", e))?;

        wm.update_site(&nginx, &site_id, |updated| {
            if updated.server_name != site.server_name || updated.ssl.dns_account_id != site.ssl.dns_account_id {
                return Err("i18n:siteCertIssueConfigChanged".into());
            }
            updated.ssl.enabled = true;
            updated.ssl.acme = true;
            let base = format!("sites-data/certs/{}", domain);
            updated.ssl.cert_path = Some(format!("{base}.crt"));
            updated.ssl.key_path = Some(format!("{base}.key"));
            updated.ssl.cert_expires_at =
                Some((chrono::Local::now() + chrono::Duration::days(90)).to_rfc3339());
            Ok(())
        })
    })
}

/// 返回所有站点的 (站点 id, 站点名, 绑定的账号 id)，供账号删除前的引用检查。
#[tauri::command]
pub fn list_account_refs(wm: State<'_, Arc<WebsiteManager>>) -> Vec<(String, String, String)> {
    wm.list()
        .into_iter()
        .filter_map(|s| {
            s.ssl
                .dns_account_id
                .map(|aid| (s.id.clone(), s.name.clone(), aid))
        })
        .collect()
}

fn sanitize_cert_name(s: &str) -> String {
    let c: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if c.is_empty() {
        "cert".to_string()
    } else {
        c
    }
}

/// 校验并规范化域名：去空白；空、含空白或路径分隔符则拒绝。
///
/// 实现已下沉到 `opx_core::utils::website::sanitize_domain`（纯字符串逻辑）。
/// 注意 crate 边界使下沉的实现 **不携带本文件的测试模块**，故测试随之迁到 core 侧。
pub use opx_core::utils::website::sanitize_domain;
