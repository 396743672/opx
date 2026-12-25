//! 新应用按不可变 ID 分配目录；旧版按名称分配的目录只在确认独占后才允许修改。
use std::path::{Path, PathBuf};

pub(super) fn name(value: &str) -> anyhow::Result<String> {
    let name = value.trim();
    anyhow::ensure!(
        !name.is_empty()
            && !name.ends_with('.')
            && !name.chars().any(|c| {
                c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            }),
        "应用名称为空或包含非法字符"
    );
    Ok(name.to_owned())
}

pub(super) fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// 目录创建本身也是排他操作。清单提交前由 TempDir 负责失败回滚。
pub(super) fn allocate(base: &Path, id: &str) -> std::io::Result<tempfile::TempDir> {
    std::fs::create_dir_all(base)?;
    tempfile::Builder::new()
        .prefix(id)
        .rand_bytes(0)
        .tempdir_in(base)
}

/// 使用记录中的实际入口，而非可能已编辑的显示名；拒绝删除外部或共用目录。
pub(super) fn exclusive<'a>(
    root: &Path,
    kind: &str,
    entry: &str,
    others: impl Iterator<Item = &'a str>,
) -> anyhow::Result<PathBuf> {
    let base = root.join(kind);
    let file = root.join(entry);
    let dir = file
        .parent()
        .ok_or_else(|| anyhow::anyhow!("应用目录无效"))?;
    anyhow::ensure!(
        dir.parent() == Some(base.as_path()) && dir.file_name().is_some(),
        "不是托管应用目录"
    );
    let resolved = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    anyhow::ensure!(
        resolved(dir).parent() == Some(resolved(&base).as_path()) || !dir.try_exists()?,
        "应用目录指向外部位置"
    );
    let key = resolved(dir).to_string_lossy().to_lowercase();
    for other in others {
        if let Some(parent) = root.join(other).parent() {
            anyhow::ensure!(
                resolved(parent).to_string_lossy().to_lowercase() != key,
                "多个应用共用运行目录，操作已取消"
            );
        }
    }
    Ok(dir.to_owned())
}
