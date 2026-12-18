//! 后端实现：LocalDir / Sftp / Webdav（Phase 1）、Ftps（Phase 2）、Baidu（CloudApi，Phase 3）。
//! Smb 保留枚举位但不实现、不注册（§9）。

pub mod baidu;
pub mod ftps;
pub mod local_dir;
pub mod sftp;
pub mod webdav;
