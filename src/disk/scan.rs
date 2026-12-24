//! Scan jobs: WizTree CSV when available, else a built-in parallel walker. Same `Report` either way.

use super::tree::{Collector, FileStats, Report, norm};
use super::wiztree;
use eframe::egui::Context;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

type DirRec = (String, u64, u64);

pub const PHASE_WIZTREE: u8 = 1;
pub const PHASE_PARSE: u8 = 2;
pub const PHASE_WALK: u8 = 3;

pub struct Job {
    pub root: String,
    pub cancel: Arc<AtomicBool>,
    pub rows: Arc<AtomicU64>,
    pub phase: Arc<AtomicU8>,
    pub started: Instant,
    pub rx: mpsc::Receiver<Result<Report, String>>,
}

pub fn start(ctx: Context, root: String, wiz: Option<PathBuf>, admin: bool) -> Job {
    let (tx, rx) = mpsc::channel();
    let job = Job {
        root: root.clone(),
        cancel: Arc::default(),
        rows: Arc::default(),
        phase: Arc::default(),
        started: Instant::now(),
        rx,
    };
    let (cancel, rows, phase) = (job.cancel.clone(), job.rows.clone(), job.phase.clone());
    std::thread::spawn(move || {
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match wiz {
            Some(exe) => via_wiztree(&exe, &root, admin, &cancel, &rows, &phase),
            None => {
                phase.store(PHASE_WALK, Relaxed);
                walk(&root, &cancel, &rows)
            }
        }))
        .unwrap_or_else(|_| Err(tr!("o scanner falhou inesperadamente", "the scanner failed unexpectedly").into()));
        let _ = tx.send(res);
        ctx.request_repaint();
    });
    job
}

fn via_wiztree(
    exe: &std::path::Path,
    root: &str,
    admin: bool,
    cancel: &AtomicBool,
    rows: &AtomicU64,
    phase: &AtomicU8,
) -> Result<Report, String> {
    let csv_path = std::env::temp_dir().join(format!("deck_wiztree_{}.csv", std::process::id()));
    phase.store(PHASE_WIZTREE, Relaxed);
    let r = wiztree::run_export(exe, root, &csv_path, admin, cancel).and_then(|()| {
        phase.store(PHASE_PARSE, Relaxed);
        let f =
            std::fs::File::open(&csv_path).map_err(|e| trf!("não abri o CSV: {e}", "could not open the CSV: {e}"))?;
        wiztree::parse_csv(std::io::BufReader::with_capacity(1 << 20, f), root, cancel, rows)
    });
    let _ = std::fs::remove_file(&csv_path);
    r
}

/// Built-in scanner: a small thread pool over a shared directory stack. Logical sizes, skips reparse
/// points (junctions/OneDrive placeholders), ignores access-denied.
pub fn walk(root: &str, cancel: &AtomicBool, rows: &AtomicU64) -> Result<Report, String> {
    const REPARSE: u32 = 0x400;
    let nroot = norm(root);
    let start = PathBuf::from(if nroot.len() == 2 { format!("{nroot}\\") } else { nroot.clone() });
    if !start.is_dir() {
        return Err(trf!("{} não é uma pasta acessível", "{} is not an accessible folder", start.display()));
    }
    let stack = Mutex::new(vec![start]);
    let pending = AtomicUsize::new(1);
    let n = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8));
    let parts: Vec<(Vec<DirRec>, FileStats)> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..n)
            .map(|_| {
                sc.spawn(|| {
                    let (mut dirs, mut stats) = (Vec::new(), FileStats::default());
                    while !cancel.load(Relaxed) {
                        let next = stack.lock().map(|mut s| s.pop()).unwrap_or(None);
                        let Some(dir) = next else {
                            if pending.load(Relaxed) == 0 {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(1));
                            continue;
                        };
                        let (mut own, mut files) = (0u64, 0u64);
                        if let Ok(rd) = std::fs::read_dir(&dir) {
                            for e in rd.flatten() {
                                let Ok(m) = e.metadata() else { continue };
                                #[cfg(windows)]
                                if std::os::windows::fs::MetadataExt::file_attributes(&m) & REPARSE != 0 {
                                    continue;
                                }
                                if m.is_dir() {
                                    pending.fetch_add(1, Relaxed);
                                    if let Ok(mut s) = stack.lock() {
                                        s.push(e.path());
                                    } else {
                                        pending.fetch_sub(1, Relaxed);
                                    }
                                } else {
                                    own += m.len();
                                    files += 1;
                                    rows.fetch_add(1, Relaxed);
                                    stats.add(m.len(), &e.file_name().to_string_lossy(), || {
                                        e.path().to_string_lossy().into_owned()
                                    });
                                }
                            }
                        }
                        dirs.push((dir.to_string_lossy().into_owned(), own, files));
                        pending.fetch_sub(1, Relaxed);
                    }
                    (dirs, stats)
                })
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    if cancel.load(Relaxed) {
        return Err(tr!("cancelado", "cancelled").into());
    }
    let mut stats = FileStats::default();
    let mut tot: HashMap<String, (u64, u64)> = HashMap::new();
    for (dirs, st) in parts {
        stats.merge(st);
        for (p, s, f) in dirs {
            let t = tot.entry(norm(&p)).or_default();
            t.0 += s;
            t.1 += f;
        }
    }
    // children are always longer than their parent: fold deepest first
    let mut keys: Vec<String> = tot.keys().cloned().collect();
    keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
    for k in &keys {
        if *k == nroot {
            continue;
        }
        let (s, f) = tot[k];
        if let Some((pp, _)) = k.rsplit_once('\\')
            && let Some(p) = tot.get_mut(pp)
        {
            p.0 += s;
            p.1 += f;
        }
    }
    let mut c = Collector::new(&nroot);
    for (k, (s, f)) in &tot {
        c.folder(k, *s, *f);
    }
    c.stats = stats;
    Ok(c.finish(tr!("scanner interno", "built-in scanner")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walker_sums_nested_dirs() {
        let d = std::env::temp_dir().join(format!("deck-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a").join("b")).expect("mk");
        std::fs::write(d.join("x.bin"), [0u8; 10]).expect("w");
        std::fs::write(d.join("a").join("y.txt"), [0u8; 20]).expect("w");
        std::fs::write(d.join("a").join("b").join("z.txt"), [0u8; 30]).expect("w");
        let r = walk(&d.display().to_string(), &AtomicBool::new(false), &AtomicU64::new(0)).expect("walk");
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(r.total, 60);
        assert_eq!(r.files, 3);
        assert_eq!(r.folders.iter().find(|f| f.path.ends_with("\\a")).map(|f| f.size), Some(50));
        assert_eq!(r.top_files[0].1, 30);
    }
}
