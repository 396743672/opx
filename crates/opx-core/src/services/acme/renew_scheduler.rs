//! ACME 证书自动续期：每小时检查一次，距到期 <30 天则续期。

use std::sync::Arc;
use std::time::Duration;

use crate::event::EventSink;

use crate::services::software_manager::SoftwareManager;
use crate::services::website_manager::WebsiteManager;

const CHECK_INTERVAL_SECS: u64 = 3600;
const RENEW_BEFORE_DAYS: i64 = 30;
/// 续期期间用户改了证书配置：本次签发结果作废，但不算续期失败。
const RENEW_CONFLICT: &str = "续期期间站点证书配置已变更";

/// 写回续期结果失败的两类原因：
///
/// - **冲突类**（站点已删除，或证书配置在续期期间被改）：不是故障，下一轮会自然重试，
///   只记 warn、不计入 `acme_renew_failed`；
/// - **其余**（nginx 校验/reload、清单写入失败）：真失败，必须上报。
fn is_renew_conflict(error: &str, site_exists: bool) -> bool {
    !site_exists || error == RENEW_CONFLICT
}

/// 是否需要续期：缺失/不可解析 → true；已过期或距到期 < days → true。
pub fn needs_renewal(expires: Option<&str>, now: chrono::DateTime<chrono::Local>, days: i64) -> bool {
    let Some(s) = expires else { return true };
    let Ok(exp) = chrono::DateTime::parse_from_rfc3339(s) else { return true };
    exp.with_timezone(&chrono::Local) - now < chrono::Duration::days(days)
}

pub async fn run_scheduler(
    _sink: std::sync::Arc<dyn EventSink>,
    wm: Arc<WebsiteManager>,
    sm: Arc<SoftwareManager>,
    dns_accounts: Arc<crate::services::dns_account::DnsAccountManager>,
) {
    let mut tick = tokio::time::interval(Duration::from_secs(CHECK_INTERVAL_SECS));
    tick.tick().await; // 消耗初始化 tick
    loop {
        tick.tick().await;
        let settings = match crate::utils::settings::read_settings() {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(error = %e, "读取设置失败，跳过本轮 ACME 续期");
                continue;
            }
        };
        let accounts = dns_accounts.list();

        // 每轮解析一次 nginx 与证书目录，避免逐站点重算
        let Ok(nginx) = crate::utils::website::resolve_nginx(&sm.get_installed()) else {
            tracing::warn!("未找到可用的 nginx 实例，跳过本轮 ACME 续期");
            continue;
        };
        let cert_dir = std::path::PathBuf::from(&nginx.install_path).join("sites-data").join("certs");

        for site in wm.list().into_iter().filter(|s| s.ssl.acme) {
            if !needs_renewal(site.ssl.cert_expires_at.as_deref(), chrono::Local::now(), RENEW_BEFORE_DAYS) {
                continue;
            }
            // 必须显式绑定账号：未绑/账号已删都跳过并留痕，
            // 绝不退回某个「默认」账号——那会签出用户没预期的证书。
            let Some(account) = site
                .ssl
                .dns_account_id
                .as_deref()
                .and_then(|id| accounts.iter().find(|a| a.id == id))
            else {
                tracing::warn!(
                    site = %site.id,
                    bound = ?site.ssl.dns_account_id,
                    "站点未绑定有效的 DNS 账号，跳过续期"
                );
                continue;
            };
            let acme = crate::services::acme::AcmeSettings {
                account: account.clone(),
                use_staging: settings.acme_use_staging,
            };
            let Some(raw) = site.server_name.clone() else { continue };
            let domain = match crate::utils::website::sanitize_domain(&raw) {
                Ok(d) => d,
                Err(e) => {
                    tracing::warn!(site = %site.id, error = %e, "域名不合法，跳过续期");
                    continue;
                }
            };
            match crate::services::acme::issue_certificate(&domain, &acme, &cert_dir, |_, _| {}).await {
                Ok(_) => {
                    // 只合并证书字段，保留签发过程中用户对其他字段的编辑。
                    let result = wm.update_site(&nginx, &site.id, |s| {
                        if !s.ssl.acme || s.server_name != site.server_name || s.ssl.dns_account_id != site.ssl.dns_account_id {
                            return Err(RENEW_CONFLICT.into());
                        }
                        let base = format!("sites-data/certs/{}", domain);
                        s.ssl.cert_path = Some(format!("{base}.crt"));
                        s.ssl.key_path = Some(format!("{base}.key"));
                        s.ssl.cert_expires_at =
                            Some((chrono::Local::now() + chrono::Duration::days(90)).to_rfc3339());
                        Ok(())
                    });
                    match result {
                        Ok(_) => {
                            crate::oplog!("acme_renew", &format!("{} ({})", site.name, domain));
                        }
                        Err(e) if is_renew_conflict(&e, wm.get(&site.id).is_some()) => {
                            // 证书已签出但配置被改动/站点被删：不能算续期失败（否则每轮都报错），
                            // 下轮调度会按最新配置重新判断（新证书已在磁盘上，可被下次写入引用）。
                            tracing::warn!(site = %site.id, error = %e, "续期结果未写回：站点配置已变更，下轮重试");
                        }
                        Err(e) => {
                            tracing::warn!(site = %site.id, error = %e, "续期后 nginx 配置重建/reload 失败");
                            crate::oplog!("acme_renew_failed", &format!("{} ({})", site.name, domain));
                        }
                    }
                }
                // {:#} 展开 error chain，便于定位真实原因（如 Cloudflare 权限/API 报错）
                Err(e) => tracing::warn!(site = %site.id, error = %format!("{:#}", e), "ACME 自动续期失败"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> chrono::DateTime<chrono::Local> {
        chrono::Local.with_ymd_and_hms(2026, 9, 11, 0, 0, 0).unwrap()
    }

    #[test]
    fn renewal_writeback_conflict_is_not_a_failure() {
        // 站点被删 / 配置在续期期间被改 → 冲突，下轮自然重试，不记 acme_renew_failed
        assert!(is_renew_conflict(RENEW_CONFLICT, true));
        assert!(is_renew_conflict("i18n:siteNotFound", false));
        // nginx 校验/reload、清单写入失败 → 真失败，必须上报
        assert!(!is_renew_conflict("i18n:nginxReloadFailed", true));
        assert!(!is_renew_conflict("保存站点列表失败", true));
    }

    #[test]
    fn needs_renewal_rules() {
        // 缺失/不可解析 → true（无从确认，重签自愈）
        assert!(needs_renewal(None, now(), 30));
        assert!(needs_renewal(Some("not-a-date"), now(), 30));
        // 已过期 → true
        let past = (now() - chrono::Duration::days(1)).to_rfc3339();
        assert!(needs_renewal(Some(&past), now(), 30));
        // 距到期 <30 天 → true
        let soon = (now() + chrono::Duration::days(10)).to_rfc3339();
        assert!(needs_renewal(Some(&soon), now(), 30));
        // 充足 → false
        let far = (now() + chrono::Duration::days(80)).to_rfc3339();
        assert!(!needs_renewal(Some(&far), now(), 30));
    }
}
