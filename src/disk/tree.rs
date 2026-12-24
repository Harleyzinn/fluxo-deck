//! Scan result (`Report`), the folder tree built from it and the squarified treemap layout.

use eframe::egui::{Rect, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub const MAX_DEPTH: usize = 3;
pub const TOP_FILES: usize = 50;
const TOP_EXT: usize = 24;
const MAX_ITEMS: usize = 80;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Folder {
    pub path: String,
    pub size: u64,
    pub files: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Report {
    pub root: String,
    pub source: String,
    pub scanned_at: String,
    pub total: u64,
    pub files: u64,
    /// every folder with depth <= MAX_DEPTH below `root`, root included
    pub folders: Vec<Folder>,
    pub top_files: Vec<(String, u64)>,
    pub by_ext: Vec<(String, u64)>,
}

/// "C:\" -> "C:", "C:\Users\" -> "C:\Users".
pub fn norm(p: &str) -> String {
    p.trim_end_matches(['\\', '/']).to_string()
}

/// Number of path components of `path` below `root` (both normalised); None when outside `root`.
pub fn depth(root: &str, path: &str) -> Option<usize> {
    let head = path.get(..root.len())?;
    if !head.eq_ignore_ascii_case(root) {
        return None;
    }
    let rest = &path[root.len()..];
    if rest.is_empty() {
        Some(0)
    } else if rest.starts_with('\\') {
        Some(rest.matches('\\').count())
    } else {
        None
    }
}

/// File-level statistics: top-N largest files, totals per extension, file count.
#[derive(Default)]
pub struct FileStats {
    heap: BinaryHeap<Reverse<(u64, String)>>,
    ext: HashMap<String, u64>,
    pub files: u64,
}

impl FileStats {
    /// `path` is only built when the file enters the top list.
    pub fn add(&mut self, size: u64, name: &str, path: impl FnOnce() -> String) {
        self.files += 1;
        let ext = match name.rsplit_once('.') {
            Some((stem, e)) if !stem.is_empty() && !e.is_empty() && e.len() <= 12 => e.to_lowercase(),
            _ => tr!("(sem ext.)", "(no ext.)").to_string(),
        };
        *self.ext.entry(ext).or_default() += size;
        if self.heap.len() < TOP_FILES {
            self.heap.push(Reverse((size, path())));
        } else if self.heap.peek().is_some_and(|Reverse((m, _))| size > *m) {
            self.heap.pop();
            self.heap.push(Reverse((size, path())));
        }
    }

    pub fn merge(&mut self, o: FileStats) {
        self.files += o.files;
        for (k, v) in o.ext {
            *self.ext.entry(k).or_default() += v;
        }
        for Reverse((s, p)) in o.heap {
            self.heap.push(Reverse((s, p)));
            if self.heap.len() > TOP_FILES {
                self.heap.pop();
            }
        }
    }
}

/// Accumulates folder rows and file rows from any source into a `Report`.
pub struct Collector {
    root: String,
    folders: Vec<Folder>,
    pub stats: FileStats,
}

impl Collector {
    pub fn new(root: &str) -> Self {
        Self { root: norm(root), folders: Vec::new(), stats: FileStats::default() }
    }

    pub fn folder(&mut self, path: &str, size: u64, files: u64) {
        let path = norm(path);
        if depth(&self.root, &path).is_some_and(|d| d <= MAX_DEPTH) {
            self.folders.push(Folder { path, size, files });
        }
    }

    pub fn file(&mut self, path: &str, size: u64) {
        let name = path.rsplit('\\').next().unwrap_or(path);
        self.stats.add(size, name, || path.to_string());
    }

    pub fn finish(self, source: &str) -> Report {
        let Collector { root, mut folders, stats } = self;
        if !folders.iter().any(|f| f.path.eq_ignore_ascii_case(&root)) {
            let size = folders.iter().filter(|f| depth(&root, &f.path) == Some(1)).map(|f| f.size).sum();
            folders.push(Folder { path: root.clone(), size, files: stats.files });
        }
        let total = folders.iter().find(|f| f.path.eq_ignore_ascii_case(&root)).map_or(0, |f| f.size);
        let mut top_files: Vec<_> = stats.heap.into_iter().map(|Reverse((s, p))| (p, s)).collect();
        top_files.sort_by_key(|(_, s)| Reverse(*s));
        let mut by_ext: Vec<_> = stats.ext.into_iter().collect();
        by_ext.sort_by_key(|(_, s)| Reverse(*s));
        by_ext.truncate(TOP_EXT);
        Report {
            root,
            source: source.into(),
            scanned_at: chrono::Local::now().format(tr!("%d/%m/%Y %H:%M", "%b %-d, %Y %H:%M")).to_string(),
            total,
            files: stats.files,
            folders,
            top_files,
            by_ext,
        }
    }
}

// ------------------------------------------------------------------ tree

pub struct Node {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

pub struct Tree {
    pub nodes: Vec<Node>,
}

/// One treemap block: a child folder, or the files directly inside the folder (`child == None`).
pub struct Item {
    pub label: String,
    pub size: u64,
    pub child: Option<usize>,
}

impl Tree {
    /// Root is always node 0. Folders whose parent is missing are dropped.
    pub fn build(r: &Report) -> Tree {
        let root = norm(&r.root);
        let mut fs: Vec<&Folder> = r.folders.iter().filter(|f| depth(&root, &f.path).is_some()).collect();
        fs.sort_by_key(|f| depth(&root, &f.path));
        let mut nodes: Vec<Node> = Vec::new();
        let mut idx: HashMap<String, usize> = HashMap::new();
        for f in fs {
            let key = f.path.to_lowercase();
            if idx.contains_key(&key) {
                continue;
            }
            let parent = if nodes.is_empty() {
                None
            } else {
                let Some(pi) = f.path.rsplit_once('\\').and_then(|(pp, _)| idx.get(&pp.to_lowercase())) else {
                    continue;
                };
                Some(*pi)
            };
            let name = if parent.is_none() {
                f.path.clone()
            } else {
                f.path.rsplit('\\').next().unwrap_or(&f.path).to_string()
            };
            nodes.push(Node { name, path: f.path.clone(), size: f.size, parent, children: Vec::new() });
            idx.insert(key, nodes.len() - 1);
            if let Some(p) = parent {
                let i = nodes.len() - 1;
                nodes[p].children.push(i);
            }
        }
        for i in 0..nodes.len() {
            let mut ch = std::mem::take(&mut nodes[i].children);
            ch.sort_by_key(|&c| Reverse(nodes[c].size));
            nodes[i].children = ch;
        }
        Tree { nodes }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Blocks to draw for node `n`, biggest first, at most MAX_ITEMS, never zero-sized.
    pub fn items(&self, n: usize) -> Vec<Item> {
        let node = &self.nodes[n];
        let mut v: Vec<Item> = node
            .children
            .iter()
            .filter(|&&c| self.nodes[c].size > 0)
            .map(|&c| Item { label: self.nodes[c].name.clone(), size: self.nodes[c].size, child: Some(c) })
            .collect();
        let inner: u64 = node.children.iter().map(|&c| self.nodes[c].size).sum();
        if node.size > inner {
            v.push(Item { label: tr!("[arquivos]", "[files]").into(), size: node.size - inner, child: None });
        }
        v.sort_by_key(|i| Reverse(i.size));
        v.truncate(MAX_ITEMS);
        v
    }

    /// Chain root..=n.
    pub fn crumbs(&self, n: usize) -> Vec<usize> {
        let mut c = vec![n];
        while let Some(p) = self.nodes[*c.last().unwrap_or(&n)].parent {
            c.push(p);
        }
        c.reverse();
        c
    }
}

// ------------------------------------------------------------------ squarified treemap

fn worst(row: &[f64], sum: f64, short: f64) -> f64 {
    let (mx, mn) = row.iter().fold((0.0f64, f64::MAX), |(a, b), &x| (a.max(x), b.min(x)));
    let s2 = short * short;
    (s2 * mx / (sum * sum)).max(sum * sum / (s2 * mn))
}

/// Squarified layout of `sizes` (all > 0, sorted descending) inside `bounds`.
/// Rect i has area proportional to sizes[i]; together they tile `bounds`.
pub fn squarify(sizes: &[u64], bounds: Rect) -> Vec<Rect> {
    let total: f64 = sizes.iter().map(|&s| s as f64).sum();
    let area = f64::from(bounds.width()) * f64::from(bounds.height());
    if sizes.is_empty() || total <= 0.0 || area <= 0.0 {
        return vec![Rect::from_min_size(bounds.min, vec2(0.0, 0.0)); sizes.len()];
    }
    let a: Vec<f64> = sizes.iter().map(|&s| s as f64 * area / total).collect();
    let mut out = vec![Rect::from_min_size(bounds.min, vec2(0.0, 0.0)); a.len()];
    let mut rest = bounds;
    let mut i = 0;
    while i < a.len() {
        let wide = rest.width() >= rest.height();
        let short = f64::from(if wide { rest.height() } else { rest.width() });
        let (mut j, mut sum, mut best) = (i, 0.0, f64::MAX);
        while j < a.len() {
            let s2 = sum + a[j];
            let w = worst(&a[i..=j], s2, short);
            if j > i && w > best {
                break;
            }
            best = w;
            sum = s2;
            j += 1;
        }
        let thick = (sum / short.max(1e-9)) as f32;
        let (mut x, mut y) = (rest.min.x, rest.min.y);
        for k in i..j {
            let len = (a[k] / f64::from(thick).max(1e-9)) as f32;
            out[k] = if wide {
                Rect::from_min_size(pos2(rest.min.x, y), vec2(thick, len))
            } else {
                Rect::from_min_size(pos2(x, rest.min.y), vec2(len, thick))
            };
            if wide { y += len } else { x += len }
        }
        if wide {
            rest.min.x = (rest.min.x + thick).min(rest.max.x);
        } else {
            rest.min.y = (rest.min.y + thick).min(rest.max.y);
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rep() -> Report {
        let mut c = Collector::new(r"C:\");
        c.folder(r"C:\", 100, 10);
        c.folder(r"C:\Users\", 60, 5);
        c.folder(r"C:\Users\ana\", 40, 3);
        c.folder(r"C:\Windows\", 30, 2);
        c.folder(r"C:\a\b\c\d\", 5, 1); // depth 4: dropped
        c.file(r"C:\Windows\big.dll", 20);
        c.file(r"C:\x.MP4", 7);
        c.finish("teste")
    }

    #[test]
    fn tree_aggregates_and_orders() {
        let t = Tree::build(&rep());
        assert_eq!(t.nodes.len(), 4);
        assert_eq!(t.nodes[0].size, 100);
        assert_eq!(t.nodes[t.nodes[0].children[0]].name, "Users"); // biggest first
        let items = t.items(0);
        assert_eq!(items.iter().map(|i| i.size).sum::<u64>(), 100); // 60 + 30 + 10 loose files
        assert_eq!(items.last().map(|i| i.label.as_str()), Some("[arquivos]"));
        let ana = t.nodes.iter().position(|n| n.name == "ana").unwrap_or(0);
        assert_eq!(t.crumbs(ana).len(), 3);
    }

    #[test]
    fn report_lists() {
        let r = rep();
        assert_eq!(r.total, 100);
        assert_eq!(r.top_files[0], (r"C:\Windows\big.dll".to_string(), 20));
        assert!(r.by_ext.contains(&("mp4".to_string(), 7)));
    }

    #[test]
    fn missing_root_row_is_synthesised() {
        let mut c = Collector::new(r"D:\");
        c.folder(r"D:\a\", 7, 1);
        c.folder(r"D:\b\", 3, 1);
        assert_eq!(c.finish("t").total, 10);
    }

    #[test]
    fn top_files_keeps_largest() {
        let mut s = FileStats::default();
        for i in 0..200u64 {
            s.add(i, "f.txt", || format!("p{i}"));
        }
        let mut c = Collector::new("C:");
        c.stats = s;
        let r = c.finish("t");
        assert_eq!(r.top_files.len(), TOP_FILES);
        assert_eq!(r.top_files[0].1, 199);
    }

    #[test]
    fn depth_rules() {
        assert_eq!(depth("C:", r"C:\a\b"), Some(2));
        assert_eq!(depth(r"C:\Users", r"c:\users\x"), Some(1));
        assert_eq!(depth(r"C:\Users", r"C:\UsersX"), None);
        assert_eq!(depth("C:", "D:\\a"), None);
    }

    fn overlap(a: Rect, b: Rect) -> f32 {
        let i = a.intersect(b);
        if i.is_positive() { i.width() * i.height() } else { 0.0 }
    }

    #[test]
    fn squarify_tiles_exactly() {
        for sizes in [vec![6u64, 6, 4, 3, 2, 2, 1], vec![1], vec![100, 1, 1, 1], vec![5, 5]] {
            for b in [
                Rect::from_min_size(pos2(10.0, 20.0), vec2(600.0, 400.0)),
                Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 300.0)),
            ] {
                let r = squarify(&sizes, b);
                let total: f32 = r.iter().map(|x| x.width() * x.height()).sum();
                assert!((total - b.width() * b.height()).abs() < b.width() * b.height() * 1e-3, "{sizes:?}");
                let sum: u64 = sizes.iter().sum();
                for (i, s) in sizes.iter().enumerate() {
                    let want = b.width() * b.height() * *s as f32 / sum as f32;
                    assert!((r[i].width() * r[i].height() - want).abs() < want * 1e-2 + 0.5);
                    assert!(b.expand(0.01).contains_rect(r[i]));
                    for k in i + 1..r.len() {
                        assert!(overlap(r[i], r[k]) < 0.5, "overlap {i} {k}");
                    }
                }
            }
        }
    }
}
