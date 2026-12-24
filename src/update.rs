//! Self-updater: GitHub Releases (public repo, unauthenticated API), sha256-verified, never silent.
//! Pure logic first (tested), then the network worker, then the egui banner / settings card.

use crate::store::Settings;
use crate::theme::{self, Palette};
use eframe::egui::{self, Frame, Margin, RichText, Stroke, Ui};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const REPO: &str = "Harleyzinn/fluxo-deck";
pub const ASSET: &str = "fluxo-deck-x86_64-pc-windows-msvc.exe";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
const MIN_SIZE: u64 = 1 << 20;
const MAX_SIZE: u64 = 200 << 20;
/// Hosts a download may be redirected through (GitHub release assets).
const HOSTS: [&str; 4] =
    ["api.github.com", "github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];

// ---------- pure logic ----------

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    pub version: semver::Version,
    pub notes: String,
    pub url: String,
    pub size: u64,
    pub digest: Option<String>,
    pub sha_url: Option<String>,
}

#[derive(Deserialize)]
struct RawRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

pub fn parse_version(tag: &str) -> Option<semver::Version> {
    semver::Version::parse(tag.trim().trim_start_matches(['v', 'V'])).ok()
}

pub fn is_newer(latest: &semver::Version, current: &semver::Version) -> bool {
    latest > current
}

/// "sha256:<hex>" (API digest field) -> lowercase hex.
pub fn parse_digest(d: &str) -> Option<String> {
    let h = d.strip_prefix("sha256:")?;
    is_hex64(h).then(|| h.to_ascii_lowercase())
}

/// `.sha256` file: "<hex>  name" (first 64 chars; tolerates BOM/whitespace).
pub fn parse_sha_file(s: &str) -> Option<String> {
    let h: String = s.trim_start_matches('\u{feff}').trim_start().chars().take(64).collect();
    is_hex64(&h).then(|| h.to_ascii_lowercase())
}

fn is_hex64(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// None = draft/prerelease/no matching asset/bad tag (stable channel only).
pub fn parse_release(json: &str) -> Result<Option<Release>, String> {
    let r: RawRelease =
        serde_json::from_str(json).map_err(|e| trf!("resposta inválida: {e}", "invalid response: {e}"))?;
    if r.draft || r.prerelease {
        return Ok(None);
    }
    let Some(version) = parse_version(&r.tag_name) else {
        return Ok(None);
    };
    let Some(a) = r.assets.iter().find(|a| a.name == ASSET) else {
        return Ok(None);
    };
    let sha_name = format!("{ASSET}.sha256");
    Ok(Some(Release {
        tag: r.tag_name,
        version,
        notes: r.body.unwrap_or_default(),
        url: a.browser_download_url.clone(),
        size: a.size,
        digest: a.digest.as_deref().and_then(parse_digest),
        sha_url: r.assets.iter().find(|a| a.name == sha_name).map(|a| a.browser_download_url.clone()),
    }))
}

/// API-free fallback: `github.com/<repo>/releases/latest` redirects to `.../releases/tag/<tag>`.
/// Asset URLs follow the fixed naming scheme; size is learned from Content-Length at download time.
pub fn release_from_location(loc: &str) -> Result<Release, String> {
    let (_, tag) =
        loc.rsplit_once("/releases/tag/").ok_or(tr!("nenhuma versão publicada ainda", "no version published yet"))?;
    let tag = tag.split(['?', '#', '/']).next().unwrap_or("");
    let version = parse_version(tag).ok_or(tr!("tag de versão inválida", "invalid version tag"))?;
    let base = format!("https://github.com/{REPO}/releases/download/{tag}");
    Ok(Release {
        tag: tag.to_string(),
        version,
        notes: trf!(
            "Notas da versão: https://github.com/{REPO}/releases/tag/{tag}",
            "Release notes: https://github.com/{REPO}/releases/tag/{tag}"
        ),
        url: format!("{base}/{ASSET}"),
        size: 0,
        digest: None,
        sha_url: Some(format!("{base}/{ASSET}.sha256")),
    })
}

/// Every available hash must match; at least one must exist.
pub fn hashes_ok(got: &str, expected: &[String]) -> bool {
    !expected.is_empty() && expected.iter().all(|e| e.eq_ignore_ascii_case(got))
}

fn host_ok(url: &str, dev: bool) -> bool {
    let (https, rest) = match url.split_once("://") {
        Some(("https", r)) => (true, r),
        Some(("http", r)) => (false, r),
        _ => return false,
    };
    if dev {
        return true;
    }
    let host = rest.split(['/', ':', '?']).next().unwrap_or("");
    https && HOSTS.contains(&host)
}

/// Rename the running exe to `old`, move `new` into place, run `relaunch`; roll back on any failure.
/// Windows lets you rename (not overwrite) a running exe.
pub fn replace(
    exe: &Path,
    new: &Path,
    old: &Path,
    relaunch: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let _ = std::fs::remove_file(old);
    std::fs::rename(exe, old)?;
    let mut moved = Err(std::io::Error::other("unreachable"));
    for _ in 0..5 {
        moved = std::fs::rename(new, exe); // antivirus may hold the new file briefly
        if moved.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if let Err(e) = moved {
        let _ = std::fs::rename(old, exe);
        return Err(e);
    }
    if let Err(e) = relaunch(exe) {
        let _ = std::fs::remove_file(exe);
        let _ = std::fs::rename(old, exe);
        return Err(e);
    }
    Ok(())
}

/// (running exe, exe.new, exe.old): derived from the real file name, whatever it is called.
fn paths() -> std::io::Result<(PathBuf, PathBuf, PathBuf)> {
    let exe = std::env::current_exe()?;
    Ok((exe.clone(), exe.with_extension("exe.new"), exe.with_extension("exe.old")))
}

/// Startup housekeeping: a stale `.old`/`.new` from a previous update (ignored if still locked).
pub fn cleanup_stale() {
    if let Ok((_, new, old)) = paths() {
        let _ = std::fs::remove_file(new);
        let _ = std::fs::remove_file(old);
    }
}

pub fn post_update_flag() -> bool {
    std::env::args().any(|a| a == "--post-update")
}

// ---------- network ----------

struct Net {
    agent: ureq::Agent,
    /// DECK_UPDATE_URL override in use: plain http / any host allowed (local testing only)
    dev: bool,
}

type Resp = ureq::http::Response<ureq::Body>;

impl Net {
    fn new(dev: bool) -> Self {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let cfg = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .user_agent("fluxo-deck-updater")
            .http_status_as_error(false)
            .max_redirects(0) // followed by hand so every hop is checked
            .tls_config(tls)
            .build();
        Self { agent: cfg.into(), dev }
    }

    fn get(&self, url: &str, etag: Option<&str>) -> Result<Resp, String> {
        let mut url = url.to_string();
        for _ in 0..5 {
            if !host_ok(&url, self.dev) {
                return Err(trf!("endereço não permitido: {url}", "address not allowed: {url}"));
            }
            let mut req = self.agent.get(&url).header("Accept", "application/vnd.github+json");
            if let Some(e) = etag {
                req = req.header("If-None-Match", e);
            }
            let resp = req.call().map_err(|e| trf!("rede: {e}", "network: {e}"))?;
            if resp.status().is_redirection() && resp.status() != 304 {
                let loc = resp
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or(tr!("redirecionamento sem destino", "redirect without a destination"))?;
                url = loc.to_string();
                continue;
            }
            return Ok(resp);
        }
        Err(tr!("redirecionamentos demais", "too many redirects").into())
    }

    /// Ok(None) = 304 or nothing applicable.
    fn latest(&self, url: &str, etag: &mut Option<String>) -> Result<Option<Release>, String> {
        let mut resp = self.get(url, etag.as_deref())?;
        match resp.status().as_u16() {
            304 => return Ok(None),
            200 => {}
            403 | 429 => {
                return Err(tr!(
                    "limite de requisições do GitHub; tente mais tarde",
                    "GitHub request limit; try again later"
                )
                .into());
            }
            404 => return Err(tr!("nenhuma versão publicada ainda", "no version published yet").into()),
            c => return Err(trf!("GitHub respondeu {c}", "GitHub answered {c}")),
        }
        *etag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).map(String::from);
        let body = resp.body_mut().read_to_string().map_err(|e| trf!("leitura: {e}", "read: {e}"))?;
        parse_release(&body)
    }

    /// Same answer as the API without its 60/h limit: read the redirect of `releases/latest`.
    fn latest_web(&self) -> Result<Release, String> {
        let url = format!("https://github.com/{REPO}/releases/latest");
        let resp = self.agent.get(&url).call().map_err(|e| trf!("rede: {e}", "network: {e}"))?;
        let loc = resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .ok_or(tr!("GitHub não informou a versão", "GitHub did not report the version"))?;
        if !host_ok(loc, false) {
            return Err(trf!("endereço não permitido: {loc}", "address not allowed: {loc}"));
        }
        release_from_location(loc)
    }

    fn text(&self, url: &str) -> Result<String, String> {
        let mut r = self.get(url, None)?;
        if r.status() != 200 {
            return Err(trf!("HTTP {} em {url}", "HTTP {} at {url}", r.status().as_u16()));
        }
        r.body_mut().read_to_string().map_err(|e| e.to_string())
    }

    /// Download + verify into `dest` (removed on any failure). `progress(done, total)`.
    fn download(&self, rel: &Release, dest: &Path, progress: impl Fn(u64, u64)) -> Result<(), String> {
        let mut expected: Vec<String> = rel.digest.iter().cloned().collect();
        if let Some(u) = &rel.sha_url {
            expected
                .push(parse_sha_file(&self.text(u)?).ok_or(tr!("arquivo .sha256 inválido", "invalid .sha256 file"))?);
        }
        if expected.is_empty() {
            return Err(tr!("versão sem hash publicado: recusada", "version without a published hash: refused").into());
        }
        if rel.size != 0 && !(MIN_SIZE..=MAX_SIZE).contains(&rel.size) {
            return Err(trf!("tamanho suspeito: {} bytes", "suspicious size: {} bytes", rel.size));
        }
        let res = self.fetch_file(rel, dest, &expected, &progress);
        if res.is_err() {
            let _ = std::fs::remove_file(dest);
        }
        res
    }

    fn fetch_file(
        &self,
        rel: &Release,
        dest: &Path,
        expected: &[String],
        progress: &impl Fn(u64, u64),
    ) -> Result<(), String> {
        let mut resp = self.get(&rel.url, None)?;
        if resp.status() != 200 {
            return Err(format!("download: HTTP {}", resp.status().as_u16()));
        }
        let total = if rel.size > 0 {
            rel.size
        } else {
            let len =
                resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok());
            len.filter(|n| (MIN_SIZE..=MAX_SIZE).contains(n))
                .ok_or(tr!("tamanho desconhecido ou suspeito", "unknown or suspicious size"))?
        };
        let mut rd = resp.body_mut().as_reader();
        let mut f = std::fs::File::create(dest)
            .map_err(|e| trf!("não consegui criar {}: {e}", "could not create {}: {e}", dest.display()))?;
        let (mut h, mut buf, mut done) = (Sha256::new(), vec![0u8; 64 * 1024], 0u64);
        let mut mz = false;
        loop {
            let n = rd.read(&mut buf).map_err(|e| format!("download: {e}"))?;
            if n == 0 {
                break;
            }
            if done == 0 {
                mz = n >= 2 && &buf[..2] == b"MZ";
            }
            done += n as u64;
            if done > total {
                return Err(tr!("arquivo maior que o declarado", "file larger than declared").into());
            }
            f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            h.update(&buf[..n]);
            progress(done, total);
        }
        f.sync_all().map_err(|e| e.to_string())?;
        if done != total || !mz {
            return Err(tr!("arquivo incompleto ou não é um executável", "incomplete file or not an executable").into());
        }
        let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if hashes_ok(&got, expected) {
            Ok(())
        } else {
            Err(tr!("SHA-256 não confere: download descartado", "SHA-256 does not match: download discarded").into())
        }
    }
}

fn releases_url() -> (String, bool) {
    match std::env::var("DECK_UPDATE_URL") {
        Ok(u) if !u.is_empty() => (u, true),
        _ => (format!("https://api.github.com/repos/{REPO}/releases/latest"), false),
    }
}

// ---------- state shared with the worker threads ----------

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading(u64, u64),
    /// new exe is in place and launched: the UI should close
    Restarting,
}

#[derive(Default)]
struct Shared {
    phase: Phase,
    release: Option<Release>,
    last_check: Option<chrono::DateTime<chrono::Local>>,
    error: Option<String>,
    etag: Option<String>,
}

pub struct Updater {
    sh: Arc<Mutex<Shared>>,
    ctx: egui::Context,
    /// "Depois": hide the banner until next start
    snoozed: bool,
    started: Option<Instant>,
}

fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Updater {
    pub fn new(ctx: egui::Context) -> Self {
        cleanup_stale();
        Self { sh: Arc::default(), ctx, snoozed: false, started: None }
    }

    /// Call every frame: runs the automatic check at startup and every 6 h.
    pub fn tick(&mut self, auto: bool) {
        self.ctx.request_repaint_after(Duration::from_secs(900)); // wake-up for the 6 h schedule
        if auto && self.started.is_none_or(|t| t.elapsed() >= CHECK_EVERY) {
            self.check();
        }
    }

    pub fn check(&mut self) {
        {
            let mut s = lock(&self.sh);
            if s.phase != Phase::Idle {
                return;
            }
            s.phase = Phase::Checking;
            s.error = None;
        }
        self.started = Some(Instant::now());
        let (sh, ctx) = (self.sh.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let (url, dev) = releases_url();
            let mut etag = lock(&sh).etag.clone();
            let net = Net::new(dev);
            let r = match net.latest(&url, &mut etag) {
                // API refused (rate limit, outage): the web redirect has no such limit
                Err(api) if !dev => net
                    .latest_web()
                    .map(Some)
                    .map_err(|web| trf!("{api}; alternativa: {web}", "{api}; fallback: {web}")),
                other => other,
            };
            let mut s = lock(&sh);
            s.phase = Phase::Idle;
            s.last_check = Some(chrono::Local::now());
            s.etag = etag;
            match r {
                Ok(Some(rel)) => {
                    s.release = parse_version(VERSION).is_some_and(|c| is_newer(&rel.version, &c)).then_some(rel)
                }
                Ok(None) => {} // 304: keep what we had
                Err(e) => s.error = Some(e),
            }
            ctx.request_repaint();
        });
    }

    pub fn install(&mut self) {
        let rel = {
            let mut s = lock(&self.sh);
            let Some(rel) = s.release.clone().filter(|_| s.phase == Phase::Idle) else {
                return;
            };
            s.phase = Phase::Downloading(0, rel.size);
            s.error = None;
            rel
        };
        let (sh, ctx) = (self.sh.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = (|| {
                let (exe, new, old) = paths().map_err(|e| e.to_string())?;
                let (sh2, ctx2) = (sh.clone(), ctx.clone());
                Net::new(releases_url().1).download(&rel, &new, move |d, t| {
                    lock(&sh2).phase = Phase::Downloading(d, t);
                    ctx2.request_repaint();
                })?;
                let relaunch = |e: &Path| std::process::Command::new(e).arg("--post-update").spawn().map(drop);
                replace(&exe, &new, &old, relaunch).map_err(|e| {
                    trf!(
                        "não consegui trocar o executável (pasta sem permissão?): {e}",
                        "could not replace the executable (no permission on the folder?): {e}"
                    )
                })
            })();
            let mut s = lock(&sh);
            match r {
                Ok(()) => s.phase = Phase::Restarting,
                Err(e) => {
                    s.phase = Phase::Idle;
                    s.error = Some(e);
                }
            }
            ctx.request_repaint();
        });
    }

    /// True once the new exe is launched; the app should close itself.
    pub fn restarting(&self) -> bool {
        lock(&self.sh).phase == Phase::Restarting
    }
}

// ---------- UI ----------

fn excerpt(notes: &str) -> String {
    let t: String = notes.trim().chars().take(400).collect();
    if notes.trim().chars().count() > 400 { format!("{t}...") } else { t }
}

fn busy_bar(ui: &mut Ui, p: &Palette, phase: &Phase) {
    match phase {
        Phase::Downloading(d, t) => {
            theme::hbar(ui, p, *d as f32 / (*t).max(1) as f32, p.text, 6.0);
            theme::caption(
                ui,
                p,
                trf!("Baixando {} / {}", "Downloading {} / {}", theme::fmt_bytes(*d), theme::fmt_bytes(*t)),
            );
        }
        Phase::Checking => theme::caption(ui, p, tr!("Verificando...", "Verifying...")),
        Phase::Restarting => theme::caption(ui, p, tr!("Reiniciando...", "Restarting...")),
        Phase::Idle => {}
    }
}

/// Non-modal card shown above the active tab. Returns true when settings changed (ignored version).
pub fn banner(ui: &mut Ui, p: &Palette, u: &mut Updater, s: &mut Settings) -> bool {
    let (phase, rel) = {
        let g = lock(&u.sh);
        (g.phase.clone(), g.release.clone())
    };
    let Some(rel) = rel.filter(|r| !u.snoozed && s.ignored_version != r.tag) else {
        return false;
    };
    let mut changed = false;
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.text))
        .corner_radius(p.look.radius)
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(trf!(
                        "Nova versão {} disponível",
                        "New version {} available",
                        rel.tag.trim_start_matches(['v', 'V'])
                    ))
                    .strong(),
                );
                if phase == Phase::Idle {
                    if ui.button(tr!("Atualizar agora", "Update now")).clicked() {
                        u.install();
                    }
                    if ui.button(tr!("Depois", "Later")).clicked() {
                        u.snoozed = true;
                    }
                    if ui.button(tr!("Ignorar esta versão", "Skip this version")).clicked() {
                        s.ignored_version = rel.tag.clone();
                        changed = true;
                    }
                }
            });
            let n = excerpt(&rel.notes);
            if !n.is_empty() {
                theme::caption(ui, p, n.lines().take(3).collect::<Vec<_>>().join("\n"));
            }
            busy_bar(ui, p, &phase);
        });
    ui.add_space(6.0);
    changed
}

/// "Atualizações" card for the Config tab. Returns true when settings changed.
pub fn card(ui: &mut Ui, p: &Palette, u: &mut Updater, s: &mut Settings) -> bool {
    let (phase, rel, last, err) = {
        let g = lock(&u.sh);
        (g.phase.clone(), g.release.clone(), g.last_check, g.error.clone())
    };
    let mut changed = false;
    theme::titled_card(ui, p, tr!("Atualizações", "Updates"), |ui| {
        ui.label(trf!("Versão atual: v{VERSION} (canal estável)", "Current version: v{VERSION} (stable channel)"));
        theme::caption(
            ui,
            p,
            match last {
                Some(t) => trf!(
                    "Última verificação: {}",
                    "Last check: {}",
                    t.format(tr!("%d/%m/%Y %H:%M", "%b %-d, %Y %H:%M"))
                ),
                None => tr!("Ainda não verificado", "Not checked yet").into(),
            },
        );
        changed |= ui.checkbox(&mut s.auto_update, tr!("Verificar automaticamente", "Check automatically")).changed();
        ui.horizontal(|ui| {
            if ui.add_enabled(phase == Phase::Idle, egui::Button::new(tr!("Verificar agora", "Check now"))).clicked() {
                u.check();
            }
            if rel.is_some() && phase == Phase::Idle && ui.button(tr!("Atualizar agora", "Update now")).clicked() {
                u.install();
            }
        });
        busy_bar(ui, p, &phase);
        match &rel {
            Some(r) => {
                ui.label(RichText::new(trf!("Disponível: {}", "Available: {}", r.tag)).strong());
                theme::caption(ui, p, excerpt(&r.notes));
            }
            None if last.is_some() && err.is_none() => {
                theme::caption(ui, p, tr!("Você está na versão mais recente.", "You have the latest version."))
            }
            None => {}
        }
        if let Some(e) = err {
            ui.label(RichText::new(e).small().color(p.danger));
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    fn v(s: &str) -> semver::Version {
        parse_version(s).expect("version")
    }

    #[test]
    fn semver_compare() {
        assert!(is_newer(&v("v0.2.0"), &v("0.1.0")));
        assert!(!is_newer(&v("0.1.0"), &v("0.1.0")));
        assert!(!is_newer(&v("0.1.0"), &v("0.2.0")));
        assert!(is_newer(&v("0.2.0"), &v("0.2.0-rc.1")));
        assert!(!is_newer(&v("0.2.0-rc.1"), &v("0.2.0")));
        assert!(is_newer(&v("V1.10.0"), &v("1.9.9")));
        assert!(parse_version("latest").is_none());
    }

    fn fixture() -> String {
        format!(
            r#"{{"tag_name":"v0.2.0","prerelease":false,"draft":false,"body":"- novo\n- fix",
      "assets":[{{"name":"{ASSET}.sha256","browser_download_url":"https://github.com/x/s","size":90}},
                {{"name":"{ASSET}","browser_download_url":"https://github.com/x/e","size":2000000,
                 "digest":"sha256:ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789"}}]}}"#
        )
    }

    #[test]
    fn release_parse_and_asset_pick() {
        let j = fixture();
        let r = parse_release(&j).expect("json").expect("release");
        assert_eq!(r.version, v("0.2.0"));
        assert_eq!(r.url, "https://github.com/x/e");
        assert_eq!(r.sha_url.as_deref(), Some("https://github.com/x/s"));
        assert_eq!(r.digest.as_deref(), Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"));
        assert_eq!(parse_release(&j.replace("\"prerelease\":false", "\"prerelease\":true")), Ok(None));
        assert_eq!(parse_release(&j.replace(&format!("\"{ASSET}\""), "\"other.exe\"")), Ok(None));
        assert!(parse_release("nope").is_err());
    }

    #[test]
    fn digest_parsing() {
        let h = "a".repeat(64);
        assert_eq!(parse_digest(&format!("sha256:{h}")), Some(h.clone()));
        assert_eq!(parse_digest("sha512:abc"), None);
        assert_eq!(parse_digest("sha256:zz"), None);
        assert_eq!(parse_sha_file(&format!("\u{feff}{h}  x.exe\r\n")), Some(h));
        assert_eq!(parse_sha_file("short"), None);
    }

    #[test]
    fn hash_verification() {
        let h = "ab".repeat(32);
        assert!(hashes_ok(&h.to_uppercase(), std::slice::from_ref(&h)));
        assert!(!hashes_ok(&h, &[h.clone(), "cd".repeat(32)]));
        assert!(!hashes_ok(&h, &[]));
    }

    #[test]
    fn host_allowlist() {
        assert!(host_ok("https://objects.githubusercontent.com/a", false));
        assert!(!host_ok("http://github.com/a", false));
        assert!(!host_ok("https://evil.example/a", false));
        assert!(!host_ok("https://github.com.evil.example/a", false));
        assert!(host_ok("http://127.0.0.1:1/a", true));
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deck-upd-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("dir");
        d
    }

    #[test]
    fn replace_ok_and_rollback() {
        let d = tmp("rep");
        let (exe, new, old) = (d.join("x.exe"), d.join("x.exe.new"), d.join("x.exe.old"));
        std::fs::write(&exe, "OLD").unwrap();
        std::fs::write(&new, "NEW").unwrap();
        replace(&exe, &new, &old, |_| Ok(())).expect("replace");
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "NEW");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "OLD");

        // relaunch fails -> previous exe restored
        std::fs::write(&new, "NEWER").unwrap();
        assert!(replace(&exe, &new, &old, |_| Err(std::io::Error::other("boom"))).is_err());
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "NEW");

        // new file missing -> rollback
        let _ = std::fs::remove_file(&new);
        assert!(replace(&exe, &new, &old, |_| Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "NEW");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Tiny local HTTP server: serves `n` GETs from `routes` on `listener`.
    fn serve(listener: TcpListener, routes: Vec<(String, Vec<u8>)>, n: usize) {
        std::thread::spawn(move || {
            for _ in 0..n {
                let Ok((mut s, _)) = listener.accept() else {
                    return;
                };
                let mut line = String::new();
                BufReader::new(&s).read_line(&mut line).ok();
                let path = line.split_whitespace().nth(1).unwrap_or("/");
                let body = routes.iter().find(|(p, _)| p == path).map(|(_, b)| b.clone()).unwrap_or_default();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"t1\"\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&body);
            }
        });
    }

    #[test]
    fn end_to_end_against_local_server() {
        let mut exe = b"MZ".to_vec();
        exe.extend(std::iter::repeat_n(7u8, MIN_SIZE as usize));
        let hash: String = Sha256::digest(&exe).iter().map(|b| format!("{b:02x}")).collect();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let json = format!(
            r#"{{"tag_name":"v9.9.9","assets":[{{"name":"{ASSET}","browser_download_url":"{base}/exe","size":{},"digest":"sha256:{hash}"}},
            {{"name":"{ASSET}.sha256","browser_download_url":"{base}/sha","size":90}}]}}"#,
            exe.len()
        );
        serve(
            l,
            vec![
                ("/rel".into(), json.into_bytes()),
                ("/exe".into(), exe.clone()),
                ("/sha".into(), format!("{hash}  x\n").into_bytes()),
            ],
            5,
        );
        let net = Net::new(true);
        let mut etag = None;
        let rel = net.latest(&format!("{base}/rel"), &mut etag).expect("latest").expect("release");
        assert_eq!(etag.as_deref(), Some("\"t1\""));
        assert!(is_newer(&rel.version, &v(VERSION)));
        let d = tmp("e2e");
        let dest = d.join("x.exe.new");
        net.download(&rel, &dest, |_, _| {}).expect("download");
        assert_eq!(std::fs::read(&dest).unwrap(), exe);

        // wrong digest -> refused and file removed
        let mut bad = rel.clone();
        bad.digest = Some("0".repeat(64));
        bad.sha_url = None;
        let err = net.download(&bad, &dest, |_, _| {}).unwrap_err();
        assert!(err.contains("SHA-256"), "{err}");
        assert!(!dest.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn web_fallback_builds_release_from_redirect() {
        let r = release_from_location("https://github.com/Harleyzinn/fluxo-deck/releases/tag/v1.2.3").expect("release");
        assert_eq!(r.tag, "v1.2.3");
        assert_eq!(r.version, semver::Version::new(1, 2, 3));
        assert!(r.url.ends_with("/releases/download/v1.2.3/fluxo-deck-x86_64-pc-windows-msvc.exe"));
        assert!(r.sha_url.as_deref().is_some_and(|u| u.ends_with(".exe.sha256")));
        assert_eq!((r.size, r.digest), (0, None));
        assert!(host_ok(&r.url, false));
        // no release yet: GitHub redirects to /releases
        assert!(release_from_location("https://github.com/Harleyzinn/fluxo-deck/releases").is_err());
        assert!(release_from_location("https://github.com/x/y/releases/tag/nao-e-versao").is_err());
    }

    /// Hits the real GitHub (no API): `cargo test real_github -- --ignored`.
    #[test]
    #[ignore]
    fn real_github_web_fallback() {
        let net = Net::new(false);
        let rel = net.latest_web().expect("latest_web");
        assert!(rel.version >= semver::Version::new(0, 1, 0), "{rel:?}");
        let sha = parse_sha_file(&net.text(rel.sha_url.as_deref().expect("sha url")).expect("sha text")).expect("hash");
        assert_eq!(sha.len(), 64);
        let dest = std::env::temp_dir().join("fluxo-deck-web-fallback-test.exe");
        net.download(&rel, &dest, |_, _| {}).expect("download");
        assert!(std::fs::metadata(&dest).expect("meta").len() > MIN_SIZE);
        let _ = std::fs::remove_file(&dest);
    }
}
