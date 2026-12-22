//! 还原目标空目录判定（§4.3 + team-lead 两轮裁决）。
//!
//! **关键**：还原命令运行在 OPX 自己的 `app_root` 内，exe/resources 必然存在；
//! 按"整个目录完全空"实现会导致自己的程序无法还原。只校验将被覆盖的资产根。
//!
//! 裁决后的两类路径集合：
//! - `REQUIRED_EMPTY`（必须为空）：`apps/`、`data/`、`config/`（但 config 下仅允许
//!   运行时可再生的 `web-token`）、`settings.json` 已由裁决放行（启动种子文件，
//!   非空不拒，还原时覆盖）。`data/fullmachine/inbox/` 是整机还原 staging 固定落点，
//!   还原后保留空目录，属 OPX 自有目录，不视为用户数据冲突。
//! - `ALLOW_EXIST`（放行）：`opx.exe`/`opx`、`resources/`、`*.dll`/`*.so`/
//!   `*.dylib`、`portable.mode`、`uninstall.exe`、`fullmachine/`、`cache/`、
//!   `tmp/`、`logs/`，加上裁决追加的 `settings.json` 与 config 内的 `web-token`。
//! - 其它未知条目：保守拒绝，防止覆盖未知用户数据。

use std::path::Path;

use super::error::FullMachineError;

/// 必须为空的资产根（顶层目录）。
pub const REQUIRED_EMPTY_DIRS: [&str; 3] = ["apps", "data", "config"];

/// 顶层放行项（文件/目录名，精确匹配）。
const ALLOW_TOP_NAMES: [&str; 10] = [
    "opx.exe",
    "opx",
    "resources",
    "portable.mode",
    "uninstall.exe",
    "fullmachine",
    "cache",
    "tmp",
    "logs",
    "settings.json", // team-lead 裁决：启动种子，放行（还原时覆盖）
];

/// config/ 内无条件允许存在的条目（运行时可再生 token）。
const CONFIG_ALLOWED_NAME: &str = "web-token";

/// 运行时可再生配置（免安装版启动自动生成，非用户数据）：仅在显式放行时允许覆盖。
/// 路径相对 app_root，用 `/` 分隔与错误串/前端拆分保持一致。
const DNS_ACCOUNTS_REL: &str = "config/dns-accounts.json";
const DESTINATIONS_REL: &str = "data/backup_transfer/destinations.json";

/// 放行的动态库扩展名（顶层 dll/so/dylib）。
fn is_allowed_lib(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".dll") || lower.ends_with(".so") || lower.ends_with(".dylib")
}

/// 顶层条目是否属于运行本体白名单（§4.3）。
fn allow_top(name: &str) -> bool {
    ALLOW_TOP_NAMES.contains(&name) || is_allowed_lib(name)
}

/// 真实冲突的报告路径：config 报到具体文件，apps/data 报到顶层目录名（保持既有契约）。
fn conflict_path(root_name: &str, child: &str) -> String {
    if root_name == "config" {
        format!("config/{child}")
    } else {
        root_name.to_string()
    }
}

/// 下钻 data/backup_transfer/：只有 `destinations.json` 普通文件算运行时配置。
/// 其余条目（policy.json / master.key / credentials.enc.json / state.json /
/// history.jsonl / inbox / 目录 / 符号链接）都是真实数据，绝不因放行而放行它们。
fn classify_backup_transfer(dir: &Path) -> Result<(Vec<String>, Option<String>), FullMachineError> {
    let mut runtime = Vec::new();
    let mut conflict = None;
    let rd = std::fs::read_dir(dir)
        .map_err(|e| FullMachineError::Io(format!("read backup_transfer: {e}")))?;
    for entry in rd {
        let entry = entry
            .map_err(|e| FullMachineError::Io(format!("read backup_transfer entry: {e}")))?;
        let child = entry.file_name().to_string_lossy().into_owned();
        let is_file = entry.file_type().map(|t| t.is_file()).unwrap_or(false);
        if child == "destinations.json" && is_file {
            runtime.push(DESTINATIONS_REL.to_string());
        } else {
            conflict = Some("data".to_string());
        }
    }
    Ok((runtime, conflict))
}

/// `dir` 的唯一子项是否为名为 `name` 的普通目录（非符号链接）。
fn only_child_is_dir(dir: &Path, name: &str) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(dir.join(name)) else {
        return false;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return false;
    }
    let mut rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(_) => return false,
    };
    let Some(first) = rd.next() else { return false };
    if first.map(|e| e.file_name().to_str() != Some(name)).unwrap_or(true) {
        return false;
    }
    rd.next().is_none()
}

/// 分类一个"必须为空"的资产根。
///
/// 返回 `(运行时配置相对路径列表, 首个真实冲突路径)`。只读不写。
/// 把两类结果正交上报（运行时防御 §1）：调用方先处理真实冲突，再决定是否放行运行时配置。
fn classify_required_dir(
    dir: &Path,
    name: &str,
) -> Result<(Vec<String>, Option<String>), FullMachineError> {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return Ok((Vec::new(), None)); // 不存在视为空
    };
    if meta.file_type().is_symlink() {
        return Ok((Vec::new(), Some(name.to_string()))); // 符号链接保守拒绝
    }
    if !meta.is_dir() {
        // 文件形态（理论上 REQUIRED_EMPTY_DIRS 都是目录）：size > 0 视为非空
        return Ok((Vec::new(), (meta.len() > 0).then(|| name.to_string())));
    }

    let mut runtime = Vec::new();
    let mut conflict = None;
    let rd =
        std::fs::read_dir(dir).map_err(|e| FullMachineError::Io(format!("read {name}: {e}")))?;
    for entry in rd {
        let entry = entry.map_err(|e| FullMachineError::Io(format!("read entry in {name}: {e}")))?;
        let child = entry.file_name().to_string_lossy().into_owned();
        let child_type = match entry.file_type() {
            Ok(t) => t,
            Err(_) => {
                if conflict.is_none() {
                    conflict = Some(conflict_path(name, &child));
                }
                continue;
            }
        };

        if name == "config" {
            // web-token 无条件放行（须为普通文件）；dns-accounts.json 归为运行时配置；
            // 其余任何条目（含隐藏、目录、符号链接）都是真实冲突。
            if child == CONFIG_ALLOWED_NAME && child_type.is_file() {
                continue;
            }
            if child == "dns-accounts.json" {
                if child_type.is_file() {
                    runtime.push(DNS_ACCOUNTS_REL.to_string());
                } else if conflict.is_none() {
                    conflict = Some(conflict_path(name, &child));
                }
                continue;
            }
        } else if name == "data" && child == "backup_transfer" {
            if child_type.is_dir() {
                let (nested_runtime, nested_conflict) = classify_backup_transfer(&entry.path())?;
                runtime.extend(nested_runtime);
                if nested_conflict.is_some() && conflict.is_none() {
                    conflict = Some("data".to_string());
                }
            } else if conflict.is_none() {
                conflict = Some("data".to_string());
            }
            continue;
        } else if name == "data" && child == "fullmachine" {
            // 整机还原 staging 固定落点：data/fullmachine/inbox/<snapshot_id>/。
            // 成功后保留 inbox 空目录，下一次还原的预检不能把自己当冲突。
            // 只放行唯一子项为 inbox 的形态；manifest.json / 历史基线 zip 仍在时
            // 依旧按冲突处理，避免把真实数据藏进 OPX 目录后静默放行。
            if child_type.is_dir() && only_child_is_dir(&entry.path(), "inbox") {
                continue;
            }
            if conflict.is_none() {
                conflict = Some("data".to_string());
            }
            continue;
        }

        // apps：任意条目即真实冲突；config/data 的其它分支同上。
        if conflict.is_none() {
            conflict = Some(conflict_path(name, &child));
        }
    }
    Ok((runtime, conflict))
}

/// 检查还原目标是否满足"空"约束（§4.3）。
///
/// `allow_runtime_config=false`（默认）：dns-accounts.json / destinations.json 也视为冲突，
/// 返回 `TargetRuntimeConfig(全部此类路径)` 供前端弹窗确认；其他冲突仍返回 `TargetNotEmpty`。
/// `allow_runtime_config=true`：这两个文件放行，其余规则完全不变。
/// 本函数只读不写，纯判定，便于单测。
pub fn check_target_empty(
    app_root: &Path,
    allow_runtime_config: bool,
) -> Result<(), FullMachineError> {
    let rd = std::fs::read_dir(app_root)
        .map_err(|e| FullMachineError::Io(format!("read app_root: {e}")))?;
    let mut runtime_files: Vec<String> = Vec::new();
    let mut hard_conflict: Option<String> = None;

    for entry in rd {
        let entry = entry.map_err(|e| FullMachineError::Io(format!("read entry: {e}")))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();

        if REQUIRED_EMPTY_DIRS.contains(&name.as_str()) {
            let (runtime, conflict) = classify_required_dir(&path, &name)?;
            runtime_files.extend(runtime);
            if hard_conflict.is_none() {
                hard_conflict = conflict;
            }
            continue;
        }
        if allow_top(&name) {
            continue;
        }
        // 未知条目：保守拒绝
        if hard_conflict.is_none() {
            hard_conflict = Some(name);
        }
    }

    // 真实用户数据优先：绝不因为"允许覆盖运行时配置"而放行真实数据。
    if let Some(conflict) = hard_conflict {
        return Err(FullMachineError::TargetNotEmpty(conflict));
    }
    if allow_runtime_config {
        return Ok(());
    }
    if !runtime_files.is_empty() {
        runtime_files.sort(); // 稳定输出：前端按 `,` 拆分顺序确定
        runtime_files.dedup();
        return Err(FullMachineError::TargetRuntimeConfig(runtime_files));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn root(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("opx_fm_target_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn fresh_install_with_runtime_files_is_allowed() {
        let r = root("fresh");
        fs::write(r.join("opx.exe"), b"binary").unwrap();
        fs::create_dir(r.join("resources")).unwrap();
        fs::write(r.join("opx.dll"), b"dll").unwrap();
        fs::write(r.join("portable.mode"), b"").unwrap();
        // settings.json 启动种子 —— 裁决放行
        fs::write(r.join("settings.json"), b"{\"theme\":\"auto\"}").unwrap();
        // config/ 仅 web-token —— 裁决放行
        fs::create_dir(r.join("config")).unwrap();
        fs::write(r.join("config/web-token"), b"ABCDEF1234").unwrap();
        assert!(check_target_empty(&r, false).is_ok());
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn web_token_only_config_allowed_but_other_file_rejected() {
        let r = root("config");
        fs::create_dir(r.join("config")).unwrap();
        fs::write(r.join("config/web-token"), b"token").unwrap();
        assert!(check_target_empty(&r, false).is_ok(), "config 仅 web-token 应放行");
        fs::write(r.join("config/installed.json"), b"[]").unwrap();
        let e = check_target_empty(&r, false).unwrap_err();
        assert_eq!(e, FullMachineError::TargetNotEmpty("config/installed.json".into()));
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn settings_json_nonempty_is_allowed_even_if_user_modified() {
        let r = root("settings");
        fs::write(r.join("settings.json"), b"{\"theme\":\"dark\",\"user\":\"modified\"}").unwrap();
        assert!(check_target_empty(&r, false).is_ok());
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn apps_data_with_user_data_rejected() {
        for dir in ["apps", "data"] {
            let r = root(dir);
            fs::create_dir(r.join(dir)).unwrap();
            fs::write(r.join(dir).join("user-data"), b"payload").unwrap();
            let e = check_target_empty(&r, false).unwrap_err();
            assert_eq!(e, FullMachineError::TargetNotEmpty(dir.into()), "dir={dir}");
            fs::remove_dir_all(&r).unwrap();
        }
    }

    #[test]
    fn hidden_file_in_apps_rejected() {
        let r = root("hidden");
        fs::create_dir(r.join("apps")).unwrap();
        fs::write(r.join("apps/.hidden"), b"x").unwrap();
        assert!(check_target_empty(&r, false).is_err());
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn unknown_top_entry_rejected() {
        let r = root("unknown");
        fs::write(r.join("mystery.dat"), b"x").unwrap();
        let e = check_target_empty(&r, false).unwrap_err();
        assert_eq!(e, FullMachineError::TargetNotEmpty("mystery.dat".into()));
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn web_token_in_config_directory_itself_is_allowed() {
        // config/web-token 若是目录（异常）应保守拒绝
        let r = root("token-dir");
        fs::create_dir(r.join("config")).unwrap();
        fs::create_dir(r.join("config/web-token")).unwrap();
        assert!(check_target_empty(&r, false).is_err());
        fs::remove_dir_all(&r).unwrap();
    }

    /// 默认模式：两个运行时配置全部列出，错误串格式精确，detail 不含内容。
    #[test]
    fn runtime_config_rejected_in_default_mode_with_exact_error() {
        let r = root("runtime-default");
        fs::create_dir(r.join("config")).unwrap();
        fs::write(r.join("config/dns-accounts.json"), b"[]").unwrap();
        fs::create_dir_all(r.join("data/backup_transfer")).unwrap();
        fs::write(r.join("data/backup_transfer/destinations.json"), b"{}").unwrap();

        let e = check_target_empty(&r, false).unwrap_err();
        assert_eq!(
            e,
            FullMachineError::TargetRuntimeConfig(vec![
                "config/dns-accounts.json".into(),
                "data/backup_transfer/destinations.json".into(),
            ])
        );
        assert_eq!(
            e.to_i18n_key(),
            "i18n:fullmachineTargetRuntimeConfig|config/dns-accounts.json,data/backup_transfer/destinations.json"
        );
        let detail = e.detail();
        assert!(!detail.contains("[]") && !detail.contains("{}"), "detail 不得带文件内容");

        fs::remove_dir_all(&r).unwrap();
    }

    /// 只存在其中一个文件时也要命中（列出本次发现的全部此类文件）。
    #[test]
    fn single_runtime_config_file_also_hits_target_runtime_config() {
        for rel in ["config/dns-accounts.json", "data/backup_transfer/destinations.json"] {
            let r = root(&rel.replace(['/', '.'], "_"));
            let p = r.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, b"[]").unwrap();
            let e = check_target_empty(&r, false).unwrap_err();
            assert_eq!(e, FullMachineError::TargetRuntimeConfig(vec![rel.into()]), "rel={rel}");
            fs::remove_dir_all(&r).unwrap();
        }
    }

    /// 放行模式：web-token + 两个运行时配置均放行，其余规则不变。
    #[test]
    fn runtime_config_alone_allowed_in_opt_in_mode() {
        let r = root("runtime-allow");
        fs::create_dir(r.join("config")).unwrap();
        fs::write(r.join("config/web-token"), b"T").unwrap();
        fs::write(r.join("config/dns-accounts.json"), b"[]").unwrap();
        fs::create_dir_all(r.join("data/backup_transfer")).unwrap();
        fs::write(r.join("data/backup_transfer/destinations.json"), b"{}").unwrap();
        assert!(check_target_empty(&r, true).is_ok());
        fs::remove_dir_all(&r).unwrap();
    }

    /// 两种模式下真实用户数据都必须拒绝（apps/data 下非运行时配置文件）。
    #[test]
    fn real_user_data_still_rejected_in_both_modes() {
        for allow in [false, true] {
            let r = root(&format!("real-apps-{allow}"));
            fs::create_dir(r.join("apps")).unwrap();
            fs::write(r.join("apps/nginx.conf"), b"x").unwrap();
            assert_eq!(
                check_target_empty(&r, allow).unwrap_err(),
                FullMachineError::TargetNotEmpty("apps".into()),
                "allow={allow}"
            );
            fs::remove_dir_all(&r).unwrap();

            let r = root(&format!("real-data-{allow}"));
            fs::create_dir(r.join("data")).unwrap();
            fs::write(r.join("data/user.db"), b"x").unwrap();
            assert_eq!(
                check_target_empty(&r, allow).unwrap_err(),
                FullMachineError::TargetNotEmpty("data".into()),
                "allow={allow}"
            );
            fs::remove_dir_all(&r).unwrap();
        }
    }

    /// 真实数据与运行时配置并存：真实数据优先，不弹"覆盖配置"确认框。
    #[test]
    fn real_data_takes_precedence_over_runtime_config() {
        let r = root("runtime-plus-real");
        fs::create_dir(r.join("config")).unwrap();
        fs::write(r.join("config/dns-accounts.json"), b"[]").unwrap();
        fs::create_dir(r.join("data")).unwrap();
        fs::write(r.join("data/user.db"), b"x").unwrap();
        let e = check_target_empty(&r, false).unwrap_err();
        assert_eq!(e, FullMachineError::TargetNotEmpty("data".into()));
        fs::remove_dir_all(&r).unwrap();
    }

    /// 安全：backup_transfer 下的凭证密文不是运行时配置，放行模式下也不能被静默覆盖。
    #[test]
    fn backup_transfer_secret_files_are_not_runtime_config() {
        let r = root("runtime-secret");
        fs::create_dir_all(r.join("data/backup_transfer")).unwrap();
        fs::write(r.join("data/backup_transfer/destinations.json"), b"{}").unwrap();
        fs::write(r.join("data/backup_transfer/master.key"), b"SECRET-VALUE").unwrap();
        let e = check_target_empty(&r, true).unwrap_err();
        assert_eq!(e, FullMachineError::TargetNotEmpty("data".into()));
        assert!(!e.detail().contains("SECRET"), "错误详情不得带凭据值");
        fs::remove_dir_all(&r).unwrap();
    }

    /// 整机还原固定落点：data/fullmachine/inbox/<snapshot_id>/ 是 OPX 自有 staging，
    /// 成功后保留空目录，下一次还原的预检不得把上一次的落点当成用户数据拒绝。
    #[test]
    fn fullmachine_inbox_staging_is_not_a_conflict() {
        let r = root("inbox");
        let staging = r.join("data/fullmachine/inbox/20261221_090000");
        fs::create_dir_all(staging.join("expand/apps/jdk/bin")).unwrap();
        fs::write(staging.join("expand/apps/jdk/bin/msvcp140.dll"), b"dll").unwrap();
        fs::write(staging.join("20261221_090000.zip"), b"zip").unwrap();
        for allow in [false, true] {
            assert!(
                check_target_empty(&r, allow).is_ok(),
                "OPX 自有 inbox staging 不得算冲突（allow={allow}）"
            );
        }
        // 但 fullmachine 下出现其它内容（如本地基线 manifest）仍是真实冲突。
        fs::write(r.join("data/fullmachine/manifest.json"), b"[]").unwrap();
        for allow in [false, true] {
            assert_eq!(
                check_target_empty(&r, allow).unwrap_err(),
                FullMachineError::TargetNotEmpty("data".into()),
                "allow={allow}"
            );
        }
        fs::remove_dir_all(&r).unwrap();
    }
}
