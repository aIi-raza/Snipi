//! "Start with Windows": a per-user `Run` registry entry that launches Snipi
//! hidden in the tray (`--background`) at sign-in. No admin rights needed.

pub const BACKGROUND_FLAG: &str = "--background";

/// The command line stored in the registry for this executable.
pub fn command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\" {BACKGROUND_FLAG}", exe.display()))
}

#[cfg(windows)]
mod win {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
    };

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "Snipi";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn read() -> Option<String> {
        let (key, value) = (wide(RUN_KEY), wide(VALUE));
        let mut buf = vec![0u16; 1024];
        let mut bytes = (buf.len() * 2) as u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                buf.as_mut_ptr() as *mut _,
                &mut bytes,
            )
        };
        if rc != 0 {
            return None;
        }
        let len = (bytes as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    pub fn write(cmd: &str) -> Result<(), String> {
        let (key, value, data) = (wide(RUN_KEY), wide(VALUE), wide(cmd));
        let rc = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                data.as_ptr() as *const _,
                (data.len() * 2) as u32,
            )
        };
        if rc == 0 { Ok(()) } else { Err(format!("Could not update the startup entry (error {rc}).")) }
    }

    pub fn delete() -> Result<(), String> {
        let (key, value) = (wide(RUN_KEY), wide(VALUE));
        let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
        // 2 = ERROR_FILE_NOT_FOUND: already gone.
        if rc == 0 || rc == 2 { Ok(()) } else { Err(format!("Could not remove the startup entry (error {rc}).")) }
    }
}

/// True if Windows will start *this* executable at sign-in.
#[cfg(windows)]
pub fn is_enabled() -> bool {
    matches!((win::read(), command()), (Some(stored), Some(ours)) if stored.eq_ignore_ascii_case(&ours))
}

#[cfg(windows)]
pub fn set_enabled(on: bool) -> Result<(), String> {
    if on {
        win::write(&command().ok_or("Cannot determine Snipi's location.")?)
    } else {
        win::delete()
    }
}

#[cfg(not(windows))]
pub fn is_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_enabled(_on: bool) -> Result<(), String> {
    Err("Start with Windows is only available on Windows.".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn command_quotes_path_and_has_flag() {
        let cmd = super::command().unwrap();
        assert!(cmd.starts_with('"'));
        assert!(cmd.ends_with(super::BACKGROUND_FLAG));
    }
}
