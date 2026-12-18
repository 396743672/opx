//! 凭证仓库：OS 凭据库优先 + 本地 AES-GCM 加密降级（技术方案 §4）。
//!
//! 分层（选择顺序在 `resolve` 里显式决定，不藏在执行逻辑里）：
//!   - WindowsCredentialStore [cfg(windows)] — windows-sys Credential Manager，
//!     CRED_PERSIST_LOCAL_MACHINE（绕开 keyring 3.x 跨进程读不到的坑，§4.2）
//!   - UnixKeyringStore [cfg(not(windows))] — keyring 3（Secret Service），
//!     headless 无 D-Bus → 降级
//!   - LocalEncryptedStore [all] — AES-256-GCM 密文 + 受限 master.key（§4.4）
//!
//! 脱敏红线：secret 不进日志/错误串/事件；错误只报 dest_id 与错误码。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use super::config::{new_id, transfer_dir};
use super::error::{CredError, TransferError};
use super::event_degrade::emit_credential_degraded;
use super::model::{BackendKind, Secret};

use crate::event::EventSink;

/// 凭证仓库 trait（定义/实现/消费者三角闭合，§2.3）。
pub trait CredentialStore: Send + Sync {
    fn get(&self, dest_id: &str) -> Result<Option<Secret>, CredError>;
    /// 返回实际落点 backend（调用方写回 destination.credential_backend_hint）。
    fn set(&self, dest_id: &str, secret: &Secret) -> Result<BackendKind, CredError>;
    fn delete(&self, dest_id: &str) -> Result<(), CredError>;
    fn backend(&self) -> BackendKind;
}

// ---------------- Windows：Credential Manager（CRED_PERSIST_LOCAL_MACHINE） ----------------

#[cfg(windows)]
mod win {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME, GetLastError};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    pub struct WindowsCredentialStore;

    fn target(dest_id: &str) -> Vec<u16> {
        format!("opx.backup.{dest_id}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    }

    impl CredentialStore for WindowsCredentialStore {
        fn get(&self, dest_id: &str) -> Result<Option<Secret>, CredError> {
            let mut t = target(dest_id);
            let mut p: *mut CREDENTIALW = null_mut();
            let ret = unsafe { CredReadW(t.as_mut_ptr(), CRED_TYPE_GENERIC, 0, &mut p) };
            if ret == 0 {
                return match unsafe { GetLastError() } {
                    ERROR_NOT_FOUND => Ok(None),
                    _ => Err(CredError::StoreUnavailable),
                };
            }
            let result = unsafe {
                let c = *p;
                let len = c.CredentialBlobSize as usize;
                let slice = std::slice::from_raw_parts(c.CredentialBlob, len);
                let s = String::from_utf8(slice.to_vec()).map_err(|_| CredError::Corrupt)?;
                CredFree(p as *mut _);
                s
            };
            Ok(Some(Secret::new(result)))
        }

        fn set(&self, dest_id: &str, secret: &Secret) -> Result<BackendKind, CredError> {
            let mut t = target(dest_id);
            let mut blob = secret.as_str().as_bytes().to_vec();
            let cred = CREDENTIALW {
                Flags: 0,
                Type: CRED_TYPE_GENERIC,
                TargetName: t.as_mut_ptr(),
                Comment: null_mut(),
                LastWritten: FILETIME {
                    dwLowDateTime: 0,
                    dwHighDateTime: 0,
                },
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                AttributeCount: 0,
                Attributes: null_mut(),
                TargetAlias: null_mut(),
                UserName: null_mut(),
            };
            let ret = unsafe { CredWriteW(&cred, 0) };
            for b in blob.iter_mut() {
                *b = 0;
            }
            if ret == 0 {
                return Err(CredError::StoreUnavailable);
            }
            // 写入后同进程回读校验（§4.2：避免"写成功读不回"再次踩坑）
            match self.get(dest_id)? {
                Some(_) => Ok(BackendKind::OsKeyring),
                None => Err(CredError::StoreUnavailable),
            }
        }

        fn delete(&self, dest_id: &str) -> Result<(), CredError> {
            let mut t = target(dest_id);
            let ret = unsafe { CredDeleteW(t.as_mut_ptr(), CRED_TYPE_GENERIC, 0) };
            if ret != 0 {
                return Ok(());
            }
            match unsafe { GetLastError() } {
                ERROR_NOT_FOUND => Ok(()),
                _ => Err(CredError::StoreUnavailable),
            }
        }

        fn backend(&self) -> BackendKind {
            BackendKind::OsKeyring
        }
    }
}

// ---------------- Unix：keyring 3（Secret Service） ----------------

#[cfg(not(windows))]
mod unix {
    use super::*;
    use keyring::Entry;

    pub struct UnixKeyringStore;

    fn entry(dest_id: &str) -> Result<Entry, CredError> {
        Entry::new("opx.backup", dest_id).map_err(|e| {
            // NoStorageAccess / PlatformFailure 都视为不可用（headless 无 D-Bus）
            tracing::warn!(error = %e, "Linux keyring Entry 创建失败");
            CredError::StoreUnavailable
        })
    }

    fn classify(e: keyring::Error) -> CredError {
        match e {
            keyring::Error::NoEntry => CredError::NoEntry,
            other => {
                tracing::warn!(error = %other, "Linux keyring 访问失败");
                CredError::StoreUnavailable
            }
        }
    }

    impl CredentialStore for UnixKeyringStore {
        fn get(&self, dest_id: &str) -> Result<Option<Secret>, CredError> {
            match entry(dest_id)?.get_password() {
                Ok(p) => Ok(Some(Secret::new(p))),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(classify(e)),
            }
        }

        fn set(&self, dest_id: &str, secret: &Secret) -> Result<BackendKind, CredError> {
            entry(dest_id)?
                .set_password(secret.as_str())
                .map_err(classify)?;
            Ok(BackendKind::OsKeyring)
        }

        fn delete(&self, dest_id: &str) -> Result<(), CredError> {
            match entry(dest_id)?.delete_credential() {
                Ok(()) => Ok(()),
                Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(classify(e)),
            }
        }

        fn backend(&self) -> BackendKind {
            BackendKind::OsKeyring
        }
    }
}

// ---------------- 本地加密降级：AES-256-GCM + 受限文件 ----------------

const MASTER_KEY_FILE: &str = "master.key";
const ENC_FILE: &str = "credentials.enc.json";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct EncEntry {
    nonce_b64: String,
    cipher_b64: String,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct EncFile {
    version: u32,
    items: HashMap<String, EncEntry>,
}

pub struct LocalEncryptedStore {
    dir: PathBuf,
}

impl LocalEncryptedStore {
    pub fn new() -> Self {
        LocalEncryptedStore {
            dir: transfer_dir(),
        }
    }

    /// 测试用：注入临时目录，避免触碰真实 app_data。
    #[cfg(test)]
    pub fn with_dir(dir: PathBuf) -> Self {
        LocalEncryptedStore { dir }
    }

    fn master_key_path(&self) -> PathBuf {
        self.dir.join(MASTER_KEY_FILE)
    }
    fn enc_path(&self) -> PathBuf {
        self.dir.join(ENC_FILE)
    }

    /// 加载或创建 32 字节 master key（None = 文件损坏/丢失，大声失败，绝不默认 key 顶上）。
    fn load_or_create_key(&self) -> Result<[u8; 32], CredError> {
        use rand_core::RngCore;
        let p = self.master_key_path();
        if p.exists() {
            let bytes = std::fs::read(&p).map_err(|_| CredError::StoreUnavailable)?;
            if bytes.len() != 32 {
                return Err(CredError::Corrupt);
            }
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            return Ok(key);
        }
        std::fs::create_dir_all(&self.dir).map_err(|_| CredError::WriteFailed)?;
        let mut key = [0u8; 32];
        rand_core::OsRng.fill_bytes(&mut key);
        super::super::super::utils::paths::write_file_restricted(&p, &key)
            .map_err(|_| CredError::WriteFailed)?;
        Ok(key)
    }

    fn read_file(&self) -> Result<EncFile, CredError> {
        let p = self.enc_path();
        if !p.exists() {
            return Ok(EncFile {
                version: 1,
                items: HashMap::new(),
            });
        }
        let s = std::fs::read_to_string(&p).map_err(|_| CredError::Corrupt)?;
        serde_json::from_str(&s).map_err(|_| CredError::Corrupt)
    }

    fn write_file(&self, f: &EncFile) -> Result<(), CredError> {
        let s = serde_json::to_string_pretty(f).map_err(|_| CredError::WriteFailed)?;
        super::super::super::utils::paths::write_file_restricted(&self.enc_path(), s)
            .map_err(|_| CredError::WriteFailed)
    }
}

impl CredentialStore for LocalEncryptedStore {
    fn get(&self, dest_id: &str) -> Result<Option<Secret>, CredError> {
        let f = self.read_file()?;
        let entry = match f.items.get(dest_id) {
            Some(e) => e,
            None => return Ok(None),
        };
        let key = self.load_or_create_key()?;
        use aes_gcm::aead::{Aead, KeyInit};
        use aes_gcm::{Aes256Gcm, Nonce};
        use base64::Engine;
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| CredError::Corrupt)?;
        let nonce_bytes = base64::engine::general_purpose::STANDARD
            .decode(&entry.nonce_b64)
            .map_err(|_| CredError::Corrupt)?;
        let cipher_bytes = base64::engine::general_purpose::STANDARD
            .decode(&entry.cipher_b64)
            .map_err(|_| CredError::Corrupt)?;
        let nonce = Nonce::try_from(nonce_bytes.as_slice()).map_err(|_| CredError::Corrupt)?;
        let plain = cipher
            .decrypt(&nonce, cipher_bytes.as_ref())
            .map_err(|_| CredError::Corrupt)?;
        Ok(Some(Secret::new(
            String::from_utf8(plain).map_err(|_| CredError::Corrupt)?,
        )))
    }

    fn set(&self, dest_id: &str, secret: &Secret) -> Result<BackendKind, CredError> {
        use aes_gcm::aead::{Aead, KeyInit};
        use aes_gcm::{Aes256Gcm, Nonce};
        use base64::Engine;
        use rand_core::RngCore;

        let key = self.load_or_create_key()?;
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| CredError::Corrupt)?;
        let mut nonce_bytes = [0u8; 12];
        rand_core::OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::try_from(nonce_bytes.as_slice()).map_err(|_| CredError::WriteFailed)?;
        let cipher_bytes = cipher
            .encrypt(&nonce, secret.as_str().as_bytes())
            .map_err(|_| CredError::WriteFailed)?;

        let mut f = self.read_file()?;
        f.version = 1;
        f.items.insert(
            dest_id.to_string(),
            EncEntry {
                nonce_b64: base64::engine::general_purpose::STANDARD.encode(nonce_bytes),
                cipher_b64: base64::engine::general_purpose::STANDARD.encode(cipher_bytes),
            },
        );
        self.write_file(&f)?;
        Ok(BackendKind::LocalEncrypted)
    }

    fn delete(&self, dest_id: &str) -> Result<(), CredError> {
        let mut f = self.read_file()?;
        f.items.remove(dest_id);
        self.write_file(&f)
    }

    fn backend(&self) -> BackendKind {
        BackendKind::LocalEncrypted
    }
}

// ---------------- 组合仓库：OS 优先，失败降级本地加密并 emit 事件 ----------------

/// 对外的统一凭证仓库：优先 OS 凭据库，写/读失败降级 LocalEncrypted，
/// 降级时 emit `backup-credential-degraded`（不静默）。
pub struct ResolvingCredentialStore {
    sink: Arc<dyn EventSink>,
    #[cfg(windows)]
    os: win::WindowsCredentialStore,
    #[cfg(not(windows))]
    os: unix::UnixKeyringStore,
    local: LocalEncryptedStore,
}

impl ResolvingCredentialStore {
    pub fn new(sink: Arc<dyn EventSink>) -> Self {
        ResolvingCredentialStore {
            sink,
            #[cfg(windows)]
            os: win::WindowsCredentialStore,
            #[cfg(not(windows))]
            os: unix::UnixKeyringStore,
            local: LocalEncryptedStore::new(),
        }
    }

    fn degrade(&self, dest_id: &str, reason: &str, backend: BackendKind) {
        emit_credential_degraded(self.sink.as_ref(), dest_id, reason, backend);
    }

    fn os_available(&self) -> bool {
        // 加载时探测：Windows 尝试读一个探针 target，Linux 尝试建 Entry。
        // ERROR_NOT_FOUND / NoEntry 视为可用（只是还没设凭证），其余视为不可用。
        #[cfg(windows)]
        {
            match self.os.get("__opx_probe__") {
                Ok(_) => true,
                Err(CredError::StoreUnavailable) => false,
                Err(_) => true,
            }
        }
        #[cfg(not(windows))]
        {
            match keyring::Entry::new("opx.backup", "__opx_probe__") {
                Ok(_) => true,
                Err(_) => false,
            }
        }
    }
}

impl CredentialStore for ResolvingCredentialStore {
    fn get(&self, dest_id: &str) -> Result<Option<Secret>, CredError> {
        if self.os_available() {
            match self.os.get(dest_id) {
                Ok(s) => return Ok(s),
                Err(CredError::NoEntry) => return Ok(None),
                Err(_) => {
                    self.degrade(dest_id, "os_read_failed", BackendKind::LocalEncrypted);
                }
            }
        } else {
            self.degrade(dest_id, "os_keyring_unavailable", BackendKind::LocalEncrypted);
        }
        self.local.get(dest_id)
    }

    fn set(&self, dest_id: &str, secret: &Secret) -> Result<BackendKind, CredError> {
        if self.os_available() {
            match self.os.set(dest_id, secret) {
                Ok(k) => return Ok(k),
                Err(_) => {
                    self.degrade(dest_id, "os_write_failed", BackendKind::LocalEncrypted);
                }
            }
        } else {
            self.degrade(dest_id, "os_keyring_unavailable", BackendKind::LocalEncrypted);
        }
        self.local.set(dest_id, secret)
    }

    fn delete(&self, dest_id: &str) -> Result<(), CredError> {
        let _ = self.os.delete(dest_id); // OS 侧删除失败不阻塞（可能已降级）
        self.local.delete(dest_id)
    }

    fn backend(&self) -> BackendKind {
        if self.os_available() {
            BackendKind::OsKeyring
        } else {
            BackendKind::LocalEncrypted
        }
    }
}

/// 把 CredError 归一化为 TransferError（公共接口只暴露一种错误表示）。
pub fn cred_error(dest_id: &str, e: CredError) -> TransferError {
    match e {
        CredError::NoEntry => TransferError::CredentialMissing {
            dest_id: dest_id.to_string(),
        },
        CredError::Corrupt => TransferError::CredentialCorrupt {
            dest_id: dest_id.to_string(),
        },
        _ => TransferError::CredentialMissing {
            dest_id: dest_id.to_string(),
        },
    }
}

/// 生成凭证条目的 id（供测试/外部构造用，与 uuid v4 同口径）。
pub fn new_credential_id() -> String {
    new_id()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_encrypted_ciphertext_not_plaintext_and_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalEncryptedStore::with_dir(dir.path().to_path_buf());
        let secret = Secret::new("my-super-secret-password-12345");
        assert_eq!(store.set("d1", &secret).unwrap(), BackendKind::LocalEncrypted);

        // 密文文件不含明文
        let enc = std::fs::read_to_string(dir.path().join(ENC_FILE)).unwrap();
        assert!(!enc.contains("my-super-secret"), "密文不得含明文");
        // master.key 32 字节
        let key = std::fs::read(dir.path().join(MASTER_KEY_FILE)).unwrap();
        assert_eq!(key.len(), 32);

        let got = store.get("d1").unwrap().unwrap();
        assert_eq!(got.as_str(), secret.as_str());
        assert!(store.get("missing").unwrap().is_none());
    }

    #[test]
    fn local_encrypted_corrupt_master_key_fails() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalEncryptedStore::with_dir(dir.path().to_path_buf());
        store
            .set("d1", &Secret::new("pw"))
            .unwrap();
        // 篡改 master.key → 解密失败（大声失败，不静默兜底）
        super::super::super::super::utils::paths::write_file_restricted(
            &dir.path().join(MASTER_KEY_FILE),
            vec![0u8; 32],
        )
        .unwrap();
        let got = store.get("d1");
        assert!(got.is_err() || matches!(got, Ok(Some(_))) == false || matches!(got, Ok(None)));
        // 核心断言：损坏时不返回原文
        if let Ok(Some(s)) = got {
            assert_ne!(s.as_str(), "pw");
        }
    }

    #[test]
    fn cred_error_maps_to_transfer_error() {
        let e = cred_error("d1", CredError::Corrupt);
        assert_eq!(e, TransferError::CredentialCorrupt { dest_id: "d1".into() });
        assert!(!e.is_retryable());
    }
}
