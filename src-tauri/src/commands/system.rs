use opx_core::models::system::SystemInfo;

/// 采样一次含 WMI/PDH/DXGI 同步调用（本机实测 p50 781ms、冷启动 2946ms）。
/// Tauri 同步命令跑在 UI 主线程，必须移到 blocking 线程池；invoke 的调用方式不变。
async fn on_blocking_pool<T>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String>
where
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|err| format!("system sampler task failed: {err}"))
}

#[tauri::command]
pub async fn system_info() -> Result<SystemInfo, String> {
    on_blocking_pool(opx_core::services::system_monitor::info::sample_system).await
}

/// 最近一次应用启动编排报告（无记录返回 null，前端展示空态）
#[tauri::command]
pub fn get_last_startup_report() -> Option<opx_core::models::startup::StartupReport> {
    opx_core::services::startup_bootstrap::last_report()
}

/// 当前应用版本（读 tauri.conf.json 的 version，供「关于」页展示）
#[tauri::command]
pub fn app_version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

/// 本机网卡地址候选（设置页「对外访问地址」下拉 + 服务配置的 bind 快捷选项）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct LocalAddressView {
    pub address: String,
    pub interface: String,
    pub loopback: bool,
    pub ipv6: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LocalAddressList {
    pub addresses: Vec<LocalAddressView>,
    /// 系统配置里显式选定的地址（空 = 自动）
    pub configured: String,
    /// 实际生效值：显式配置优先，否则本机首选非回环地址
    pub effective: String,
}

/// 列出本机地址，供配置界面让用户在多网卡之间指定「对外访问地址」。
///
/// 多网卡机器（Docker / VPN / 双网卡）光靠文本输入很容易绑错地址，
/// 绑到不存在的地址服务根本起不来，所以候选列表由后端探测、前端只做展示。
#[tauri::command]
pub fn list_local_addresses() -> LocalAddressList {
    use opx_core::services::software_manager::netutils;
    let configured = opx_core::utils::settings::read_settings()
        .map(|s| s.service_bind_address.trim().to_string())
        .unwrap_or_default();
    LocalAddressList {
        addresses: netutils::local_addresses()
            .into_iter()
            .map(|a| LocalAddressView {
                address: a.address,
                interface: a.interface,
                loopback: a.loopback,
                ipv6: a.ipv6,
            })
            .collect(),
        effective: netutils::default_service_bind(),
        configured,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// 回归：命令的重活必须离开调用线程（Tauri 同步命令会占用 UI 主线程）。
    #[tokio::test]
    async fn blocking_work_does_not_run_on_calling_thread() {
        let caller = std::thread::current().id();
        let worker = on_blocking_pool(move || std::thread::current().id())
            .await
            .expect("blocking task must join");
        assert_ne!(caller, worker);
    }

    /// 回归：await system_info 期间，调用方自己的单线程 executor 仍可推进其它任务。
    #[tokio::test(flavor = "current_thread")]
    async fn awaiting_system_info_does_not_stall_the_executor() {
        let ticks = Arc::new(AtomicUsize::new(0));
        let counter = ticks.clone();
        let ticker = tokio::spawn(async move {
            loop {
                counter.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });

        let before = ticks.load(Ordering::Relaxed);
        let info = system_info().await.expect("system_info must succeed");
        let after = ticks.load(Ordering::Relaxed);
        ticker.abort();

        assert!(after > before, "采样阻塞了调用方 executor（同步命令回归）");
        assert!(info.cpu_count > 0 || info.memory_total > 0);
    }
}
