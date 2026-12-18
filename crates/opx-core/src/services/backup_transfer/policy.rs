//! 策略解析与退避计算。
//!
//! 默认值 `TransferPolicy::default()` 显式给出（chunk 8MiB / concurrency 2 /
//! retries 3 / connect 15s / chunk 60s / budget 10min / keep 5 / TTL 90d），
//! 不藏在执行逻辑里（runtime-defensive）。

use std::time::Duration;

use super::error::TransferError;
use super::model::TransferPolicy;

/// 重试基础延迟（毫秒）：`delay = min(base * 2^attempt, max) * jitter`。
pub const BACKOFF_BASE_MS: u64 = 500;
/// 重试延迟上限（毫秒）。
pub const BACKOFF_MAX_MS: u64 = 8_000;

/// 计算带抖动的退避延迟。公式对齐 reliability.md §三：
/// `min(base * 2^attempt, max) * (0.5 + jitter*0.5)`，jitter ∈ [0,1)。
pub fn backoff_delay(attempt: u32, jitter: f64) -> Duration {
    let base = BACKOFF_BASE_MS.saturating_mul(1u64 << attempt.min(10));
    let capped = base.min(BACKOFF_MAX_MS) as f64;
    let factor = 0.5 + jitter.clamp(0.0, 1.0) * 0.5;
    Duration::from_millis((capped * factor) as u64)
}

/// 从 `[0,1)` 取一个抖动值。`rand_core` 已在 opx-core 锁定，用 OsRng 取 4 字节。
pub fn random_jitter() -> f64 {
    use rand_core::RngCore;
    let mut b = [0u8; 4];
    rand_core::OsRng.fill_bytes(&mut b);
    (u32::from_le_bytes(b) as f64) / (u32::MAX as f64)
}

/// 读取持久化策略文件（不存在 → 默认；存在但非法 → InvalidPolicy，大声失败）。
pub fn resolve_policy() -> Result<TransferPolicy, TransferError> {
    let path = super::config::transfer_dir().join("policy.json");
    if !path.exists() {
        return Ok(TransferPolicy::default());
    }
    let content = std::fs::read_to_string(&path)
        .map_err(|e| TransferError::Io(format!("read policy: {e}")))?;
    let p: TransferPolicy = serde_json::from_str(&content)
        .map_err(|e| TransferError::InvalidPolicy(format!("parse: {e}")))?;
    p.validate()?;
    Ok(p)
}

/// 写入策略文件（普通权限，不含秘密）。
pub fn write_policy(policy: &TransferPolicy) -> Result<(), TransferError> {
    policy.validate()?;
    let dir = super::config::transfer_dir();
    std::fs::create_dir_all(&dir).map_err(|e| TransferError::Io(format!("mkdir: {e}")))?;
    let path = dir.join("policy.json");
    let content = serde_json::to_string_pretty(policy)
        .map_err(|e| TransferError::Io(format!("serialize policy: {e}")))?;
    std::fs::write(&path, content).map_err(|e| TransferError::Io(format!("write policy: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_bounds_and_growth() {
        // attempt=0: base=500ms, jitter∈[0,1) → [250,500)
        let d0min = backoff_delay(0, 0.0);
        let d0max = backoff_delay(0, 0.999);
        assert!(d0min >= Duration::from_millis(250) && d0min < Duration::from_millis(500));
        assert!(d0max < Duration::from_millis(500));
        // 指数增长并封顶
        assert!(backoff_delay(2, 0.5) > backoff_delay(1, 0.5));
        let capped = backoff_delay(10, 1.0);
        assert!(capped <= Duration::from_millis(BACKOFF_MAX_MS));
    }

    #[test]
    fn jitter_range() {
        for _ in 0..100 {
            let j = random_jitter();
            assert!((0.0..1.0).contains(&j));
        }
    }
}
