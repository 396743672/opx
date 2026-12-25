use std::sync::Arc;
use std::time::Duration;

use chrono::Local;
use tauri::State;

use opx_http::AppContext;
use opx_core::event::{EventSink, EventSinkExt};

use opx_core::models::software::{
    BackupMode, Catalog, CatalogEntry, ConfigFieldType, ConfigSchema, CustomInstallParams,
    CustomStartCommand, InstallParams, InstalledSoftware, JreUsageReport, LogChunk, LogSource,
    SnapshotMeta, SoftwareStatus, UninstallSafetyReport,
};
use crate::services::software_manager::config_editor::FormData;
use opx_core::services::software_manager::providers::custom_templates;
use opx_core::services::software_manager::providers::{ConfigContext, DataDirContext};
use crate::services::software_manager::{
    backup, backup_scheduler, config_editor, health_check, installer, lifecycle,
    uninstall_guard, SoftwareManager,
};
use opx_core::services::software_manager::{catalog, log_viewer, providers};
// 阶段 3 批次 3B：`start_stop.rs` 的 13 个函数已搬入 core，本文件只留三个
// `#[tauri::command]` 薄封装（参数接收 + 错误转字符串）。下列 4 个符号在本文件
// 仍有调用点，故重导出保持原路径可写；其余 9 个只在 core 内部使用，
// 不重导出以收窄壳层可见面。沿用批次 3A2 在 `lifecycle.rs` 上验证过的
// 「同名模块用 pub use 转发消歧」手法——写错路径会编译失败而非静默用错实现。
pub use opx_core::services::software_manager::start_stop::{
    collect_configured_ports, do_start_software, ensure_dependencies, graceful_stop_software,
    wait_dependency_ready,
};
use opx_core::{audited_async, oplog_begin, oplog_fail, oplog_result};

/// 获取可安装软件列表（catalog）
#[tauri::command]
pub async fn list_available_software(
    manager: State<'_, Arc<SoftwareManager>>,
) -> Result<Vec<CatalogEntry>, String> {
    // ponytail: 以 builtin 为底，用旧缓存补齐 builtin 没有的额外 key。
    // builtin（含新增 provider）优先，避免旧缓存把新增内置软件覆盖回过期版本。
    let builtin = catalog::build_builtin_catalog();
    let cached = catalog::load_catalog_cache();
    let catalog = catalog::merge_with_builtin(builtin, cached);
    manager.set_catalog(catalog);
    Ok(manager.get_catalog().entries)
}

/// 刷新 catalog：重新拉取远程并合并
#[tauri::command]
pub async fn refresh_catalog(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
) -> Result<Vec<CatalogEntry>, String> {
    let builtin = catalog::build_builtin_catalog();

    // 从 settings 读取 mirror_url（远程 catalog.json，可选）
    let mirror_url = {
        let sp = opx_core::utils::paths::settings_path();
        if sp.exists() {
            std::fs::read_to_string(&sp)
                .ok()
                .and_then(|c| serde_json::from_str::<opx_core::models::settings::AppSettings>(&c).ok())
                .map(|s| s.mirror_url)
                .unwrap_or_else(|| "https://mirrors.aliyun.com".to_string())
        } else {
            "https://mirrors.aliyun.com".to_string()
        }
    };
    let remote_catalog = catalog::fetch_remote_catalog(&mirror_url).await;
    let mut merged = catalog::merge_catalogs(builtin, remote_catalog);

    merged.updated_at = Some(chrono::Local::now().to_rfc3339());
    manager.set_catalog(merged.clone());
    catalog::save_catalog_cache(&merged); // ponytail: 缓存到文件
    ctx.sink.clone().emit_ser("catalog-refreshed", merged.entries.clone());
    Ok(merged.entries)
}

/// 获取指定软件的远程版本列表（前端打开安装对话框时调用）
/// 返回包装后的 CatalogEntry（含远程版本），失败返回错误信息供前端展示
#[tauri::command]
pub async fn fetch_remote_versions_for(
    manager: State<'_, Arc<SoftwareManager>>,
    key: String,
) -> Result<Vec<CatalogEntry>, String> {
    // 用 spawn_blocking 调用 provider 的 sync fetch_remote_versions
    // 避免 reqwest::blocking 在 async 上下文中 panic
    let key_for_blocking = key.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let providers = providers::all_providers();
        let provider = providers
            .iter()
            .find(|p| p.key() == key_for_blocking)
            .ok_or_else(|| format!("未知软件: {}", key_for_blocking))?;
        Ok::<_, String>(provider.fetch_remote_versions())
    })
    .await
    .map_err(|e| format!("获取版本列表失败: {}", e))?;

    match result {
        Ok(Some(versions)) => {
            manager.merge_entry_versions(&key, versions.clone());
            // ponytail: 更新缓存
            catalog::save_catalog_cache(&manager.get_catalog());

            // 包装成单条 CatalogEntry 返回（前端合并展示）
            let providers = providers::all_providers();
            let provider = providers.iter().find(|p| p.key() == key);
            if let Some(p) = provider {
                let mut entry = p.catalog_entry();
                entry.versions = versions;
                Ok(vec![entry])
            } else {
                Err(format!("未知软件: {}", key))
            }
        }
        Ok(None) => {
            // 该软件不支持动态拉取（如 MySQL/RustFS/Redis），返回空
            Ok(vec![])
        }
        Err(e) => Err(e),
    }
}

/// 获取已安装软件列表
#[tauri::command]
pub async fn list_installed_software(
    manager: State<'_, Arc<SoftwareManager>>,
) -> Result<Vec<InstalledSoftware>, String> {
    let catalog = manager.get_catalog();
    let mut list = manager.get_installed();
    // 为每个已装软件附加 catalog 分类与图标（自定义软件无对应 entry，保持默认）
    for sw in list.iter_mut() {
        if sw.category.is_none() || sw.icon.is_empty() {
            if let Some(e) = catalog.entries.iter().find(|e| e.key == sw.key) {
                if sw.category.is_none() {
                    sw.category = Some(e.category.clone());
                }
                if sw.icon.is_empty() {
                    sw.icon = e.icon.clone();
                }
            }
        }
    }
    Ok(list)
}

/// 扫描当前便携目录中的软件、配置和 Java 可用性，不修改文件。
#[tauri::command]
pub async fn scan_installation_repair(
    manager: State<'_, Arc<SoftwareManager>>,
) -> Result<opx_core::services::software_manager::repair::InstallationRepairReport, String> {
    let manager = manager.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager.scan_installation_repair().map_err(|e| format!("{e:#}"))
    }).await.map_err(|e| format!("安装检查任务失败：{e}"))?
}

/// 仅应用用户在扫描报告中选择的项目；核心会重新校验、备份并支持失败回滚。
#[tauri::command]
pub async fn apply_installation_repair(
    manager: State<'_, Arc<SoftwareManager>>,
    item_ids: Vec<String>,
) -> Result<opx_core::services::software_manager::repair::InstallationRepairResult, String> {
    let manager = manager.inner().clone();
    audited_async!("repair_installations", "installed software", format!("items={}", item_ids.len()), {
        tauri::async_runtime::spawn_blocking(move || {
            manager.apply_installation_repair(&item_ids).map_err(|e| format!("{e:#}"))
        }).await.map_err(|e| format!("安装修复任务失败：{e}"))?
    })
}
/// 按本次安装/升级的任务 ID 补查最新进度。无记录不等于安装成功或失败。
#[tauri::command]
pub fn get_install_progress(
    manager: State<'_, Arc<SoftwareManager>>,
    install_id: String,
) -> Option<serde_json::Value> {
    manager.get_install_progress(&install_id)
}

/// 安装预置软件（在线镜像）
#[tauri::command]
pub async fn install_software(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
    params: InstallParams,
) -> Result<String, String> {
    let install_id = uuid::Uuid::new_v4().to_string();
    oplog_begin!("install", &params.key, &params.version);
    installer::register_install_audit(&install_id, "install", &params.key, &params.version);
    let manager_arc: Arc<SoftwareManager> = manager.inner().clone();
    let install_id_for_task = install_id.clone();
    let sink = manager_arc.track_install(&install_id, ctx.sink.clone());
    tauri::async_runtime::spawn(async move {
        installer::install_software(sink, manager_arc, params, install_id_for_task).await;
    });
    Ok(install_id)
}

/// 替换式升级：独占新版目录 → 下载 → 停旧 → 迁移与备份 → 原位更新记录。
/// 返回安装任务 id（供前端跟踪和补查进度），进度/完成事件复用 install-progress。
#[tauri::command]
pub async fn upgrade_software(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
    installed_id: String,
) -> Result<String, String> {
    let install_id = uuid::Uuid::new_v4().to_string();
    let audit_target = manager
        .find_installed(&installed_id)
        .map(|s| s.name)
        .unwrap_or_default();
    oplog_begin!("upgrade", &audit_target);
    let manager_arc: Arc<SoftwareManager> = manager.inner().clone();
    let installed_id_for_task = installed_id.clone();
    let install_id_for_task = install_id.clone();
    // spawn 需 'static：先构造owned 的事件通道再move 进去。
    let sink = manager_arc.track_install(&install_id, ctx.sink.clone());
    tauri::async_runtime::spawn(async move {
        let audit_target_for_task = audit_target.clone();
        let r = do_upgrade(
            &manager_arc,
            &sink,
            &installed_id_for_task,
            &install_id_for_task,
        )
        .await;
        oplog_result!("upgrade", &audit_target_for_task, "", r);
        if let Err(ref e) = r {
            sink.emit_ser(
                "install-progress",
                serde_json::json!({
                    "install_id": install_id_for_task,
                    "phase": "failed",
                    // {:#} 展开 anyhow 错误链：{ } 只打印最外层，底层原因（磁盘/权限/网络）全丢
                    "error": format!("{:#}", e),
                    "stage": "upgrade"
                }),
            );
        }
    });
    Ok(install_id)
}

/// 替换式升级核心流程（供 upgrade_software 后台任务执行）
async fn do_upgrade(
    manager: &Arc<SoftwareManager>,
    sink: &Arc<dyn EventSink>,
    installed_id: &str,
    install_id: &str,
) -> anyhow::Result<()> {
    let software = manager
        .find_installed(installed_id)
        .ok_or_else(|| anyhow::anyhow!("未找到安装记录: {}", installed_id))?;

    // 目标版本：compute_upgrades 中该实例的 target_version（无可升级则报错）。
    // 必须按 installed_id 匹配：同一 key 可并存多个实例，按 key 取会拿到别的实例的目标版本。
    let catalog = manager.get_catalog();
    let installed_all = manager.get_installed();
    let target_version = compute_upgrades(&installed_all, &catalog)
        .into_iter()
        .find(|u| u.installed_id == installed_id)
        .and_then(|u| u.target_version)
        .ok_or_else(|| anyhow::anyhow!("{} 无可用升级目标，版本已最新或目标已占用", software.name))?;

    let providers_list = providers::all_providers();
    let provider = providers_list
        .iter()
        .find(|p| p.key() == software.key)
        .ok_or_else(|| anyhow::anyhow!("未找到 provider: {}", software.key))?;

    // 数据/配置迁移目录（相对 install_path）+ 配置文件相对路径
    let data_dirs = provider.data_dirs(&DataDirContext {
        install_path: software.install_path.clone(),
        version: software.version.clone(),
        config: software.config.clone(),
    });
    let config_file_path = provider.config_file_path(&ConfigContext {
        install_path: software.install_path.clone(),
        version: software.version.clone(),
        config: software.config.clone(),
    });

    let catalog_entry = catalog
        .entries
        .iter()
        .find(|e| e.key == software.key)
        .ok_or_else(|| anyhow::anyhow!("未知软件：{}", software.key))?;
    let version_info = catalog_entry
        .versions
        .iter()
        .find(|v| v.version == target_version)
        .ok_or_else(|| anyhow::anyhow!("{} 不支持版本 {}", catalog_entry.name, target_version))?;
    // 选可联网下载的镜像（builtin 镜像无真实 URL，download_and_extract 走 HTTP 下载）。
    // 只定「首选源」的下标，实际下载由 download_with_mirror_fallback 按序回退。
    let preferred_index = version_info
        .mirrors
        .iter()
        .position(|m| m.builtin.is_none() && m.url.starts_with("http"))
        .ok_or_else(|| anyhow::anyhow!("{} 无可用镜像源", target_version))?;

    let params = InstallParams {
        key: software.key.clone(),
        version: target_version.clone(),
        mirror_index: 0,
        set_as_default_jre: false,
    };

    // 先独占目标并完成下载，避免目标冲突或镜像失败时中断现有服务。
    let change = manager.reserve_version_change(&software, &target_version)?;
    installer::download_with_mirror_fallback(
        &params,
        change.path(),
        sink.clone(),
        install_id,
        version_info,
        preferred_index,
    ).await?;
    stop_for_version_change(manager, &software).await?;
    let old = std::path::Path::new(&software.install_path);
    copy_paths_to_new(old, old, change.path(), &data_dirs, &config_file_path)?;

    // 先完整写出新的备份，失败时既有备份和当前安装目录均保持不变。
    let backup_dir = instance_backup_dir(&software, &target_version);
    std::fs::create_dir_all(&backup_dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(&backup_dir)?;
    // 直接往临时文件的句柄里写 zip：Windows 下 NamedTempFile 是独占句柄，老写法
    // `File::create(temp.path())` 会以第二句柄重开同一路径 → Sharing Violation。
    zip_dir(old, temp.as_file_mut())?;
    temp.as_file().sync_all()?;
    temp.persist(backup_dir.join(format!("{}.bak.zip", software.version)))?;
    change.commit(&format!("{} {}", catalog_entry.name, target_version))?;
    // 旧版本目录在切换成功后删除；删不掉（被占用）不影响结果，但必须在事件里说清楚，
    // 否则磁盘上悄悄留着一份孤儿旧目录，用户无从得知。
    let leftover = old.try_exists().unwrap_or(false).then(|| old.display().to_string());
    sink.emit_ser(
        "install-progress",
        serde_json::json!({
            "install_id": install_id,
            "phase": "completed",
            "installed_id": software.id,
            "leftover_path": leftover,
        }),
    );
    Ok(())
}

async fn stop_for_version_change(
    manager: &SoftwareManager,
    software: &InstalledSoftware,
) -> anyhow::Result<()> {
    let current = manager.find_installed(&software.id)
        .ok_or_else(|| anyhow::anyhow!("安装记录已移除"))?;
    anyhow::ensure!(
        !matches!(current.status, SoftwareStatus::Starting | SoftwareStatus::Initializing | SoftwareStatus::Stopping),
        "实例正在启停，请稍后重试"
    );
    if current.status == SoftwareStatus::Running {
        let pid = current.pid.ok_or_else(|| anyhow::anyhow!("进程状态为运行中但无 PID，无法停止"))?;
        let (ok, _) = tokio::task::spawn_blocking(move || lifecycle::stop_one(pid)).await?;
        anyhow::ensure!(ok, "停止当前版本进程失败（PID {} 仍在运行），请先手动停止", pid);
        manager.update_runtime_fields(&current.id, SoftwareStatus::Stopped, None, None, None, None)?;
        lifecycle::unregister(&current.id);
    } else {
        anyhow::ensure!(!current.pid.is_some_and(health_check::is_process_alive), "请先停止当前实例");
    }
    Ok(())
}

/// 从源目录复制 data_dirs（目录递归）+ config_file_path 指向的文件到新目录。
/// 目标父目录不存在则创建；跳过源不存在的路径。
/// data_dirs 可能返回绝对路径（旧 install_path 内），先归一化为相对路径再映射到新目录。
fn copy_paths_to_new(
    src_path: &std::path::Path,
    old_install_path: &std::path::Path,
    new_install_path: &std::path::Path,
    data_dirs: &[std::path::PathBuf],
    config_file_path: &Option<std::path::PathBuf>,
) -> anyhow::Result<()> {
    for rel in data_dirs {
        let rel = rel.strip_prefix(old_install_path).unwrap_or(rel);
        // 外部数据目录保持原位。绝对路径 join 会丢弃基目录并造成自拷贝。
        if rel.is_absolute() { continue; }
        let src = src_path.join(rel);
        if src.exists() {
            let dst = new_install_path.join(rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| anyhow::anyhow!("创建目标目录失败 {}: {}", parent.display(), e))?;
            }
            copy_dir_recursive(&src, &dst)?;
        }
    }

    if let Some(rel) = config_file_path {
        // 与 data_dirs 一致：绝对路径（旧 install_path 内）先归一化为相对路径，否则 join 静默失效
        let rel = rel.strip_prefix(old_install_path).unwrap_or(rel);
        if rel.is_absolute() { return Ok(()); }
        let src = src_path.join(rel);
        if src.exists() {
            let dst = new_install_path.join(rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| anyhow::anyhow!("创建目标目录失败 {}: {}", parent.display(), e))?;
            }
            std::fs::copy(&src, &dst)
                .map_err(|e| anyhow::anyhow!("复制配置文件失败 {}: {}", dst.display(), e))?;
        }
    }
    Ok(())
}

/// 递归复制目录（std::fs，无第三方依赖）
fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dst)
        .map_err(|e| anyhow::anyhow!("创建目录失败 {}: {}", dst.display(), e))?;
    for entry in std::fs::read_dir(src)
        .map_err(|e| anyhow::anyhow!("读取目录失败 {}: {}", src.display(), e))?
    {
        let entry = entry.map_err(|e| anyhow::anyhow!("读取目录项失败: {}", e))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)
                .map_err(|e| anyhow::anyhow!("复制文件失败 {}: {}", to.display(), e))?;
        }
    }
    Ok(())
}

/// 递归把目录压缩进**已打开的写入器**（Deflated）。zip 内条目为相对路径，统一 `/` 分隔。
/// 空目录跳过（备份目录树由文件承载，空目录无保留价值）。
///
/// 接收写入器而不是目标路径：Windows 下 `tempfile::NamedTempFile` 持有独占句柄
/// （`share_mode(0)`），对它已打开的文件再 `File::create(path)` 会被拒绝
/// （Sharing Violation / os error 32）。调用方传 `temp.as_file_mut()` 即可，
/// Windows 与 Unix 走同一条路径。
fn zip_dir<W: std::io::Write + std::io::Seek>(src: &std::path::Path, writer: W) -> std::io::Result<W> {
    let mut zip = zip::ZipWriter::new(writer);
    let opts =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut files = 0;
    for entry in walkdir::WalkDir::new(src) {
        let entry = entry?;
        let path = entry.path();
        if path == src || path.is_dir() {
            continue;
        }
        let rel = path.strip_prefix(src).unwrap_or(path);
        let name = rel.to_string_lossy().replace('\\', "/");
        zip.start_file(&name, opts)?;
        std::io::copy(&mut std::fs::File::open(path)?, &mut zip)?;
        files += 1;
    }
    if files == 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "源目录为空"));
    }
    Ok(zip.finish()?)
}

/// 解压 zip 到 dst_dir（完整目录树）。跳过目录条目；覆盖写（以解压文件为准）。
fn unzip_to(zip_path: &std::path::Path, dst_dir: &std::path::Path) -> std::io::Result<()> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    let mut files = 0;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        if file.is_dir() {
            continue;
        }
        let rel = file.enclosed_name().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "备份含无效文件名")
        })?;
        let outpath = dst_dir.join(rel);
        if let Some(parent) = outpath.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&outpath)?;
        std::io::copy(&mut file, &mut out)?;
        files += 1;
    }
    if files == 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "备份不含文件"));
    }
    Ok(())
}

/// 安装用户上传的自定义压缩包
#[tauri::command]
pub async fn install_custom(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
    params: CustomInstallParams,
) -> Result<String, String> {
    let install_id = uuid::Uuid::new_v4().to_string();
    oplog_begin!("install_custom", &params.name);
    installer::register_install_audit(&install_id, "install_custom", &params.name, "");
    let manager_arc: Arc<SoftwareManager> = manager.inner().clone();
    let install_id_for_task = install_id.clone();
    let sink = manager_arc.track_install(&install_id, ctx.sink.clone());
    tauri::async_runtime::spawn(async move {
        installer::install_custom(sink, manager_arc, params, install_id_for_task).await;
    });
    Ok(install_id)
}

/// 卸载已安装软件
///
/// 流程：
/// 1. 复查卸载安全性（防止前端绕过 check_uninstall_safety 直接调用）
/// 2. 强杀兜底（防意外残留 PID）
/// 3. 从 installed.json 移除记录 + 删除安装目录
/// 4. emit "software-uninstalled" 事件
#[tauri::command]
pub async fn uninstall_software(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
    installed_id: String,
) -> Result<bool, String> {
    let software = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let target = software.name.clone();
    let detail = String::new();

    audited_async!("uninstall", target, detail, {
        let report =
            uninstall_guard::check_uninstall_safety(&software).map_err(|e| e.to_string())?;
        if !report.safe {
            let reasons = report
                .blockers
                .iter()
                .map(|b| b.kind.clone())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("卸载被阻止：{}", reasons));
        }

        // 强杀兜底（防意外残留 PID）
        if let Some(pid) = software.pid {
            if health_check::is_process_alive(pid) {
                let _ = lifecycle::stop_one(pid);
            }
        }
        lifecycle::unregister(&installed_id);

        // 删除记录 + 安装目录。
        // ponytail: remove_installed 内含 remove_dir_all 删整个安装目录（可能数百 MB），
        // 同步执行会阻塞 async worker → 前端 await 挂起、卸载框不关。移入 spawn_blocking。
        let manager_arc: Arc<SoftwareManager> = manager.inner().clone();
        let id_for_remove = installed_id.clone();
        tokio::task::spawn_blocking(move || manager_arc.remove_installed(&id_for_remove))
            .await
            .map_err(|e| format!("卸载线程异常: {}", e))?
            .map_err(|e| e.to_string())?;

        ctx.sink.clone().emit_ser("software-uninstalled", &installed_id);
        Ok(true)
    })
}

// ===== 启停命令（任务 10.1）=====

/// 启动软件
///
/// 流程：状态转换校验 → PID 残留校验 → 异步 spawn 启动任务
/// （构造 StartCommand → 首次初始化 → spawn 子进程 → 注册 PID →
///   emit Starting → 异步健康检查 → emit Running/Error）
#[tauri::command]
pub async fn start_software(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
    installed_id: String,
    init_password: Option<String>,
) -> Result<(), String> {
    let software = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let audit_target = software.name.clone();
    let audit_detail = format!("{} ({})", software.version, software.id);
    oplog_begin!("start", &audit_target, &audit_detail);

    // PID 残留校验：旧 PID 仍存活则拒绝启动（纯读，先于任何状态变更）
    if let Some(pid) = software.pid {
        if health_check::is_process_alive(pid) {
            let msg = format!("进程 {} 仍在运行，请先停止", pid);
            oplog_fail!("start", &audit_target, &audit_detail, &msg);
            return Err(msg);
        }
    }

    // P1-2 启动竞态修复：原子「校验 + 占位 Starting」。
    // 历史上校验在命令入口、置 Starting 在 spawn 后的异步任务里（do_start_software
    // 之前还要跑依赖编排 + 首次初始化，最长 180s），间隙内并发第二次 start 可通过
    // 校验 → 双进程/端口冲突。现在写锁内一次完成，重复启动被 Starting 状态拒绝。
    if let Err(e) = manager.try_reserve_start(&installed_id) {
        oplog_fail!("start", &audit_target, &audit_detail, &e);
        return Err(e.to_string());
    }

    let manager_arc: Arc<SoftwareManager> = manager.inner().clone();
    let installed_id_for_task = installed_id.clone();
    // spawn 需 'static：先构造 owned 的事件通道再 move 进去。
    let sink = ctx.sink.clone();
    let audit_target_task = audit_target.clone();
    let audit_detail_task = audit_detail.clone();

    // 异步执行启动流程，命令本身立即返回
    tauri::async_runtime::spawn(async move {
        // 依赖编排：先按拓扑序拉起未运行的依赖，再启动自身
        if let Err(e) = ensure_dependencies(&manager_arc, &sink, &installed_id_for_task).await
        {
            let msg = format!("依赖编排失败：{}", e);
            oplog_fail!("start", &audit_target_task, &audit_detail_task, &msg);
            tracing::warn!(error = %e, installed_id = %installed_id_for_task, "依赖编排失败");
            let _ = manager_arc.update_runtime_fields(
                &installed_id_for_task,
                SoftwareStatus::Error,
                None,
                None,
                None,
                Some(msg.clone()),
            );
            lifecycle::emit_status_changed(
                &sink,
                &installed_id_for_task,
                SoftwareStatus::Error,
                None,
                Some(msg.clone()),
            );
            return;
        }
        let result = do_start_software(
            &manager_arc,
            &sink,
            &installed_id_for_task,
            init_password,
        )
        .await;
        oplog_result!("start", &audit_target_task, &audit_detail_task, result);
        if let Err(e) = result {
            let _ = manager_arc.update_runtime_fields(
                &installed_id_for_task,
                SoftwareStatus::Error,
                None,
                None,
                None,
                Some(format!("启动失败：{}", e)),
            );
            lifecycle::emit_status_changed(
                &sink,
                &installed_id_for_task,
                SoftwareStatus::Error,
                None,
                Some(format!("启动失败：{}", e)),
            );
            tracing::error!(
                error = %e,
                installed_id = %installed_id_for_task,
                "start_software failed",
            );
        }
    });

    Ok(())
}

/// 更新软件的依赖清单（需已安装的软件 id；自动去重、剔除自引用与不存在项）。
#[tauri::command]
pub async fn update_software_deps(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    depends_on: Vec<String>,
) -> Result<InstalledSoftware, String> {
    manager
        .update_dependencies(&installed_id, depends_on)
        .map_err(|e| e.to_string())?;
    manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))
}

/// 解析某软件的依赖拓扑（分层 + 环检测），供前端依赖图/启动预览。返回被拉起的依赖顺序。
#[tauri::command]
pub async fn resolve_software_deps(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
) -> Result<serde_json::Value, String> {
    let manager_arc: Arc<SoftwareManager> = manager.inner().clone();
    let software = manager_arc
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let deps_ids: Vec<String> = software.depends_on.clone();
    let deps = |n: &str| -> Vec<String> {
        manager_arc
            .find_installed(n)
            .map(|sw| sw.depends_on)
            .unwrap_or_default()
    };
    let tiebreak: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    // 闭包展开
    let mut visited: Vec<String> = Vec::new();
    let mut stack: Vec<String> = vec![installed_id.clone()];
    while let Some(id) = stack.pop() {
        if visited.contains(&id) {
            continue;
        }
        visited.push(id.clone());
        for dep in deps(&id) {
            stack.push(dep);
        }
    }
    let plan = opx_core::utils::topo::topo_layers(&visited, deps, &tiebreak);
    let missing: Vec<String> = visited
        .iter()
        .filter(|id| id.as_str() != installed_id && manager_arc.find_installed(id).is_none())
        .cloned()
        .collect();
    Ok(serde_json::json!({
        "layers": plan.layers,
        "cycle": plan.cycle,
        "missing": missing,
        "direct": deps_ids,
    }))
}

/// 单个配置端口的诊断状态
#[derive(Debug, Clone, serde::Serialize)]
pub struct PortStatus {
    pub port: u16,
    /// listening=本软件正常监听 / conflict=被其他进程占用 / not-listening=未监听 / unknown=已监听但宿主未知
    pub state: String,
    pub owner_pid: Option<u32>,
    pub owner_name: Option<String>,
}

/// 某软件的端口图谱报告
#[derive(Debug, Clone, serde::Serialize)]
pub struct PortReport {
    /// 配置声明的端口及诊断
    pub configured: Vec<PortStatus>,
    /// 本软件进程实际监听的所有端口（含配置外的）
    pub listening: Vec<u16>,
}

/// 采集某软件的端口监听与冲突诊断（仅运行中实例有意义）。
#[tauri::command]
pub async fn get_software_port_report(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
) -> Result<PortReport, String> {
    let software = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;

    // 1. 配置端口（自定义软件走 custom_start_command，无 provider）
    let providers_list = providers::all_providers();
    let provider = providers_list.iter().find(|p| p.key() == software.key);
    let configured_ports = collect_configured_ports(&software, provider.map(|p| &**p));

    // 2. 实际监听（命令失败降级为空集）
    let entries = crate::services::software_manager::netutils::listen_entries();
    let my_pid = software.pid;
    let mut listening: Vec<u16> = entries
        .iter()
        .filter(|e| my_pid.map_or(false, |p| e.pid == Some(p)))
        .map(|e| e.port)
        .collect();
    listening.sort_unstable();
    listening.dedup();

    // 3. 配置端口 × 监听集 → 诊断
    let mut configured = Vec::new();
    for port in configured_ports {
        let owner = entries.iter().find(|e| e.port == port);
        let (state, owner_pid, owner_name) = match owner {
            None => ("not-listening", None, None),
            Some(e) => match (my_pid, e.pid) {
                (Some(mine), Some(op)) if mine == op => ("listening", Some(op), None),
                (_, Some(op)) => (
                    "conflict",
                    Some(op),
                    crate::services::software_manager::process_monitor::process_name(op),
                ),
                (_, None) => ("unknown", None, None),
            },
        };
        configured.push(PortStatus {
            port,
            state: state.to_string(),
            owner_pid,
            owner_name,
        });
    }

    Ok(PortReport {
        configured,
        listening,
    })
}

/// 停止软件
#[tauri::command]
pub async fn stop_software(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
    installed_id: String,
) -> Result<bool, String> {
    let software = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let target = software.name.clone();
    let detail = format!("{} ({})", software.version, software.id);

    audited_async!("stop", target, detail, {
        lifecycle::validate_stop_transition(software.status.clone()).map_err(|e| e.to_string())?;
        let sink = ctx.sink.clone();

        // 无 PID（如初始化失败卡住时）：直接设为 Stopped 返回
        let pid = match software.pid {
            Some(p) => p,
            None => {
                manager
                    .update_runtime_fields(
                        &installed_id,
                        SoftwareStatus::Stopped,
                        None,
                        None,
                        Some(Local::now().naive_local()),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                lifecycle::unregister(&installed_id);
                lifecycle::emit_status_changed(
                    &sink,
                    &installed_id,
                    SoftwareStatus::Stopped,
                    None,
                    None,
                );
                return Ok(true);
            }
        };

        // 更新状态为 Stopping
        manager
            .update_runtime_fields(
                &installed_id,
                SoftwareStatus::Stopping,
                None,
                None,
                None,
                None,
            )
            .map_err(|e| e.to_string())?;
        lifecycle::emit_status_changed(&sink, &installed_id, SoftwareStatus::Stopping, None, None);

        let pid_for_status = pid;
        // P1-3：优先语义化优雅停止（provider 关闭命令），失败/超时回退强杀；
        // 外层 30s 超时给优雅停止命令（最长 15s）留足余量。
        let stop_sw = software.clone();
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            tokio::task::spawn_blocking(move || graceful_stop_software(&stop_sw, pid)),
        )
        .await;

        let graceful = match result {
            Ok(Ok((true, _))) => true,
            other => {
                tracing::warn!(installed_id = %installed_id, pid = pid_for_status,
                stop_result = ?other, "stop_one incomplete/unexpected");
                false
            }
        };

        let manager_arc: Arc<SoftwareManager> = manager.inner().clone();
        let installed_id_clone = installed_id.clone();

        // 停止成功：置 Stopped。停止失败（进程仍存活）：如实反馈 Error，保留 pid 供下次 stop，
        // 避免 UI 假报"已停止"导致进程残留占用端口。
        if graceful {
            manager_arc
                .update_runtime_fields(
                    &installed_id_clone,
                    SoftwareStatus::Stopped,
                    None,
                    None,
                    Some(Local::now().naive_local()),
                    None,
                )
                .map_err(|e| e.to_string())?;
            lifecycle::unregister(&installed_id_clone);
            lifecycle::emit_status_changed(
                &sink,
                &installed_id_clone,
                SoftwareStatus::Stopped,
                None,
                None,
            );
            tracing::info!(installed_id = %installed_id_clone, pid = pid_for_status, "software stopped");
            Ok(graceful)
        } else {
            let msg = format!(
                "进程 PID {} 未能停止，可能仍在运行并占用端口，请重试或手动结束该进程。",
                pid_for_status
            );
            manager_arc
                .update_runtime_fields(
                    &installed_id_clone,
                    SoftwareStatus::Error,
                    Some(pid_for_status),
                    None,
                    None,
                    Some(msg.clone()),
                )
                .map_err(|e| e.to_string())?;
            lifecycle::emit_status_changed(
                &sink,
                &installed_id_clone,
                SoftwareStatus::Error,
                Some(pid_for_status),
                Some(msg.clone()),
            );
            tracing::error!(installed_id = %installed_id_clone, pid = pid_for_status, "software stop failed, process may still hold ports");
            Err(msg)
        }
    })
}

/// 重启软件
#[tauri::command]
pub async fn restart_software(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
    installed_id: String,
    init_password: Option<String>,
) -> Result<(), String> {
    let software = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let target = software.name.clone();
    let detail = format!("{} ({})", software.version, software.id);

    audited_async!("restart", target, detail, {
        let should_stop = software.status == SoftwareStatus::Running
            || software.status == SoftwareStatus::Starting;
        if should_stop {
            let pid = software.pid.ok_or_else(|| "无 PID".to_string())?;
            // P1-3：重启前的停止也走语义化优雅停止，避免强杀数据库
            let restart_sw = software.clone();
            let _ = tokio::task::spawn_blocking(move || graceful_stop_software(&restart_sw, pid))
                .await
                .map_err(|e| format!("停止失败: {}", e))?;
            manager
                .update_runtime_fields(
                    &installed_id,
                    SoftwareStatus::Stopped,
                    None,
                    None,
                    None,
                    None,
                )
                .map_err(|e| e.to_string())?;
            lifecycle::unregister(&installed_id);
        }

        // 再启动
        let sink = ctx.sink.clone();
        let installed_id_clone = installed_id.clone();
        let manager_arc: Arc<SoftwareManager> = manager.inner().clone();
        if let Err(e) =
            do_start_software(&manager_arc, &sink, &installed_id_clone, init_password).await
        {
            // 启动失败（如端口占用）：置为 Error 并 emit，让管理页显示失败原因
            let msg = format!("启动失败：{}", e);
            let _ = manager_arc.update_runtime_fields(
                &installed_id_clone,
                SoftwareStatus::Error,
                None,
                None,
                None,
                Some(msg.clone()),
            );
            lifecycle::emit_status_changed(
                &sink,
                &installed_id_clone,
                SoftwareStatus::Error,
                None,
                Some(msg.clone()),
            );
            return Err(msg);
        }
        Ok(())
    })
}

/// 查询单个软件状态
#[tauri::command]
pub async fn get_software_status(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
) -> Result<SoftwareStatus, String> {
    let sw = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    Ok(sw.status)
}

// ===== 配置编辑命令（任务 10.2）=====

/// 获取指定软件的表单 schema
/// 自定义软件返回 None（无统一表单）
#[tauri::command]
pub async fn get_config_schema(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
) -> Result<Option<ConfigSchema>, String> {
    let software = load_software_for_id(&installed_id)?;
    if software.is_custom {
        return Ok(None);
    }
    let providers_list = providers::all_providers();
    let provider = providers_list
        .iter()
        .find(|p| p.key() == software.key)
        .ok_or_else(|| format!("未找到 provider: {}", software.key))?;
    let mut schema = match provider.config_schema() {
        Some(s) => s,
        None => return Ok(None),
    };

    // JDK 选择字段填充：凡 config_schema 含 key=="jdk" 的 Select 字段（nacos/kafka/elasticsearch 等 Java 中间件），
    // 动态列出已装 JDK/JRE 作为 Select options。provider 的 config_schema 是静态的，options 为空，需在此处填充。
    let has_jdk_field = schema.fields.iter().any(|f| f.key == "jdk");
    if has_jdk_field {
        fill_jdk_options(&mut schema, manager.inner(), provider.min_jdk_version());
    }
    // 注：nacos 的 mysql_* 连接字段是否显示，交由 schema.field_rules（visible_when storage=mysql）
    // 在前端按表单实时值切换，避免此处按已保存 config 静态剥离导致改 storage 后字段不出现。

    Ok(Some(schema))
}

/// 解析 JDK/JRE 版本串的主版本号：
/// - 以 "1." 开头取第二段（"1.8.0" → 8）
/// - 否则取首段（"17.0.12" → 17、"21" → 21）
fn parse_jdk_major(version: &str) -> Option<u32> {
    let v = version.trim();
    if let Some(rest) = v.strip_prefix("1.") {
        rest.split('.').next().and_then(|s| s.parse::<u32>().ok())
    } else {
        v.split(['.', '-'])
            .next()
            .and_then(|s| s.parse::<u32>().ok())
    }
}

/// 把已装 JDK/JRE 填充进 schema 中 key=="jdk" 的 Select 字段：
/// - options 存 installed_id（稳定标识，便携版路径变动不影响）
/// - labels 存 "name (version) [JDK/JRE]"（与 SpringBoot 应用选择一致）
/// 供 Nacos 等需选 JDK 的软件复用。找不到 JDK 时保留空 options（前端显示"未安装 JDK"）。
/// `min_jdk_version` 用于过滤低于软件最低要求的 JDK/JRE（如 Kafka 隐藏 <11、ES 隐藏 <17）。
fn fill_jdk_options(
    schema: &mut ConfigSchema,
    manager: &SoftwareManager,
    min_jdk_version: Option<u32>,
) {
    let jdks: Vec<InstalledSoftware> = manager
        .get_installed()
        .into_iter()
        .filter(|s| s.key == "jdk" || s.key == "jre")
        .filter(|s| match min_jdk_version {
            Some(min) => parse_jdk_major(&s.version)
                .map(|mj| mj >= min)
                .unwrap_or(false),
            None => true,
        })
        .collect();
    if jdks.is_empty() {
        return;
    }
    let ids: Vec<String> = jdks.iter().map(|s| s.id.clone()).collect();
    let labels: Vec<String> = jdks
        .iter()
        .map(|s| {
            format!(
                "{} ({}) {}",
                s.name,
                s.version,
                if s.key == "jdk" { "[JDK]" } else { "[JRE]" }
            )
        })
        .collect();
    for field in &mut schema.fields {
        if field.key == "jdk" {
            if let ConfigFieldType::Select {
                options,
                labels: lbls,
                ..
            } = &mut field.field_type
            {
                *options = ids.clone();
                *lbls = labels.clone();
                // 默认选中第一个 JDK（若默认值为空）
                if field
                    .default_value
                    .as_str()
                    .map(|s| s.is_empty())
                    .unwrap_or(true)
                {
                    field.default_value = serde_json::json!(ids[0]);
                }
            }
        }
    }
}

/// 读表单数据：优先从 installed.json 的 config 字段读（权威来源），
/// 缺失字段用 schema default_value 兜底
#[tauri::command]
pub async fn read_config_form(installed_id: String) -> Result<FormData, String> {
    let software = load_software_for_id(&installed_id)?;
    if software.is_custom {
        return Err("自定义软件无表单 schema".to_string());
    }
    let providers_list = providers::all_providers();
    let provider = providers_list
        .iter()
        .find(|p| p.key() == software.key)
        .ok_or_else(|| format!("未找到 provider: {}", software.key))?;
    let schema = provider
        .config_schema()
        .ok_or_else(|| "该软件无表单 schema".to_string())?;

    // 从 installed.json 的 config 字段读，缺失用 default_value
    let mut form = FormData::new();
    for field in &schema.fields {
        let mut value = software
            .config
            .get(&field.key)
            .cloned()
            .unwrap_or_else(|| field.default_value.clone());
        // 归一化 innodb_buffer_pool_size：前端 Number 输入不认 "128M" 字符串，
        // 把已存储的带 M/G 后缀值转为纯数字，避免 v-model.number 得 NaN
        if field.key == "innodb_buffer_pool_size" {
            if let Some(s) = value.as_str() {
                let stripped = s.trim_end_matches('M').trim_end_matches('G');
                if let Ok(n) = stripped.parse::<i64>() {
                    value = serde_json::json!(n);
                }
            }
        }
        form.insert(field.key.clone(), value);
    }
    Ok(form)
}

/// 写表单数据：把表单字段写回配置文件，并同步更新 installed.json 的 config
#[tauri::command]
pub async fn write_config_form(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    mut data: FormData,
) -> Result<(), String> {
    let software = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let target = format!("{} ({})", software.name, installed_id);
    let detail = String::new();

    audited_async!("config_form", target, detail, {
        if software.is_custom {
            return Err("自定义软件无表单 schema".to_string());
        }
        let providers_list = providers::all_providers();
        let provider = providers_list
            .iter()
            .find(|p| p.key() == software.key)
            .ok_or_else(|| format!("未找到 provider: {}", software.key))?;
        let schema = provider
            .config_schema()
            .ok_or_else(|| "该软件无表单 schema".to_string())?;

        // 归一化 innodb_buffer_pool_size：前端 Number 输入传纯数字（如 512），
        // MySQL 要求带 M/G 单位后缀；若值不含单位则自动追加 "M"
        if let Some(v) = data.get("innodb_buffer_pool_size") {
            let needs_suffix = match v {
                serde_json::Value::Number(_) => true,
                serde_json::Value::String(s) => !s.ends_with('M') && !s.ends_with('G'),
                _ => false,
            };
            if needs_suffix {
                let num_str = match v {
                    serde_json::Value::Number(n) => n.to_string(),
                    serde_json::Value::String(s) => s.clone(),
                    _ => String::new(),
                };
                if !num_str.is_empty() {
                    data.insert(
                        "innodb_buffer_pool_size".to_string(),
                        serde_json::Value::String(format!("{}M", num_str)),
                    );
                }
            }
        }

        let cctx = ConfigContext {
            install_path: software.install_path.clone(),
            version: software.version.clone(),
            config: software.config.clone(),
        };
        // MinIO/RustFS 无配置文件（config_file_path 返回 None），此时仅更新 installed.json 的 config 字段
        if let Some(file_path) = provider.config_file_path(&cctx) {
            let full_path = std::path::Path::new(&software.install_path).join(file_path);
            config_editor::write_form_to_config(&full_path, &schema, &data)
                .map_err(|e| e.to_string())?;
        }

        // 同步 config 到 installed.json
        let mut new_config = software.config.clone();
        if let Some(obj) = new_config.as_object_mut() {
            for (k, v) in &data {
                // 跳过 ephemeral 字段（如 MySQL 初始化密码），绝不写入 installed.json（不落盘）
                if schema.ephemeral_keys.iter().any(|ek| ek == k) {
                    continue;
                }
                obj.insert(k.clone(), v.clone());
            }
        }
        manager
            .update_config(&installed_id, new_config)
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// 读配置文件源码（整个文件内容）
#[tauri::command]
pub async fn read_config_source(installed_id: String) -> Result<String, String> {
    let software = load_software_for_id(&installed_id)?;
    let providers_list = providers::all_providers();
    let provider = providers_list
        .iter()
        .find(|p| p.key() == software.key)
        .ok_or_else(|| format!("未找到 provider: {}", software.key))?;
    let cctx = ConfigContext {
        install_path: software.install_path.clone(),
        version: software.version.clone(),
        config: software.config.clone(),
    };
    let file_path = provider
        .config_file_path(&cctx)
        .ok_or_else(|| "该软件无配置文件".to_string())?;
    let full_path = std::path::Path::new(&software.install_path).join(file_path);
    config_editor::read_config_source(&full_path).map_err(|e| e.to_string())
}

/// 写配置文件源码（整个文件内容，含备份 + 原子写）
#[tauri::command]
pub async fn write_config_source(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    content: String,
) -> Result<(), String> {
    let software = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let target = format!("{} ({})", software.name, installed_id);
    let detail = String::new();

    audited_async!("config_source", target, detail, {
        let providers_list = providers::all_providers();
        let provider = providers_list
            .iter()
            .find(|p| p.key() == software.key)
            .ok_or_else(|| format!("未找到 provider: {}", software.key))?;
        let cctx = ConfigContext {
            install_path: software.install_path.clone(),
            version: software.version.clone(),
            config: software.config.clone(),
        };
        let file_path = provider
            .config_file_path(&cctx)
            .ok_or_else(|| "该软件无配置文件".to_string())?;
        let full_path = std::path::Path::new(&software.install_path).join(file_path);
        config_editor::write_config_source(&full_path, &content).map_err(|e| e.to_string())
    })
}

/// 辅助：按 installed_id 从 installed.json 读单条记录（不依赖 State）
/// 适用于不需要修改 installed.json 的只读命令（如 get_config_schema、read_config_form）
fn load_software_for_id(installed_id: &str) -> Result<InstalledSoftware, String> {
    let path = opx_core::utils::paths::config_dir().join("installed.json");
    let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let list: opx_core::models::software::InstalledSoftwareList =
        serde_json::from_str(&content).map_err(|e| e.to_string())?;
    let mut sw = list
        .software
        .into_iter()
        .find(|s| s.id == installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    sw.install_path = opx_core::utils::paths::resolve_install_path(&sw.install_path)
        .to_string_lossy()
        .to_string();
    Ok(sw)
}

// ===== 卸载校验 + 自定义启动命令 + 启动设置命令（任务 10.3）=====

/// 检查卸载是否安全
/// - 运行中/启动中/停止中/初始化中 → 阻止
/// - JRE 且是默认或被依赖 → 阻止
#[tauri::command]
pub async fn check_uninstall_safety(installed_id: String) -> Result<UninstallSafetyReport, String> {
    let software = load_software_for_id(&installed_id)?;
    uninstall_guard::check_uninstall_safety(&software).map_err(|e| e.to_string())
}

/// 检查 JRE 是否被使用（默认 JRE / 被 SpringBoot 应用依赖）
#[tauri::command]
pub async fn check_jre_in_use(jre_installed_id: String) -> Result<JreUsageReport, String> {
    uninstall_guard::check_jre_in_use(&jre_installed_id).map_err(|e| e.to_string())
}

/// 获取自定义软件的启动命令配置
/// 标准软件返回 None
#[tauri::command]
pub async fn get_custom_start_command(
    installed_id: String,
) -> Result<Option<CustomStartCommand>, String> {
    let software = load_software_for_id(&installed_id)?;
    Ok(software.custom_start_command)
}

/// 保存自定义软件的启动命令
/// 复用 SoftwareManager::set_custom_start_command（含写锁 + 持久化）
#[tauri::command]
pub async fn save_custom_start_command(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    cmd: CustomStartCommand,
) -> Result<(), String> {
    let name = manager
        .find_installed(&installed_id)
        .map(|s| s.name)
        .unwrap_or_default();
    let target = format!("{} ({})", name, installed_id);
    audited_async!("save_start_command", target, "", {
        manager
            .set_custom_start_command(&installed_id, cmd)
            .map_err(|e| e.to_string())
    })
}

/// 列出内置自定义模板
/// 返回简化 JSON（前端按 id 选择模板后填表）
#[tauri::command]
pub async fn list_custom_templates() -> Result<Vec<serde_json::Value>, String> {
    let templates = custom_templates::builtin_templates();
    Ok(templates
        .iter()
        .map(|t| {
            serde_json::json!({
                "id": t.id,
                "name_i18n": t.name_i18n,
                "executable": t.executable,
                "args": t.args,
                "config_file_relative": t.config_file_relative,
            })
        })
        .collect())
}

/// 保存启动设置（auto_start + startup_order + auto_restart）
#[tauri::command]
pub async fn save_startup_settings(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    auto_start: bool,
    order: u32,
    auto_restart: bool,
) -> Result<(), String> {
    let name = manager
        .find_installed(&installed_id)
        .map(|s| s.name)
        .unwrap_or_default();
    let target = format!("{} ({})", name, installed_id);
    audited_async!("save_startup", target, "", {
        manager
            .update_startup_settings(&installed_id, auto_start, order, auto_restart)
            .map_err(|e| e.to_string())
    })
}

/// 列出配置文件的备份列表
#[tauri::command]
pub async fn list_config_backups(installed_id: String) -> Result<Vec<serde_json::Value>, String> {
    let software = load_software_for_id(&installed_id)?;
    let providers_list = providers::all_providers();
    let provider = providers_list
        .iter()
        .find(|p| p.key() == software.key)
        .ok_or_else(|| format!("未找到 provider: {}", software.key))?;
    let cctx = ConfigContext {
        install_path: software.install_path.clone(),
        version: software.version.clone(),
        config: software.config.clone(),
    };
    let file_path = provider
        .config_file_path(&cctx)
        .ok_or_else(|| "该软件无配置文件".to_string())?;
    let full_path = std::path::Path::new(&software.install_path).join(file_path);
    let backup_dir = full_path.parent().unwrap().join("backups");
    if !backup_dir.exists() {
        return Ok(Vec::new());
    }
    let filename = full_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let suffix = format!("_{}", filename);
    let mut entries: Vec<_> = std::fs::read_dir(&backup_dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .map(|n| n.ends_with(&suffix))
                .unwrap_or(false)
        })
        .collect();
    entries.sort_by_key(|e| e.file_name());
    let backups: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            let meta = e.metadata().ok();
            serde_json::json!({
                "name": e.file_name().to_string_lossy(),
                "size": meta.as_ref().map(|m| m.len()).unwrap_or(0),
                "modified": meta.and_then(|m| m.modified().ok())
                    .map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs())
                    .unwrap_or(0),
            })
        })
        .collect();
    Ok(backups)
}

/// 从备份还原配置文件（覆盖当前配置，原始文件另存为新备份）
#[tauri::command]
pub async fn restore_config_backup(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    backup_name: String,
) -> Result<(), String> {
    let software = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let target = format!("{} ({})", software.name, installed_id);
    let detail = String::new();

    audited_async!("restore_backup", target, detail, {
        let providers_list = providers::all_providers();
        let provider = providers_list
            .iter()
            .find(|p| p.key() == software.key)
            .ok_or_else(|| format!("未找到 provider: {}", software.key))?;
        let cctx = ConfigContext {
            install_path: software.install_path.clone(),
            version: software.version.clone(),
            config: software.config.clone(),
        };
        let file_path = provider
            .config_file_path(&cctx)
            .ok_or_else(|| "该软件无配置文件".to_string())?;
        let full_path = std::path::Path::new(&software.install_path).join(file_path);
        config_editor::restore_config(&full_path, &backup_name).map_err(|e| e.to_string())
    })
}

/// 采样进程的 CPU / 内存使用
#[tauri::command]
pub fn sample_process_resources(
    pids: Vec<u32>,
) -> Result<Vec<crate::services::software_manager::process_monitor::ProcessSample>, String> {
    Ok(crate::services::software_manager::process_monitor::sample_processes(&pids))
}

// ===== C 扩展：日志查看器 + 备份/恢复 命令（任务 T2 / T3）=====

/// 获取某实例的日志来源列表（StdoutRedirect / ProviderFile）
#[tauri::command]
pub async fn get_log_sources(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
) -> Result<Vec<LogSource>, String> {
    let sw = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    log_viewer::list_log_sources(&sw).map_err(|e| e.to_string())
}

/// 读取日志（tail / 增量 / 历史分页 + 关键字/正则/级别过滤）
///
/// - offset = None → tail 末尾 limit 行（默认 2000）
/// - offset = Some(o), before = false → 从字节 o 向前（朝 EOF）读取增量
/// - offset = Some(o), before = true  → 读取字节 o 之前（朝文件头）的 limit 行（历史分页）
#[tauri::command]
pub async fn read_log(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    source_index: usize,
    archive_index: Option<usize>,
    offset: Option<u64>,
    before: Option<bool>,
    limit: Option<u64>,
    keyword: Option<String>,
    regex: bool,
    level: Option<String>,
) -> Result<LogChunk, String> {
    let limit = limit.map(|l| l as usize).unwrap_or(2000);
    let before = before.unwrap_or(false);
    let archive_index = archive_index.unwrap_or(0);
    let sw = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    log_viewer::read_log(
        &sw,
        source_index,
        offset,
        before,
        limit,
        keyword.as_deref(),
        regex,
        level.as_deref(),
        archive_index,
    )
    .map_err(|e| e.to_string())
}

/// 下载（拷贝）指定日志源到用户选择的路径
#[tauri::command]
pub async fn download_log(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    source_index: usize,
    dest_path: String,
) -> Result<(), String> {
    let sw = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let sources = log_viewer::list_log_sources(&sw).map_err(|e| e.to_string())?;
    let source = sources
        .get(source_index)
        .ok_or_else(|| format!("日志源索引越界: {}", source_index))?;
    log_viewer::download_log(&source.path, &dest_path).map_err(|e| e.to_string())
}

/// 合并导出：当前日志源 + 历史归档（旧→新）拼接为单一文件
#[tauri::command]
pub async fn export_combined_log(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    source_index: usize,
    dest_path: String,
) -> Result<(), String> {
    let sw = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let sources = log_viewer::list_log_sources(&sw).map_err(|e| e.to_string())?;
    let source = sources
        .get(source_index)
        .ok_or_else(|| format!("日志源索引越界: {}", source_index))?;
    log_viewer::export_combined_source(
        std::path::Path::new(&source.path),
        &source.archives,
        &dest_path,
    )
    .map_err(|e| e.to_string())
}

/// 全局日志关键字搜索（所有已装软件的日志源 + 归档）
#[tauri::command]
pub async fn search_all_logs(
    manager: State<'_, Arc<SoftwareManager>>,
    keyword: String,
    per_source_limit: Option<usize>,
    total_limit: Option<usize>,
) -> Result<Vec<opx_core::models::software::LogHit>, String> {
    Ok(log_viewer::search_all(
        &manager.get_installed(),
        &keyword,
        per_source_limit.unwrap_or(50),
        total_limit.unwrap_or(200),
    ))
}

/// 注册日志文件监听（notify），返回 watcher id（前端用于匹配事件）
#[tauri::command]
pub fn watch_log_file(path: String) -> Result<u64, String> {
    crate::services::software_manager::log_watcher::LogWatcher::register(&path)
        .ok_or_else(|| "日志监听启动失败".to_string())
}

/// 注销日志文件监听
#[tauri::command]
pub fn unwatch_log_file(id: u64) {
    crate::services::software_manager::log_watcher::LogWatcher::unregister(id);
}

/// 审计目标：`软件名 版本`；实例不存在时退回 id（不阻断命令本身）。
fn software_audit_target(manager: &SoftwareManager, installed_id: &str) -> String {
    manager
        .find_installed(installed_id)
        .map(|s| format!("{} {}", s.name, s.version))
        .unwrap_or_else(|| installed_id.to_string())
}

/// 创建快照（压缩 data_dirs → <app_data>/backups/<id>/<ts>.zip，并写 manifest）
#[tauri::command]
pub async fn create_snapshot(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
    installed_id: String,
    mode: BackupMode,
    name: Option<String>,
    note: Option<String>,
) -> Result<SnapshotMeta, String> {
    let target = software_audit_target(&manager, &installed_id);
    let mode_label = format!("{mode:?}");
    let res = backup::create_snapshot(
        &manager,
        &ctx.website,
        &ctx.sink.clone(),
        &installed_id,
        mode,
        name,
        note,
        super::config::read_settings().unwrap_or_default().snapshot_keep.max(1) as usize,
    );
    let detail = match &res {
        Ok(meta) => format!("snapshot={} mode={} size={}", meta.id, mode_label, meta.size_bytes),
        Err(_) => format!("mode={mode_label}"),
    };
    oplog_result!("backup_create", target, detail, res);
    res.map_err(|e| e.to_string())
}

/// 列出某实例的全部快照
#[tauri::command]
pub async fn list_snapshots(installed_id: String) -> Result<Vec<SnapshotMeta>, String> {
    backup::list_snapshots(&installed_id).map_err(|e| e.to_string())
}

/// 恢复快照（运行态需先停服；跨大版本需 force 确认）
#[tauri::command]
pub async fn restore_snapshot(
    manager: State<'_, Arc<SoftwareManager>>,
    ctx: State<'_, AppContext>,
    installed_id: String,
    snapshot_id: String,
    force: bool,
) -> Result<(), String> {
    let target = software_audit_target(&manager, &installed_id);
    let detail = snapshot_id.clone();
    let res = backup::restore_snapshot(&manager, &ctx.website, &installed_id, &snapshot_id, force);
    oplog_result!("backup_restore", target, detail, res);
    res.map_err(|e| e.to_string())
}

/// 删除快照（删 zip + 更新 manifest）
#[tauri::command]
pub async fn delete_snapshot(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    snapshot_id: String,
) -> Result<(), String> {
    let target = software_audit_target(&manager, &installed_id);
    let detail = snapshot_id.clone();
    let res = backup::delete_snapshot(
        &installed_id,
        &snapshot_id,
        super::config::read_settings().unwrap_or_default().snapshot_keep.max(1) as usize,
    );
    oplog_result!("backup_delete", target, detail, res);
    res.map_err(|e| e.to_string())
}

/// 设置某实例的定时备份间隔（分钟；0 关闭）。返回全部配置。
#[tauri::command]
pub async fn set_backup_schedule(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
    minutes: u64,
) -> Result<std::collections::HashMap<String, u64>, String> {
    let target = software_audit_target(&manager, &installed_id);
    let detail = if minutes == 0 {
        "off".to_string()
    } else {
        format!("every {minutes} min")
    };
    let res = backup_scheduler::set_schedule(&installed_id, minutes);
    oplog_result!("backup_schedule", target, detail, res);
    res.map_err(|e| e.to_string())
}

/// 查询某实例的定时备份间隔（分钟；0 表示未启用）
#[tauri::command]
pub async fn get_backup_schedule(installed_id: String) -> Result<u64, String> {
    backup_scheduler::get_schedule(&installed_id).map_err(|e| e.to_string())
}

/// 一键重置（对每个 data_dir 重建空态，含护栏）
#[tauri::command]
pub async fn reset_instance(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
) -> Result<(), String> {
    // 审计目标：软件名 + 版本(id)；查不到则退回 id（不阻断重置本身，由 reset 内部报错）
    let (target, detail) = manager
        .find_installed(&installed_id)
        .map(|s| (s.name.clone(), format!("{} ({})", s.version, s.id)))
        .unwrap_or_else(|| (installed_id.clone(), installed_id.clone()));

    audited_async!("reset", target, detail, {
        backup::reset_instance(&manager, &installed_id).map_err(|e| e.to_string())
    })
}

/// 数字分段版本比较：5.7.44 < 8.0.36；7.4.9 < 7.10.0；
/// 任一段含非数字时退化为字符串比较（v1 < v2）。
///
/// 实现已下沉到 `opx-core::utils::semver::compare_versions`——升级检测与各 provider
/// 的远程版本排序必须共用同一份语义，搬进 core 后 `providers` 也能直接引用而
/// 无需反向依赖壳层 commands。此处 `pub use` 重导出以保持既有调用方零改动。
pub use opx_core::utils::semver::compare_versions;

/// 计算已装软件的升级目标：catalog 中高于当前版本的最高版本
fn compute_upgrades(
    installed: &[InstalledSoftware],
    catalog: &Catalog,
) -> Vec<opx_core::models::software::UpgradeInfo> {
    use opx_core::models::software::UpgradeInfo;
    let mut out = Vec::new();
    for sw in installed {
        if sw.is_custom || sw.category == Some(opx_core::models::software::SoftwareCategory::Runtime) {
            continue;
        }
        let Some(entry) = catalog.entries.iter().find(|e| e.key == sw.key) else {
            continue;
        };
        let target = entry
            .versions
            .iter()
            .map(|v| v.version.as_str())
            .filter(|v| compare_versions(v, &sw.version) == std::cmp::Ordering::Greater)
            .max_by(|x, y| compare_versions(x, y))
            .filter(|v| target_free(sw, installed, v))
            .map(|s| s.to_string());
        out.push(UpgradeInfo {
            installed_id: sw.id.clone(),
            key: sw.key.clone(),
            name: entry.name.clone(),
            current_version: sw.version.clone(),
            target_version: target,
            rollback_to: rollback_candidate(sw, installed).map(|(version, _)| version),
        });
    }
    out
}

/// 升级检测：基于当前 catalog（含内置 + 远程合并缓存）纯本地对比，立即返回
#[tauri::command]
pub fn check_upgrades(
    manager: State<'_, Arc<SoftwareManager>>,
) -> Vec<opx_core::models::software::UpgradeInfo> {
    let catalog = manager.get_catalog();
    let installed = manager.get_installed();
    compute_upgrades(&installed, &catalog)
}

/// 备份与原实例、升级后的版本绑定。连续升级时可依次回滚。
fn instance_backup_dir(sw: &InstalledSoftware, version: &str) -> std::path::PathBuf {
    opx_core::utils::paths::resolve_install_path(&sw.install_path)
        .with_file_name(".opx-rollbacks")
        .join(&sw.id)
        .join(version)
}

fn target_free(sw: &InstalledSoftware, installed: &[InstalledSoftware], version: &str) -> bool {
    let dir = opx_core::utils::paths::resolve_install_path(&sw.install_path);
    !installed.iter().any(|s| s.key == sw.key && s.version == version)
        && matches!(dir.with_file_name(version).try_exists(), Ok(false))
}

/// UI 和执行端共用同一个选择器。旧版备份无实例标识，仅在同一软件只有一个实例时匹配。
fn rollback_candidate(sw: &InstalledSoftware, installed: &[InstalledSoftware]) -> Option<(String, std::path::PathBuf)> {
    let dir = opx_core::utils::paths::resolve_install_path(&sw.install_path);
    let backup_dir = instance_backup_dir(sw, &sw.version);
    let entries = match std::fs::read_dir(&backup_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
            && !installed.iter().any(|s| s.key == sw.key && s.id != sw.id) => {
                std::fs::read_dir(dir.parent()?).ok()?
            }
        Err(_) => return None,
    };
    entries.filter_map(Result::ok).filter_map(|entry| {
        if !entry.file_type().ok()?.is_file() { return None; }
        let name = entry.file_name().into_string().ok()?;
        let version = name.strip_suffix(".bak.zip")?;
        if version.is_empty() || compare_versions(version, &sw.version) != std::cmp::Ordering::Less {
            return None;
        }
        Some((version.to_string(), entry.path()))
    })
    .max_by(|(a, _), (b, _)| compare_versions(a, b).then_with(|| a.cmp(b)))
    .filter(|(v, _)| target_free(sw, installed, v))
}

/// 先完整解压到独占目录，提交记录成功后再清理当前版本与已使用的备份。
#[tauri::command]
pub async fn rollback_software(
    manager: State<'_, Arc<SoftwareManager>>,
    installed_id: String,
) -> Result<(), String> {
    let software = manager
        .find_installed(&installed_id)
        .ok_or_else(|| format!("未找到安装记录: {}", installed_id))?;
    let target = software.name.clone();
    let detail = String::new();

    audited_async!("rollback", target, detail, {
        let (version, archive) = rollback_candidate(&software, &manager.get_installed())
            .ok_or_else(|| "无可用回滚备份或目标版本已被占用".to_string())?;
        let change = manager.reserve_version_change(&software, &version)
            .map_err(|e| e.to_string())?;
        unzip_to(&archive, change.path()).map_err(|e| format!("解压恢复备份失败: {}", e))?;
        stop_for_version_change(&manager, &software).await.map_err(|e| e.to_string())?;
        let catalog = manager.get_catalog();
        let name = catalog.entries.iter().find(|e| e.key == software.key)
            .map(|e| e.name.as_str()).unwrap_or(&software.key);
        change.commit(&format!("{} {}", name, version)).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::remove_file(&archive) {
            tracing::warn!(path = %archive.display(), error = %e, "回滚已完成，清理备份失败");
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    // `post_init_already_done` / `probe_reports_done` 的单测已随函数迁入
    // `opx_core::services::software_manager::start_stop`（批次 3B）——
    // 单测与被测函数同处一个 crate，故此处不再引用。
    use super::compare_versions;
    use std::cmp::Ordering;

    use opx_core::models::software::{
        Catalog, CatalogEntry, CatalogVersion, InstallSource, InstalledSoftware, SoftwareCategory,
        SoftwareStatus,
    };

    fn dummy_installed(key: &str, version: &str) -> InstalledSoftware {
        InstalledSoftware {
            id: format!("{}-{version}", key),
            key: key.into(),
            version: version.into(),
            name: format!("{key} {version}"),
            install_path: format!("{key}/{version}"),
            install_time: chrono::Utc::now().naive_utc(),
            status: SoftwareStatus::Unknown,
            port: 0,
            config: serde_json::json!({}),
            is_custom: false,
            auto_start_on_app_start: false,
            startup_order: 0,
            source: InstallSource::Mirror {
                mirror_name: "m".into(),
                url: "http://x".into(),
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

    fn dummy_catalog(key: &str, versions: &[&str]) -> Catalog {
        Catalog {
            updated_at: None,
            entries: vec![CatalogEntry {
                key: key.into(),
                name: key.to_uppercase(),
                description: String::new(),
                description_i18n: None,
                category: SoftwareCategory::Database,
                icon: String::new(),
                versions: versions
                    .iter()
                    .map(|v| CatalogVersion {
                        version: v.to_string(),
                        mirrors: vec![],
                        archive: opx_core::models::software::ArchiveInfo {
                            format: opx_core::models::software::ArchiveFormat::Zip,
                            size: None,
                            sha256: None,
                        },
                    })
                    .collect(),
                default_version: versions[0].to_string(),
            }],
        }
    }

    #[test]
    fn compute_upgrades_picks_highest() {
        let installed = vec![dummy_installed("mysql", "5.7.44")];
        let catalog = dummy_catalog("mysql", &["5.7.44", "8.0.36", "8.4.0"]);
        let ups = super::compute_upgrades(&installed, &catalog);
        assert_eq!(ups.len(), 1);
        assert_eq!(ups[0].target_version.as_deref(), Some("8.4.0"));
    }

    /// 回归：同一 key 并存多实例时，升级状态必须按实例判定。
    /// 曾按 key 聚合，导致旧实例的"可升级"标记到已是最新版的实例上。
    #[test]
    fn compute_upgrades_is_per_instance_not_per_key() {
        let installed = vec![
            dummy_installed("minio", "RELEASE.2026-09-16T00-00-00Z"),
            dummy_installed("minio", "RELEASE.2025-04-22"),
        ];
        let catalog = dummy_catalog(
            "minio",
            &["RELEASE.2026-09-16T00-00-00Z", "RELEASE.2025-04-22"],
        );
        let ups = super::compute_upgrades(&installed, &catalog);
        assert_eq!(ups.len(), 2);
        assert_eq!(ups[0].installed_id, "minio-RELEASE.2026-09-16T00-00-00Z");
        assert_eq!(ups[1].installed_id, "minio-RELEASE.2025-04-22");

        assert_eq!(
            ups[0].target_version, None,
            "已是最新版的实例不应被标记为可升级"
        );
        assert_eq!(
            ups[1].target_version, None,
            "目标版本已归其他实例所有，不能将升级任务写入该目录"
        );
    }

    #[test]
    fn compute_upgrades_none_when_latest() {
        let installed = vec![dummy_installed("mysql", "8.4.0")];
        let catalog = dummy_catalog("mysql", &["5.7.44", "8.0.36", "8.4.0"]);
        let ups = super::compute_upgrades(&installed, &catalog);
        assert_eq!(ups[0].target_version, None);
    }

    #[test]
    fn version_cross_major() {
        assert_eq!(compare_versions("5.7.44", "8.0.36"), Ordering::Less);
    }
    #[test]
    fn version_equal() {
        assert_eq!(compare_versions("8.0.36", "8.0.36"), Ordering::Equal);
    }
    #[test]
    fn version_prefix_longer_is_greater() {
        assert_eq!(compare_versions("1.31.2", "1.31"), Ordering::Greater);
    }
    #[test]
    fn version_numeric_segment() {
        assert_eq!(compare_versions("7.4.9", "7.10.0"), Ordering::Less);
    }
    #[test]
    fn version_non_numeric_falls_back_to_string() {
        assert_eq!(compare_versions("v1", "v2"), Ordering::Less);
    }

    #[test]
    fn copy_paths_migrates_relative_and_absolute_data_dirs() {
        use std::path::PathBuf;
        // 构造临时目录：old/data/keep.txt、old/conf/nginx.conf
        let tmp = std::env::temp_dir().join(format!("opx_upg_test_{}", uuid::Uuid::new_v4()));
        let old = tmp.join("old");
        let bak = tmp.join("old.bak");
        let new = tmp.join("new");
        std::fs::create_dir_all(old.join("data")).unwrap();
        std::fs::create_dir_all(old.join("conf")).unwrap();
        std::fs::write(old.join("data").join("keep.txt"), b"x").unwrap();
        std::fs::write(old.join("conf").join("nginx.conf"), b"server {}").unwrap();
        std::fs::rename(&old, &bak).unwrap();

        // 混合：相对 data/、绝对 {old}/data（模拟默认 provider 返回绝对路径）
        let data_dirs = vec![PathBuf::from("data"), old.join("data")];
        let config = Some(PathBuf::from("conf/nginx.conf"));
        super::copy_paths_to_new(&bak, &old, &new, &data_dirs, &config).unwrap();

        assert!(new.join("data").join("keep.txt").exists());
        assert!(new.join("conf").join("nginx.conf").exists());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn copy_paths_migrates_absolute_config_file_path() {
        use std::path::PathBuf;
        // 绝对路径 config_file_path（模拟 nginx 返回 {install_path}/conf/nginx.conf）
        let tmp = std::env::temp_dir().join(format!("opx_upg_test_{}", uuid::Uuid::new_v4()));
        let old = tmp.join("old");
        let bak = tmp.join("old.bak");
        let new = tmp.join("new");
        let old_install_path = tmp.join("apps").join("nginx");
        std::fs::create_dir_all(old.join("conf")).unwrap();
        std::fs::write(old.join("conf").join("nginx.conf"), b"server {}").unwrap();
        std::fs::rename(&old, &bak).unwrap();

        let data_dirs: Vec<PathBuf> = vec![];
        // 绝对路径 config：{install_path}/conf/nginx.conf，需归一化后迁到新目录 conf/nginx.conf
        let config = Some(old_install_path.join("conf").join("nginx.conf"));
        super::copy_paths_to_new(&bak, &old_install_path, &new, &data_dirs, &config).unwrap();

        assert!(new.join("conf").join("nginx.conf").exists());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn zip_dir_unzip_to_roundtrip() {
        // 临时目录写 2 层文件 → 压缩 → 解压到另一临时目录 → 断言内容与相对路径一致
        let tmp = std::env::temp_dir().join(format!("opx_zip_rt_{}", uuid::Uuid::new_v4()));
        let src = tmp.join("src");
        let dst = tmp.join("dst");
        std::fs::create_dir_all(src.join("sub/dir")).unwrap();
        std::fs::write(src.join("root.txt"), b"root").unwrap();
        std::fs::write(src.join("sub/dir/deep.txt"), b"deep middleware").unwrap();
        std::fs::write(src.join("sub/a.txt"), b"a").unwrap();

        let zip_path = tmp.join("backup.bak.zip");
        let file = std::fs::File::create(&zip_path).unwrap();
        super::zip_dir(&src, file).unwrap();

        let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        // 断言相对路径（/ 分隔，无绝对路径/.. ）
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        assert!(names.contains(&"root.txt".to_string()));
        assert!(names.contains(&"sub/dir/deep.txt".to_string()));
        assert!(names.contains(&"sub/a.txt".to_string()));
        assert!(names
            .iter()
            .all(|n| !n.starts_with('/') && !n.contains("..")));

        super::unzip_to(&zip_path, &dst).unwrap();
        assert_eq!(std::fs::read(dst.join("root.txt")).unwrap(), b"root");
        assert_eq!(
            std::fs::read(dst.join("sub/dir/deep.txt")).unwrap(),
            b"deep middleware"
        );
        assert_eq!(std::fs::read(dst.join("sub/a.txt")).unwrap(), b"a");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// 回归（P0）：zip 必须写进 NamedTempFile **已打开的句柄**，不得二次打开同一路径。
    /// Windows 下 `File::create(temp.path())` 会被独占句柄拒绝（Sharing Violation / os error 32）；
    /// 这里用 Seek+read 从同一句柄读回字节并解压校验，两个平台都能挡住"重开路径"的写法。
    #[test]
    fn zip_dir_writes_into_the_open_temp_handle() {
        use std::io::{Read, Seek, SeekFrom};
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("apps/mysql/8.0.36");
        std::fs::create_dir_all(src.join("data")).unwrap();
        std::fs::write(src.join("data/ibdata1"), b"page").unwrap();

        let dir = tmp.path().join("backups");
        std::fs::create_dir_all(&dir).unwrap();
        let mut temp = tempfile::NamedTempFile::new_in(&dir).unwrap();
        super::zip_dir(&src, temp.as_file_mut()).unwrap();
        temp.as_file().sync_all().unwrap();

        // 内容确实落在同一个（仍被独占的）句柄里：换新句柄读不算数，必须从本句柄读回
        let mut bytes = Vec::new();
        temp.as_file_mut().seek(SeekFrom::Start(0)).unwrap();
        temp.as_file_mut().read_to_end(&mut bytes).unwrap();
        assert!(bytes.starts_with(b"PK"), "句柄内应已有 zip 数据");
        // 备份目录里只有那一个在途临时文件（persist 之后就是备份本身）
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        let dest = dir.join("8.0.36.bak.zip");
        temp.persist(&dest).unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&dest).unwrap()).unwrap();
        let mut body = String::new();
        archive
            .by_name("data/ibdata1")
            .unwrap()
            .read_to_string(&mut body)
            .unwrap();
        assert_eq!(body, "page");
    }

    /// 模拟软件目录：<apps_dir>/<key>/<cur> + <key>/<old>.bak.zip
    fn make_apps_layout(tmp: &std::path::Path, key: &str, cur: &str, old: &str) {
        let apps = tmp.join("apps");
        let cur_dir = apps.join(key).join(cur);
        std::fs::create_dir_all(&cur_dir).unwrap();
        std::fs::write(cur_dir.join("f.txt"), b"x").unwrap();
        // 旧版本备份 zip：内容即一个文件
        let src = tmp.join("oldsrc");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("old.txt"), b"old").unwrap();
        let dst = apps.join(key).join(format!("{}.bak.zip", old));
        let file = std::fs::File::create(&dst).unwrap();
        super::zip_dir(&src, file).unwrap();
    }

    #[test]
    fn upgrade_and_rollback_skip_occupied_targets() {
        let tmp = tempfile::tempdir().unwrap();
        make_apps_layout(tmp.path(), "mysql", "2", "1");
        let key_dir = tmp.path().join("apps/mysql");
        std::fs::create_dir(key_dir.join("1")).unwrap();
        std::fs::write(key_dir.join("1/live"), b"another instance").unwrap();
        let mut current = dummy_installed("mysql", "2");
        let mut old = dummy_installed("mysql", "1");
        current.install_path = key_dir.join("2").to_string_lossy().into_owned();
        old.install_path = key_dir.join("1").to_string_lossy().into_owned();
        let catalog = dummy_catalog("mysql", &["1", "2"]);
        let ups = super::compute_upgrades(&[current.clone(), old.clone()], &catalog);
        assert!(ups.iter().all(|u| u.rollback_to.is_none() && u.target_version.is_none()));
        assert!(super::compute_upgrades(&[current], &catalog)[0].rollback_to.is_none());
        let reinst = super::compute_upgrades(&[old], &catalog);
        assert!(reinst[0].rollback_to.is_none());
        assert!(reinst[0].target_version.is_none());
        assert_eq!(std::fs::read(key_dir.join("1/live")).unwrap(), b"another instance");
        assert!(key_dir.join("1.bak.zip").is_file());
    }

    #[test]
    fn scan_rollback_backup_sees_bak_zip() {
        let tmp = std::env::temp_dir().join(format!("opx_scan_rt_{}", uuid::Uuid::new_v4()));
        make_apps_layout(&tmp, "mysql", "8.0.36", "5.7.44");
        let install_path = tmp.join("apps/mysql/8.0.36").to_string_lossy().into_owned();
        let mut sw = dummy_installed("mysql", "8.0.36");
        sw.install_path = install_path;
        assert_eq!(
            super::rollback_candidate(&sw, std::slice::from_ref(&sw)).map(|r| r.0).as_deref(),
            Some("5.7.44")
        );
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
