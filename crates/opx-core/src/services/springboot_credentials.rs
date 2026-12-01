//! Spring Boot Actuator 密码的跨平台系统凭据存储。
//!
//! 用户名、地址等非敏感配置保存在应用注册信息中；密码只进入 Windows Credential
//! Manager、macOS Keychain 或 Linux Secret Service，不进入 apps.json、启动参数和日志。

#[cfg(windows)]
#[path = "springboot_credentials_win.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "springboot_credentials_keyring.rs"]
mod platform;

pub fn set_password(app_id: &str, password: &str) -> Result<(), String> {
    platform::set_password(app_id, password)
}

pub fn get_password(app_id: &str) -> Result<Option<String>, String> {
    platform::get_password(app_id)
}

pub fn clear_password(app_id: &str) -> Result<(), String> {
    platform::clear_password(app_id)
}

pub fn has_password(app_id: &str) -> bool {
    get_password(app_id).ok().flatten().is_some()
}
