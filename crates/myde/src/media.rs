//! PDFs and images in the notes (Spec 7.6): text of a PDF, private copies, the external viewer;
//! PBM/PGM/PPM/XBM pictures as block graphics in the notes panel and the picture window.

use crate::app::App;
use crate::docview::{DocView, NoteLock};
use myde_core::Document;
use myde_core::image::{self, Cells, Picture};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const PDF_LIMIT: Duration = Duration::from_secs(10);
/// Text of a PDF beyond what the editor opens is not shown.
const PDF_TEXT_MAX: u64 = myde_core::fileio::MAX_EDITABLE;
pub const PDF_RO: &str = "PDF – F4 öffnet das Original";
pub const IMAGE_RO: &str = "Bild – F4 öffnet das Original";
/// A picture note in a text format: F4 shows its source instead of a viewer.
pub const PICTURE_RO: &str = "Bild – F4 zeigt den Quelltext";

/// A picture whose file is text worth reading: XBM (C source) and plain PBM/PGM/PPM (P1–P3).
fn text_picture(rel: &str, bytes: &[u8]) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.ends_with(".xbm")
        || (image::is_picture(&lower) && [b"P1", b"P2", b"P3"].iter().any(|m| bytes.starts_with(*m)))
}

/// The name in the first `#include "name.xbm"` line of C source `text`, if it is a plain file
/// name (no folder).
fn xbm_include(text: &str) -> Option<&str> {
    let name = text.lines().find_map(|l| {
        let rest = l.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start();
        rest.strip_prefix('"')?.split('"').next().filter(|n| n.to_ascii_lowercase().ends_with(".xbm"))
    })?;
    (!name.contains('/')).then_some(name)
}

fn ext(rel: &str) -> String {
    rel.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

pub fn is_pdf(rel: &str) -> bool {
    ext(rel) == "pdf"
}

pub fn is_image(rel: &str) -> bool {
    matches!(ext(rel).as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg")
}

/// Pixel size from a PNG header (IHDR).
pub fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 24 || &data[..8] != b"\x89PNG\r\n\x1a\n" || &data[12..16] != b"IHDR" {
        return None;
    }
    let be = |r: std::ops::Range<usize>| u32::from_be_bytes(data[r].try_into().expect("4 bytes"));
    Some((be(16..20), be(20..24)))
}

/// Tab text of an image note; the picture itself is drawn below it in kitty.
pub fn image_info(name: &str, data: &[u8]) -> String {
    let kind = ext(name).to_uppercase();
    let size = match png_size(data) {
        Some((w, h)) => format!(" · {w}×{h} Pixel"),
        None => String::new(),
    };
    format!("Bild: {name}\n{kind} · {} KB{size}\nF4 öffnet das Bild im Betrachter.\n", data.len().div_ceil(1024))
}

/// pdftotext ends every page with a form feed: pages get a `── Seite N ──` line instead.
pub fn page_breaks(text: &str) -> String {
    let mut pages: Vec<&str> = text.split('\u{c}').collect();
    while pages.len() > 1 && pages.last().is_some_and(|p| p.trim().is_empty()) {
        pages.pop();
    }
    let mut out = String::new();
    for (k, page) in pages.iter().enumerate() {
        if k > 0 {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("── Seite {} ──\n", k + 1));
        }
        out.push_str(page);
    }
    out
}

static PRIVATE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Private folder for copies of embedded notes, made fresh once per run like `mkdtemp`: a new
/// name that nobody can have created before, mode 0700. A shared /tmp offers no other safety.
pub fn private_dir() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    if let Some(d) = PRIVATE.get() {
        return Ok(d.clone());
    }
    let base = std::env::temp_dir();
    for n in 0..100u32 {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let tag = myde_core::paths::fnv64(format!("{}-{nanos}-{n}", std::process::id()).as_bytes());
        let dir = base.join(format!("myde-{}-{tag:016x}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(PRIVATE.get_or_init(|| dir).clone()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("kein privater Temp-Ordner"))
}

/// Removes private folders (`myde-<pid>-<16 hex>`) of this user left in `base` by runs that ended
/// without cleaning up (killed, crashed).
pub fn sweep_stale(base: &Path) {
    use std::os::unix::fs::MetadataExt;
    let Ok(rd) = std::fs::read_dir(base) else { return };
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((pid, tag)) = name.strip_prefix("myde-").and_then(|r| r.split_once('-')) else { continue };
        let Ok(pid) = pid.parse::<i32>() else { continue };
        if pid <= 0 || tag.len() != 16 || !tag.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        // SAFETY: probing with signal 0 has no effect on the process.
        let alive =
            unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH);
        let ours = std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir() && m.uid() == uid);
        if !alive && ours {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Removes the private folder at the end of the run.
pub fn cleanup() {
    if let Some(d) = PRIVATE.get() {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// Writes `data` of the note `rel` into the private folder under its file name; notes of the same
/// name from different folders get their own subfolder. An old copy of the same note is replaced,
/// a symlink never followed.
pub fn private_copy(rel: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let rel = Path::new(rel);
    let name = rel.file_name().map_or_else(|| "notiz".into(), |n| n.to_string_lossy().into_owned());
    let mut dir = private_dir()?;
    if let Some(parent) = rel.parent().filter(|p| !p.as_os_str().is_empty()) {
        dir = dir.join(format!("{:016x}", myde_core::paths::fnv64(parent.as_os_str().as_bytes())));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !std::fs::symlink_metadata(&dir)?.is_dir() {
                    return Err(std::io::Error::other("kein normaler Ordner"));
                }
            }
            Err(e) => return Err(e),
        }
    }
    let path = dir.join(name);
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => std::fs::remove_file(&path)?,
        Ok(_) => return Err(std::io::Error::other("kein normaler Dateiname")),
        Err(_) => {}
    }
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    f.write_all(data)?;
    Ok(path)
}

/// `./name` for a name that starts with `-`, so programs never read it as an option.
fn arg(path: &Path) -> PathBuf {
    if path.to_string_lossy().starts_with('-') { Path::new(".").join(path) } else { path.to_path_buf() }
}

/// Starts the viewer on `file` in the background, in its own session (never touches myDE's
/// terminal); it is reaped by a thread when it ends.
pub fn open_in_viewer(cmd: &[String], file: &Path) -> Result<(), String> {
    let (exe, extra) = cmd.split_first().ok_or("kein Betrachter eingestellt ([notes] viewer)")?;
    let mut command = Command::new(exe);
    command.args(extra).arg(arg(file)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let spawned = command.spawn();
    match spawned {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && exe == "xdg-open" => {
            Err(format!("{exe} nicht gefunden (apt: xdg-utils)"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("{exe} nicht gefunden ([notes] viewer)")),
        Err(e) => Err(format!("{exe}: {e}")),
    }
}

/// Text of a PDF via `cmd file -`; gives up after `limit`.
pub fn pdf_text(cmd: &[String], file: &Path, limit: Duration) -> Result<String, String> {
    let (exe, extra) = cmd.split_first().ok_or("kein Programm für PDF-Text ([notes] pdf_text)")?;
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let out = private_dir().map_err(|e| e.to_string())?.join(format!("pdf-{n}.txt"));
    let _ = std::fs::remove_file(&out);
    let file_out = std::fs::OpenOptions::new().write(true).create_new(true).open(&out).map_err(|e| e.to_string())?;
    let mut command = Command::new(exe);
    command.args(extra).arg(arg(file)).arg("-").stdin(Stdio::null()).stdout(file_out).stderr(Stdio::null());
    // A crafted PDF unpacks to gigabytes of text: the extractor writes at most one byte more than
    // a tab may hold (SIGXFSZ ends it), instead of filling the temp folder and myDE's memory.
    // SAFETY: setrlimit is async-signal-safe and only reads the local behind the pointer.
    unsafe {
        command.pre_exec(|| {
            let max = PDF_TEXT_MAX + 1;
            libc::setrlimit(libc::RLIMIT_FSIZE, &libc::rlimit { rlim_cur: max, rlim_max: max });
            Ok(())
        });
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(format!("{exe} nicht gefunden")),
        Err(e) => return Err(format!("{exe}: {e}")),
    };
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&out);
                return Err(format!("{exe} antwortet nicht"));
            }
        }
    };
    let too_big = std::fs::metadata(&out).is_ok_and(|m| m.len() > PDF_TEXT_MAX);
    let text = std::fs::read(&out).map(|b| String::from_utf8_lossy(&b).into_owned());
    let _ = std::fs::remove_file(&out);
    if too_big {
        return Err(format!("Text der PDF über {} MB", PDF_TEXT_MAX / 1_000_000));
    }
    match text {
        Ok(t) if status.success() && t.replace('\u{c}', "").trim().is_empty() => {
            Err("die PDF enthält keinen Text (eingescannt?)".into())
        }
        Ok(t) if status.success() => Ok(page_breaks(&t)),
        Ok(_) => Err(format!("{exe} meldet einen Fehler: PDF beschädigt oder mit Passwort geschützt?")),
        Err(e) => Err(e.to_string()),
    }
}

/// What a picture was made from: the file's stamp, the version of an open tab, an embedded note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seen {
    File(Option<myde_core::fileio::Stamp>),
    Tab(u64),
    Note,
}

/// A decoded picture and its last fit into the room on screen.
struct Shown {
    path: PathBuf,
    seen: Seen,
    picture: Result<Picture, String>,
    fit: Option<((usize, usize), Option<Cells>)>,
}

impl Shown {
    /// The picture in `cols`×`rows` cells, computed again only when the room changes.
    fn cells(&mut self, cols: usize, rows: usize) -> Option<&Cells> {
        if self.fit.as_ref().is_none_or(|(room, _)| *room != (cols, rows)) {
            let c = self.picture.as_ref().ok().and_then(|p| image::cells(p, cols, rows));
            self.fit = Some(((cols, rows), c));
        }
        self.fit.as_ref().and_then(|(_, c)| c.as_ref())
    }
}

/// The picture window (`myDE.ImagePreview`) and the picture of the shown note.
#[derive(Default)]
pub struct Pictures {
    preview: Option<Preview>,
    note: Option<Shown>,
}

/// The picture window: drawn at the right of code and notes panel, the keys stay in the editor;
/// it follows the file (a program rewriting test.pbm) or the open tab's text (an XBM being typed).
struct Preview {
    shown: Shown,
    /// From the tab of the file (its unsaved text) instead of the disk.
    tab: bool,
    polled: Instant,
}

impl App {
    /// `myDE.ImagePreview`: the picture of the file selected in the project tree or of the active
    /// tab; the same file again closes the window.
    pub(crate) fn toggle_image_preview(&mut self) {
        if !self.config.media.preview {
            return self.set_status("Bildvorschau ist aus ([media] preview = false in config.toml)");
        }
        let path =
            if self.tree_focused() { self.tree_selected_path() } else { self.active_doc().map(|d| d.doc.path.clone()) };
        let Some(path) = path.filter(|p| !p.is_dir()) else {
            return self.set_error("Bildvorschau: erst eine Datei öffnen oder im Projektbaum wählen");
        };
        let source = path.clone();
        let path = self.xbm_include_of(path);
        if self.pictures.preview.as_ref().is_some_and(|p| p.shown.path == path) {
            self.pictures.preview = None;
            return self.set_status("Bildvorschau geschlossen");
        }
        // A tab's own text, unsaved edits included – but not a PDF/image tab's info text, not a
        // hex view's dump, and for netpbm only the text formats P1–P3 (P4–P6 are binary).
        let lower = path.to_string_lossy().to_ascii_lowercase();
        let netpbm = image::is_picture(&lower) && !lower.ends_with(".xbm");
        let tab = self.docs.iter().any(|d| {
            d.doc.path == path
                && d.note != Some(NoteLock::Derived)
                && d.hex.is_none()
                && (!netpbm || d.doc.rope().get_slice(..2).is_some_and(|m| m == "P1" || m == "P2" || m == "P3"))
        });
        let seen = self.picture_seen(&path, tab);
        let picture = self.picture_load(&path, seen);
        let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let follows = if tab { "folgt dem Text" } else { "folgt der Datei" };
        let from = match source.file_name().filter(|_| source != path) {
            Some(c) => format!("#include in {}, ", c.to_string_lossy()),
            None => String::new(),
        };
        self.set_status(format!("Bildvorschau: {name} ({from}{follows}) – Esc schließt"));
        let shown = Shown { path, seen, picture, fit: None };
        self.pictures.preview = Some(Preview { shown, tab, polled: Instant::now() });
    }

    /// The picture `path` stands for: a C/C++ file whose own text (the tab's, unsaved edits
    /// included) holds no XBM picture shows the file of its first `#include "name.xbm"`, if that
    /// names a file in the same folder that exists – also after links (a project from elsewhere
    /// could link to any file of the user); else `path` itself.
    fn xbm_include_of(&self, path: PathBuf) -> PathBuf {
        let lang = myde_core::lang::Lang::from_path(&path);
        if lang != myde_core::lang::Lang::C && lang.id != "cpp" {
            return path;
        }
        let tab = self.docs.iter().find(|d| d.doc.path == path && d.hex.is_none());
        if self.picture_load(&path, self.picture_seen(&path, tab.is_some())).is_ok() {
            return path;
        }
        let text = match tab {
            Some(dv) => dv.doc.contents(),
            None => myde_core::fileio::read_text(&path, self.config.media.limits().0).unwrap_or_default(),
        };
        let dir = path.parent().unwrap_or(Path::new(""));
        let inside = |p: &Path| match (p.canonicalize(), dir.canonicalize()) {
            (Ok(p), Ok(dir)) => p.parent() == Some(dir.as_path()),
            _ => false,
        };
        xbm_include(&text).map(|name| dir.join(name)).filter(|p| p.is_file() && inside(p)).unwrap_or(path)
    }

    /// The picture window is open (health: it belongs to the notes part).
    pub(crate) fn preview_shown(&self) -> bool {
        self.pictures.preview.is_some()
    }

    /// Esc with nothing else to do: the picture window closes.
    pub(crate) fn close_preview(&mut self) -> bool {
        self.pictures.preview.take().is_some()
    }

    /// Looks every `[media] refresh_ms` whether the picture's file or tab changed and decodes it again.
    pub(crate) fn tick_preview(&mut self, now: Instant) {
        if !self.config.media.preview {
            self.pictures.preview = None;
        }
        let every = self.config.media.limits().2;
        let Some(p) = self.pictures.preview.as_ref().filter(|p| now.saturating_duration_since(p.polled) >= every)
        else {
            return;
        };
        let (path, tab, old) = (p.shown.path.clone(), p.tab, p.shown.seen);
        let seen = self.picture_seen(&path, tab);
        let picture = (seen != old).then(|| self.picture_load(&path, seen));
        if let Some(p) = &mut self.pictures.preview {
            p.polled = now;
            if let Some(picture) = picture {
                p.shown = Shown { path, seen, picture, fit: None };
            }
        }
    }

    fn picture_seen(&self, path: &Path, tab: bool) -> Seen {
        // A tab switched to the hex view meanwhile: the file on disk (the tab shows its dump).
        if let Some(dv) = self.docs.iter().find(|d| tab && d.doc.path == path && d.hex.is_none()) {
            return Seen::Tab(dv.doc.version());
        }
        match myde_core::fileio::stamp(path) {
            Ok(s) => Seen::File(Some(s)),
            Err(_) if self.note_rel(path).is_some() => Seen::Note,
            Err(_) => Seen::File(None),
        }
    }

    /// The picture from where `seen` says, within `[media] max_mb` and `max_megapixels`.
    fn picture_load(&self, path: &Path, seen: Seen) -> Result<Picture, String> {
        let (max_bytes, max_pixels, _) = self.config.media.limits();
        let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let too_big =
            || format!("{name} ist zu groß für die Bildvorschau (über {} MB, [media] max_mb)", max_bytes >> 20);
        let data = match seen {
            Seen::Tab(_) => {
                let dv = self
                    .docs
                    .iter()
                    .find(|d| d.doc.path == path && d.hex.is_none())
                    .ok_or_else(|| format!("{name} ist nicht mehr offen"))?;
                if dv.doc.rope().len_bytes() as u64 > max_bytes {
                    return Err(too_big());
                }
                dv.doc.contents().into_bytes()
            }
            Seen::File(None) => return Err(format!("{name} gibt es (noch) nicht")),
            Seen::File(Some(s)) if s.len > max_bytes => return Err(too_big()),
            Seen::File(Some(_)) => {
                myde_core::fileio::read_bytes(path, max_bytes).map_err(|e| format!("{name}: {e}"))?
            }
            Seen::Note => {
                let data = self.note_rel(path).and_then(|rel| self.notes.notes.read(&rel));
                let data = data.ok_or_else(|| format!("{name} gibt es nicht mehr"))?;
                if data.len() as u64 > max_bytes {
                    return Err(too_big());
                }
                data
            }
        };
        image::decode(&data, max_pixels)
    }

    /// Block graphics of this frame: the shown picture note in the notes panel (`side`, its body)
    /// and the picture window at the right of `room` (code and notes panel).
    pub(crate) fn draw_pictures(&mut self, buf: &mut Buffer, side: Rect, room: Rect) {
        if !self.config.media.preview {
            return;
        }
        if side.width > 0 {
            self.draw_note_picture(buf, side);
        }
        self.draw_preview(buf, room);
    }

    fn draw_note_picture(&mut self, buf: &mut Buffer, body: Rect) {
        let Some(dv) = self.shown_in(true).and_then(|i| self.docs.get(i)) else { return };
        let path = dv.doc.path.clone();
        if dv.note != Some(NoteLock::Derived) || !image::is_picture(&path.to_string_lossy()) || body.height < 6 {
            return;
        }
        // A stat per frame: a note edited on disk is shown anew.
        let seen = self.picture_seen(&path, false);
        if self.pictures.note.as_ref().is_none_or(|s| s.path != path || s.seen != seen) {
            let picture = self.picture_load(&path, seen);
            self.pictures.note = Some(Shown { path, seen, picture, fit: None });
        }
        let Some(s) = &mut self.pictures.note else { return };
        // Below the three info lines; the fourth says how the picture is shown.
        let area = Rect::new(body.x + 1, body.y + 4, body.width.saturating_sub(2), body.height - 4);
        s.cells(usize::from(area.width), usize::from(area.height));
        let cells = s.fit.as_ref().and_then(|(_, c)| c.as_ref());
        let label = match (&s.picture, cells) {
            (Err(e), _) => e.clone(),
            (Ok(p), c) => [p.summary(), c.map(|c| c.zoom.label()).unwrap_or_default()]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(", "),
        };
        let style = ratatui::style::Style::default().fg(self.theme.gutter_fg).bg(self.theme.bg);
        buf.set_stringn(area.x, body.y + 3, label, usize::from(area.width), style);
        if let Some(c) = cells {
            myde_tui::picture::render_cells(buf, area, c, self.theme.bg);
        }
    }

    fn draw_preview(&mut self, buf: &mut Buffer, room: Rect) {
        let Some(p) = &mut self.pictures.preview else { return };
        if room.width < 12 || room.height < 5 {
            return;
        }
        let name = p.shown.path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        // At most the right half of the room (but 24 columns), the full height.
        let max_w = (room.width / 2).max(24).min(room.width);
        let mut lines = match &p.shown.picture {
            Ok(pic) => std::iter::once(pic.summary()).chain(pic.notes.iter().cloned()).collect(),
            Err(e) => vec![e.clone()],
        };
        // The scale needs the room, the room the lines: the label is a line of its own when it
        // does not fit beside the size.
        let fit = |lines: &[String]| -> Vec<String> {
            lines.iter().flat_map(|l| myde_tui::overlays::wrap(l, usize::from(max_w - 3))).map(String::from).collect()
        };
        let info = fit(&lines);
        let rows = room.height.saturating_sub(2).saturating_sub(u16::try_from(info.len() + 1).unwrap_or(u16::MAX));
        let cells = p.shown.cells(usize::from(max_w - 2), usize::from(rows));
        if let Some(z) = cells.map(|c| c.zoom.label()).filter(|z| !z.is_empty()) {
            lines[0] = format!("{}, {z}", lines[0]);
        }
        let info = fit(&lines);
        let title = format!("Bildvorschau {name} (Esc)");
        let text_w = info.iter().chain([&title]).map(|l| l.chars().count() + 2).max().unwrap_or(0);
        let w = cells.map_or(0, |c| c.cols).max(text_w).saturating_add(2).min(usize::from(max_w)) as u16;
        let h = (info.len() + cells.map_or(0, |c| c.rows) + 2).min(usize::from(room.height)) as u16;
        let r = Rect::new(room.right() - w, room.y, w, h);
        myde_tui::picture::render_picture(buf, r, &title, &info, cells, &self.theme);
        self.layout.preview = r;
    }

    /// Text prepared by release.sh for a PDF note, with page breaks.
    #[cfg(feature = "find-in-path")]
    pub(crate) fn prepared_pdf_text(&self, rel: &str) -> Option<String> {
        self.notes.notes.prepared_text(rel).map(|t| page_breaks(&t))
    }

    /// A PDF or image note opens as a read-only tab with text made from it. False for other notes.
    pub(crate) fn open_media_note(&mut self, rel: &str, name: &str, path: PathBuf, bytes: &[u8]) -> bool {
        // PBM/XBM notes are drawn as block graphics below the info lines (`draw_note_picture`).
        if is_image(rel) || (self.config.media.preview && image::is_picture(rel)) {
            let mut text = image_info(name, bytes);
            let mut reason = IMAGE_RO;
            if text_picture(rel, bytes) {
                text = text.replace("F4 öffnet das Bild im Betrachter.", "F4 zeigt den Quelltext.");
                reason = PICTURE_RO;
            }
            self.push_derived(path, &text, reason);
            return true;
        }
        if is_pdf(rel) {
            let text = self.pdf_text(rel, bytes);
            self.push_derived(path, &text, PDF_RO);
            return true;
        }
        false
    }

    /// F4 on a picture note in a text format (XBM, P1–P3): the tab shows the note's text instead,
    /// as any text note (read-only, F4 again edits it; the picture window can show it from there).
    /// False for other notes.
    pub(crate) fn picture_source(&mut self) -> bool {
        let Some(path) = self.active_doc().map(|d| d.doc.path.clone()) else { return false };
        let Some(rel) = self.note_rel(&path) else { return false };
        if !self.notes.notes.read(&rel).is_some_and(|b| text_picture(&rel, &b)) {
            return false;
        }
        // The derived tab gives way to the text one (the same path, so only one of them).
        self.close_active();
        self.open_note_as(&rel, false)
    }

    /// F4 on a PDF or image note: the file in the viewer; an embedded one via a private copy.
    pub(crate) fn open_original(&mut self, path: &Path) {
        let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let file = if path.is_file() {
            Ok(path.to_path_buf())
        } else {
            let note = self.note_rel(path).and_then(|rel| Some((self.notes.notes.read(&rel)?, rel)));
            note.ok_or_else(|| format!("{name} gibt es nicht mehr"))
                .and_then(|(d, rel)| private_copy(&rel, &d).map_err(|e| e.to_string()))
        };
        match file.and_then(|f| open_in_viewer(&self.config.notes.viewer, &f)) {
            Ok(()) => self.set_status(format!("Öffne {name} im Betrachter")),
            Err(e) => self.set_error(e),
        }
    }

    /// The screen was cleared (after a drawing error): kitty escapes that remove the picture; the
    /// next `graphics_update` places it again.
    pub fn screen_cleared(&mut self) -> Option<Vec<u8>> {
        self.image_shown.take().map(|_| myde_tui::graphics::kitty_delete())
    }

    /// kitty escapes when the picture to show changed (new, moved, gone); None when nothing changed.
    pub fn graphics_update(&mut self) -> Option<Vec<u8>> {
        if self.image_want == self.image_shown {
            return None;
        }
        let mut out = Vec::new();
        if self.image_shown.take().is_some() {
            out.extend(myde_tui::graphics::kitty_delete());
        }
        if let Some((path, area)) = self.image_want.clone() {
            let data = match self.note_rel(&path) {
                Some(rel) => self.notes.notes.read(&rel),
                None => std::fs::read(&path).ok(),
            };
            if let Some(size) = data.as_deref().and_then(png_size) {
                let (cols, rows) = myde_tui::graphics::fit_cells(size, (area.width, area.height));
                let data = data.unwrap_or_default();
                out.extend(myde_tui::graphics::kitty_place(1, &data, area.x, area.y, cols, rows));
            }
            self.image_shown = Some((path, area));
        }
        Some(out)
    }

    /// Where the notes panel's tab wants its picture: a PNG note, kitty, nothing over the editor.
    pub(crate) fn wanted_image(&self, body: Rect) -> Option<(PathBuf, Rect)> {
        let dv = self.docs.get(self.shown_in(true)?)?;
        let path = &dv.doc.path;
        let png = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
        if !self.graphics
            || !png
            || self.pictures.preview.is_some()
            || dv.note != Some(NoteLock::Derived)
            || !matches!(self.overlay, crate::overlay::Overlay::None)
        {
            return None;
        }
        // Below the three info lines and a blank one.
        (body.height > 6)
            .then(|| (path.clone(), Rect::new(body.x + 1, body.y + 4, body.width.saturating_sub(2), body.height - 5)))
    }

    /// Text of a PDF note: prepared by release.sh, else from `[notes] pdf_text`, else an explanation.
    pub(crate) fn pdf_text(&self, rel: &str, bytes: &[u8]) -> String {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        if let Some(t) = self.notes.notes.prepared_text(rel).filter(|t| !t.replace('\u{c}', "").trim().is_empty()) {
            return page_breaks(&t);
        }
        let path = self.notes.notes.path(rel);
        let file = if path.is_file() { Ok(path) } else { private_copy(rel, bytes) };
        let result = file.map_err(|e| e.to_string()).and_then(|f| pdf_text(&self.config.notes.pdf_text, &f, PDF_LIMIT));
        match result {
            Ok(t) => t,
            Err(e) => {
                // Installing it only helps where it is missing, not with a scan or a password.
                let hint = if e.ends_with("nicht gefunden") {
                    "Text aus PDFs braucht pdftotext (apt: poppler-utils) oder ein Archiv von scripts/release.sh.\n"
                } else {
                    ""
                };
                format!("Kein Text für {name} ({e}).\n\nF4 öffnet das Original im Betrachter.\n{hint}")
            }
        }
    }

    /// A read-only tab whose text is made from the note (PDF, image).
    pub(crate) fn push_derived(&mut self, path: PathBuf, text: &str, reason: &str) {
        let mut dv = DocView::new(Document::new(path, text));
        dv.doc.read_only = Some(reason.to_string());
        dv.note = Some(NoteLock::Derived);
        dv.side = true;
        self.docs.push(dv);
        self.activate(self.docs.len() - 1);
        self.set_status(reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_size_from_header() {
        let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        v.extend_from_slice(&800u32.to_be_bytes());
        v.extend_from_slice(&600u32.to_be_bytes());
        assert_eq!(png_size(&v), Some((800, 600)));
        assert_eq!(png_size(b"\xff\xd8\xff"), None);
        assert_eq!(png_size(&v[..20]), None);
    }

    #[test]
    fn page_lines_replace_form_feeds() {
        assert_eq!(page_breaks("a\n\u{c}b\n\u{c}"), "a\n── Seite 2 ──\nb\n");
        assert_eq!(page_breaks("ohne"), "ohne");
        assert_eq!(page_breaks("a\u{c}b"), "a\n── Seite 2 ──\nb");
    }

    #[test]
    fn slow_extractor_gives_up() {
        let cmd: Vec<String> = ["sh", "-c", "sleep 30; true"].map(String::from).to_vec();
        let t = Instant::now();
        let r = pdf_text(&cmd, Path::new("/x.pdf"), Duration::from_millis(200));
        assert_eq!(r, Err("sh antwortet nicht".into()));
        assert!(t.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn endless_text_from_a_pdf_is_cut_off() {
        let cmd: Vec<String> = ["sh", "-c", "head -c 50000000 /dev/zero | tr '\\0' a"].map(String::from).to_vec();
        let t = Instant::now();
        let r = pdf_text(&cmd, Path::new("/bombe.pdf"), Duration::from_secs(20));
        assert_eq!(r, Err("Text der PDF über 10 MB".into()));
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    }

    #[test]
    fn private_copies_are_private_and_never_follow_symlinks() {
        use std::os::unix::fs::PermissionsExt;
        let p = private_copy("../../x a.pdf", b"eins").unwrap();
        assert_eq!(p.file_name().unwrap(), "x a.pdf");
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(p.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        let p2 = private_copy("x a.pdf", b"zwei").unwrap();
        assert_eq!(std::fs::read(&p2).unwrap(), b"zwei");
        let target = std::env::temp_dir().join(format!("myde-victim-{}", std::process::id()));
        std::fs::write(&target, "bleibt").unwrap();
        let link = private_dir().unwrap().join("link.pdf");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(private_copy("link.pdf", b"boese").is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "bleibt");
    }

    #[test]
    fn folders_of_ended_runs_are_swept() {
        use std::os::unix::fs::MetadataExt;
        let base = std::env::temp_dir().join(format!("myde-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let mut child = Command::new("true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        let stale = base.join(format!("myde-{dead}-0123456789abcdef"));
        std::fs::create_dir(&stale).unwrap();
        std::fs::write(stale.join("a.pdf"), "x").unwrap();
        let live = base.join(format!("myde-{}-0123456789abcdef", std::process::id()));
        std::fs::create_dir(&live).unwrap();
        let other = base.join(format!("myde-{dead}-kein-hex"));
        std::fs::create_dir(&other).unwrap();
        assert_eq!(std::fs::metadata(&stale).unwrap().uid(), unsafe { libc::getuid() });
        sweep_stale(&base);
        assert!(!stale.exists(), "the run that made it has ended");
        assert!(live.exists(), "a running myDE keeps its folder");
        assert!(other.exists(), "only exact names are touched");
    }

    #[test]
    fn viewer_runs_in_its_own_session() {
        let out = std::env::temp_dir().join(format!("myde-viewer-{}", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let cmd: Vec<String> = ["sh", "-c", "cut -d' ' -f1,6 /proc/$$/stat > \"$1\"", "sh"].map(String::from).into();
        open_in_viewer(&cmd, &out).unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        let text = loop {
            match std::fs::read_to_string(&out) {
                Ok(t) if t.ends_with('\n') => break t,
                _ => assert!(std::time::Instant::now() < end, "viewer did not run"),
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let f: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(f[0], f[1], "session leader: no controlling terminal of myDE: {text}");
    }

    #[test]
    fn same_name_in_two_folders_gets_two_copies() {
        let a = private_copy("eins/skript.pdf", b"eins").unwrap();
        let b = private_copy("zwei/skript.pdf", b"zwei").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"eins", "a viewer showing the first keeps its file");
        assert_eq!(b.file_name().unwrap(), "skript.pdf");
        assert_eq!(private_copy("eins/skript.pdf", b"neu").unwrap(), a, "the same note reuses its copy");
    }

    #[test]
    fn private_dir_is_fresh_and_unguessable() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let planted = std::env::temp_dir().join(format!("myde-{}", std::process::id()));
        let _ = std::fs::create_dir(&planted);
        let d = private_dir().unwrap();
        assert_ne!(d, planted, "a folder someone could create beforehand is never used");
        assert_eq!(private_dir().unwrap(), d, "one folder per run");
        let m = std::fs::symlink_metadata(&d).unwrap();
        assert!(m.is_dir() && m.permissions().mode() & 0o777 == 0o700);
        // SAFETY: geteuid has no preconditions.
        assert_eq!(m.uid(), unsafe { libc::geteuid() });
    }
}
