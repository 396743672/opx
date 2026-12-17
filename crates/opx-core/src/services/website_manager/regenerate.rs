//! 在同一个写操作内同步站点配置、校验、持久化并重载 nginx。
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::models::software::{InstalledSoftware, SoftwareStatus};
use crate::models::website::{Site, WebsiteList};
use crate::services::website_manager::nginx_conf;
use crate::utils::paths;
use crate::utils::process;

/// 决定调用哪个 nginx 可执行文件。
///
/// Windows 一直是 `<install>/nginx.exe`。非 Windows 此前写死 `"nginx"`（靠 PATH），
/// 但 opx 自建的 nginx 在 `<install>/sbin/nginx`，**根本不在 PATH 里** →
/// 保存站点时 `nginx -t` 报 `os error 2`，表现为「上传静态包后保存失败」（实测 Debian 13）。
/// 现在优先用自建路径，只有在它不存在时才退回 PATH（给系统包安装的 nginx 留出口）。
pub fn nginx_program(install_path: &Path) -> std::path::PathBuf {
    #[cfg(windows)]
    {
        install_path.join("nginx.exe")
    }
    #[cfg(not(windows))]
    {
        let built = install_path.join("sbin").join("nginx");
        if built.is_file() {
            built
        } else {
            std::path::PathBuf::from("nginx")
        }
    }
}

pub fn run_nginx(install_path: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    let program = nginx_program(install_path);

    process::hidden(program)
        .args(args)
        .current_dir(install_path)
        .output()
}

/// 每次只替换有变化的配置文件，保留被覆盖的字节用于还原。
#[derive(Default)]
struct ConfigChanges(Vec<(PathBuf, Option<Vec<u8>>)>);

fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn replace(path: &Path, content: Option<&[u8]>) -> io::Result<()> {
    if let Some(bytes) = content {
        let parent = path.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("配置路径无父目录: {}", path.display()),
            )
        })?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        // 继承原配置权限（Unix mode / Windows 属性）：nginx 配置可能被非 opx 账号读取，
        // 不能因为换了临时文件就把它变成 0600。
        if let Ok(metadata) = fs::metadata(path) {
            file.as_file().set_permissions(metadata.permissions())?;
        }
        file.write_all(bytes)?;
        // 按约定顺序替换：先放开目标只读位 → persist → 恢复。Unix 下本函数不改权限位
        // （继承来的 mode 原样保留），Windows 下清只读位才能 rename 覆盖。
        paths::persist_keeping_readonly(file, path)?;
        Ok(())
    } else {
        fs::remove_file(path)
    }
}

impl ConfigChanges {
    fn set(&mut self, path: &Path, content: Option<&[u8]>) -> io::Result<()> {
        let old = read_optional(path)?;
        if old.as_deref() != content {
            replace(path, content)?;
            self.0.push((path.to_owned(), old));
        }
        Ok(())
    }

    fn transaction(update: impl FnOnce(&mut Self) -> Result<(), String>) -> Result<(), String> {
        let mut files = Self::default();
        if let Err(mut err) = update(&mut files) {
            for (path, old) in files.0.into_iter().rev() {
                if let Err(e) = replace(&path, old.as_deref()) {
                    err.push_str(&format!("\n还原配置 {} 失败: {e}", path.display()));
                }
            }
            return Err(err);
        }
        Ok(())
    }

    fn sync(&mut self, dir: &Path, old: &[Site], sites: &[Site], source: Option<(&str, &str)>) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut names = std::collections::HashSet::new();
        for site in sites {
            let filename = nginx_conf::site_conf_filename(site);
            if !names.insert(filename.to_ascii_lowercase()) {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("i18n:siteConfNameConflict: {filename}")));
            }
            let mut dest = dir.join(&filename);
            let mut other = dir.join(format!("{filename}.disabled"));
            if !site.enabled {
                std::mem::swap(&mut dest, &mut other);
            }
            if let Some((_, text)) = source.filter(|(id, _)| *id == site.id) {
                self.set(&dest, Some(text.as_bytes()))?;
            } else if site.custom_conf {
                // 手写模式只切换文件名，不能用表单覆盖已保存的手写配置。
                if !dest.try_exists()? {
                    // 手写配置还得从停用态文件（.conf.disabled）搬过来；两个文件都不存在时
                    // （首次保存的手写站点）退回表单生成内容，不能让 read 的 NotFound 阻断保存。
                    let bytes = match read_optional(&other)? {
                        Some(bytes) => bytes,
                        None => nginx_conf::generate_server_block(site).into_bytes(),
                    };
                    self.set(&dest, Some(&bytes))?;
                }
            } else {
                // 新建停用站点也写完整配置，启用时同步应用最新生成规则。
                self.set(&dest, Some(nginx_conf::generate_server_block(site).as_bytes()))?;
            }
            self.set(&other, None)?;
        }
        // 只删除由本次修改移除或改名的文件，保留用户自行添加的配置。
        for site in old {
            let filename = nginx_conf::site_conf_filename(site);
            if !names.contains(&filename.to_ascii_lowercase()) {
                self.set(&dir.join(&filename), None)?;
                self.set(&dir.join(format!("{filename}.disabled")), None)?;
            }
        }
        Ok(())
    }
}

pub(super) fn commit(
    nginx: &InstalledSoftware,
    old: &WebsiteList,
    next: &WebsiteList,
    store: &Path,
    source: Option<(&str, &str)>,
) -> Result<(), String> {
    let base = Path::new(&nginx.install_path);
    commit_with(base, old, next, store, source, |args, error| {
        if nginx.status == SoftwareStatus::Running {
            let output = run_nginx(base, args).map_err(|e| e.to_string())?;
            if !output.status.success() {
                tracing::warn!(stderr = %String::from_utf8_lossy(&output.stderr), ?args, "nginx 命令失败");
                return Err(error.to_string());
            }
        }
        Ok(())
    })
}

pub(super) fn commit_with(
    base: &Path,
    old: &WebsiteList,
    next: &WebsiteList,
    store: &Path,
    source: Option<(&str, &str)>,
    run: impl Fn(&[&str], &str) -> Result<(), String>,
) -> Result<(), String> {
    ConfigChanges::transaction(|files| {
        let conf = base.join("conf");
        files.sync(&conf.join("sites"), &old.websites, &next.websites, source).map_err(|e| e.to_string())?;
        let main = conf.join("nginx.conf");
        if main.try_exists().map_err(|e| e.to_string())? {
            let text = fs::read_to_string(&main).map_err(|e| e.to_string())?;
            files.set(&main, Some(nginx_conf::ensure_include(&text).as_bytes())).map_err(|e| e.to_string())?;
        }
        run(&["-t"], "i18n:nginxConfInvalid")?;
        files.set(store, Some(&serde_json::to_vec_pretty(next).map_err(|e| e.to_string())?)).map_err(|e| e.to_string())?;
        run(&["-s", "reload"], "i18n:nginxReloadFailed")
    })
}

/// 仅同步指定站点，不清理未列出的文件。
pub fn sync_site_files(sites_dir: &Path, sites: &[Site]) -> io::Result<()> {
    ConfigChanges::transaction(|files| files.sync(sites_dir, &[], sites, None).map_err(|e| e.to_string()))
        .map_err(io::Error::other)
}
#[cfg(all(test, unix))]
mod tests {
    use super::nginx_program;

    /// 回归：自建 nginx 在 `<install>/sbin/nginx`，非 Windows 必须优先用它。
    /// 此前写死 `"nginx"`（PATH 查找），服务器上必然 `os error 2`——
    /// 表现为「上传静态包后保存站点失败」。
    #[test]
    fn nginx_program_prefers_self_built_binary() {
        let dir = std::env::temp_dir().join(format!("opx_nginx_program_{}", std::process::id()));
        let sbin = dir.join("sbin");
        std::fs::create_dir_all(&sbin).unwrap();
        let bin = sbin.join("nginx");
        std::fs::write(&bin, b"#!/bin/sh\n").unwrap();
        assert_eq!(nginx_program(&dir), bin, "存在自建二进制时应返回 sbin/nginx");

        std::fs::remove_file(&bin).unwrap();
        assert_eq!(
            nginx_program(&dir),
            std::path::PathBuf::from("nginx"),
            "自建二进制不存在时退回 PATH"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
