//! 配置检查是纯读取：生成拟写入内容，不调用 provider 的安装/启动钩子。
use super::{contained_path, read_optional, FileChange};
use crate::models::software::InstalledSoftware;
use anyhow::Result;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub(super) fn config_path(key: &str, install: &Path) -> Option<PathBuf> {
    let relative = match key {
        "mysql" => {
            if cfg!(windows) {
                "my.ini"
            } else {
                "my.cnf"
            }
        }
        "redis" => "redis.conf",
        "nginx" => "conf/nginx.conf",
        "postgresql" => "data/postgresql.conf",
        _ => return None,
    };
    Some(install.join(relative))
}

pub(super) fn inspect(
    root: &Path,
    original: &InstalledSoftware,
    candidate: &mut InstalledSoftware,
    install: &Path,
    problems: &mut Vec<String>,
    changes: &mut Vec<String>,
) -> Result<Vec<FileChange>> {
    let mut config_changed = false;
    if let Some(obj) = candidate.config.as_object_mut() {
        for (key, value) in obj.iter_mut() {
            if is_path_key(key) {
                if let Some(new) = value.as_str().and_then(|s| rebase(s, original, install)) {
                    *value = Value::String(new);
                    config_changed = true;
                } else if let Some(value) = value.as_str().filter(|v| unresolved_path(v, install)) {
                    problems.push(format!(
                        "安装参数 {key} 的绝对路径已失效且无法确认迁移关系，需人工检查：{value}"
                    ));
                }
            }
        }
    }
    if config_changed {
        changes.push("更新安装参数中指向旧安装目录的路径，保留其他参数".into());
    }
    let mut files = Vec::new();
    let mut paths = Vec::new();
    if let Some(primary) = config_path(&candidate.key, install) {
        // PostgreSQL 的配置由 initdb 生成；未初始化时不能凭空创建集群配置。
        if candidate.key != "postgresql"
            || install.join("data/PG_VERSION").is_file()
            || primary.exists()
        {
            paths.push(primary);
        }
    }
    if candidate.key == "nginx" {
        let sites = install.join("conf/sites");
        if sites.exists() && contained_path(&root.join("apps"), &sites) {
            for e in std::fs::read_dir(sites)? {
                let e = e?;
                if e.file_type()?.is_file() && e.path().extension().is_some_and(|x| x == "conf") {
                    paths.push(e.path());
                }
            }
        }
    }
    paths.sort();
    for p in paths {
        if !contained_path(&root.join("apps"), &p) {
            problems.push(format!(
                "配置路径超出当前 apps 目录，需人工检查：{}",
                p.display()
            ));
            continue;
        }
        let changes_start = changes.len();
        let before = read_optional(&p)?;
        let missing = before.is_none();
        let content = if let Some(bytes) = &before {
            bytes.clone()
        } else if let Some((backup, bytes)) = latest_backup(&p, &root.join("apps"))? {
            problems.push(format!("配置文件缺失：{}", p.display()));
            changes.push(format!("从备份恢复配置：{}", backup.display()));
            bytes
        } else if let Some(template) = fresh_template(candidate, install) {
            problems.push(format!("配置文件缺失：{}", p.display()));
            changes.push("根据已有安装参数补建基础配置；未记录的自定义内容无法恢复".into());
            template.into_bytes()
        } else {
            problems.push(format!(
                "配置文件缺失且没有可用备份，需手动恢复：{}",
                p.display()
            ));
            continue;
        };
        let Ok(text) = std::str::from_utf8(&content) else {
            problems.push(format!(
                "配置不是 UTF-8 文本，保留原文件并请手动检查：{}",
                p.display()
            ));
            changes.truncate(changes_start);
            continue;
        };
        let updated = rewrite_paths(text, original, install);
        for line in updated.lines() {
            if let Some((key, span)) = directive(line) {
                let value = unquote(&line[span]);
                if is_path_key(key) && unresolved_path(value, install) {
                    problems.push(format!(
                        "配置 {key} 的绝对路径已失效且无法确认迁移关系，需人工检查：{value}"
                    ));
                }
            }
        }
        if updated != text {
            changes.push(format!("更新配置中指向旧安装目录的路径：{}", p.display()));
        }
        if missing {
            let values = read_values(&candidate.key, &updated);
            let mut conflicts = Vec::new();
            for (key, value) in &values {
                let recorded = candidate.config.get(key).cloned().or_else(|| {
                    if key == "port" && candidate.port > 0 {
                        Some(Value::from(candidate.port))
                    } else {
                        None
                    }
                });
                let as_text = |v: &Value| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                };
                if recorded
                    .as_ref()
                    .is_some_and(|recorded| as_text(recorded) != as_text(value))
                {
                    conflicts.push(key.clone());
                }
            }
            if !conflicts.is_empty() {
                // Do not expose passwords in the report or reset newer recorded credentials from an older backup.
                problems.push(format!(
                    "可恢复配置与当前安装参数冲突（{}），请手动确认后恢复；已保留原记录和备份",
                    conflicts.join("、")
                ));
                // Changes for this file were only previews; remove them because this file will not be written.
                changes.truncate(changes_start);
                continue;
            }
            merge_config(candidate, values);
        }
        if before.as_deref() != Some(updated.as_bytes()) {
            files.push(FileChange {
                path: p,
                before,
                after: updated.into_bytes(),
            });
        }
    }
    Ok(files)
}

pub(super) fn recovered_config(key: &str, install: &Path) -> Value {
    let values = config_path(key, install)
        .and_then(|p| read_optional(&p).ok().flatten())
        .and_then(|b| String::from_utf8(b).ok())
        .map(|s| read_values(key, &s))
        .unwrap_or_default();
    let mut config = Value::Object(values);
    if (key == "mysql" && install.join("data/mysql").is_dir())
        || (key == "postgresql" && install.join("data/PG_VERSION").is_file())
    {
        config["initialized"] = Value::Bool(true);
    }
    config
}

fn merge_config(sw: &mut InstalledSoftware, values: Map<String, Value>) {
    if let Some(config) = sw.config.as_object_mut() {
        for (key, value) in values {
            config.entry(key).or_insert(value);
        }
        if sw.port == 0 {
            sw.port = config
                .get("port")
                .and_then(Value::as_u64)
                .filter(|p| *p <= u16::MAX as u64)
                .unwrap_or(0) as u16;
        }
    }
}

fn latest_backup(file: &Path, apps: &Path) -> Result<Option<(PathBuf, Vec<u8>)>> {
    let dir = file.parent().unwrap().join("backups");
    if !dir.exists() || !contained_path(apps, &dir) {
        return Ok(None);
    }
    let suffix = format!("_{}", file.file_name().unwrap().to_string_lossy());
    let mut candidates = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_file() && e.file_name().to_string_lossy().ends_with(&suffix) {
            candidates.push(e.path());
        }
    }
    candidates.sort();
    for p in candidates.into_iter().rev() {
        if let Some(bytes) = read_optional(&p)? {
            if !bytes.is_empty() && std::str::from_utf8(&bytes).is_ok() {
                return Ok(Some((p, bytes)));
            }
        }
    }
    Ok(None)
}

fn fresh_template(sw: &InstalledSoftware, install: &Path) -> Option<String> {
    // Never guess credentials or storage settings for an initialized/restarted instance.
    let data = install.join("data");
    if sw.last_started_at.is_some()
        || ["dump.rdb", "appendonly.aof", "appendonlydir"]
            .iter()
            .any(|p| install.join(p).exists())
        || sw.config.get("initialized").and_then(Value::as_bool) == Some(true)
        || (data.exists() && std::fs::read_dir(&data).ok()?.next().is_some())
    {
        return None;
    }
    // Also recognize provider-specific, user-selected data paths (for example Redis `dir ./store`).
    for key in ["dir", "datadir", "data_dir", "data_directory", "dbpath"] {
        if let Some(value) = sw.config.get(key).and_then(Value::as_str) {
            let path = Path::new(value);
            let path = if path.is_absolute() {
                path.to_owned()
            } else {
                install.join(path)
            };
            if (path.is_absolute() && !path.exists())
                || (path.is_dir() && std::fs::read_dir(path).ok()?.next().is_some())
            {
                return None;
            }
        }
    }
    let provider = crate::services::software_manager::providers::all_providers()
        .into_iter()
        .find(|provider| provider.key() == sw.key)?;
    let provider_defaults = provider.install_defaults();
    let fields: &[(&str, &str)] = match sw.key.as_str() {
        "mysql" => &[
            ("port", "3306"),
            ("bind-address", "127.0.0.1"),
            ("max_connections", "151"),
            ("character-set-server", "utf8mb4"),
            ("innodb_buffer_pool_size", "128M"),
            ("basedir", ""),
            ("datadir", ""),
        ],
        "redis" => &[
            ("port", "6379"),
            ("bind", "127.0.0.1"),
            ("protected-mode", "yes"),
            ("requirepass", ""),
            ("dir", ""),
            ("maxmemory", ""),
            ("maxmemory-policy", ""),
        ],
        _ => return None,
    };
    let mut result = if sw.key == "mysql" {
        "[mysql]\ndefault-character-set=utf8mb4\n\n[mysqld]\n".to_string()
    } else {
        String::new()
    };
    for (key, default) in fields {
        let val = sw
            .config
            .get(*key)
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            })
            .or_else(|| {
                provider_defaults.get(*key).map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                })
            })
            .unwrap_or_else(|| {
                if *key == "port" && sw.port > 0 {
                    sw.port.to_string()
                } else {
                    default.to_string()
                }
            });
        if val.contains(['\n', '\r', '\0']) {
            return None;
        }
        if val.is_empty() {
            continue;
        }
        let encoded = if val.contains([' ', '"', '\\', '#']) {
            serde_json::to_string(&val).ok()?
        } else {
            val
        };
        result.push_str(&format!(
            "{key}{}{encoded}\n",
            if sw.key == "mysql" { "=" } else { " " }
        ));
    }
    if sw.key == "mysql" {
        result.push_str(&format!(
            "lower_case_table_names={}\n",
            if cfg!(windows) {
                1
            } else if cfg!(target_os = "macos") {
                2
            } else {
                0
            }
        ));
    }
    Some(result)
}

fn unresolved_path(value: &str, install: &Path) -> bool {
    let normalized = value.replace('\\', "/");
    if normalized.contains("://")
        || !(Path::new(value).is_absolute()
            || (normalized.len() > 2 && normalized.as_bytes()[1] == b':'))
        || Path::new(value).exists()
    {
        return false;
    }
    let root = install.to_string_lossy().replace('\\', "/");
    let fold = |s: &str| {
        if cfg!(windows) {
            s.to_ascii_lowercase()
        } else {
            s.to_owned()
        }
    };
    let (value, root) = (fold(&normalized), fold(root.trim_end_matches('/')));
    value != root && !value.starts_with(&format!("{root}/"))
}

fn is_path_key(key: &str) -> bool {
    matches!(
        key,
        "basedir"
            | "datadir"
            | "data_directory"
            | "data-dir"
            | "data_dir"
            | "dbpath"
            | "dir"
            | "logfile"
            | "log-error"
            | "log_error"
            | "pidfile"
            | "pid-file"
            | "tmpdir"
            | "root"
            | "alias"
            | "include"
            | "access_log"
            | "error_log"
            | "pid"
            | "client_body_temp_path"
            | "proxy_temp_path"
            | "fastcgi_temp_path"
            | "uwsgi_temp_path"
            | "scgi_temp_path"
            | "path.data"
            | "path.logs"
    )
}

// 返回指令名及第一个值的字节范围，保留行的其余部分（注释、格式和额外参数）。
fn directive(line: &str) -> Option<(&str, std::ops::Range<usize>)> {
    let start = line.len() - line.trim_start().len();
    let rest = &line[start..];
    if rest.starts_with(['#', ';', '[']) || rest.is_empty() {
        return None;
    }
    let end_key = rest.find(|c: char| c.is_whitespace() || c == '=')? + start;
    let key = &line[start..end_key];
    let value_start = end_key + line[end_key..].find(|c: char| !c.is_whitespace() && c != '=')?;
    let tail = &line[value_start..];
    let end = if tail.starts_with(['\'', '"']) {
        // 带转义的引号配置交由原软件处理；这里仅定位未转义的闭合引号。
        let quote = tail.as_bytes()[0];
        let mut escaped = false;
        let mut closing = None;
        for (i, b) in tail.bytes().enumerate().skip(1) {
            if b == quote && !escaped {
                closing = Some(i + 1);
                break;
            }
            escaped = b == b'\\' && !escaped;
        }
        closing?
    } else {
        tail.find(|c: char| c.is_whitespace() || c == ';' || c == '#')
            .unwrap_or(tail.len())
    };
    Some((key, value_start..value_start + end))
}

fn unquote(value: &str) -> &str {
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

fn read_values(key: &str, content: &str) -> Map<String, Value> {
    let allowed: &[&str] = match key {
        "redis" => &[
            "port",
            "bind",
            "protected-mode",
            "requirepass",
            "maxmemory",
            "maxmemory-policy",
            "dir",
        ],
        "mysql" => &[
            "port",
            "bind-address",
            "max_connections",
            "character-set-server",
            "innodb_buffer_pool_size",
            "basedir",
            "datadir",
        ],
        "postgresql" => &[
            "port",
            "listen_addresses",
            "max_connections",
            "shared_buffers",
            "data_directory",
        ],
        "nginx" => &["listen", "root", "worker_processes", "worker_connections"],
        _ => &[],
    };
    let mut values = Map::new();
    let mut mysql_section = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if key == "mysql" && trimmed.starts_with('[') {
            mysql_section = trimmed.eq_ignore_ascii_case("[mysqld]");
        }
        if key == "mysql" && !mysql_section {
            continue;
        }
        if let Some((field, span)) = directive(line) {
            if !allowed.contains(&field) {
                continue;
            }
            let raw = unquote(&line[span]);
            let decoded = if line.contains('"') && key == "redis" {
                serde_json::from_str::<String>(&format!("\"{raw}\"")).unwrap_or_else(|_| raw.into())
            } else {
                raw.into()
            };
            let value = if matches!(
                field,
                "port" | "listen" | "max_connections" | "worker_connections"
            ) {
                decoded
                    .parse::<u64>()
                    .map(Value::from)
                    .unwrap_or_else(|_| Value::String(decoded))
            } else {
                Value::String(decoded)
            };
            values.insert(field.into(), value);
        }
    }
    values
}

fn rewrite_paths(content: &str, sw: &InstalledSoftware, install: &Path) -> String {
    let mut result = String::with_capacity(content.len());
    for line in content.split_inclusive('\n') {
        if let Some((key, span)) = directive(line) {
            if is_path_key(key) {
                let value = unquote(&line[span.clone()]);
                if let Some(updated) = rebase(value, sw, install) {
                    let quoted = if sw.key == "postgresql" {
                        format!("'{}'", updated.replace('\'', "''"))
                    } else if updated.contains([' ', '#', ';', '\'']) {
                        format!("\"{}\"", updated.replace('"', "\\\""))
                    } else {
                        updated
                    };
                    result.push_str(&line[..span.start]);
                    result.push_str(&quoted);
                    result.push_str(&line[span.end..]);
                    continue;
                }
            }
        }
        result.push_str(line);
    }
    result
}

fn rebase(value: &str, sw: &InstalledSoftware, install: &Path) -> Option<String> {
    let normalized = value.replace('\\', "/");
    // 不能把相对目录、环境变量、URL 或外部仍有效的路径误当作迁移残留。
    if !(Path::new(value).is_absolute()
        || (normalized.len() > 2 && normalized.as_bytes()[1] == b':'))
        || normalized.contains("://")
    {
        return None;
    }
    let new_root = install.to_string_lossy().replace('\\', "/");
    let fold = |s: &str| {
        if cfg!(windows) {
            s.to_ascii_lowercase()
        } else {
            s.to_owned()
        }
    };
    let norm_cmp = fold(&normalized);
    let new_cmp = fold(&new_root);
    if norm_cmp == new_cmp || norm_cmp.starts_with(&format!("{new_cmp}/")) {
        return None;
    }
    if Path::new(value).exists() {
        return None;
    }
    let old = sw
        .install_path
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_owned();
    let old_cmp = fold(old.trim_end_matches('/'));
    // A folder name alone does not establish that an unavailable external database belongs to this installation.
    // Only an explicit old absolute installation root is evidence for an automatic rebase.
    if !(Path::new(&sw.install_path).is_absolute() || old.contains(":/"))
        || !(norm_cmp == old_cmp || norm_cmp.starts_with(&format!("{old_cmp}/")))
    {
        return None;
    }
    let suffix = normalized[old.len()..].trim_start_matches('/').to_string();
    if suffix.split('/').any(|p| p == ".." || p.contains(':')) {
        return None;
    }
    Some(if suffix.is_empty() {
        new_root
    } else {
        format!("{new_root}/{suffix}")
    })
}
