//! Loading with format detection and crash-safe saving.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const MAX_EDITABLE: u64 = 10 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn apply(&self, text: &str) -> String {
        match self {
            LineEnding::Lf => text.to_string(),
            LineEnding::CrLf => text.replace('\n', "\r\n"),
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::CrLf => "CRLF",
        }
    }
}

/// How the file's bytes map to text. Not UTF-8 is read as Latin-1 (ISO-8859-1): every byte is one
/// char, so saving writes exactly the bytes that were read (old Windows files with umlauts).
/// A byte order mark (Windows Notepad) is no text: in the buffer, what is typed at the top of the
/// file would land before it, and gcc stops at the stray bytes behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Latin1,
}

/// The byte order mark Windows programs write at the start of UTF-8 files.
pub const BOM: char = '\u{feff}';

impl Encoding {
    /// The bytes to write; None when the text has a char Latin-1 cannot hold.
    pub fn encode(&self, text: &str) -> Option<Vec<u8>> {
        match self {
            Encoding::Utf8 => Some(text.as_bytes().to_vec()),
            Encoding::Utf8Bom => Some(format!("{BOM}{text}").into_bytes()),
            Encoding::Latin1 => text.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect(),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 BOM",
            Encoding::Latin1 => "ISO-8859-1",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub mtime: SystemTime,
    pub len: u64,
}

impl Stamp {
    fn of(meta: &fs::Metadata) -> Self {
        Self { mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), len: meta.len() }
    }
}

#[derive(Clone, Debug)]
pub struct Loaded {
    pub text: String,
    pub line_ending: LineEnding,
    pub encoding: Encoding,
    /// Both CRLF and LF lines: saving writes all with `line_ending`.
    pub mixed_endings: bool,
    pub read_only: Option<String>,
    pub stamp: Option<Stamp>,
    /// A NUL byte in the first 8 KiB (shown lossy and read-only), or a raw netpbm image: opens
    /// in the hex view unless that is switched off.
    pub binary: bool,
}

pub fn stamp(path: &Path) -> io::Result<Stamp> {
    Ok(Stamp::of(&fs::metadata(path)?))
}

pub fn load(path: &Path) -> io::Result<Loaded> {
    load_limited(path, MAX_EDITABLE)
}

fn load_limited(path: &Path, max: u64) -> io::Result<Loaded> {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(Loaded {
                text: String::new(),
                line_ending: LineEnding::Lf,
                encoding: Encoding::Utf8,
                mixed_endings: false,
                read_only: None,
                stamp: None,
                binary: false,
            });
        }
        Err(e) => return Err(e),
    };
    if meta.is_dir() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "ist ein Verzeichnis"));
    }
    // Opening a FIFO would block until a writer appears; devices are no text either.
    if !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "keine normale Datei (Pipe oder Gerät)"));
    }
    let mut read_only = None;
    let mut bytes = Vec::new();
    // Decide by what was read: the size in `meta` may be stale (growing file) or 0 (procfs).
    // A silently cut, editable buffer would truncate the file on the next save.
    File::open(path)?.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max || meta.len() > max {
        bytes.truncate(max as usize);
        read_only = Some("Datei größer als 10 MB (gekürzt angezeigt)".to_string());
    }
    // A raw PBM/PGM/PPM may hold no NUL, but CR/LF in its pixel data would change on a save: a
    // binary too. Set before the write protection, which a `chmod +w` lifts while running.
    let binary = bytes[..bytes.len().min(8192)].contains(&0)
        || crate::hexdump::raw_netpbm(&bytes, meta.len().max(bytes.len() as u64));
    if binary {
        read_only.get_or_insert_with(|| "Binärdatei".to_string());
    }
    let mut encoding = Encoding::Utf8;
    let text = match String::from_utf8(bytes) {
        Ok(s) => match s.strip_prefix(BOM) {
            Some(rest) => {
                encoding = Encoding::Utf8Bom;
                rest.to_string()
            }
            None => s,
        },
        // A binary file stays read-only and is shown lossy.
        Err(e) if read_only.is_some() => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        Err(e) => {
            encoding = Encoding::Latin1;
            e.as_bytes().iter().map(|&b| char::from(b)).collect()
        }
    };
    if write_protected(path) {
        read_only.get_or_insert_with(|| PROTECTED.to_string());
    }
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count() - crlf;
    let line_ending = if crlf > lf { LineEnding::CrLf } else { LineEnding::Lf };
    let text = if crlf > 0 { text.replace("\r\n", "\n") } else { text };
    let mixed_endings = crlf > 0 && lf > 0;
    Ok(Loaded { text, line_ending, encoding, mixed_endings, read_only, stamp: Some(Stamp::of(&meta)), binary })
}

/// The error of a path without a file, also when a file took the place of its folder.
pub fn is_missing(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// `fs::read_to_string` for a file looked up by its name (settings, project files) of at most
/// `max` bytes: a FIFO in its place would block opening forever, a device would never end.
pub fn read_text(path: &Path, max: u64) -> io::Result<String> {
    String::from_utf8(read_bytes(path, max)?)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "kein gültiges UTF-8"))
}

/// `fs::read` for a file looked up by its name, like [`read_text`].
pub fn read_bytes(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let f = fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
    let meta = f.metadata()?;
    if meta.is_dir() {
        return Err(io::Error::from_raw_os_error(libc::EISDIR));
    }
    if !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "keine normale Datei (Pipe oder Gerät)"));
    }
    let mut bytes = Vec::new();
    f.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("Datei zu groß (über {} KB)", max / 1024)));
    }
    Ok(bytes)
}

/// The first `max` bytes of a regular file (the hex view), its size and stamp; never blocks on
/// a FIFO put in its place.
pub fn read_prefix(path: &Path, max: u64) -> io::Result<(Vec<u8>, u64, Stamp)> {
    let f = fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "keine normale Datei (Pipe oder Gerät)"));
    }
    let mut bytes = Vec::new();
    f.take(max).read_to_end(&mut bytes)?;
    Ok((bytes, meta.len(), Stamp::of(&meta)))
}

/// `Loaded::read_only` of a file that may become writable again (`chmod +w`).
pub const PROTECTED: &str = "Datei ist schreibgeschützt";

/// No write bit at all (that counts for root too), or not writable for this user.
pub fn write_protected(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) || !writable(path)
}

/// Whether this user may write the file: the mode bits alone say nothing about the owner
/// (e.g. /usr/include/stdio.h is 644 but belongs to root).
fn writable(path: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else { return false };
    // SAFETY: `c` is a NUL-terminated string that outlives the call; access only reads it.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

/// Writes via temp file + fsync + rename. Falls back to in-place write only
/// when the directory forbids creating the temp file but the file itself is writable.
pub fn save_atomic(path: &Path, data: &[u8]) -> io::Result<Stamp> {
    let target: PathBuf = match fs::canonicalize(path) {
        Ok(t) => t,
        // Dangling or looping link: following it could create a file wherever the link's
        // owner points it (cf. fs.protected_symlinks), replacing it would break the link.
        Err(_) if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) => {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Symlink ohne gültiges Ziel"));
        }
        Err(_) => path.to_path_buf(),
    };
    let dir = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = target.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "kein Dateiname"))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(".myde-tmp");
    // A name near the limit of 255 bytes would make the temp name too long to create.
    if tmp_name.len() > 255 {
        use std::os::unix::ffi::OsStrExt;
        tmp_name = format!(".{:016x}.myde-tmp", crate::paths::fnv64(name.as_bytes())).into();
    }
    let tmp = dir.join(tmp_name);
    let meta = fs::metadata(&target).ok();
    // Write-protected since it was opened (chmod 444, another owner, read-only mount): the
    // rename below would replace it anyway, as the folder allows it. The text stays in the
    // buffer and the journal.
    if meta.is_some() && !writable(&target) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, PROTECTED));
    }
    // A new file in a folder that does not exist yet (myde neu/aufgabe.c): made like `mkdir -p`.
    if meta.is_none() {
        fs::create_dir_all(dir)?;
    }
    let perms = meta.as_ref().map(|m| m.permissions());
    let mode = perms.as_ref().map_or(0o666, |p| p.mode() & 0o777);
    let write_tmp = || -> io::Result<()> {
        // Never follow a stale or planted temp entry: remove it, then create exclusively
        // (O_EXCL) with the target's mode so the content is never more readable than the file.
        match fs::remove_file(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&tmp)?;
        f.write_all(data)?;
        if let Some(m) = &meta {
            // The new inode belongs to us: give it the old owner and group, or at least the
            // group (allowed for members), so a shared file stays writable for the others.
            // Before set_permissions: chown clears setuid/setgid.
            if std::os::unix::fs::fchown(&f, Some(m.uid()), Some(m.gid())).is_err() {
                let _ = std::os::unix::fs::fchown(&f, None, Some(m.gid()));
            }
        }
        if let Some(p) = &perms {
            f.set_permissions(p.clone())?;
        }
        f.sync_all()?;
        fs::rename(&tmp, &target)?;
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    };
    match write_tmp() {
        Ok(()) => {}
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            let writable = perms.as_ref().is_some_and(|p| !p.readonly());
            if e.kind() == io::ErrorKind::PermissionDenied && writable {
                // Reserve the room first: a full disk then fails before anything is overwritten,
                // not with a cut file. fallocate, not posix_fallocate: glibc's fallback for file
                // systems without it writes zeros into the file. Without support: go on as before.
                let mut f = fs::OpenOptions::new().write(true).open(&target)?;
                let old_len = f.metadata()?.len();
                let len = libc::off_t::try_from(data.len()).unwrap_or(libc::off_t::MAX);
                loop {
                    // SAFETY: `f` is an open file descriptor for the whole call; mode 0 only allocates.
                    if unsafe { libc::fallocate(f.as_raw_fd(), 0, 0, len) } == 0 {
                        break;
                    }
                    let e = io::Error::last_os_error();
                    match e.raw_os_error() {
                        Some(libc::EINTR) => continue,
                        // No support for reserving (FUSE, old kernels, seccomp sandboxes): as before.
                        Some(libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS) => break,
                        _ => return Err(e),
                    }
                }
                let written = f.write_all(data).and_then(|()| f.set_len(data.len() as u64)).and_then(|()| f.sync_all());
                if let Err(e) = written {
                    // A longer text was reserved beyond the old end: cut those zero bytes off again
                    // (the text itself is safe in buffer and journal).
                    if data.len() as u64 > old_len {
                        let _ = f.set_len(old_len);
                    }
                    return Err(e);
                }
            } else {
                return Err(e);
            }
        }
    }
    stamp(&target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-io-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn crlf_roundtrip() {
        let d = tmp("crlf");
        let p = d.join("a.c");
        fs::write(&p, "a\r\nb\r\n").unwrap();
        let l = load(&p).unwrap();
        assert_eq!(l.text, "a\nb\n");
        assert_eq!(l.line_ending, LineEnding::CrLf);
        save_atomic(&p, l.line_ending.apply(&l.text).as_bytes()).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "a\r\nb\r\n");
    }

    #[test]
    fn missing_file_is_empty_new() {
        let l = load(&tmp("missing").join("neu.c")).unwrap();
        assert_eq!(l.text, "");
        assert!(l.stamp.is_none());
        assert!(l.read_only.is_none());
    }

    #[test]
    fn file_owned_by_someone_else_is_read_only() {
        // 644 and owned by root: the mode has a write bit, but not for us.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let l = load(Path::new("/etc/passwd")).unwrap();
        assert!(l.read_only.is_some());
    }

    #[test]
    fn fifo_is_refused_without_blocking() {
        let p = tmp("fifo").join("pipe");
        let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(load(&p).is_err());
    }

    #[test]
    fn content_beyond_stated_size_makes_read_only() {
        // procfs reports size 0 for files with content, like a file growing during load.
        // /proc/self/comm is writable by its owner, so only the size check can flag it.
        let l = load_limited(Path::new("/proc/self/comm"), 4).unwrap();
        assert_eq!(l.text.len(), 4);
        assert!(l.read_only.is_some(), "a cut buffer must never be editable");
        let small = tmp("limit").join("a.c");
        fs::write(&small, "x".repeat(64)).unwrap();
        assert!(load_limited(&small, 64).unwrap().read_only.is_none());
    }

    #[test]
    fn prefix_of_a_file_stops_at_the_cap_and_knows_the_size() {
        let d = tmp("prefix");
        let f = d.join("b");
        fs::write(&f, [7u8; 100]).unwrap();
        let (bytes, size, stamp) = read_prefix(&f, 40).unwrap();
        assert_eq!((bytes.len(), size), (40, 100));
        assert_eq!(Some(stamp), self::stamp(&f).ok());
        assert_eq!(read_prefix(&f, 1000).unwrap().0.len(), 100);
        assert!(read_prefix(&d, 10).is_err(), "a folder");
        assert!(read_prefix(&d.join("missing"), 10).is_err());
    }

    #[test]
    fn binary_is_read_only() {
        let d = tmp("bin");
        fs::write(d.join("b"), [0u8, 1, 2]).unwrap();
        let l = load(&d.join("b")).unwrap();
        assert!(l.read_only.is_some() && l.binary);
        // Larger than the editable limit: still known as binary, not only as cut.
        fs::write(d.join("big"), [0u8; 100]).unwrap();
        assert!(load_limited(&d.join("big"), 50).unwrap().binary);
        fs::write(d.join("t"), "text").unwrap();
        assert!(!load(&d.join("t")).unwrap().binary);
        // A P4 image without a NUL: binary and read-only too (a save would rewrite CR/LF in it),
        // also when it is write-protected (that reason is lifted by `chmod +w`, this one never).
        fs::write(d.join("p.pbm"), b"P4\n8 1\n\xa5").unwrap();
        let l = load(&d.join("p.pbm")).unwrap();
        assert!(l.binary && l.read_only.as_deref() == Some("Binärdatei"), "{:?}", l.read_only);
        let mut perm = fs::metadata(d.join("p.pbm")).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(d.join("p.pbm"), perm).unwrap();
        assert_eq!(load(&d.join("p.pbm")).unwrap().read_only.as_deref(), Some("Binärdatei"));
    }

    #[test]
    fn latin1_file_is_editable_and_saved_byte_for_byte() {
        // "// Schlüssel\n" from an old Windows editor, plus a byte without a Latin-1 letter.
        let d = tmp("latin1");
        let bytes = b"// Schl\xfcssel \x80\r\n".to_vec();
        fs::write(d.join("u.c"), &bytes).unwrap();
        let l = load(&d.join("u.c")).unwrap();
        assert!(l.read_only.is_none());
        assert_eq!(l.encoding, Encoding::Latin1);
        assert_eq!(l.text, "// Schlüssel \u{80}\n");
        assert_eq!(l.encoding.encode(&l.line_ending.apply(&l.text)).unwrap(), bytes);
        assert_eq!(Encoding::Latin1.encode("€"), None, "not in Latin-1");
        assert_eq!(Encoding::Utf8.encode("€").unwrap(), "€".as_bytes());
    }

    #[test]
    fn atomic_save_keeps_permissions_and_no_temp() {
        let d = tmp("perm");
        let p = d.join("run.sh");
        fs::write(&p, "old").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        let st = save_atomic(&p, b"new content").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "new content");
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(st.len, 11);
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
    }

    #[test]
    fn save_failure_keeps_original() {
        let d = tmp("ro");
        let p = d.join("a.c");
        fs::write(&p, "original").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
        let r = save_atomic(&p, b"zerstoert");
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(r.is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "original");
    }

    #[test]
    fn planted_temp_symlink_is_not_followed() {
        let d = tmp("plant");
        let victim = d.join("victim");
        fs::write(&victim, "secret").unwrap();
        fs::write(d.join("a.c"), "old").unwrap();
        std::os::unix::fs::symlink(&victim, d.join(".a.c.myde-tmp")).unwrap();
        save_atomic(&d.join("a.c"), b"new").unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "secret");
        assert!(!fs::symlink_metadata(d.join("a.c")).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "new");
    }

    #[test]
    fn private_file_stays_private() {
        let d = tmp("private");
        let p = d.join("key.c");
        fs::write(&p, "x").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        save_atomic(&p, b"y").unwrap();
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn save_keeps_the_group_of_a_shared_file() {
        let d = tmp("group");
        let p = d.join("shared.c");
        fs::write(&p, "x").unwrap();
        let own = fs::metadata(&p).unwrap().gid();
        let ids = std::process::Command::new("id").arg("-G").output().unwrap().stdout;
        let other = String::from_utf8_lossy(&ids).split_whitespace().filter_map(|g| g.parse().ok()).find(|g| *g != own);
        let Some(group) = other else { return }; // no second group to test with
        std::os::unix::fs::chown(&p, None, Some(group)).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o664)).unwrap();
        save_atomic(&p, b"y").unwrap();
        assert_eq!(fs::metadata(&p).unwrap().gid(), group, "group members must keep write access");
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o664);
    }

    #[test]
    fn save_refuses_dangling_and_looping_symlinks() {
        let d = tmp("dangling");
        fs::create_dir_all(d.join("shared")).unwrap();
        std::os::unix::fs::symlink("shared/new.c", d.join("link.c")).unwrap();
        assert!(save_atomic(&d.join("link.c"), b"y").is_err());
        assert!(fs::symlink_metadata(d.join("link.c")).unwrap().file_type().is_symlink());
        assert!(!d.join("shared/new.c").exists(), "a dangling link must not create its target");
        std::os::unix::fs::symlink("loop2.c", d.join("loop1.c")).unwrap();
        std::os::unix::fs::symlink("loop1.c", d.join("loop2.c")).unwrap();
        assert!(save_atomic(&d.join("loop1.c"), b"y").is_err());
        assert!(fs::symlink_metadata(d.join("loop1.c")).unwrap().file_type().is_symlink());
    }

    #[test]
    fn save_follows_symlink() {
        let d = tmp("link");
        fs::write(d.join("real.c"), "x").unwrap();
        std::os::unix::fs::symlink(d.join("real.c"), d.join("link.c")).unwrap();
        save_atomic(&d.join("link.c"), b"y").unwrap();
        assert!(fs::symlink_metadata(d.join("link.c")).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(d.join("real.c")).unwrap(), "y");
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-qa-io-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_file_with_the_longest_allowed_name_can_be_saved() {
        // 255 bytes is the limit of a name; ".<name>.myde-tmp" would exceed it.
        let d = tmp("longname");
        let p = d.join(format!("{}.c", "a".repeat(253)));
        fs::write(&p, "old").unwrap();
        save_atomic(&p, b"new").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "new");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "no temp file left");
    }

    #[test]
    fn in_place_save_in_a_read_only_folder_shrinks_and_grows() {
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let d = tmp("inplace");
        let p = d.join("a.c");
        fs::write(&p, "0123456789").unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
        let short = save_atomic(&p, b"abc");
        let short_text = fs::read_to_string(&p).unwrap();
        let long = save_atomic(&p, b"abcdefghijklmnop");
        let long_text = fs::read_to_string(&p).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(short.unwrap().len, 3);
        assert_eq!(short_text, "abc");
        assert_eq!(long.unwrap().len, 16);
        assert_eq!(long_text, "abcdefghijklmnop");
    }

    #[test]
    fn load_edge_cases_never_panic_and_round_trip() {
        let d = tmp("edges");
        let cases: &[&[u8]] = &[
            b"",
            b"\n",
            b"\r\n",
            b"\r",
            b"a\r\r\nb",
            b"no newline at end",
            b"\xef\xbb\xbfint x;\r\n",
            "emoji 😀 e\u{301}\t\n".as_bytes(),
            b"\xc3",
            b"x\xff\r\ny\n",
        ];
        for (i, &bytes) in cases.iter().enumerate() {
            let p = d.join(format!("{i}.c"));
            fs::write(&p, bytes).unwrap();
            let l = load(&p).unwrap();
            if !l.mixed_endings {
                let out = l.encoding.encode(&l.line_ending.apply(&l.text)).unwrap();
                assert_eq!(out, bytes, "case {i}");
            }
        }
    }

    #[test]
    fn a_file_write_protected_after_opening_is_not_replaced() {
        if unsafe { libc::geteuid() } == 0 {
            return; // root may write anything
        }
        let d = tmp("protected");
        let p = d.join("a.c");
        fs::write(&p, "alt").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
        let e = save_atomic(&p, b"neu").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_to_string(&p).unwrap(), "alt");
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o444);
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        save_atomic(&p, b"neu").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "neu");
    }

    #[test]
    fn a_new_file_in_missing_folders_creates_them() {
        let d = tmp("mkdir");
        let p = d.join("neu/tief/aufgabe.c");
        save_atomic(&p, b"int main(void) {}\n").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "int main(void) {}\n");
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;

    #[test]
    fn read_text_refuses_what_is_no_regular_file_without_blocking() {
        let d = std::env::temp_dir().join(format!("myde-qa7-io-read-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let fifo = d.join("config.toml");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        // Opened without O_NONBLOCK this would wait for a writer forever.
        assert_eq!(read_text(&fifo, 100).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(read_text(Path::new("/dev/zero"), 100).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(read_text(&d, 100).unwrap_err().raw_os_error(), Some(libc::EISDIR));
        assert_eq!(read_text(&d.join("fehlt"), 100).unwrap_err().kind(), io::ErrorKind::NotFound);
        fs::write(d.join("a.toml"), "a = 1\n").unwrap();
        assert_eq!(read_text(&d.join("a.toml"), 6).unwrap(), "a = 1\n");
        assert_eq!(read_text(&d.join("a.toml"), 5).unwrap_err().kind(), io::ErrorKind::InvalidData, "never cut");
        fs::write(d.join("l.toml"), b"a = \"\xfc\"\n").unwrap();
        assert_eq!(read_text(&d.join("l.toml"), 100).unwrap_err().kind(), io::ErrorKind::InvalidData);
        let _ = fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod qa7_mut_data_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-qa7-io-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn files_up_to_ten_megabytes_are_editable_and_larger_ones_are_cut_read_only() {
        // The manual promises 10 MB: a generated test input of a few MB must stay editable.
        let d = tmp("ten-mb");
        let limit = 10 * 1024 * 1024;
        let p = d.join("big.txt");
        fs::write(&p, "x".repeat(limit)).unwrap();
        let l = load(&p).unwrap();
        assert!(l.read_only.is_none(), "{:?}", l.read_only);
        assert_eq!(l.text.len(), limit);
        fs::write(&p, "x".repeat(limit + 1)).unwrap();
        let l = load(&p).unwrap();
        assert!(l.read_only.is_some(), "a cut buffer must never be editable");
        assert_eq!(l.text.len(), limit);
    }

    #[test]
    fn a_path_that_cannot_be_examined_is_an_error_not_an_empty_new_file() {
        // An empty "new" buffer for an existing but unreachable file would be saved over it.
        let d = tmp("loop");
        std::os::unix::fs::symlink("b.c", d.join("a.c")).unwrap();
        std::os::unix::fs::symlink("a.c", d.join("b.c")).unwrap();
        assert!(load(&d.join("a.c")).is_err());
    }

    #[test]
    fn a_cut_utf8_file_is_shown_as_utf8_not_as_latin1() {
        // Cutting at the size limit can split a multi-byte char: the rest is still UTF-8 text.
        let d = tmp("cut-utf8");
        let p = d.join("log.txt");
        fs::write(&p, "äöü".repeat(4)).unwrap();
        let l = load_limited(&p, 7).unwrap();
        assert!(l.read_only.is_some());
        assert_eq!(l.encoding, Encoding::Utf8);
        assert!(l.text.starts_with("äöü"), "{:?}", l.text);
    }

    #[test]
    fn only_a_file_with_both_line_endings_is_mixed() {
        // `mixed_endings` makes the status bar warn that saving unifies the line endings.
        let d = tmp("mixed");
        for (bytes, mixed, ending) in [
            (&b"a\r\nb\n"[..], true, LineEnding::Lf),
            (b"a\r\nb\r\nc\n", true, LineEnding::CrLf),
            (b"a\r\nb\r\n", false, LineEnding::CrLf),
            (b"a\nb\n", false, LineEnding::Lf),
            (b"ab", false, LineEnding::Lf),
        ] {
            let p = d.join("m.c");
            fs::write(&p, bytes).unwrap();
            let l = load(&p).unwrap();
            assert_eq!(l.mixed_endings, mixed, "{bytes:?}");
            assert_eq!(l.line_ending, ending, "{bytes:?}");
        }
    }

    #[test]
    fn missing_means_no_file_there_not_any_error() {
        let d = tmp("missing");
        fs::write(d.join("f"), "x").unwrap();
        let e = |p: &Path| fs::metadata(p).unwrap_err();
        assert!(is_missing(&e(&d.join("gone.c"))));
        assert!(is_missing(&e(&d.join("f/inner.c"))), "a file took the place of the folder");
        std::os::unix::fs::symlink("l2", d.join("l1")).unwrap();
        std::os::unix::fs::symlink("l1", d.join("l2")).unwrap();
        assert!(!is_missing(&e(&d.join("l1"))), "a link loop is there, only unreadable");
    }

    #[test]
    fn only_a_permission_problem_falls_back_to_writing_in_place() {
        // Writing in place truncates the file first: after any other failure (full disk, a stray
        // entry in the way) it could leave a cut file. The original must stay as it was.
        let d = tmp("no-fallback");
        let p = d.join("a.c");
        fs::write(&p, "original").unwrap();
        fs::create_dir_all(d.join(".a.c.myde-tmp/inside")).unwrap();
        assert!(save_atomic(&p, b"neu").is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "original");
    }

    #[test]
    fn status_bar_labels() {
        assert_eq!(LineEnding::Lf.label(), "LF");
        assert_eq!(LineEnding::CrLf.label(), "CRLF");
        assert_eq!(Encoding::Utf8.label(), "UTF-8");
        assert_eq!(Encoding::Utf8Bom.label(), "UTF-8 BOM");
        assert_eq!(Encoding::Latin1.label(), "ISO-8859-1");
    }
}
