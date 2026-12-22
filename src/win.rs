//! Small Windows integrations: single instance, start with Windows, idle time.

#[cfg(windows)]
mod imp {
    use crate::tools::wide;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_VALUE: &str = "Fluxo Deck";

    /// Two copies would overwrite each other's JSON files. Returns false (after bringing the running
    /// window forward) when another copy is open. After an update the old process may still be
    /// closing, so `wait` gives it that long to leave.
    pub fn claim_single_instance(wait: Duration) -> bool {
        let name = wide("Local\\FluxoDeckSingleInstance");
        let end = Instant::now() + wait;
        loop {
            // SAFETY: NUL-terminated name, null security attributes allowed. The handle is kept
            // open on purpose: the mutex must live as long as the process.
            let (h, taken) = unsafe {
                let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
                (h, GetLastError() == ERROR_ALREADY_EXISTS)
            };
            if h.is_null() || !taken {
                return true;
            }
            // SAFETY: valid handle from above, closed once.
            unsafe { CloseHandle(h) };
            if Instant::now() >= end {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let title = wide("Fluxo Deck");
        // SAFETY: NUL-terminated title; the handle is checked before use.
        unsafe {
            let w = FindWindowW(std::ptr::null(), title.as_ptr());
            if !w.is_null() {
                if IsIconic(w) != 0 {
                    ShowWindow(w, SW_RESTORE);
                }
                SetForegroundWindow(w);
            }
        }
        false
    }

    pub fn autostart() -> bool {
        get(RUN_VALUE)
    }

    pub fn set_autostart(on: bool) -> Result<(), String> {
        set(RUN_VALUE, on)
    }

    fn get(value: &str) -> bool {
        let (k, v) = (wide(RUN_KEY), wide(value));
        // SAFETY: NUL-terminated strings; null output pointers ask only whether the value exists.
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                v.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == 0
        }
    }

    fn set(value: &str, on: bool) -> Result<(), String> {
        let (k, v) = (wide(RUN_KEY), wide(value));
        let rc = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let data = wide(&format!("\"{}\"", exe.display()));
            // SAFETY: buffers are NUL-terminated and outlive the call; the size is in bytes.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    k.as_ptr(),
                    v.as_ptr(),
                    REG_SZ,
                    data.as_ptr().cast(),
                    (data.len() * 2) as u32,
                )
            }
        } else {
            // SAFETY: NUL-terminated strings.
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr()) }
        };
        if rc == 0 { Ok(()) } else { Err(format!("erro {rc} do Windows")) }
    }

    /// Time since the last keyboard/mouse input anywhere in Windows.
    pub fn idle() -> Duration {
        let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: cbSize is set and the struct outlives the call.
        unsafe {
            if GetLastInputInfo(&mut i) == 0 {
                return Duration::ZERO;
            }
            // both are 32-bit tick counts, so the wrapping difference stays right after 49 days
            Duration::from_millis(u64::from(GetTickCount().wrapping_sub(i.dwTime)))
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn autostart_value_round_trip() {
            let name = format!("Fluxo Deck test {}", std::process::id());
            assert!(!super::get(&name));
            super::set(&name, true).expect("set");
            assert!(super::get(&name));
            super::set(&name, false).expect("unset");
            assert!(!super::get(&name));
        }
    }
}

#[cfg(windows)]
pub use imp::*;

#[cfg(not(windows))]
mod imp {
    use std::time::Duration;
    pub fn claim_single_instance(_: Duration) -> bool {
        true
    }
    pub fn autostart() -> bool {
        false
    }
    pub fn set_autostart(_: bool) -> Result<(), String> {
        Err("só no Windows".into())
    }
    pub fn idle() -> Duration {
        Duration::ZERO
    }
}

#[cfg(not(windows))]
pub use imp::*;
