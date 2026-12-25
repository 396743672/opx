//! 整机快照与灾难还原（01-spec.md 契约）。
//!
//! 分层：`opx-core`（本模块，零 tauri 依赖）← 壳层 `commands/fullmachine` 薄壳。
//! 设计权威：`docs/fullmachine-snapshot/01-spec.md`（架构师签发，§4 命令契约不可改）。
//! 上传/下载复用 `backup_transfer` 的 5 后端 + 8MiB 分片 + sha256 + 断点续传，
//! 仅以 `TransferJob.package_kind` 分支（§5），不改 trait / 5 后端。
//!
//! - [`model`] —— DTO（meta / result / refill / progress / completed / schedule）
//! - [`redact`] —— SENSITIVE_KEYS（11 项）唯一事实源 + 内存脱敏 + needs_refill
//! - [`target`] —— 空目录判定（apps/data 严格空、config 仅 web-token、settings 放行）
//! - [`pack`] —— 流式 zip + 内嵌 meta
//! - [`manifest`] —— `data/fullmachine/manifest.json` 原子读写 + 滚动保留
//! - [`restore_support`] —— zip slip / CRC / 原子落地 + 逆序回滚
//! - [`restore_staging`] —— 固定 inbox 落点 + 整机操作并发守卫 + 终态清理
//! - [`restore`] —— 下载→校验→解压→落地→增量扫描编排
//! - [`schedule`] —— 独立 `fullmachine_schedule.json`，默认关闭
//! - [`error`] —— 统一错误 + i18n_name/detail/is_retryable
//! - [`event_degrade`] —— `fullmachine-progress` / `fullmachine-completed`

pub mod error;
pub mod event_degrade;
pub mod manifest;
pub mod model;
pub mod pack;
pub mod redact;
pub mod restore;
pub mod restore_staging;
pub mod restore_support;
pub mod schedule;
pub mod target;
pub mod upload;

pub use error::FullMachineError;
pub use restore_staging::try_acquire;
