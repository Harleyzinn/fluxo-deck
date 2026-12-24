//! WizTree integration. Detect-only (license: never bundled, never downloaded).
//! Flags / CSV layout come from docs/RESEARCH2.md; not run against a real WizTree here.

use super::tree::{Collector, Report, norm};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const DOWNLOAD_URL: &str = "https://diskanalyzer.com/download";
const TIMEOUT: Duration = Duration::from_secs(600);

/// User-configured path first, then the usual install folders, then PATH.
pub fn detect(configured: &str) -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = Vec::new();
    if !configured.trim().is_empty() {
        c.push(PathBuf::from(configured.trim()));
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(pf) = std::env::var_os(var) {
            c.push(Path::new(&pf).join("WizTree").join("WizTree64.exe"));
            c.push(Path::new(&pf).join("WizTree64").join("WizTree64.exe"));
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        c.extend(std::env::split_paths(&path).map(|d| d.join("WizTree64.exe")));
    }
    if let Some(found) = c.iter().find(|p| p.is_file()) {
        return Some(found.clone());
    }
    portable_copy()
}

/// Portable zips are usually unpacked to `Downloads\wiztree_x_y_portable`: look one level down.
fn portable_copy() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    for dir in ["Downloads", "Desktop", "Documents"] {
        let Ok(rd) = std::fs::read_dir(home.join(dir)) else { continue };
        for e in rd.flatten() {
            let is_wiztree = e.file_name().to_string_lossy().to_ascii_lowercase().starts_with("wiztree");
            let exe = e.path().join("WizTree64.exe");
            if is_wiztree && exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

/// Parse a WizTree CSV export. The comment line and the (localised) header are skipped: data starts at the first row with a numeric Size.
/// Folder rows end with `\`; their Size already includes descendants.
pub fn parse_csv<R: Read>(src: R, root: &str, cancel: &AtomicBool, rows: &AtomicU64) -> Result<Report, String> {
    let mut rd = csv::ReaderBuilder::new().has_headers(false).flexible(true).from_reader(src);
    let mut col = Collector::new(root);
    let mut rec = csv::ByteRecord::new();
    let mut seen_header = false;
    let num = |r: &csv::ByteRecord, i: usize| -> u64 {
        r.get(i).and_then(|b| std::str::from_utf8(b).ok()).and_then(|s| s.trim().parse().ok()).unwrap_or(0)
    };
    loop {
        match rd.read_byte_record(&mut rec) {
            Ok(true) => {}
            Ok(false) => break,
            Err(e) => return Err(trf!("CSV inválido: {e}", "invalid CSV: {e}")),
        }
        let Some(first) = rec.get(0) else { continue };
        let name = String::from_utf8_lossy(first);
        let name = name.trim_start_matches('\u{feff}');
        // The comment line and the header are localised ("Nome do Arquivo" in pt-BR), so data starts
        // at the first row whose Size column is a number.
        if !seen_header {
            seen_header =
                rec.get(1).is_some_and(|b| std::str::from_utf8(b).is_ok_and(|s| s.trim().parse::<u64>().is_ok()));
            if !seen_header {
                continue;
            }
        }
        let n = rows.fetch_add(1, Relaxed);
        if n.is_multiple_of(8192) && cancel.load(Relaxed) {
            return Err(tr!("cancelado", "cancelled").into());
        }
        if name.ends_with('\\') {
            col.folder(name, num(&rec, 1), num(&rec, 5));
        } else {
            col.file(name, num(&rec, 1));
        }
    }
    if !seen_header {
        return Err(tr!(
            "CSV sem linhas de dados (versão do WizTree não suportada?)",
            "CSV without data rows (unsupported WizTree version?)"
        )
        .into());
    }
    Ok(col.finish("WizTree"))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn quote(p: &str) -> String {
    if p.contains(' ') { format!("\"{p}\"") } else { p.to_string() }
}

/// Scan target as WizTree wants it: drives keep the trailing `\`, folders do not.
fn target(root: &str) -> String {
    let r = norm(root);
    if r.len() == 2 { format!("{r}\\") } else { r }
}

/// Run WizTree headless (hidden window) into `csv_path` and wait. `admin` elevates via UAC
/// (`/admin=1` = fast MFT scan). The wait polls so Cancelar and the timeout can kill it.
pub fn run_export(exe: &Path, root: &str, csv_path: &Path, admin: bool, cancel: &AtomicBool) -> Result<(), String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{TerminateProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};

    let _ = std::fs::remove_file(csv_path);
    let params = format!(
        "{} /export=\"{}\" /admin={} /exportfolders=1 /exportfiles=1",
        quote(&target(root)),
        csv_path.display(),
        u8::from(admin)
    );
    let (verb, file, params) =
        (wide(if admin { "runas" } else { "open" }), wide(&exe.display().to_string()), wide(&params));
    // SAFETY: zeroed SHELLEXECUTEINFOW is a valid "all null" value; the wide buffers outlive the call.
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = params.as_ptr();
    sei.nShow = 0; // SW_HIDE
    // SAFETY: sei is fully initialised above.
    if unsafe { ShellExecuteExW(&mut sei) } == 0 || sei.hProcess.is_null() {
        return Err(
            tr!("Não consegui iniciar o WizTree (UAC negado?).", "Could not start WizTree (UAC denied?).").into()
        );
    }
    let h = sei.hProcess;
    let start = Instant::now();
    let res = loop {
        // SAFETY: h is a valid process handle until CloseHandle below.
        if unsafe { WaitForSingleObject(h, 200) } == 0 {
            break Ok(());
        }
        if cancel.load(Relaxed) {
            break Err(tr!("cancelado", "cancelled").to_string());
        }
        if start.elapsed() > TIMEOUT {
            break Err(tr!("WizTree demorou mais de 10 min.", "WizTree took more than 10 min.").to_string());
        }
    };
    if res.is_err() {
        // SAFETY: valid handle. Elevated processes may refuse; then it just finishes on its own.
        unsafe { TerminateProcess(h, 1) };
    }
    // SAFETY: handle owned by us.
    unsafe { CloseHandle(h) };
    res?;
    if csv_path.is_file() {
        Ok(())
    } else {
        Err(tr!("WizTree terminou sem gerar o CSV.", "WizTree finished without creating the CSV.").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str, root: &str) -> Report {
        let (c, r) = (AtomicBool::new(false), AtomicU64::new(0));
        parse_csv(s.as_bytes(), root, &c, &r).expect("parse")
    }

    #[test]
    fn parses_quotes_commas_unicode_bom() {
        let csv = "\u{feff}Generated by WizTree 4.2\r\n\
            \"File Name\",Size,Allocated,Modified,Attributes,Files,Folders\r\n\
            \"C:\\\",1000,1000,2024/01/01 10:00:00,0,5,2\r\n\
            \"C:\\Meus, \"\"docs\"\"\\\",600,600,2024/01/01 10:00:00,0,3,1\r\n\
            \"C:\\Meus, \"\"docs\"\"\\relatório ação.PDF\",400,400,2024/01/01 10:00:00,32,0,0\r\n\
            \"C:\\a\\b\\c\\d\\\",50,50,2024/01/01 10:00:00,0,1,0\r\n\
            \"C:\\vídeo.mp4\",300,300,2024/01/01 10:00:00,32,0,0\r\n";
        let r = parse(csv, r"C:\");
        assert_eq!(r.total, 1000);
        assert_eq!(r.folders.len(), 2); // root + docs; depth-4 folder dropped
        assert!(r.folders.iter().any(|f| f.path == "C:\\Meus, \"docs\"" && f.size == 600 && f.files == 3));
        assert_eq!(r.top_files[0], ("C:\\Meus, \"docs\"\\relatório ação.PDF".to_string(), 400));
        assert!(r.by_ext.contains(&("pdf".to_string(), 400)));
        assert!(r.by_ext.contains(&("mp4".to_string(), 300)));
    }

    #[test]
    fn parses_localised_pt_br_export() {
        // Real header of WizTree 4.31 on a pt-BR Windows (comment line + localised header + drive columns).
        let csv = "Gerado por WizTree 4.31 12/22/2026 3:52:16 PM (Você pode esconder esta mensagem)\r\n\
            Nome do Arquivo,Tamanho,Alocado,Modificado,Atributos,Arquivos,Pastas,DRIVECAPACITY,FREESPACE,USEDSPACE,RESERVEDSPACE\r\n\
            \"C:\\Pasta\\\",2000,2048,2026/12/22 15:52:05,0,3,1,510939623424,71101554688,439838068736,0\r\n\
            \"C:\\Pasta\\a.bin\",1500,1536,2026/12/22 15:52:05,32,0,0\r\n";
        let r = parse(csv, r"C:\Pasta");
        assert_eq!(r.total, 2000);
        assert_eq!(r.top_files[0].1, 1500);
    }

    #[test]
    fn rejects_garbage_and_honours_cancel() {
        let (c, r) = (AtomicBool::new(false), AtomicU64::new(0));
        assert!(parse_csv("nada,aqui\n".as_bytes(), "C:", &c, &r).is_err());
        let c = AtomicBool::new(true);
        let big = format!("File Name,Size\n{}", "\"C:\\x.txt\",1\n".repeat(10));
        assert!(parse_csv(big.as_bytes(), "C:", &c, &AtomicU64::new(0)).is_err());
    }
}
