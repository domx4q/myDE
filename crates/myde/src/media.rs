//! PDFs and images in the notes (Spec 7.6): text of a PDF, private copies, the external viewer.

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const PDF_LIMIT: Duration = Duration::from_secs(10);
pub const PDF_RO: &str = "PDF – F4 öffnet das Original";
pub const IMAGE_RO: &str = "Bild – F4 öffnet das Original";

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

/// Removes the private folder at the end of the run.
pub fn cleanup() {
    if let Some(d) = PRIVATE.get() {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// Writes `data` as `name` into the private folder; an old copy is replaced, a symlink never followed.
pub fn private_copy(name: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    let name = Path::new(name).file_name().map_or_else(|| "notiz".into(), |n| n.to_string_lossy().into_owned());
    let path = private_dir()?.join(name);
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => std::fs::remove_file(&path)?,
        Ok(_) => return Err(std::io::Error::other("kein normaler Dateiname")),
        Err(_) => {}
    }
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    f.write_all(data)?;
    Ok(path)
}

/// `./name` for a name that starts with `-`, so programs never read it as an option.
fn arg(path: &Path) -> PathBuf {
    if path.to_string_lossy().starts_with('-') { Path::new(".").join(path) } else { path.to_path_buf() }
}

/// Starts the viewer on `file` in the background; it is reaped by a thread when it ends.
pub fn open_in_viewer(cmd: &[String], file: &Path) -> Result<(), String> {
    let (exe, extra) = cmd.split_first().ok_or("kein Betrachter eingestellt ([notes] viewer)")?;
    let spawned = Command::new(exe)
        .args(extra)
        .arg(arg(file))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    match spawned {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("{exe} nicht gefunden (apt: xdg-utils)")),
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
    let mut child = match Command::new(exe)
        .args(extra)
        .arg(arg(file))
        .arg("-")
        .stdin(Stdio::null())
        .stdout(file_out)
        .stderr(Stdio::null())
        .spawn()
    {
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
    let text = std::fs::read(&out).map(|b| String::from_utf8_lossy(&b).into_owned());
    let _ = std::fs::remove_file(&out);
    match text {
        Ok(t) if status.success() && t.replace('\u{c}', "").trim().is_empty() => {
            Err("die PDF enthält keinen Text (eingescannt?)".into())
        }
        Ok(t) if status.success() => Ok(page_breaks(&t)),
        Ok(_) => Err(format!("{exe} meldet einen Fehler")),
        Err(e) => Err(e.to_string()),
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
