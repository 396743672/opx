//! 平台无关的硬件规格采集。
//!
//! 目标：把 Argus 性能页那套「规格清单」的数据来源收敛到一处，并按平台分发。
//! 约定：
//! - 任何字段取不到都保持 `None`，由前端显示「不可用」，**不允许**用 0 或估算值顶替；
//! - 某个平台/某次查询失败只影响该字段，不能拖垮 `/system/info` 的整体采样；
//! - 平台专有概念（Windows 的句柄、分页池）在别的平台永远是 `None`，这是语义而非缺失。

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

/// macOS 以及其他平台：能编译、不伪造，全部留空。
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
mod other;

use crate::models::system::SystemSpecs;

/// 采集当前平台的规格。永不 panic，失败即为空。
pub fn collect() -> SystemSpecs {
    let mut specs = SystemSpecs::default();

    #[cfg(target_os = "windows")]
    windows::collect(&mut specs);

    #[cfg(target_os = "linux")]
    linux::collect(&mut specs);

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    other::collect(&mut specs);

    specs
}

/// KB → 字节，WMI 的内存类属性普遍是 KB。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn kb_to_bytes(kb: u64) -> u64 {
    kb.saturating_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kb_to_bytes_does_not_overflow() {
        assert_eq!(kb_to_bytes(1), 1024);
        assert_eq!(kb_to_bytes(u64::MAX), u64::MAX);
    }

    #[test]
    fn collect_never_panics_and_leaves_unknowns_empty() {
        // 采集结果允许全空（例如无权限、虚拟机），但必须能安全调用。
        let specs = collect();
        assert!(specs.memory.committed_used.is_none() || specs.memory.committed_total.is_some());
    }
}
