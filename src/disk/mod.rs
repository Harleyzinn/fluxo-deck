//! Disk usage: scan (WizTree or built-in), tree/treemap model, safe actions on paths.

pub mod scan;
pub mod tree;
pub mod wiztree;

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskCfg {
    pub wiztree_path: String,
    pub admin: bool,
}

/// Cache file name for a scan root: `disk_C.json`, `disk_C_Users_x.json`.
pub fn cache_name(root: &str) -> String {
    let s: String = root.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("disk_{}.json", s.trim_matches('_'))
}

/// Why `path` must never be moved to the recycle bin (None = allowed).
/// `protected` = off limits with everything below them; `exact` = off limits themselves only.
pub fn trash_refusal(path: &str, protected: &[String], exact: &[String]) -> Option<&'static str> {
    let p = tree::norm(path);
    let b = p.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if !drive || p.contains("..") || p.starts_with("\\\\") {
        return Some(tr!("caminho inválido", "invalid path"));
    }
    if p.len() == 2 {
        return Some(tr!("a raiz de um disco não pode ser apagada", "the root of a drive can not be deleted"));
    }
    let low = p.to_lowercase();
    for q in protected {
        let q = tree::norm(q).to_lowercase();
        if !q.is_empty() && (low == q || low.starts_with(&format!("{q}\\"))) {
            return Some(tr!("pasta protegida do sistema", "protected system folder"));
        }
    }
    if exact.iter().any(|q| tree::norm(q).to_lowercase() == low) {
        return Some(tr!("pasta pessoal/de dados do sistema", "personal or system data folder"));
    }
    None
}

fn env_paths(vars: &[&str]) -> Vec<String> {
    vars.iter().filter_map(|v| std::env::var(v).ok()).collect()
}

pub fn protected_paths() -> Vec<String> {
    env_paths(&["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"])
}

pub fn exact_paths() -> Vec<String> {
    env_paths(&["USERPROFILE", "ProgramData"])
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Move to the Windows recycle bin (never a permanent delete: FOF_ALLOWUNDO, and the shell warns
/// via FOF_WANTNUKEWARNING when it could not recycle).
pub fn move_to_trash(path: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW,
    };
    if let Some(why) = trash_refusal(path, &protected_paths(), &exact_paths()) {
        return Err(why.into());
    }
    if !Path::new(path).exists() {
        return Err(tr!("o caminho não existe mais", "the path no longer exists").into());
    }
    let mut from = wide(path);
    from.push(0); // double NUL terminator
    // SAFETY: zeroed SHFILEOPSTRUCTW is valid; `from` outlives the call.
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING) as u16;
    // SAFETY: op is initialised above.
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted != 0 {
        return Err(trf!("a Lixeira recusou (código {rc})", "the Recycle Bin refused (code {rc})"));
    }
    Ok(())
}

pub fn show_in_explorer(path: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn();
}

pub fn open_in_wiztree(exe: &Path, path: &str) {
    use std::os::windows::process::CommandExt;
    let p = tree::norm(path);
    let arg = if p.len() == 2 { format!("{p}\\") } else { format!("\"{p}\"") };
    let _ = std::process::Command::new(exe).raw_arg(arg).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_guard() {
        let prot = vec![r"C:\Windows".to_string(), r"C:\Program Files".to_string()];
        let ex = vec![r"C:\Users\a".to_string()];
        assert!(trash_refusal(r"C:\", &prot, &ex).is_some());
        assert!(trash_refusal("D:", &prot, &ex).is_some());
        assert!(trash_refusal(r"c:\windows", &prot, &ex).is_some());
        assert!(trash_refusal(r"C:\Windows\System32\x.dll", &prot, &ex).is_some());
        assert!(trash_refusal(r"C:\Program Files\App", &prot, &ex).is_some());
        assert!(trash_refusal(r"C:\Users\a\..\..\Windows", &prot, &ex).is_some());
        assert!(trash_refusal(r"\\srv\share\x", &prot, &ex).is_some());
        assert!(trash_refusal("relativo", &prot, &ex).is_some());
        assert!(trash_refusal(r"C:\Users\a", &prot, &ex).is_some());
        assert!(trash_refusal(r"C:\WindowsOld", &prot, &ex).is_none()); // prefix of a name is not the folder
        assert!(trash_refusal(r"C:\Users\a\Downloads\big.iso", &prot, &ex).is_none());
    }

    #[test]
    fn cache_names() {
        assert_eq!(cache_name(r"C:\"), "disk_C.json");
        assert_eq!(cache_name(r"C:\Users\x y"), "disk_C__Users_x_y.json");
    }
}
