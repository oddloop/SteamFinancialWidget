use std::ptr;

use crate::profile::ProfileOptions;
use crate::win32::{
    DWORD, ERROR_SUCCESS, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE,
    REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, get_executable_path, to_wide,
};

const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn is_enabled(profile: &ProfileOptions) -> bool {
    let subkey = to_wide(RUN_KEY_PATH);
    let val_name = to_wide(&profile.startup_value_name());
    let mut hkey: HKEY = ptr::null_mut();

    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != ERROR_SUCCESS {
            return false;
        }
        let mut reg_type: DWORD = 0;
        let mut cb_data: DWORD = 0;
        let status = RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            ptr::null_mut(),
            &mut reg_type,
            ptr::null_mut(),
            &mut cb_data,
        );
        RegCloseKey(hkey);
        status == ERROR_SUCCESS && reg_type == REG_SZ && cb_data > 2
    }
}

pub fn set_enabled(profile: &ProfileOptions, enabled: bool) {
    let subkey = to_wide(RUN_KEY_PATH);
    let val_name = to_wide(&profile.startup_value_name());
    let mut hkey: HKEY = ptr::null_mut();

    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            ptr::null_mut(),
        ) != ERROR_SUCCESS
        {
            return;
        }

        if enabled {
            let exe = get_executable_path();
            if !exe.is_empty() {
                let cmd = to_wide(&profile.build_startup_command(&exe));
                let byte_len = (cmd.len() * std::mem::size_of::<u16>()) as DWORD;
                RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    cmd.as_ptr() as *const u8,
                    byte_len,
                );
            }
        } else {
            RegDeleteValueW(hkey, val_name.as_ptr());
        }

        RegCloseKey(hkey);
    }
}

pub fn refresh_path_if_enabled(profile: &ProfileOptions) {
    if is_enabled(profile) {
        set_enabled(profile, true);
    }
}
