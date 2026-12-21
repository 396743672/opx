//! 还原目标空目录判定（§4.3 + team-lead 两轮裁决）。
//!
//! **关键**：还原命令运行在 OPX 自己的 `app_root` 内，exe/resources 必然存在；
//! 按"整个目录完全空"实现会导致自己的程序无法还原。只校验将被覆盖的资产根。
//!
//! 裁决后的两类路径集合：
//! - `REQUIRED_EMPTY`（必须为空）：`apps/`、`data/`、`config/`（但 config 下仅允许
//!   运行时可再生的 `web-token`）、`settings.json` 已由裁决放行（启动种子文件，
//!   非空不拒，还原时覆盖）。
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

/// config/ 内唯一允许存在的条目（运行时可再生 token）。
const CONFIG_ALLOWED_NAME: &str = "web-token";

/// 放行的动态库扩展名（顶层 dll/so/dylib）。
fn is_allowed_lib(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".dll") || lower.ends_with(".so") || lower.ends_with(".dylib")
}

/// 顶层条目是否属于运行本体白名单（§4.3）。
fn allow_top(name: &str) -> bool {
    ALLOW_TOP_NAMES.contains(&name) || is_allowed_lib(name)
}

/// 判定单个顶层条目是否为空（用于要求为空的资产根）。
fn entry_is_empty(path: &Path, name: &str) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return true; // 不存在视为空
    };
    if meta.file_type().is_symlink() {
        return false; // 符号链接保守拒绝
    }
    if meta.is_dir() {
        if name == "config" {
            // 裁决：config/ 下只允许 web-token 一个**普通文件**；其余任何条目（含隐藏、
            // 目录、符号链接）拒绝。web-token 是运行时可再生 token，不是用户数据。
            return std::fs::read_dir(path)
                .map(|rd| {
                    rd.filter_map(Result::ok).all(|e| {
                        let n = e.file_name().to_string_lossy().into_owned();
                        if n != CONFIG_ALLOWED_NAME {
                            return false;
                        }
                        // web-token 必须是普通文件（目录/符号链接形态异常，保守拒绝）
                        e.file_type().map(|t| t.is_file()).unwrap_or(false)
                    })
                })
                .unwrap_or(false);
        }
        // apps/data：含任意条目（含隐藏文件）即非空
        return std::fs::read_dir(path)
            .map(|mut rd| rd.next().is_none())
            .unwrap_or(false);
    }
    // 文件（理论上 REQUIRED_EMPTY_DIRS 都是目录）：size > 0 视为非空
    meta.len() == 0
}

/// 检查还原目标是否满足"空"约束（§4.3）。
///
/// 返回 `Ok(())` 表示可安全还原；否则 `TargetNotEmpty(冲突路径名)`，零文件写入。
/// 本函数只读不写，纯判定，便于单测。
pub fn check_target_empty(app_root: &Path) -> Result<(), FullMachineError> {
    let rd = std::fs::read_dir(app_root)
        .map_err(|e| FullMachineError::Io(format!("read app_root: {e}")))?;
    for entry in rd {
        let entry = entry.map_err(|e| FullMachineError::Io(format!("read entry: {e}")))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();

        if REQUIRED_EMPTY_DIRS.contains(&name.as_str()) {
            if !entry_is_empty(&path, &name) {
                let conflict = if name == "config" {
                    conflict_in_config(&path).unwrap_or_else(|| name.clone())
                } else {
                    name
                };
                return Err(FullMachineError::TargetNotEmpty(conflict));
            }
            continue;
        }
        if allow_top(&name) {
            continue;
        }
        // 未知条目：保守拒绝
        return Err(FullMachineError::TargetNotEmpty(name));
    }
    Ok(())
}

/// 找出 config/ 内导致非空的第一个冲突条目名（仅用于日志，不含内容）。
fn conflict_in_config(dir: &Path) -> Option<String> {
    std::fs::read_dir(dir).ok()?.filter_map(Result::ok).find_map(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        (n != CONFIG_ALLOWED_NAME).then_some(format!("config/{n}"))
    })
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
        assert!(check_target_empty(&r).is_ok());
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn web_token_only_config_allowed_but_other_file_rejected() {
        let r = root("config");
        fs::create_dir(r.join("config")).unwrap();
        fs::write(r.join("config/web-token"), b"token").unwrap();
        assert!(check_target_empty(&r).is_ok(), "config 仅 web-token 应放行");
        fs::write(r.join("config/installed.json"), b"[]").unwrap();
        let e = check_target_empty(&r).unwrap_err();
        assert_eq!(e, FullMachineError::TargetNotEmpty("config/installed.json".into()));
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn settings_json_nonempty_is_allowed_even_if_user_modified() {
        let r = root("settings");
        fs::write(r.join("settings.json"), b"{\"theme\":\"dark\",\"user\":\"modified\"}").unwrap();
        assert!(check_target_empty(&r).is_ok());
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn apps_data_with_user_data_rejected() {
        for dir in ["apps", "data"] {
            let r = root(dir);
            fs::create_dir(r.join(dir)).unwrap();
            fs::write(r.join(dir).join("user-data"), b"payload").unwrap();
            let e = check_target_empty(&r).unwrap_err();
            assert_eq!(e, FullMachineError::TargetNotEmpty(dir.into()), "dir={dir}");
            fs::remove_dir_all(&r).unwrap();
        }
    }

    #[test]
    fn hidden_file_in_apps_rejected() {
        let r = root("hidden");
        fs::create_dir(r.join("apps")).unwrap();
        fs::write(r.join("apps/.hidden"), b"x").unwrap();
        assert!(check_target_empty(&r).is_err());
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn unknown_top_entry_rejected() {
        let r = root("unknown");
        fs::write(r.join("mystery.dat"), b"x").unwrap();
        let e = check_target_empty(&r).unwrap_err();
        assert_eq!(e, FullMachineError::TargetNotEmpty("mystery.dat".into()));
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn web_token_in_config_directory_itself_is_allowed() {
        // config/web-token 若是目录（异常）应保守拒绝
        let r = root("token-dir");
        fs::create_dir(r.join("config")).unwrap();
        fs::create_dir(r.join("config/web-token")).unwrap();
        assert!(check_target_empty(&r).is_err());
        fs::remove_dir_all(&r).unwrap();
    }
}
