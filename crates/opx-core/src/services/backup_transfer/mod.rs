//! 备份远程传输服务（Phase 1：本地目录 / SFTP / WebDAV）。
//!
//! 设计权威：`docs/backup-transfer/02-technical-spec.md`（架构师签发，§7 命令契约不可改）。
//! 分层：`opx-core`（本模块，零 tauri 依赖） ← 壳层 commands 薄壳。
//! 本地备份链路（`software_manager::backup`）零改动；本模块只读其产出的 zip + meta。

pub mod backend;
pub mod backends;
pub mod config;
pub mod credential;
pub mod error;
pub mod event_degrade;
pub mod integrity;
pub mod model;
pub mod path_template;
pub mod policy;
pub mod restore_enrich;
pub mod restore_service;
pub mod restore_support;
pub mod runner;
pub mod service;
pub mod state;

pub use error::TransferError;
pub use service::TransferService;

use model::Destination;

pub(crate) fn validate_keep(keep: usize) -> Result<(), TransferError> {
    if !(1..=100).contains(&keep) {
        return Err(TransferError::InvalidPolicy("keep_count: 1..=100".into()));
    }
    Ok(())
}

/// 校验远端根路径：本地目录不得位于 OPX 采集范围内或包含该范围。
/// WebDAV/SFTP 只查协议白名单与 `..`（协议专属校验在 backend 内）。
pub fn validate_remote_base(dest: &Destination) -> Result<(), TransferError> {
    if dest.remote_base.is_empty() {
        return Err(TransferError::InvalidPath("remote_base empty".into()));
    }
    match dest.kind {
        model::DestinationKind::LocalDir => {
            backends::local_dir::resolved_base(dest)?;
        }
        model::DestinationKind::Webdav => {
            if !(dest.remote_base.starts_with("https://") || dest.remote_base.starts_with("http://")) {
                return Err(TransferError::InvalidPath("webdav scheme".into()));
            }
        }
        model::DestinationKind::CloudApi => {
            // Phase 3 仅百度网盘：个人开发者应用只能操作 /apps/<应用名>/ 下
            if dest.cloud_provider.as_deref() != Some(backends::baidu::BAIDU_PROVIDER) {
                return Err(TransferError::UnknownKind(
                    format!("cloud_api provider {:?}", dest.cloud_provider),
                ));
            }
            let base = dest.remote_base.trim().trim_end_matches('/');
            let app = base.strip_prefix("/apps/").unwrap_or("");
            if app.is_empty() || base.contains("..") || base.contains('\\') {
                return Err(TransferError::InvalidPath(
                    "baidu remote_base must be under /apps/<app_name>".into(),
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// 校验路径模板串本身（保存目的地时，§3.5.4 / §8.1）：
/// 用假上下文渲染一次，未知变量 / 空模板 / 超长 / 非法字符即报错。
pub fn validate_template(template: &Option<String>) -> Result<(), TransferError> {
    let ctx = path_template::preview_context();
    let _ = path_template::render_remote_path(&ctx, template.as_deref())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::backup_transfer::model::DestinationKind;

    fn dest(base: &str, kind: DestinationKind) -> Destination {
        Destination {
            id: "d".into(), name: "n".into(), kind, enabled: true, auto_upload: false,
            installed_ids: vec![], remote_base: base.into(), path_template: None, keep_count: 5,
            credential_backend_hint: None, cloud_provider: None, created_at: "t".into(),
            updated_at: "t".into(), deleted_at: None, host: None, port: None, username: None,
            tls_mode: None, accept_invalid_certs: false,
        }
    }

    #[test]
    fn validate_remote_base_rules() {
        assert!(validate_remote_base(&dest("", DestinationKind::LocalDir)).is_err());
        assert!(validate_remote_base(&dest(&tempfile::tempdir().unwrap().path().to_string_lossy(), DestinationKind::LocalDir)).is_ok());
        assert!(validate_remote_base(&dest("../escape", DestinationKind::LocalDir)).is_err());
        assert!(validate_remote_base(&dest("ftp://x", DestinationKind::Webdav)).is_err());
        assert!(validate_remote_base(&dest("https://nas/dav", DestinationKind::Webdav)).is_ok());
    }

    #[test]
    fn validate_template_rules() {
        assert!(validate_template(&None).is_ok());
        assert!(validate_template(&Some("".into())).is_err());
        assert!(validate_template(&Some("{foo}/".into())).is_err());
        assert!(validate_template(&Some(path_template::DATE_SOFTWARE_TEMPLATE.to_string())).is_ok());
    }
}
