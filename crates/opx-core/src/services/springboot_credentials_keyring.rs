//! macOS/Linux Actuator 密码：使用系统凭据库，而不是普通配置文件。

use keyring::{Entry, Error as KeyringError};

fn entry(app_id: &str) -> Result<Entry, String> {
    Entry::new("opx", &format!("springboot-actuator:{app_id}"))
        .map_err(|_| "i18n:springBootActuatorCredentialUnavailable".to_string())
}

pub fn set_password(app_id: &str, password: &str) -> Result<(), String> {
    entry(app_id)?
        .set_password(password)
        .map_err(|_| "i18n:springBootActuatorCredentialUnavailable".to_string())
}

pub fn get_password(app_id: &str) -> Result<Option<String>, String> {
    match entry(app_id)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(KeyringError::NoEntry) => Ok(None),
        Err(_) => Err("i18n:springBootActuatorCredentialUnavailable".to_string()),
    }
}

pub fn clear_password(app_id: &str) -> Result<(), String> {
    match entry(app_id)?.delete_credential() {
        Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
        Err(_) => Err("i18n:springBootActuatorCredentialUnavailable".to_string()),
    }
}
