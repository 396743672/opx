//! Phase 1 后端实现：LocalDir / Sftp / Webdav。
//! Ftps / Smb / CloudApi 保留枚举位但本阶段不实现、不注册（§9）。

pub mod local_dir;
pub mod sftp;
pub mod webdav;
