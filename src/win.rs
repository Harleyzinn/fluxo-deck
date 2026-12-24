//! Small Windows integrations: single instance, start with Windows, idle time, passwords, screen lock.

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

    /// "Animation effects" in the Windows settings.
    pub fn animations() -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
        let mut on: i32 = 1;
        // SAFETY: this action writes one BOOL, which `on` is.
        unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
        on != 0
    }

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
        if rc == 0 { Ok(()) } else { Err(trf!("erro {rc} do Windows", "Windows error {rc}")) }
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

    /// First installs start in the language Windows shows.
    pub fn portuguese() -> bool {
        // SAFETY: no preconditions. The low 10 bits are the language, whatever the country.
        unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == 0x16 }
    }

    /// (column separator, decimal separator) that Excel expects on this PC.
    pub fn csv_format() -> (char, char) {
        use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL, LOCALE_SLIST};
        let first = |what, default| {
            let mut buf = [0u16; 8];
            // SAFETY: the buffer length is passed in; a null name means the user's own locale.
            let n = unsafe { GetLocaleInfoEx(std::ptr::null(), what, buf.as_mut_ptr(), buf.len() as i32) };
            let c = char::decode_utf16(buf).next().and_then(Result::ok);
            c.filter(|c| n > 1 && c.is_ascii()).unwrap_or(default)
        };
        (first(LOCALE_SLIST, ';'), first(LOCALE_SDECIMAL, ','))
    }

    /// Ask a program's windows to close, or end it at once with `force`. `name` is what the list showed:
    /// Windows reuses process numbers, so the program there now may be another one.
    pub fn close_program(pid: u32, name: &str, force: bool) -> Result<(), String> {
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
            QueryFullProcessImageNameW, TerminateProcess,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
        };
        /// (process, windows asked to close)
        unsafe extern "system" fn ask(w: HWND, data: LPARAM) -> i32 {
            // SAFETY: `data` is the tuple below, alive during EnumWindows.
            unsafe {
                let (pid, asked) = &mut *(data as *mut (u32, u32));
                let mut owner = 0;
                GetWindowThreadProcessId(w, &mut owner);
                if owner == *pid && IsWindowVisible(w) != 0 && PostMessageW(w, WM_CLOSE, 0, 0) != 0 {
                    *asked += 1;
                }
            }
            1
        }
        if pid == std::process::id() {
            return Err(tr!("Para fechar o Deck, use Sair", "To close the Deck, use Quit").into());
        }
        // SAFETY: the handle is checked and closed once; the buffer length is passed in and comes back.
        unsafe {
            let rights = PROCESS_QUERY_LIMITED_INFORMATION | if force { PROCESS_TERMINATE } else { 0 };
            let h = OpenProcess(rights, 0, pid);
            if h.is_null() {
                return Err(trf!(
                    "O Windows não deixa fechar {name}, ou ele já fechou",
                    "Windows does not allow closing {name}, or it already closed"
                ));
            }
            let mut buf = [0u16; 1024];
            let mut n = buf.len() as u32;
            let known = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut n) != 0;
            let path = String::from_utf16_lossy(&buf[..if known { n as usize } else { 0 }]);
            let result = match may_close(&path, name, &std::env::var("SystemRoot").unwrap_or_default()) {
                Err(e) => Err(e),
                Ok(()) if force => {
                    if TerminateProcess(h, 1) != 0 {
                        Ok(())
                    } else {
                        Err(trf!("Não consegui encerrar {name}", "Could not end {name}"))
                    }
                }
                Ok(()) => {
                    let mut data = (pid, 0u32);
                    EnumWindows(Some(ask), &raw mut data as LPARAM);
                    if data.1 > 0 {
                        Ok(())
                    } else {
                        Err(trf!(
                            "{name} não tem janela para fechar; use Forçar",
                            "{name} has no window to close; use Force"
                        ))
                    }
                }
            };
            CloseHandle(h);
            result
        }
    }

    fn may_close(path: &str, name: &str, windows: &str) -> Result<(), String> {
        let (path, windows) = (path.to_lowercase(), windows.to_lowercase());
        if path.rsplit('\\').next() != Some(name.to_lowercase().as_str()) {
            return Err(trf!("{name} já fechou", "{name} already closed"));
        }
        // ending one of these can take the whole PC down
        if windows.is_empty() || path.starts_with(&format!("{windows}\\")) {
            return Err(trf!(
                "{name} faz parte do Windows, então não mexo nele",
                "{name} is part of Windows, so I leave it alone"
            ));
        }
        Ok(())
    }

    /// Process that owns the window in front, and whether that window covers its whole monitor.
    pub fn foreground() -> Option<(u32, bool)> {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowExW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
        };
        let class = wide("Windows.UI.Core.CoreWindow");
        let mut pid = 0;
        // SAFETY: the window handle is checked, every struct outlives its call and cbSize is set.
        unsafe {
            let w = GetForegroundWindow();
            if w.is_null() {
                return None;
            }
            // Store apps live in a child of a shared host window
            let app = FindWindowExW(w, std::ptr::null_mut(), class.as_ptr(), std::ptr::null());
            GetWindowThreadProcessId(if app.is_null() { w } else { app }, &mut pid);
            let mut r: RECT = std::mem::zeroed();
            let mut m: MONITORINFO = std::mem::zeroed();
            m.cbSize = size_of::<MONITORINFO>() as u32;
            let full = GetWindowRect(w, &mut r) != 0
                && GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut m) != 0
                && (r.left, r.top, r.right, r.bottom)
                    == (m.rcMonitor.left, m.rcMonitor.top, m.rcMonitor.right, m.rcMonitor.bottom);
            (pid != 0).then_some((pid, full))
        }
    }

    /// Normal shutdown: programs with unsaved work can still hold it (a delay above 0 would force them closed).
    pub fn shut_down() -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let status = std::process::Command::new(std::path::Path::new(&root).join(r"System32\shutdown.exe"))
            .args(["/s", "/t", "0"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| trf!("Não consegui desligar o PC: {e}", "Could not shut down the PC: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(tr!("O Windows não deixou desligar o PC", "Windows did not allow shutting down the PC").into())
        }
    }

    pub fn lock_pc() -> bool {
        // SAFETY: no preconditions.
        unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation() != 0 }
    }

    /// Random password with lower case, upper case, digits and symbols. No look-alikes (l, I, O, 0, 1).
    pub fn password(len: usize) -> Option<String> {
        use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
        const SETS: [&[u8]; 4] =
            [b"abcdefghijkmnopqrstuvwxyz", b"ABCDEFGHJKLMNPQRSTUVWXYZ", b"23456789", b"!@#$%&*-_=+?"];
        let all = SETS.concat();
        // bytes past the last full multiple are thrown away, otherwise some characters would be likelier
        let limit = 256 - 256 % all.len();
        if len < SETS.len() {
            return None;
        }
        loop {
            let mut out = Vec::with_capacity(len);
            while out.len() < len {
                let mut b = [0u8; 64];
                // SAFETY: the buffer and its length match; a null provider is allowed with this flag.
                let rc = unsafe {
                    BCryptGenRandom(
                        std::ptr::null_mut(),
                        b.as_mut_ptr(),
                        b.len() as u32,
                        BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                    )
                };
                if rc != 0 {
                    return None;
                }
                let good = b.iter().map(|v| usize::from(*v)).filter(|v| *v < limit).map(|v| all[v % all.len()]);
                out.extend(good.take(len - out.len()));
            }
            if SETS.iter().all(|s| out.iter().any(|c| s.contains(c))) {
                return String::from_utf8(out).ok();
            }
        }
    }

    /// Copy text marked as secret: Windows' clipboard history and cloud sync, password-aware tools
    /// and the Deck's own history all skip it.
    pub fn copy_secret(text: &str) -> Result<(), String> {
        use windows_sys::Win32::Foundation::GlobalFree;
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
        };
        use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
        const CF_UNICODETEXT: u32 = 13;

        /// SAFETY: the clipboard must be open. It owns the memory once SetClipboardData succeeds.
        unsafe fn put(format: u32, data: &[u8]) -> bool {
            unsafe {
                let h = GlobalAlloc(GMEM_MOVEABLE, data.len());
                if h.is_null() {
                    return false;
                }
                let p = GlobalLock(h).cast::<u8>();
                if !p.is_null() {
                    p.copy_from_nonoverlapping(data.as_ptr(), data.len());
                    GlobalUnlock(h);
                    if !SetClipboardData(format, h).is_null() {
                        return true;
                    }
                }
                GlobalFree(h);
                false
            }
        }

        let bytes: Vec<u8> = wide(text).iter().flat_map(|c| c.to_le_bytes()).collect();
        // SAFETY: opened and closed here; every string is NUL-terminated.
        unsafe {
            if !(0..5).any(|i| {
                if i > 0 {
                    std::thread::sleep(Duration::from_millis(20));
                }
                OpenClipboard(std::ptr::null_mut()) != 0
            }) {
                return Err(tr!("a área de transferência está ocupada", "the clipboard is busy").into());
            }
            EmptyClipboard();
            // the marks go first: if one fails, the secret is not copied at all
            let ok = [
                "ExcludeClipboardContentFromMonitorProcessing",
                "CanIncludeInClipboardHistory",
                "CanUploadToCloudClipboard",
            ]
            .iter()
            .all(|f| put(RegisterClipboardFormatW(wide(f).as_ptr()), &0u32.to_le_bytes()))
                && put(CF_UNICODETEXT, &bytes);
            CloseClipboard();
            if ok { Ok(()) } else { Err(tr!("não consegui copiar a senha", "could not copy the password").into()) }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_closes_the_right_program() {
            let ok = |path, name| may_close(path, name, r"C:\Windows").is_ok();
            assert!(ok(r"D:\Jogos\A.exe", "a.exe"));
            assert!(!ok(r"D:\Jogos\B.exe", "A.exe") && !ok("", "A.exe"));
            assert!(!ok(r"c:\windows\System32\svchost.exe", "svchost.exe"));
            assert!(may_close(r"D:\A.exe", "A.exe", "").is_err());
            assert!(close_program(std::process::id(), "x", true).is_err());

            // a sleeping copy of this test program
            let exe = std::env::current_exe().expect("exe");
            let name = exe.file_name().expect("name").to_string_lossy().into_owned();
            let mut child = std::process::Command::new(&exe)
                .args(["sleeper", "--ignored"])
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("spawn");
            assert!(close_program(child.id(), "outro.exe", true).is_err());
            assert!(close_program(child.id(), &name, false).is_err_and(|e| e.contains(tr!("Forçar", "Force"))));
            assert!(child.try_wait().expect("wait").is_none());
            assert_eq!(close_program(child.id(), &name, true), Ok(()));
            assert_eq!(child.wait().expect("wait").code(), Some(1));
        }

        #[test]
        #[ignore = "helper: started by only_closes_the_right_program"]
        fn sleeper() {
            std::thread::sleep(Duration::from_secs(20));
        }
        #[test]
        fn passwords() {
            let a = super::password(16).expect("rng");
            assert_eq!(a.len(), 16);
            assert!(a.bytes().any(|c| c.is_ascii_digit()) && a.bytes().any(|c| c.is_ascii_uppercase()));
            assert!(a.bytes().any(|c| c.is_ascii_lowercase()) && a.bytes().any(|c| c.is_ascii_punctuation()));
            assert_ne!(super::password(16), Some(a));
            assert_eq!(super::password(64).map(|p| p.len()), Some(64));
            assert_eq!(super::password(3), None);
        }

        /// Replaces what is on the clipboard, so it only runs when asked.
        #[test]
        #[ignore]
        fn secret_reaches_the_clipboard() {
            super::copy_secret("deck-teste-ação").expect("copy");
        }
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
        Err(tr!("só no Windows", "only on Windows").into())
    }
    pub fn idle() -> Duration {
        Duration::ZERO
    }
    pub fn lock_pc() -> bool {
        false
    }
    pub fn foreground() -> Option<(u32, bool)> {
        None
    }
    pub fn portuguese() -> bool {
        true
    }
    pub fn animations() -> bool {
        true
    }
    pub fn csv_format() -> (char, char) {
        (';', ',')
    }
    pub fn close_program(_: u32, _: &str, _: bool) -> Result<(), String> {
        Err(tr!("só no Windows", "only on Windows").into())
    }
    pub fn shut_down() -> Result<(), String> {
        Err(tr!("só no Windows", "only on Windows").into())
    }
    pub fn password(_: usize) -> Option<String> {
        None
    }
    pub fn copy_secret(_: &str) -> Result<(), String> {
        Err(tr!("só no Windows", "only on Windows").into())
    }
}

#[cfg(not(windows))]
pub use imp::*;
