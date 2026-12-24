//! Backup of the app's data as one JSON file in Documents, and restoring it on the next start.

use crate::store;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The clipboard history stays out: it may hold private text. Quotes are just a cache.
const FILES: [&str; 13] = [
    "settings.json",
    "notes.json",
    "agenda.json",
    "focus.json",
    "weather.json",
    "news.json",
    "usage.json",
    "tools.json",
    "tools_launchers.json",
    "disk_cfg.json",
    "speed.json",
    "roblox.json",
    "money.json",
];
pub const RESTORED: &str = "Backup restaurado. Os dados anteriores também foram guardados.";
const PENDING: &str = "restore_pending.json";
const APP: &str = "fluxo-deck";
const MAX_SIZE: u64 = 50_000_000;

#[derive(Serialize, Deserialize)]
struct Backup {
    app: String,
    version: String,
    files: BTreeMap<String, Value>,
}

/// `Documentos\Fluxo Deck`
pub fn folder() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| u.document_dir().map(Path::to_path_buf))
        .unwrap_or_else(store::data_dir)
        .join("Fluxo Deck")
}

/// Bundle the data files into `folder`; returns the new file.
pub fn create(data: &Path, folder: &Path, prefix: &str) -> Result<PathBuf, String> {
    let mut files = BTreeMap::new();
    for name in FILES {
        // a missing or broken file is simply not part of the backup
        if let Some(v) = std::fs::read(data.join(name)).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            files.insert(name.to_string(), v);
        }
    }
    if files.is_empty() {
        return Err(tr!("Ainda não há dados para guardar", "There is no data to back up yet").into());
    }
    let b = Backup { app: APP.into(), version: crate::update::VERSION.into(), files };
    let path = folder.join(format!("{prefix}-{}.json", chrono::Local::now().format("%Y-%m-%d-%H%M%S")));
    store::save_atomic(&path, &b)
        .map_err(|e| trf!("Falha ao salvar o backup: {e}", "Could not save the backup: {e}"))?;
    Ok(path)
}

/// Backups in the folder, newest first.
pub fn list(folder: &Path) -> Vec<PathBuf> {
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    v.sort();
    v.into_iter().rev().map(|x| x.1).collect()
}

fn read(path: &Path) -> Result<Backup, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| trf!("Não consegui abrir o backup: {e}", "Could not open the backup: {e}"))?
        .len();
    if size > MAX_SIZE {
        return Err(
            tr!("Esse arquivo é grande demais para ser um backup", "This file is too big to be a backup").into()
        );
    }
    let bytes =
        std::fs::read(path).map_err(|e| trf!("Não consegui abrir o backup: {e}", "Could not open the backup: {e}"))?;
    let b: Backup = serde_json::from_slice(&bytes)
        .map_err(|_| tr!("Esse arquivo não é um backup do Fluxo Deck", "This file is not a Fluxo Deck backup"))?;
    if b.app != APP || b.files.is_empty() {
        return Err(tr!("Esse arquivo não é um backup do Fluxo Deck", "This file is not a Fluxo Deck backup").into());
    }
    Ok(b)
}

/// Check the backup and leave it ready for `apply_pending`. The running app would overwrite the
/// files when it closes, so they are only replaced on the next start.
pub fn stage(backup: &Path, data: &Path) -> Result<(), String> {
    let b = read(backup)?;
    store::save_atomic(&data.join(PENDING), &b)
        .map_err(|e| trf!("Falha ao preparar a restauração: {e}", "Could not prepare the restore: {e}"))
}

/// Give up a staged restore (the restart did not work).
pub fn unstage(data: &Path) {
    let _ = std::fs::remove_file(data.join(PENDING));
}

/// Call before anything reads the data files. None = nothing was waiting.
pub fn apply_pending(data: &Path, folder: &Path) -> Option<Result<(), String>> {
    let pending = data.join(PENDING);
    if !pending.exists() {
        return None;
    }
    let result = read(&pending).and_then(|b| {
        // the way back; without it nothing is replaced (a brand-new install has nothing to keep)
        if FILES.iter().any(|f| data.join(f).exists()) {
            create(data, folder, "antes-de-restaurar")?;
        }
        for name in FILES {
            if let Some(v) = b.files.get(name) {
                store::save_atomic(&data.join(name), v)
                    .map_err(|e| trf!("Falha ao restaurar {name}: {e}", "Could not restore {name}: {e}"))?;
            }
        }
        Ok(())
    });
    // removed even after a failure, otherwise it would be tried again on every start
    let _ = std::fs::remove_file(&pending);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn round_trip() {
        let root = std::env::temp_dir().join(format!("deck-backup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (data, out) = (root.join("data"), root.join("docs"));
        fs::create_dir_all(&data).expect("dir");
        assert!(create(&data, &out, "backup").is_err()); // nothing to save yet
        fs::write(data.join("notes.json"), r#"{"notes":"ação"}"#).expect("write");
        fs::write(data.join("tools_clipboard.json"), r#"["segredo"]"#).expect("write");
        fs::write(data.join("focus.json"), "quebrado").expect("write");
        let file = create(&data, &out, "backup").expect("backup");
        let text = fs::read_to_string(&file).expect("read");
        assert!(text.contains("ação") && !text.contains("segredo") && !text.contains("quebrado"));

        assert!(apply_pending(&data, &out).is_none());
        fs::write(data.join("notes.json"), r#"{"notes":"nova"}"#).expect("write");
        stage(&file, &data).expect("stage");
        assert_eq!(apply_pending(&data, &out), Some(Ok(())));
        assert!(fs::read_to_string(data.join("notes.json")).expect("read").contains("ação"));
        assert!(apply_pending(&data, &out).is_none()); // only once
        let all = list(&out);
        assert_eq!(all.len(), 2);
        // what was replaced can be brought back
        let undo = all.iter().find(|p| p.to_string_lossy().contains("antes-de-restaurar")).expect("undo");
        assert!(fs::read_to_string(undo).expect("read").contains("nova"));

        // foreign files and paths are refused or ignored
        fs::write(root.join("x.json"), r#"{"tasks":[]}"#).expect("write");
        assert!(stage(&root.join("x.json"), &data).is_err());
        let evil = r#"{"app":"fluxo-deck","version":"9","files":{"..\\fora.json":1}}"#;
        fs::write(root.join("x.json"), evil).expect("write");
        stage(&root.join("x.json"), &data).expect("stage");
        assert_eq!(apply_pending(&data, &out), Some(Ok(())));
        assert!(!root.join("fora.json").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
