//! User-defined launchers for files, folders, URLs and apps.

use super::wide;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Launcher {
    pub name: String,
    pub target: String,
    pub admin: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherData {
    pub items: Vec<Launcher>,
}

pub fn launch(l: &Launcher) -> Result<(), String> {
    let t = l.target.trim().trim_matches('"');
    if t.is_empty() {
        return Err(tr!("alvo vazio", "empty target").into());
    }
    if l.admin {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let (verb, file) = (wide("runas"), wide(t));
        // SAFETY: wide buffers are NUL-terminated and outlive the call; null HWND/params/dir are allowed.
        let r = unsafe {
            ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1)
        };
        // ShellExecuteW returns a value > 32 on success
        if (r as usize) > 32 {
            Ok(())
        } else {
            Err(tr!("não consegui abrir como administrador", "could not open as administrator").into())
        }
    } else {
        open::that_detached(t).map_err(|e| trf!("não consegui abrir: {e}", "could not open: {e}"))
    }
}
