pub mod commands;
pub mod event_sink;
pub mod services;
pub mod utils;

use std::sync::OnceLock;

use tauri::{
    menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Listener, Manager, WindowEvent,
};

/// headless 模式标志（run() 开头写入；on_window_event 等非 setup 上下文读取）。
static HEADLESS_MODE: OnceLock<bool> = OnceLock::new();

/// release 构建为 `windows_subsystem = "windows"`（无控制台），headless 需要
/// 控制台横幅：优先附着父进程控制台（从 cmd/PowerShell 启动），失败则自建。
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{AllocConsole, AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            // 双击启动 / 无父控制台：自建一个控制台窗口承载横幅输出
            AllocConsole();
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 批次 4.5（D2 方案 A 能力）：--headless 进入无窗 web-only 模式。
    //
    // ⚠️ 与设计 D2 原文「跳过 tauri::Builder」的一处偏差（已记入汇报）：4.2
    // 钉死 tauri `State<T>` 不可凭空构造（无 From<&T>），113 个命令的注册
    // 闭包依赖 `AppHandle::state::<T>()` 取与 IPC 相同的 State 实例（D7 铁律：
    // 调用与 Tauri IPC 同一个命令函数）——没有 AppHandle 就没有命令注册表。
    // 故 headless 仍走最小 tauri runtime：不注册任何插件（单实例 R8 / updater
    // / dialog / fs / opener / process 全跳过）、不建托盘、关闭主窗口；事件
    // 循环照常泵（无窗口无托盘零消息负担），业务全在 tokio 侧。
    let headless = std::env::args().any(|a| a == "--headless");
    if headless {
        #[cfg(windows)]
        attach_console();
        #[cfg(not(windows))]
        {}
    }
    HEADLESS_MODE.get_or_init(|| headless);

    let mut builder = tauri::Builder::default();
    if !headless {
        builder = builder
            .plugin(tauri_plugin_opener::init())
            .plugin(tauri_plugin_dialog::init())
            .plugin(tauri_plugin_fs::init())
            .plugin(tauri_plugin_updater::Builder::new().build())
            .plugin(tauri_plugin_process::init())
            // 单例：第二实例启动时激活已有窗口（headless 跳过，R8）
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = set_focus_safe(&window);
                }
            }));
    }
    builder
        .setup(move |app| setup_app(app, headless))
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    // headless：主窗口在 setup 里主动关闭（配置窗口无法按条件
                    // 跳过创建），必须放行——prevent_close 会让它永远关不掉
                    if *HEADLESS_MODE.get().unwrap_or(&false) {
                        return;
                    }
                    api.prevent_close();
                    let _ = window.app_handle().emit("close-requested", ());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::system::system_info,
            commands::system::get_last_startup_report,
            commands::system::app_version,
            commands::system::list_local_addresses,
            commands::db_access::allow_mysql_remote,
            commands::config::get_settings,
            commands::config::save_settings,
            commands::config::get_autostart,
            commands::config::set_autostart,
            commands::config::get_web_token,
            commands::config::reset_web_token,
            commands::config::get_web_access_urls,
            commands::config::check_port_free,
            refresh_tray_menu,
            commands::config::test_alert_webhook,
            commands::config::sync_ddns_now,
            commands::app::quit_app,
            commands::app::exit_app,
            commands::app::hide_main_window,
            commands::audit::list_audit_entries,
            commands::audit::audit_stats,
            commands::audit::export_audit_entries,
            commands::software::list_available_software,
            commands::software::refresh_catalog,
            commands::software::list_installed_software,
            commands::software::scan_installation_repair,
            commands::software::apply_installation_repair,
            commands::software::get_install_progress,
            commands::software::install_software,
            commands::software::upgrade_software,
            commands::software::rollback_software,
            commands::software::install_custom,
            commands::software::uninstall_software,
            commands::software::fetch_remote_versions_for,
            commands::software::check_upgrades,
            commands::software::start_software,
            commands::software::stop_software,
            commands::software::restart_software,
            commands::software::update_software_deps,
            commands::software::resolve_software_deps,
            commands::software::get_software_port_report,
            commands::software::get_software_status,
            commands::software::get_config_schema,
            commands::software::read_config_form,
            commands::software::write_config_form,
            commands::software::read_config_source,
            commands::software::write_config_source,
            commands::software::check_uninstall_safety,
            commands::software::check_jre_in_use,
            commands::software::get_custom_start_command,
            commands::software::save_custom_start_command,
            commands::software::list_custom_templates,
            commands::software::save_startup_settings,
            commands::software::list_config_backups,
            commands::software::restore_config_backup,
            commands::software::get_log_sources,
            commands::software::read_log,
            commands::software::download_log,
            commands::software::export_combined_log,
            commands::software::search_all_logs,
            commands::software::watch_log_file,
            commands::software::unwatch_log_file,
            commands::software::create_snapshot,
            commands::software::list_snapshots,
            commands::software::restore_snapshot,
            commands::software::delete_snapshot,
            commands::software::reset_instance,
            commands::software::set_backup_schedule,
            commands::software::get_backup_schedule,
            commands::software::sample_process_resources,
            commands::website::list_websites,
            commands::website::save_website,
            commands::website::delete_website,
            commands::website::set_website_enabled,
            commands::website::upload_site_bundle,
            commands::website::upload_site_bundle_data,
            commands::website::get_site_conf,
            commands::website::set_site_conf,
            commands::website::unlock_site_conf,
            commands::website::generate_self_signed_cert,
            commands::website::issue_site_certificate,
            commands::website::list_account_refs,
            commands::dns_account::list_dns_accounts,
            commands::dns_account::save_dns_account,
            commands::dns_account::delete_dns_account,
            commands::dns_account::test_dns_account,
            commands::firewall::get_firewall_overview,
            commands::firewall::set_firewall_port,
            commands::firewall::set_firewall_port_sources,
            commands::firewall::add_manual_port,
            commands::firewall::remove_manual_port,
            commands::firewall::set_instance_bind_all,
            commands::firewall::set_instance_bind,
            commands::springboot::list_springboot_apps,
            commands::springboot::upload_jar_file,
            commands::springboot::create_springboot_app,
            commands::springboot::update_springboot_app,
            commands::springboot::delete_springboot_app,
            commands::springboot::start_springboot_app,
            commands::springboot::stop_springboot_app,
            commands::springboot::restart_springboot_app,
            commands::springboot::replace_springboot_jar,
            commands::springboot::replace_springboot_jar_and_restart,
            commands::springboot::get_springboot_jvm_metrics,
            commands::springboot::list_springboot_groups,
            commands::springboot::save_springboot_groups,
            commands::springboot::get_springboot_global_env_vars,
            commands::springboot::set_springboot_global_env_vars,
            commands::springboot::get_recommended_jvm_opts,
            commands::springboot::list_springboot_dependency_candidates,
            commands::springboot::read_jar_info,
            commands::springboot::read_jar_port,
            commands::springboot::list_springboot_log_sources,
            commands::springboot::read_springboot_log,
            commands::springboot::download_springboot_log,
            commands::node_app::list_node_apps,
            commands::node_app::add_node_app,
            commands::node_app::update_node_app,
            commands::node_app::delete_node_app,
            commands::node_app::start_node_app,
            commands::node_app::stop_node_app,
            commands::node_app::read_node_app_log,
            commands::node_app::upload_node_entry,
            commands::springboot::export_springboot_config,
            commands::springboot::import_springboot_config,
            commands::stack::list_stacks,
            commands::stack::get_stack,
            commands::stack::create_stack,
            commands::stack::update_stack,
            commands::stack::delete_stack,
            commands::stack::start_stack,
            commands::stack::stop_stack,
            commands::stack::restart_stack,
            commands::stack::export_stack,
            commands::stack::import_stack,
            commands::update::check_app_update,
            commands::update::install_app_update,
            commands::update::is_portable_build,
            commands::lock_screen::set_lock_password,
            commands::lock_screen::verify_lock_password,
            commands::lock_screen::has_lock_password,
            commands::lock_screen::clear_lock_password,
            commands::backup_transfer::list_backup_destinations,
            commands::backup_transfer::save_backup_destination,
            commands::backup_transfer::delete_backup_destination,
            commands::backup_transfer::test_backup_destination,
            commands::backup_transfer::set_destination_credential,
            commands::backup_transfer::get_destination_credential_status,
            commands::backup_transfer::upload_snapshot,
            commands::backup_transfer::list_transfer_jobs,
            commands::backup_transfer::get_transfer_job,
            commands::backup_transfer::retry_transfer_job,
            commands::backup_transfer::cancel_transfer_job,
            commands::backup_transfer::list_transfer_history,
            commands::backup_transfer::set_auto_upload,
            commands::backup_transfer::get_transfer_policy,
            commands::backup_transfer::set_transfer_policy,
            commands::backup_transfer::baidu_auth_start,
            commands::backup_transfer::baidu_auth_poll,
            commands::backup_transfer::list_remote_backups,
            commands::backup_transfer::download_remote_backup,
            commands::backup_transfer::import_remote_manifest,
            commands::fullmachine::create_fullmachine_snapshot,
            commands::fullmachine::list_fullmachine_snapshots,
            commands::fullmachine::upload_fullmachine_snapshot,
            commands::fullmachine::delete_fullmachine_snapshot,
            commands::fullmachine::download_and_restore_fullmachine,
            commands::fullmachine::get_fullmachine_schedule,
            commands::fullmachine::set_fullmachine_schedule,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            // headless：无窗 web-only 模式，setup 里主动关掉唯一主窗口后，
            // 触发 tauri「最后一个窗口关闭即退出」的默认行为
            // （RunEvent::ExitRequested，code=None=用户交互/窗口全关），
            // web 入口随进程秒退——实测启动后 ~1.4s 自行退出。此处仅拦截
            // code=None 的退出请求保住事件循环；code=Some 是
            // AppHandle::exit()/restart() 的主动退出（exit_app、headless 的
            // Ctrl-C 处理均走 exit(0)），照常放行，不影响正常退出路径。
            if let tauri::RunEvent::ExitRequested { code, api, .. } = event {
                if *HEADLESS_MODE.get().unwrap_or(&false) && code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}

/// 应用装配（桌面与 headless 共用；差异由 `headless` flag 控制）。
///
/// 桌面路径与批次 4.4 前逐字节等价（除 FanOut 组合里常驻 Ws——无订阅者时
/// emit 为 no-op，桌面行为不变）。
fn setup_app(app: &mut tauri::App, headless: bool) -> Result<(), Box<dyn std::error::Error>> {
    // headless：关闭配置创建的主窗口（窗口创建无法按条件跳过；CloseRequested
    // 在 on_window_event 中对 headless 放行，故能真正关掉）
    if headless {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.close();
        }
    }

    // 事件出口：core 内服务统一经 `EventSink` 推事件，壳层实现转发给前端。
    // 批次 4.5：WsEventSink **常驻**（身份不变约束——启停 server 不重建 sink，
    // 6 个后台任务持引用）；桌面 sink = FanOut[Tauri, Ws]（无订阅者时 Ws 分支
    // no-op，桌面行为不变），headless sink = FanOut[Ws]（设计 §8 装配表）。
    let tauri_sink: std::sync::Arc<dyn opx_core::event::EventSink> = std::sync::Arc::new(
        crate::event_sink::TauriEventSink::new(app.handle().clone()),
    );
    let ws_sink = opx_http::WsEventSink::shared();
    app.manage(ws_sink.clone());
    let ctx_sink: std::sync::Arc<dyn opx_core::event::EventSink> = std::sync::Arc::new(
        opx_http::FanOutSink::new(if headless {
            vec![ws_sink.clone()]
        } else {
            vec![tauri_sink.clone(), ws_sink.clone()]
        }),
    );

    // 日志文件监听后台线程（notify 实时推送增量）——桌面专属：Web 前端的
    // watch 通道（watch/unwatch_log_file 命令）未挂 HTTP 注册表，headless 无意义
    if !headless {
        crate::services::software_manager::log_watcher::LogWatcher::init(tauri_sink.clone());
    }

    // 便携布局：启动时主动创建所有运行目录（exe 同级）
    {
        let _ = opx_core::utils::paths::apps_dir();
        let _ = opx_core::utils::paths::config_dir();
        let _ = opx_core::utils::paths::data_dir();
        let _ = opx_core::utils::paths::tmp_dir();
        let _ = opx_core::utils::paths::logs_dir();
        // settings.json 不存在时建档（安装引导设计 §3/§5；升级绝不覆盖既有配置）：
        // headless 种子 = 局域网默认开（服务器无浏览器，127.0.0.1 对运维工作站
        // 无意义）；所有新装 first_run_done=Some(false) 进入首次引导——存量安装
        // 无此字段（反序列化为 None）自动豁免，不会被强制引导。
        let sp = opx_core::utils::paths::settings_path();
        match opx_core::utils::settings::seed_settings_if_absent_at(&sp, |s| {
            if headless {
                s.web_lan_access = true;
            }
            s.first_run_done = Some(false);
        }) {
            Ok(true) if headless => {
                tracing::info!("headless 首启：已建档 settings.json（局域网默认开，等待首次引导）")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "首启建档失败（按默认设置继续）"),
        }
        // 初始化下载代理配置
        if let Ok(content) = std::fs::read_to_string(&sp) {
            if let Ok(settings) =
                serde_json::from_str::<opx_core::models::settings::AppSettings>(&content)
            {
                opx_core::utils::download::init_download_config(
                    settings.github_proxy_url,
                    settings.proxy_url.clone(),
                );
                opx_core::utils::http::set_global_proxy(&settings.proxy_url);
            }
        }
    }

    // 注册 SoftwareManager State（用 Arc 包装，供命令层 clone 入后台 task）
    let software_mgr =
        std::sync::Arc::new(crate::services::software_manager::SoftwareManager::new());
    app.manage(software_mgr.clone());
    // 旧全局 DNS 配置 → DNS 账号（一次性）。必须在 WebsiteManager::new()
    // 之前：迁移会给 websites.json 写 dns_account_id，晚了就落不进内存。
    if let Err(e) = crate::services::dns_account::run_startup_migration() {
        tracing::warn!(error = %format!("{:#}", e), "DNS 账号迁移失败（已跳过）");
    }
    let website_mgr =
        std::sync::Arc::new(opx_core::services::website_manager::WebsiteManager::new());
    app.manage(website_mgr.clone());
    let dns_account_mgr =
        std::sync::Arc::new(crate::services::dns_account::DnsAccountManager::new());
    app.manage(dns_account_mgr.clone());
    let springboot_mgr =
        std::sync::Arc::new(crate::services::springboot_manager::SpringBootManager::new());
    app.manage(springboot_mgr.clone());
    // Node 应用管理：注册 State（auto_start 应用由底部统一启动编排协调器拉起）
    let node_mgr =
        std::sync::Arc::new(crate::services::node_app_manager::NodeAppManager::new());
    let node_exe = crate::commands::node_app::resolve_node_exe(&software_mgr, None);
    app.manage(node_mgr.clone());
    // 注册 StackManager State（携带 SoftwareManager / SpringBootManager 的 Arc）
    let stack_mgr = std::sync::Arc::new(crate::services::stack_manager::StackManager::new(
        software_mgr.clone(),
        springboot_mgr.clone(),
    ));
    app.manage(stack_mgr.clone());

    // 批次 4.1：AppContext 共享命令胶水（设计 D7-A，opx-http 定义、桌面/headless
    // 两边共用）。批次 4.5：sink 扩为常驻 Ws 的 FanOut 组合（见上），后台任务
    // 一并改用组合 sink——Web 端才能收到 bootstrap/watchdog/告警事件（桌面
    // 分支逐字节透传，行为不变）。
    // 同一份字段克隆出两种管理形态：plain（命令层 State<AppContext>）与
    // Arc（axum AppState 组装用），底层管理器实例完全共享。
    let ctx = opx_http::AppContext {
        software: software_mgr.clone(),
        website: website_mgr.clone(),
        springboot: springboot_mgr.clone(),
        node: node_mgr.clone(),
        dns: dns_account_mgr.clone(),
        stack: stack_mgr,
        sink: ctx_sink.clone(),
        node_exe: node_exe.clone(),
    };
    app.manage(ctx.clone());
    app.manage(std::sync::Arc::new(ctx));

    // 初始化审计日志（tracing + 按日 rolling），并清理 7 天前的旧日志
    // guard 必须用 Mutex 包装后 manage 到 Tauri State，
    // 否则 setup 退出时 guard drop，tracing_appender 会停止 flush
    let _audit_guard = match crate::services::software_manager::audit_log::init() {
        Ok(g) => {
            let log_dir = opx_core::utils::paths::logs_dir();
            crate::services::software_manager::audit_log::cleanup_old_logs(&log_dir, 7);
            Some(g)
        }
        Err(e) => {
            eprintln!("[audit_log] 初始化失败: {}", e);
            None
        }
    };
    if let Some(g) = _audit_guard {
        app.manage(std::sync::Mutex::new(g));
    }

    // 统一启动编排：把软件/Node/Stack 的 auto_start 收敛为单一有序序列，
    // 失败逆序回滚已拉起项，产出并持久化启动报告。后台异步执行。
    let sw_mgr_arc = app
        .state::<std::sync::Arc<crate::services::software_manager::SoftwareManager>>()
        .inner()
        .clone();
    // 定时备份调度（复用协调器拿到的 software Arc clone）
    let bs_manager = sw_mgr_arc.clone();
    let bs_sink = ctx_sink.clone();

    // 备份远程传输服务（Phase 1）：构造 Arc 并 manage，供命令层 State 与 scheduler hook 共享。
    // 配置/state 损坏时内部大声记录并重建为空，不阻断启动（命令层仍严格校验新输入）。
    let transfer = std::sync::Arc::new(
        opx_core::services::backup_transfer::TransferService::new(
            ctx_sink.clone(),
            sw_mgr_arc.clone(),
        ),
    );
    app.manage(transfer.clone());
    let bs_transfer = transfer.clone();
    let stack_mgr_arc = app
        .state::<std::sync::Arc<crate::services::stack_manager::StackManager>>()
        .inner()
        .clone();
    let node_mgr_arc = node_mgr.clone();
    let node_exe_for_boot = node_exe.clone();
    let boot_sink = ctx_sink.clone();

    // 防火墙端口全量校对（幂等）。
    //
    // 为什么要在启动时重放一遍：nftables 后端无法持久化到系统配置（我们不写
    // /etc/nftables.conf，避免改坏用户的防火墙配置），重启后 `inet opx` 表就没了；
    // 用户也可能手工清过 ufw/firewalld 规则。按「已装软件 + JAR + 站点 + 自身」
    // 重放一遍，代价是几次 nft/ufw 调用，换来「重启后端口仍然通」。
    // 失败只记日志：绝不能因为防火墙而拖垮启动。
    {
        let fw_sw = sw_mgr_arc.clone();
        let fw_sb = app
            .state::<std::sync::Arc<crate::services::springboot_manager::SpringBootManager>>()
            .inner()
            .clone();
        let fw_wm = app
            .state::<std::sync::Arc<opx_core::services::website_manager::WebsiteManager>>()
            .inner()
            .clone();
        // 放到独立线程：ufw/nft 是外部进程调用，不能占住 async 运行时
        std::thread::spawn(move || {
            let providers_list = opx_core::services::software_manager::providers::all_providers();
            let mut ports: Vec<u16> = Vec::new();
            for sw in fw_sw.get_installed() {
                let provider = providers_list.iter().find(|p| p.key() == sw.key);
                ports.extend(
                    opx_core::services::software_manager::start_stop::collect_configured_ports(
                        &sw,
                        provider.map(|p| &**p),
                    ),
                );
            }
            for app in fw_sb.export_apps() {
                if let Some(p) = app.port {
                    ports.push(p);
                }
            }
            for site in fw_wm.list() {
                if site.enabled {
                    ports.push(site.listen);
                    if site.ssl.enabled {
                        ports.push(443);
                    }
                }
            }
            if let Ok(s) = opx_core::utils::settings::read_settings() {
                ports.push(s.web_port);
            }
            ports.sort_unstable();
            ports.dedup();
            if ports.is_empty() {
                return;
            }
            let (allowed, errors) = opx_core::services::firewall::allow_tcp(&ports);
            if !allowed.is_empty() {
                tracing::info!(?allowed, "启动时防火墙端口校对完成");
            }
            for e in errors {
                tracing::warn!(error = %e, "启动时端口放行失败（不影响启动）");
            }
        });
    }

    tauri::async_runtime::spawn(async move {
        opx_core::services::startup_bootstrap::run_bootstrap(
            sw_mgr_arc,
            node_mgr_arc,
            stack_mgr_arc,
            boot_sink,
            node_exe_for_boot,
        )
        .await;
    });

    // 定时备份调度：后台循环按配置间隔自动对实例做Hot 快照
    tauri::async_runtime::spawn(async move {
        crate::services::software_manager::backup_scheduler::run_scheduler(
            bs_manager, website_mgr, bs_sink, bs_transfer, env!("CARGO_PKG_VERSION"),
        )
        .await;
    });

    // ACME 证书自动续期：每小时检查，距到期 <30 天则重签并 reload
    let renew_wm = app
        .state::<std::sync::Arc<opx_core::services::website_manager::WebsiteManager>>()
        .inner()
        .clone();
    let renew_sm = app
        .state::<std::sync::Arc<crate::services::software_manager::SoftwareManager>>()
        .inner()
        .clone();
    let renew_sink = ctx_sink.clone();
    let renew_accounts = app
        .state::<std::sync::Arc<crate::services::dns_account::DnsAccountManager>>()
        .inner()
        .clone();
    tauri::async_runtime::spawn(async move {
        crate::services::acme::renew_scheduler::run_scheduler(
            renew_sink, renew_wm, renew_sm, renew_accounts,
        )
        .await;
    });

    // 崩溃自愈看门狗：周期性检测意外退出并按策略自动拉起
    let wd_software = app
        .state::<std::sync::Arc<crate::services::software_manager::SoftwareManager>>()
        .inner()
        .clone();
    let wd_springboot = app
        .state::<std::sync::Arc<crate::services::springboot_manager::SpringBootManager>>()
        .inner()
        .clone();
    let wd_node = node_mgr.clone();
    let wd_sink = ctx_sink.clone();
    let wd_node_exe = node_exe.clone();
    tauri::async_runtime::spawn(async move {
        opx_core::services::watchdog::run_watchdog(
            wd_software,
            wd_springboot,
            wd_node,
            wd_sink,
            wd_node_exe,
        )
        .await;
    });

    // 指标采样器：30s 采样整机与运行中实例，落盘 7 天，并做阈值告警
    // （全部 tauri-free；Web 端 Dashboard 的 resource-alert
    // 依赖本任务产数，headless 同启）
    let rec_sink = ctx_sink.clone();
    let rec_sw = app
        .state::<std::sync::Arc<crate::services::software_manager::SoftwareManager>>()
        .inner()
        .clone();
    let rec_sb = app
        .state::<std::sync::Arc<crate::services::springboot_manager::SpringBootManager>>()
        .inner()
        .clone();
    tauri::async_runtime::spawn(async move {
        opx_core::services::system_monitor::recorder::run_recorder(rec_sink, rec_sw, rec_sb)
            .await;
    });

    // DDNS 动态域名：5 分钟一轮公网 IP 检测与记录同步
    // （常驻循环，停用只跳过本轮，改设置即时生效）
    tauri::async_runtime::spawn(async move {
        crate::services::ddns::scheduler::run_ddns_scheduler().await;
    });

    // 应用更新自动检查：启动 10s 后首查，之后每 24h 一次（受 auto_check_update 控制）
    // ——桌面专属（updater 插件 + AppHandle 事件），headless 跳过
    if !headless {
        let au_app = app.handle().clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                if let Ok(s) = crate::commands::config::read_settings() {
                    if s.auto_check_update {
                        crate::commands::update::auto_check(au_app.clone()).await;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(24 * 3600)).await;
            }
        });
    }

    // Web 服务器生命周期（批次 4.5）：supervisor 2s 轮询 settings/token 变更
    // 热生效（启停/换端口/换 token 均重启任务，sink 身份不变）。桌面按
    // web_enabled 开关启停；headless 无条件启动（唯一入口）。
    app.manage(crate::services::web_server::WebServerState::new(headless));
    crate::services::web_server::spawn_supervisor(app.handle());

    // headless：Ctrl-C 优雅停——级联停止运行中的软件（对照桌面 quit_app 的
    // stop_all_on_exit 语义）后退出 tauri 事件循环
    if headless {
        let exit_handle = app.handle().clone();
        let stop_sink = ctx_sink.clone();
        tauri::async_runtime::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                println!("[opx] 收到 Ctrl-C，级联停止运行中的软件…");
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    crate::services::software_manager::lifecycle::stop_all_on_exit(&stop_sink);
                })
                .await;
                exit_handle.exit(0);
            }
        });
    }

    #[cfg(desktop)]
    {
        if !headless {
            // 托盘右键菜单（R7：动态列出运行中软件，点击即停止）
            let tray_manager: std::sync::Arc<
                crate::services::software_manager::SoftwareManager,
            > = app
                .state::<std::sync::Arc<crate::services::software_manager::SoftwareManager>>()
                .inner()
                .clone();

            let (menu, tooltip) = build_tray_menu(app.handle(), &tray_manager)?;

            let icon = app.default_window_icon().cloned();
            // 固定 id：语言切换后可用 tray_by_id 取回托盘以重建菜单文案
            let mut builder = TrayIconBuilder::with_id("main")
                .menu(&menu)
                .show_menu_on_left_click(false);
            if let Some(img) = icon {
                builder = builder.icon(img);
            }
            if !tooltip.is_empty() {
                builder = builder.tooltip(&tooltip);
            }
            let tray = builder
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "quit" => {
                        let _ = app.emit("close-requested", ());
                    }
                    other => {
                        // running_{installed_id}：转发给前端执行停止
                        if let Some(id) = other.strip_prefix("running_") {
                            let _ = app.emit("tray-software-stop", id.to_string());
                        }
                    }
                })
                .on_tray_icon_event(move |tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        show_main_window(app);
                    }
                })
                .build(app)?;

            // 软件状态变化时重建托盘，保持「运行中列表 + tooltip 运行数」同步
            let tray_for_listen = tray.clone();
            let manager_for_listen = tray_manager.clone();
            app.handle().listen("software-status-changed", move |_| {
                let handle = tray_for_listen.app_handle().clone();
                if let Ok((menu, tooltip)) = build_tray_menu(&handle, &manager_for_listen) {
                    let _ = tray_for_listen.set_menu(Some(menu));
                    let tooltip = if tooltip.is_empty() {
                        None
                    } else {
                        Some(tooltip)
                    };
                    let _ = tray_for_listen.set_tooltip(tooltip);
                }
            });
        }
    }
    Ok(())
}

fn set_focus_safe(window: &tauri::WebviewWindow) -> Result<(), tauri::Error> {
    window.set_focus()
}

/// 显示并聚焦主窗口（托盘恢复用）。Windows 前台锁可能让 set_focus 被忽略
/// （后台进程无法抢前台），用「置顶→取消」强制把窗口提到最前（社区通用做法）。
fn show_main_window(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        eprintln!("[tray] show_main_window: main window not found");
        return;
    };
    let _ = window.show();
    let _ = window.unminimize();
    let _ = set_focus_safe(&window);
    let _ = window.set_always_on_top(true);
    let _ = window.set_always_on_top(false);
}

/// 构建含运行中软件列表的托盘菜单，并返回 tooltip 文本。
/// 菜单项：显示窗口 / (分隔) / 运行中软件(点击停止) / (分隔) / 退出。
#[cfg(desktop)]
/// 界面语言是否为英文（托盘文案跟随 AppSettings.language）
fn tray_is_english() -> bool {
    crate::commands::config::read_settings()
        .map(|s| s.language.starts_with("en"))
        .unwrap_or(false)
}

fn build_tray_menu(
    app: &AppHandle,
    manager: &std::sync::Arc<crate::services::software_manager::SoftwareManager>,
) -> tauri::Result<(Menu<tauri::Wry>, String)> {
    let en = tray_is_english();
    let quit_item = MenuItem::with_id(
        app,
        "quit",
        if en { "Quit" } else { "退出" },
        true,
        None::<&str>,
    )?;

    let (running, count) = running_softwares(&manager.get_installed());
    let tooltip = if count == 0 {
        String::new()
    } else if en {
        format!("{} app(s) running", count)
    } else {
        format!("运行中：{} 个软件", count)
    };

    // 用 owned Box 持有全部菜单项，再取引用构造成异构图项数组（解决异构生命周期借用）
    let mut owned: Vec<Box<dyn IsMenuItem<tauri::Wry>>> = Vec::new();
    if !running.is_empty() {
        owned.push(Box::new(PredefinedMenuItem::separator(app)?));
        for (id, name) in &running {
            owned.push(Box::new(MenuItem::with_id(
                app,
                format!("running_{}", id),
                name.clone(),
                true,
                None::<&str>,
            )?));
        }
    }
    owned.push(Box::new(PredefinedMenuItem::separator(app)?));
    owned.push(Box::new(quit_item));

    let refs: Vec<&dyn IsMenuItem<tauri::Wry>> = owned
        .iter()
        .map(|b| b.as_ref() as &dyn IsMenuItem<tauri::Wry>)
        .collect();
    let menu = Menu::with_items(app, &refs)?;
    Ok((menu, tooltip))
}

/// 重建托盘菜单与 tooltip（语言切换后调用，使托盘文案跟随界面语言）
#[tauri::command]
fn refresh_tray_menu(app: AppHandle) -> Result<(), String> {
    #[cfg(desktop)]
    {
        let manager = app
            .state::<std::sync::Arc<crate::services::software_manager::SoftwareManager>>()
            .inner()
            .clone();
        let tray = app
            .tray_by_id("main")
            .ok_or_else(|| "托盘尚未初始化".to_string())?;
        let (menu, tooltip) = build_tray_menu(&app, &manager).map_err(|e| e.to_string())?;
        tray.set_menu(Some(menu)).map_err(|e| e.to_string())?;
        tray.set_tooltip(if tooltip.is_empty() {
            None
        } else {
            Some(tooltip)
        })
        .map_err(|e| e.to_string())?;
    }
    #[cfg(not(desktop))]
    let _ = app;
    Ok(())
}

/// 从已安装列表筛出运行中软件，返回 (id, name) 列表与 tooltip 文本。
/// 分离为纯函数以便单测验证筛选与 tooltip 逻辑。
/// 返回运行中的软件 (id, name) 列表与数量；tooltip 文案由调用方按语言生成
fn running_softwares(
    installed: &[opx_core::models::software::InstalledSoftware],
) -> (Vec<(String, String)>, usize) {
    use opx_core::models::software::SoftwareStatus;
    let running: Vec<_> = installed
        .iter()
        .filter(|s| s.status == SoftwareStatus::Running)
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect();
    let count = running.len();
    (running, count)
}

#[cfg(test)]
mod tests {
    use opx_core::models::software::{InstalledSoftware, SoftwareStatus};

    fn sample(status: SoftwareStatus) -> InstalledSoftware {
        InstalledSoftware {
            id: "id-1".into(),
            key: "k".into(),
            version: "1.0".into(),
            name: "测试软件".into(),
            install_path: "p".into(),
            install_time: chrono::NaiveDateTime::default(),
            status,
            port: 0,
            config: serde_json::Value::Null,
            is_custom: false,
            auto_start_on_app_start: false,
            startup_order: 0,
            source: opx_core::models::software::InstallSource::Builtin {
                version: "1.0".into(),
            },
            pid: None,
            last_started_at: None,
            last_stopped_at: None,
            last_error: None,
            custom_start_command: None,
            icon: String::new(),
            category: None,
            depends_on: vec![],
            auto_restart: false,
        }
    }

    #[test]
    fn running_softwares_filters_and_counts() {
        let list = vec![
            sample(SoftwareStatus::Running),
            sample(SoftwareStatus::Stopped),
            sample(SoftwareStatus::Error),
        ];
        let (running, count) = super::running_softwares(&list);
        assert_eq!(running.len(), 1);
        assert_eq!(running[0].1, "测试软件");
        assert_eq!(count, 1);
    }

    #[test]
    fn running_softwares_empty_count() {
        let list = vec![sample(SoftwareStatus::Stopped)];
        assert!(super::running_softwares(&list).0.is_empty());
        assert_eq!(super::running_softwares(&list).1, 0);
    }
}
