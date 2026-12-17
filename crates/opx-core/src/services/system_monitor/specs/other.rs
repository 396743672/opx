//! macOS 与其他平台的占位实现。
//!
//! 这些平台目前没有构建产物，也不在支持范围内：这里不猜、不伪造，
//! 让所有规格字段保持 `None`，前端统一显示「不可用」。
//! 将来要支持 macOS 时，用 sysctl / ioreg 在这里补真实采集即可。

use crate::models::system::SystemSpecs;

pub(super) fn collect(_specs: &mut SystemSpecs) {}
