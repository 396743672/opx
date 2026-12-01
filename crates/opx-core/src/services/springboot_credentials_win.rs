//! Windows Credential Manager backend for Spring Boot Actuator passwords.

use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME, GetLastError};
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

fn target(app_id: &str) -> Vec<u16> {
    format!("opx.springboot.actuator.{app_id}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

pub fn set_password(app_id: &str, password: &str) -> Result<(), String> {
    let mut target_w = target(app_id);
    let mut blob = password.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Flags: 0,
        Type: CRED_TYPE_GENERIC,
        TargetName: target_w.as_mut_ptr(),
        Comment: null_mut(),
        LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: null_mut(),
        TargetAlias: null_mut(),
        UserName: null_mut(),
    };
    let ok = unsafe { CredWriteW(&credential, 0) };
    blob.fill(0);
    if ok == 0 {
        Err("i18n:springBootActuatorCredentialUnavailable".to_string())
    } else {
        Ok(())
    }
}

pub fn get_password(app_id: &str) -> Result<Option<String>, String> {
    let mut target_w = target(app_id);
    let mut raw: *mut CREDENTIALW = null_mut();
    if unsafe { CredReadW(target_w.as_mut_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
        return if unsafe { GetLastError() } == ERROR_NOT_FOUND {
            Ok(None)
        } else {
            Err("i18n:springBootActuatorCredentialUnavailable".to_string())
        };
    }
    let result = unsafe {
        let credential = *raw;
        let bytes = std::slice::from_raw_parts(
            credential.CredentialBlob,
            credential.CredentialBlobSize as usize,
        );
        String::from_utf8(bytes.to_vec())
            .map(Some)
            .map_err(|_| "i18n:springBootActuatorCredentialUnavailable".to_string())
    };
    unsafe { CredFree(raw as *mut _) };
    result
}

pub fn clear_password(app_id: &str) -> Result<(), String> {
    let mut target_w = target(app_id);
    let ok = unsafe { CredDeleteW(target_w.as_mut_ptr(), CRED_TYPE_GENERIC, 0) };
    if ok != 0 || unsafe { GetLastError() } == ERROR_NOT_FOUND {
        Ok(())
    } else {
        Err("i18n:springBootActuatorCredentialUnavailable".to_string())
    }
}
