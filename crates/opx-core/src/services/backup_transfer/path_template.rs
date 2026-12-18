//! 远端路径模板渲染（纯函数，无 IO，单测直接调）——技术方案 §3.5 的核心。
//!
//! 数据流：`SnapshotMeta.source_key/created_at` + manager 查得的 `name/version`
//! 在 enqueue 时冻结进 `TransferJob`（§5.5），本函数只读 `PathRenderContext`，
//! 不查 manager、不取 `now()` → 同一快照重传/续传日期夹不漂移。
//!
//! 清洗边界（§3.5.4）：只在「保存目的地」与「enqueue 渲染」两处调用；
//! 函数内部替换后对变量值逐段清洗、对最终路径做 §8.1 归一化复核，
//! 但不再逐字段防御性复检（跨出去的才校验，没跨出去的信类型）。

use chrono::DateTime;

use super::error::TransferError;
use super::model::{PathRenderContext, RemotePath};

/// 默认（传统）预设：`None`/缺字段的等价展开值，旧配置零影响。
pub const DEFAULT_TEMPLATE: &str = "{source_key}/{installed_id}/";
/// 日期+软件预设（新需求）。日期取快照生成时间，软件层用人可读显示名+版本。
pub const DATE_SOFTWARE_TEMPLATE: &str = "{yyyy}/{MM}/{dd}/{name_version}/";
/// 相对路径总长上限（字节）。
const MAX_PATH_BYTES: usize = 1024;
/// 单段长度上限（字节）。
const MAX_SEGMENT_BYTES: usize = 255;

/// 保存目的地时用于「只校验模板串」的预览上下文（值仅用于占位，不会落盘）。
/// 时间用合法 RFC3339 常量；清洗/变量校验逻辑与真实渲染完全一致。
pub fn preview_context() -> PathRenderContext<'static> {
    PathRenderContext {
        source_key: "preview",
        installed_id: "preview",
        software_name: "Preview",
        software_version: "0",
        snapshot_created_at: "2020-01-01T00:00:00+00:00",
        snapshot_id: "preview",
        source_version: "0",
    }
}

/// 8 个合法变量。
const KNOWN_VARS: [&str; 8] = [
    "source_key",
    "installed_id",
    "name",
    "version",
    "name_version",
    "yyyy",
    "MM",
    "dd",
];

/// 渲染远端相对路径。
///
/// - `template = None` → 走 [`DEFAULT_TEMPLATE`]，与旧版逐字节一致。
/// - `template = Some("")` → `InvalidTemplate`（空模板大声失败，不静默兜底）。
/// - 未知变量 / 超长 / 非法路径 → 对应错误，不猜、不回退当前日期。
pub fn render_remote_path(
    ctx: &PathRenderContext<'_>,
    template: Option<&str>,
) -> Result<RemotePath, TransferError> {
    let template = match template {
        None => DEFAULT_TEMPLATE,
        Some(t) if t.is_empty() => {
            return Err(TransferError::InvalidTemplate("empty template".into()))
        }
        Some(t) => t,
    };
    if template.len() > MAX_PATH_BYTES {
        return Err(TransferError::InvalidTemplate("template too long".into()));
    }

    // 1. 解析 created_at 自带的时区偏移，不转 UTC（+08:00 午夜快照不被算到前一天）。
    let created = DateTime::parse_from_rfc3339(ctx.snapshot_created_at).map_err(|_| {
        TransferError::InvalidTemplate(format!(
            "invalid created_at: {}",
            ctx.snapshot_created_at
        ))
    })?;
    let vars_date = (
        created.format("%Y").to_string(),
        created.format("%m").to_string(),
        created.format("%d").to_string(),
    );

    // 2. 变量替换（未知变量直接失败并点名）。
    let mut rendered = String::with_capacity(template.len() + 64);
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let end = template[i + 1..]
                .find('}')
                .ok_or_else(|| TransferError::InvalidTemplate("unterminated {var}".into()))?
                + i
                + 1;
            let var = &template[i + 1..end];
            if !KNOWN_VARS.contains(&var) {
                return Err(TransferError::InvalidTemplate(format!(
                    "unknown variable {{{var}}}"
                )));
            }
            rendered.push_str(&resolve_var(var, ctx, &vars_date));
            i = end + 1;
        } else {
            let ch = template[i..].chars().next().unwrap();
            rendered.push(ch);
            i += ch.len_utf8();
        }
    }

    // 3. 清洗 + 归一化复核（§8.1）：反斜杠伪装、绝对路径、跨段一律拒绝。
    let dir = normalize_dir(&rendered)?;
    if dir.as_bytes().len() > MAX_PATH_BYTES {
        return Err(TransferError::InvalidTemplate("rendered path too long".into()));
    }

    Ok(RemotePath {
        template: template.to_string(),
        dir,
        filename: format!("{}.zip", ctx.snapshot_id),
    })
}

/// 解析单个变量：日期变量的原始值直接取（纯数字安全），其余走统一清洗。
fn resolve_var(
    var: &str,
    ctx: &PathRenderContext<'_>,
    date: &(String, String, String),
) -> String {
    match var {
        "source_key" => sanitize(ctx.source_key),
        "installed_id" => sanitize(ctx.installed_id),
        "name" => sanitize(ctx.software_name),
        "version" => sanitize(ctx.software_version),
        "name_version" => sanitize_name_version(ctx),
        "yyyy" => date.0.clone(),
        "MM" => date.1.clone(),
        "dd" => date.2.clone(),
        _ => unreachable!("KNOWN_VARS 已校验"),
    }
}

/// `{name_version}`：先各自清洗，再用单个 `-` 连接；空则用 source_key/source_version 兜底；
/// 仍为空则该变量渲染为空串并告警（§3.5.4.3，不静默吞掉整个路径）。
fn sanitize_name_version(ctx: &PathRenderContext<'_>) -> String {
    let name = {
        let n = sanitize(ctx.software_name);
        if n.is_empty() {
            sanitize(ctx.source_key)
        } else {
            n
        }
    };
    let version = {
        let v = sanitize(ctx.software_version);
        if v.is_empty() {
            sanitize(ctx.source_version)
        } else {
            v
        }
    };
    match (name.is_empty(), version.is_empty()) {
        (false, false) => format!("{name}-{version}"),
        (false, true) => name,
        (true, false) => version,
        (true, true) => {
            tracing::warn!(
                installed_id = ctx.installed_id,
                "路径模板 {{name_version}} 清洗后为空，渲染为空段"
            );
            String::new()
        }
    }
}

/// 非法字符清洗：删除 `< > : " / \ | ? *` 与控制字符；连续空白折叠为 `-`；
/// 去掉首尾空白 / `-` / `.`。故 `a/b\c` → `abc`（不产生跨段）。
pub fn sanitize(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_dash = false;
    for ch in raw.chars() {
        if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || ch.is_control()
        {
            // 非法字符直接删；它两侧的空白不因此折叠成多余的 `-`
            continue;
        }
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_dash = true;
            }
            continue;
        }
        if pending_dash {
            out.push('-');
            pending_dash = false;
        }
        out.push(ch);
    }
    // 首尾的空白 / '-' / '.' 去掉
    out.trim_matches(|c: char| c.is_whitespace() || c == '-' || c == '.')
        .to_string()
}

/// 归一化相对目录：按 `/` 拆段，逐段校验长度与 `.`/`..`，整条复核绝对路径与反斜杠。
/// 返回以单个 `/` 结尾的相对目录（空目录返回空串）。越界报 `InvalidPath`（§8.1）。
fn normalize_dir(rendered: &str) -> Result<String, TransferError> {
    if rendered.contains('\\') {
        return Err(TransferError::InvalidPath("backslash in path".into()));
    }
    if rendered.starts_with('/') {
        return Err(TransferError::InvalidPath("absolute path".into()));
    }
    let mut segments = Vec::new();
    for seg in rendered.split('/') {
        if seg.is_empty() {
            continue; // 模板末尾 `/` 与连续 `/` 归一化掉
        }
        if seg == "." || seg == ".." {
            return Err(TransferError::InvalidPath(format!("unsafe segment {seg}")));
        }
        if seg.as_bytes().len() > MAX_SEGMENT_BYTES {
            return Err(TransferError::InvalidTemplate(format!(
                "segment too long: {} bytes",
                seg.as_bytes().len()
            )));
        }
        // 段内若残留非法字符（模板字面量里带的）同样清洗
        let cleaned = sanitize(seg);
        if cleaned.is_empty() {
            return Err(TransferError::InvalidPath("empty segment after sanitize".into()));
        }
        if cleaned != seg {
            return Err(TransferError::InvalidPath(format!(
                "illegal char in segment: {seg}"
            )));
        }
        segments.push(seg.to_string());
    }
    if segments.is_empty() {
        return Ok(String::new());
    }
    Ok(format!("{}/", segments.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>(
        created: &'a str,
        name: &'a str,
        version: &'a str,
        snap_id: &'a str,
    ) -> PathRenderContext<'a> {
        PathRenderContext {
            source_key: "postgresql",
            installed_id: "ins_8f3a",
            software_name: name,
            software_version: version,
            snapshot_created_at: created,
            snapshot_id: snap_id,
            source_version: "16.1",
        }
    }

    const TS: &str = "2026-12-17T09:31:04+08:00";

    /// ① None 与字面量默认预设渲染逐字节一致。
    #[test]
    fn default_template_matches_none() {
        let c = ctx(TS, "PostgreSQL", "16.2", "20261217_093104");
        let a = render_remote_path(&c, None).unwrap();
        let b = render_remote_path(&c, Some(DEFAULT_TEMPLATE)).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.dir, "postgresql/ins_8f3a/");
        assert_eq!(a.filename, "20261217_093104.zip");
    }

    /// ② 日期+软件预设 → `2026/12/17/PostgreSQL-16.2/`。
    #[test]
    fn date_software_preset() {
        let c = ctx(TS, "PostgreSQL", "16.2", "s1");
        let p = render_remote_path(&c, Some(DATE_SOFTWARE_TEMPLATE)).unwrap();
        assert_eq!(p.dir, "2026/12/17/PostgreSQL-16.2/");
        assert_eq!(p.template, DATE_SOFTWARE_TEMPLATE);
    }

    /// ③ 特殊字符清洗：`a/b\c` 删斜杠不跨段，空白折叠 `-`，非法字符删除。
    #[test]
    fn sanitize_special_chars() {
        assert_eq!(sanitize("Postgres SQL 16"), "Postgres-SQL-16");
        assert_eq!(sanitize("a/b\\c"), "abc");
        assert_eq!(sanitize("  nginx  "), "nginx");
        assert_eq!(sanitize("<a:b?c*>"), "abc");
        // 非法字符 `*`/`/` 删除、空白折叠 `-`；版本里的 `.` 保留（预设要求 16.2）
        let c = ctx(TS, "Postgres SQL/16*2", "1.0", "s1");
        let p = render_remote_path(&c, Some(DATE_SOFTWARE_TEMPLATE)).unwrap();
        assert!(p.dir.ends_with("Postgres-SQL162-1.0/"), "{}", p.dir);
        assert_eq!(p.dir.matches('/').count(), 4, "不得跨段: {}", p.dir);
        // 版本点号保留（与日期+软件预设的 PostgreSQL-16.2 一致）
        let c2 = ctx(TS, "PostgreSQL", "16.2", "s1");
        assert!(render_remote_path(&c2, Some(DATE_SOFTWARE_TEMPLATE))
            .unwrap()
            .dir
            .ends_with("PostgreSQL-16.2/"));
    }

    /// ④ 时间基准不漂移：+08:00 午夜按自带偏移解析，不转 UTC 到前一天。
    #[test]
    fn timezone_does_not_drift() {
        let midnight = ctx("2026-12-17T00:30:00+08:00", "nginx", "1.24", "s1");
        let p = render_remote_path(&midnight, Some(DATE_SOFTWARE_TEMPLATE)).unwrap();
        assert!(p.dir.starts_with("2026/12/17/"), "{}", p.dir);
        // 两次渲染同值
        let p2 = render_remote_path(&midnight, Some(DATE_SOFTWARE_TEMPLATE)).unwrap();
        assert_eq!(p.dir, p2.dir);
    }

    /// ⑤ 快照重传（不同"上传时间"/job.created_at）渲染同一 dir —— 函数只认 created_at。
    #[test]
    fn retransmit_same_dir() {
        let c = ctx(TS, "PostgreSQL", "16.2", "s1");
        let first = render_remote_path(&c, Some(DATE_SOFTWARE_TEMPLATE)).unwrap();
        // 模拟重传：唯一变化的是 snapshot_id（新 job），created_at 不变
        let c2 = ctx(TS, "PostgreSQL", "16.2", "s2");
        let second = render_remote_path(&c2, Some(DATE_SOFTWARE_TEMPLATE)).unwrap();
        assert_eq!(first.dir, second.dir);
        assert_ne!(first.filename, second.filename);
    }

    /// ⑥ 未知变量 / 空模板 / 超长段 → InvalidTemplate。
    #[test]
    fn invalid_templates_fail() {
        let c = ctx(TS, "PostgreSQL", "16.2", "s1");
        assert!(matches!(
            render_remote_path(&c, Some("{foo}/{yyyy}/")),
            Err(TransferError::InvalidTemplate(_))
        ));
        assert!(matches!(
            render_remote_path(&c, Some("")),
            Err(TransferError::InvalidTemplate(_))
        ));
        let long = format!("{{name}}/{}/", "x".repeat(256));
        assert!(matches!(
            render_remote_path(&c, Some(&long)),
            Err(TransferError::InvalidTemplate(_))
        ));
    }

    /// ⑦ `{name}` 走 manager 显示名，不得用 SnapshotMeta.name（用户备注名）。
    #[test]
    fn name_uses_software_name_not_snapshot_name() {
        // 用例里 software_name = "PostgreSQL"（manager），meta.name 是用户备注名，不在 ctx 中
        let c = ctx(TS, "PostgreSQL", "16.2", "s1");
        let p = render_remote_path(&c, Some("{name}/{version}/")).unwrap();
        assert_eq!(p.dir, "PostgreSQL/16.2/");
        assert!(!p.dir.contains("我的备注"));
    }

    /// ⑧ {name_version} 空清洗走兜底（source_key / source_version）。
    #[test]
    fn name_version_fallback() {
        let c = ctx(TS, "//", "??", "s1");
        let p = render_remote_path(&c, Some("{name_version}/")).unwrap();
        assert_eq!(p.dir, "postgresql-16.1/");
    }

    /// 路径穿越防护：绝对路径与 `..` 被拒。
    #[test]
    fn path_traversal_rejected() {
        let c = ctx(TS, "PostgreSQL", "16.2", "s1");
        assert!(matches!(
            render_remote_path(&c, Some("/etc/{name}/")),
            Err(TransferError::InvalidPath(_))
        ));
        assert!(matches!(
            render_remote_path(&c, Some("../{name}/")),
            Err(TransferError::InvalidPath(_))
        ));
    }

    /// created_at 非法 → InvalidTemplate，不回退当前日期。
    #[test]
    fn invalid_created_at_fails() {
        let c = ctx("not-a-date", "PostgreSQL", "16.2", "s1");
        assert!(matches!(
            render_remote_path(&c, Some(DATE_SOFTWARE_TEMPLATE)),
            Err(TransferError::InvalidTemplate(_))
        ));
    }
}
