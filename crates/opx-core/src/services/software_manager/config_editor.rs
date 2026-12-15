use anyhow::Result;
use std::path::{Path, PathBuf};

use crate::models::software::ConfigSchema;

pub type FormData = std::collections::BTreeMap<String, serde_json::Value>;

#[derive(Debug, Clone, PartialEq)]
pub enum ConfigFormat {
    Ini,
    KeyValue,
    NginxConf,
    Json,
    Plaintext,
}

pub fn detect_format(file_path: &Path) -> ConfigFormat {
    let name = file_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.ends_with(".ini") || name == "my.cnf" {
        ConfigFormat::Ini
    } else if name == "postgresql.conf" {
        // PostgreSQL 配置是 `key = value`（等号分隔、无 section），本质即 INI 语法
        ConfigFormat::Ini
    } else if name == "redis.conf" {
        ConfigFormat::KeyValue
    } else if name.ends_with(".conf") {
        if name == "nginx.conf" {
            ConfigFormat::NginxConf
        } else {
            ConfigFormat::KeyValue
        }
    } else if name.ends_with(".json") {
        ConfigFormat::Json
    } else {
        ConfigFormat::Plaintext
    }
}

/// 把表单数据写回配置文件（保留未涉及的字段）
pub fn write_form_to_config(
    file_path: &Path,
    schema: &ConfigSchema,
    form: &FormData,
) -> Result<()> {
    let content = std::fs::read_to_string(file_path).unwrap_or_default();
    let format = detect_format(file_path);
    let mut new_content = content;

    for (key, value) in form {
        // 跳过 ephemeral 字段：敏感一次性值（如 MySQL 初始化密码）绝不写入配置文件
        if schema.ephemeral_keys.iter().any(|k| k == key) {
            continue;
        }
        let field = schema.fields.iter().find(|f| &f.key == key);
        if let Some(field) = field {
            new_content = match format {
                ConfigFormat::Ini => {
                    ini_upsert(&new_content, field.section.as_deref(), key, value)?
                }
                ConfigFormat::KeyValue => kv_upsert(&new_content, key, value)?,
                ConfigFormat::NginxConf => nginx_upsert(&new_content, key, value)?,
                ConfigFormat::Json => json_upsert(&new_content, key, value)?,
                ConfigFormat::Plaintext => new_content,
            };
        }
    }

    backup_config(file_path)?;
    // 原子写：写 .tmp + rename，避免崩溃/断电损坏配置文件
    let tmp_path = file_path.with_extension("tmp");
    std::fs::write(&tmp_path, new_content)?;
    std::fs::rename(&tmp_path, file_path)?;
    Ok(())
}

pub fn read_config_source(file_path: &Path) -> Result<String> {
    Ok(std::fs::read_to_string(file_path)?)
}

pub fn write_config_source(file_path: &Path, content: &str) -> Result<()> {
    backup_config(file_path)?;
    // 原子写
    let tmp_path = file_path.with_extension("tmp");
    std::fs::write(&tmp_path, content)?;
    std::fs::rename(&tmp_path, file_path)?;
    Ok(())
}

#[cfg(test)]
mod restore_tests {
    use super::*;
    use std::fs;

    #[test]
    fn restore_oldest_at_capacity_keeps_previous_configuration() -> Result<()> {
        let root = tempfile::tempdir()?;
        let config = root.path().join("app.conf");
        let dir = root.path().join("backups");
        fs::create_dir(&dir)?;
        for i in 1..=5 {
            fs::write(dir.join(format!("2026010{i}_000000_app.conf")), [i])?;
        }
        fs::write(&config, b"current")?;
        restore_config(&config, "20260101_000000_app.conf")?;
        assert_eq!(fs::read(&config)?, [1]);
        let files = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
        assert_eq!(files.len(), 5);
        assert!(files.iter().any(|f| fs::read(f.path()).unwrap() == b"current"));
        Ok(())
    }

    #[test]
    fn consecutive_backups_are_distinct_and_missing_selection_is_harmless() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("app.conf");
        fs::write(&path, b"first")?;
        let first = backup_config(&path)?;
        fs::write(&path, b"second")?;
        let second = backup_config(&path)?;
        assert_ne!(first, second);
        assert!(restore_config(&path, "missing_app.conf").is_err());
        assert_eq!(fs::read(&first)?, b"first");
        assert_eq!(fs::read(&path)?, b"second");
        assert_eq!(fs::read_dir(root.path().join("backups"))?.count(), 2);
        Ok(())
    }
}

pub fn backup_config(file_path: &Path) -> Result<PathBuf> {
    let backup = create_backup(file_path)?;
    rotate_backups(file_path)?;
    Ok(backup)
}

/// 先在配置目录暂存所选内容，替换成功后再轮转，避免淘汰正在恢复的备份。
pub fn restore_config(file_path: &Path, backup_name: &str) -> Result<()> {
    let parent = file_path.parent().ok_or_else(|| anyhow::anyhow!("配置文件路径无父目录"))?;
    let name = file_path.file_name().and_then(|n| n.to_str()).unwrap_or("config");
    anyhow::ensure!(Path::new(backup_name).file_name() == Some(backup_name.as_ref())
        && backup_name.ends_with(&format!("_{name}")), "备份文件名不匹配");
    let selected = parent.join("backups").join(backup_name);
    let staged = tempfile::NamedTempFile::new_in(parent)?;
    std::fs::copy(selected, staged.path())?;
    staged.as_file().sync_all()?;
    create_backup(file_path)?;
    staged.persist(file_path)?;
    rotate_backups(file_path)
}

fn create_backup(file_path: &Path) -> Result<PathBuf> {
    let parent = file_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("配置文件路径无父目录: {}", file_path.display()))?;
    let backup_dir = parent.join("backups");
    std::fs::create_dir_all(&backup_dir)?;

    let ts = chrono::Local::now().format("%Y%m%d_%H%M%S_%9f");
    let filename = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let mut backup_path = backup_dir.join(format!("{ts}_{filename}"));
    if !file_path.try_exists()? {
        return Ok(backup_path);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(&backup_dir)?;
    std::fs::copy(file_path, tmp.path())?;
    for seq in 1u32.. {
        match tmp.persist_noclobber(&backup_path) {
            Ok(_) => return Ok(backup_path),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                tmp = e.file;
                backup_path = backup_dir.join(format!("{ts}_{seq:08}_{filename}"));
            }
            Err(e) => return Err(e.into()),
        }
    }
    unreachable!()
}

fn rotate_backups(file_path: &Path) -> Result<()> {
    let filename = file_path.file_name().and_then(|n| n.to_str()).unwrap_or("config");
    let dir = file_path.with_file_name("backups");
    cleanup_old_backups(&dir, filename, 5)
}

fn cleanup_old_backups(dir: &Path, target_filename: &str, retain: usize) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter(|e| {
            // 仅保留以 _{target_filename} 结尾的条目（本配置文件的备份）
            e.file_name()
                .to_str()
                .map(|name| name.ends_with(&format!("_{}", target_filename)))
                .unwrap_or(false)
        })
        .collect();
    entries.sort_by_key(|e| e.file_name());
    if entries.len() > retain {
        for entry in entries.iter().take(entries.len() - retain) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

// —— INI 解析（[section] + key=value） ——

/// 规范化 section 名：去掉两端的方括号（schema 可存 "[mysqld]" 或 "mysqld"）
fn normalize_section(s: &str) -> &str {
    let s = s.trim();
    if s.starts_with('[') && s.ends_with(']') && s.len() >= 2 {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn ini_upsert(
    content: &str,
    section: Option<&str>,
    key: &str,
    value: &serde_json::Value,
) -> Result<String> {
    let v_str = value_to_string(value);
    let target_section = section.map(normalize_section);
    let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
    let mut section_idx: Option<usize> = None;
    let mut found = false;

    if let Some(s) = target_section {
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim();
            if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
                let inner = &t[1..t.len() - 1];
                if inner == s {
                    section_idx = Some(i);
                    break;
                }
            }
        }
        if section_idx.is_none() {
            lines.push(String::new());
            lines.push(format!("[{}]", s));
            lines.push(format!("{}={}", key, v_str));
            return Ok(lines.join("\n"));
        }
    }

    let start = section_idx.unwrap_or(0);
    let mut insert_at = start + 1;
    for i in start + 1..lines.len() {
        let t = lines[i].trim();
        // section=None 时，遇到第一个 [section] 块就停止（与 ini_lookup 语义对称）
        if t.starts_with('[') && t.ends_with(']') {
            break;
        }
        if let Some(eq) = t.find('=') {
            let k = t[..eq].trim();
            if k == key {
                lines[i] = format!("{}={}", key, v_str);
                found = true;
                break;
            }
        }
        insert_at = i + 1;
    }

    if !found {
        // 空内容（len=0）时 start+1=1 越界，clamp 到 len 避免 panic。
        // 场景：PG 首次初始化前 postgresql.conf 尚不存在，首次写配置为空内容。
        let insert_at = insert_at.min(lines.len());
        lines.insert(insert_at, format!("{}={}", key, v_str));
    }
    Ok(lines.join("\n"))
}

// —— KeyValue 解析（key value 空格分隔，无 section） ——

fn kv_upsert(
    content: &str,
    key: &str,
    value: &serde_json::Value,
) -> Result<String> {
    let v_str = value_to_string(value);
    let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
    let mut found = false;
    for i in 0..lines.len() {
        let t = lines[i].trim();
        if t.starts_with('#') || t.is_empty() {
            continue;
        }
        let mut parts = t.splitn(2, char::is_whitespace);
        if let Some(k) = parts.next() {
            if k == key {
                if v_str.is_empty() {
                    // 空值：注释掉该行，避免配置文件中出现 bare key 如 `requirepass` 导致启动失败
                    lines[i] = format!("#{}", lines[i]);
                } else {
                    lines[i] = format!("{} {}", key, v_str);
                }
                found = true;
                break;
            }
        }
    }
    if !found && !v_str.is_empty() {
        lines.push(format!("{} {}", key, v_str));
    }
    Ok(lines.join("\n"))
}

// —— NginxConf 解析（行级匹配 + upsert） ——

fn nginx_upsert(
    content: &str,
    key: &str,
    value: &serde_json::Value,
) -> Result<String> {
    let v_str = value_to_string(value);
    let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
    let mut found = false;
    for i in 0..lines.len() {
        let t = lines[i].trim();
        if t.starts_with('#') || t.is_empty() {
            continue;
        }
        let mut parts = t.splitn(2, char::is_whitespace);
        if let Some(k) = parts.next() {
            if k == key {
                if v_str.is_empty() {
                    lines[i] = format!("#{}", lines[i]);
                } else {
                    lines[i] = format!("{} {};", key, v_str);
                }
                found = true;
                break;
            }
        }
    }
    if !found && !v_str.is_empty() {
        lines.push(format!("{} {};", key, v_str));
    }
    Ok(lines.join("\n"))
}

// —— JSON 解析 ——

fn json_upsert(
    content: &str,
    key: &str,
    value: &serde_json::Value,
) -> Result<String> {
    let mut v: serde_json::Value = if content.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(content)?
    };
    let obj = v
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("JSON 根不是对象，无法 upsert 字段 {}", key))?;
    obj.insert(key.to_string(), value.clone());
    Ok(serde_json::to_string_pretty(&v)?)
}

// —— 辅助 ——

fn value_to_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

