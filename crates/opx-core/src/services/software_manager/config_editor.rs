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

    /// 备份/恢复都写临时文件的句柄（不再二次打开同一路径），且不留下临时文件。
    /// Windows 上老写法（`fs::copy(.., tmp.path())`）会直接 Sharing Violation，
    /// Unix 不报错但同样的行为断言保证两个平台一致。
    #[test]
    fn backup_and_restore_write_through_the_temp_handle() -> Result<()> {
        let root = tempfile::tempdir()?;
        let config = root.path().join("app.conf");
        fs::write(&config, b"original")?;
        let backup = backup_config(&config)?;
        assert_eq!(fs::read(&backup)?, b"original");
        // 备份目录里只有备份文件本身，没有残留在途的临时文件
        assert_eq!(fs::read_dir(root.path().join("backups"))?.count(), 1);
        fs::write(&config, b"changed")?;
        restore_config(&config, backup.file_name().unwrap().to_str().unwrap())?;
        assert_eq!(fs::read(&config)?, b"original");
        // 配置目录只有配置 + backups/，没有 .tmp 之类的中间文件
        let names: Vec<String> = fs::read_dir(root.path())?
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"app.conf".to_string()));
        assert!(names.contains(&"backups".to_string()));
        assert_eq!(names.len(), 2, "配置目录多出中间文件: {:?}", names);
        Ok(())
    }

    /// 恢复时沿用目标已有权限：0600 的配置不会被 0644 覆盖，反之亦然。
    #[cfg(unix)]
    #[test]
    fn restore_keeps_target_permissions() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir()?;
        let config = root.path().join("app.conf");
        fs::write(&config, b"secret")?;
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600))?;
        let backup = backup_config(&config)?;
        assert_eq!(fs::metadata(&backup)?.permissions().mode() & 0o777, 0o600);
        fs::set_permissions(&config, fs::Permissions::from_mode(0o640))?;
        restore_config(&config, backup.file_name().unwrap().to_str().unwrap())?;
        assert_eq!(
            fs::metadata(&config)?.permissions().mode() & 0o777,
            0o640,
            "恢复不得改变目标配置的权限位"
        );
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
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    // 直接写暂存文件的句柄：Windows 下 NamedTempFile 的是独占句柄（share_mode=0），
    // 再对 staged.path() 做 fs::copy/File::create 会被第二个句柄拒绝（Sharing Violation）。
    if let Some(meta) = std::fs::metadata(file_path)
        .or_else(|_| std::fs::metadata(&selected))
        .ok()
    {
        inherit_permissions(&meta, staged.as_file())?;
    }
    copy_into(&selected, staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    create_backup(file_path)?;
    staged.persist(file_path)?;
    rotate_backups(file_path)
}

/// 把源文件内容写入已打开的句柄（不重新打开目标路径，见 `restore_config` 的说明）。
fn copy_into(source: &Path, target: &mut std::fs::File) -> std::io::Result<()> {
    let mut input = std::fs::File::open(source)?;
    std::io::copy(&mut input, target)?;
    Ok(())
}

/// 让暂存文件继承 `metadata` 的权限位（Unix mode / Windows 属性）。
///
/// 重写配置时若丢掉原有权限（原本 0644 的 my.cnf 被 0600 的临时文件覆盖），
/// 以其他账号运行的服务就读不到自己的配置。Windows 的只读属性会挡住随后的 rename 覆盖，
/// 故先去掉（Unix 没有这个概念，mode 原样保留）。
fn inherit_permissions(metadata: &std::fs::Metadata, staged: &std::fs::File) -> std::io::Result<()> {
    let perms = metadata.permissions();
    #[cfg(windows)]
    let perms = {
        let mut perms = perms;
        perms.set_readonly(false);
        perms
    };
    staged.set_permissions(perms)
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
    // 写已打开的句柄而不是 tmp.path()（Windows 独占句柄 + 第二句柄 = Sharing Violation）
    if let Ok(meta) = std::fs::metadata(file_path) {
        inherit_permissions(&meta, tmp.as_file())?;
    }
    copy_into(file_path, tmp.as_file_mut())?;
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

