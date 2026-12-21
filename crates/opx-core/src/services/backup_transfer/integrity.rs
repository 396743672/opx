//! 完整性校验：流式 sha256（不整文件入内存）+ `.sha256` sidecar。
//!
//! 强制校验，不可关。不匹配 → `IntegrityMismatch`，不删本地、不自动重试。

use std::io::{Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use super::error::TransferError;

/// 流式计算文件 sha256（hex 小写），返回 (摘要, 字节数)。
pub fn sha256_file(path: &Path) -> Result<(String, u64), TransferError> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| TransferError::Io(format!("open for hashing: {e}")))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| TransferError::Io(format!("read for hashing: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex(&hasher.finalize()), total))
}

/// 从字节流计算 sha256（远端下载流回读校验用）。
pub fn sha256_reader<R: Read>(mut reader: R) -> Result<String, TransferError> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| TransferError::Io(format!("read stream: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// 流式下载：边读远端流、边写本地文件、边算 sha256（每 256 KiB 检查一次取消）。
/// 返回 `(bytes_written, sha256_hex)`；不负责最终落地，写入目标通常是 staging `.part`。
pub fn sha256_copy<R: Read, W: Write>(
    mut reader: R,
    writer: &mut W,
    cancel: &CancellationToken,
) -> Result<(u64, String), TransferError> {
    if cancel.is_cancelled() {
        return Err(TransferError::Cancelled);
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        if cancel.is_cancelled() {
            return Err(TransferError::Cancelled);
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| TransferError::Io(format!("download read: {e}")))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| TransferError::Io(format!("download write: {e}")))?;
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    writer
        .flush()
        .map_err(|e| TransferError::Io(format!("download flush: {e}")))?;
    Ok((total, hex(&hasher.finalize())))
}

/// 归一化 `.zip.sha256` sidecar 内容：trim + 大小写不敏感，非法内容大声失败。
pub fn normalize_expected_hex(sidecar_bytes: &[u8]) -> Result<String, TransferError> {
    let s = String::from_utf8_lossy(sidecar_bytes);
    let s = s.trim();
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(TransferError::ManifestInvalid("checksum sidecar format".into()));
    }
    Ok(s.to_ascii_lowercase())
}

/// 校验 sidecar 内容（明文 hex，非敏感）。期望值来自本地计算。
pub fn verify_sidecar(sidecar_bytes: &[u8], expected_hex: &str) -> Result<(), TransferError> {
    let got = String::from_utf8_lossy(sidecar_bytes);
    let got = got.trim();
    if !got.eq_ignore_ascii_case(expected_hex) {
        return Err(TransferError::Io("sidecar checksum differs".into()));
    }
    Ok(())
}

pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn known_sha256() {
        // echo -n "abc" | sha256sum
        let got = sha256_reader(Cursor::new(b"abc")).unwrap();
        assert_eq!(
            got,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sha256_copy_streams_and_hashes() {
        let mut out = Vec::new();
        let tok = CancellationToken::new();
        let (n, hash) = sha256_copy(Cursor::new(b"abc"), &mut out, &tok).unwrap();
        assert_eq!(n, 3);
        assert_eq!(out, b"abc");
        assert_eq!(hash, sha256_reader(Cursor::new(b"abc")).unwrap());
        tok.cancel();
        assert_eq!(
            sha256_copy(Cursor::new(b"x"), &mut out, &tok).unwrap_err(),
            super::TransferError::Cancelled
        );
    }

    #[test]
    fn expected_hex_is_case_insensitive_and_trimmed() {
        let raw = b"BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD\n";
        assert_eq!(
            normalize_expected_hex(raw).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(normalize_expected_hex(b"short").is_err());
    }

    #[test]
    fn sha256_file_and_tamper() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.bin");
        std::fs::write(&p, b"hello world").unwrap();
        let (h, n) = sha256_file(&p).unwrap();
        assert_eq!(n, 11);
        assert_eq!(h.len(), 64);
        assert!(verify_sidecar(format!("{h}\n").as_bytes(), &h).is_ok());
        std::fs::write(&p, b"hello worlD").unwrap();
        let (h2, _) = sha256_file(&p).unwrap();
        assert_ne!(h, h2);
        assert!(verify_sidecar(h2.as_bytes(), &h).is_err());
    }
}
