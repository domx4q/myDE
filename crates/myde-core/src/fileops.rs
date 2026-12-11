//! File operations of the project tree: never overwrite, symlinks stay links, a private trash.

use std::io;
use std::path::{Component, Path, PathBuf};

pub const TRASH_MAX: u64 = 50 * 1024 * 1024;
const EXDEV: i32 = 18;

/// `text` relative to the project root → absolute path. Rejects empty, absolute and `..` paths.
pub fn resolve(root: &Path, text: &str) -> Result<PathBuf, String> {
    let t = text.trim();
    if t.trim_end_matches('/').is_empty() {
        return Err("Name fehlt".into());
    }
    let mut out = root.to_path_buf();
    for c in Path::new(t).components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir => {}
            Component::ParentDir => return Err("„..“ ist hier nicht erlaubt".into()),
            Component::RootDir | Component::Prefix(_) => return Err("Pfad relativ zur Projektwurzel angeben".into()),
        }
    }
    if out == root {
        return Err("Name fehlt".into());
    }
    Ok(out)
}

fn exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Creates a file, or a folder when `text` ends with `/`; missing folders on the way are created.
pub fn create(root: &Path, text: &str) -> Result<PathBuf, String> {
    let path = resolve(root, text)?;
    let shown = path.strip_prefix(root).unwrap_or(&path).display().to_string();
    if exists(&path) {
        return Err(format!("{shown} existiert schon"));
    }
    let res = (|| {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        if text.trim().ends_with('/') {
            std::fs::create_dir(&path)
        } else {
            std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map(|_| ())
        }
    })();
    res.map(|()| path).map_err(|e| format!("{shown}: {e}"))
}

fn check_target(from: &Path, to: &Path) -> io::Result<()> {
    if exists(to) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} existiert schon", to.display())));
    }
    if to.starts_with(from) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Ziel liegt im Ordner selbst"));
    }
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
        // Also through symlinks: a folder copied into itself would copy its own output forever.
        // The last component of `from` stays unresolved, a link is moved or copied as a link.
        let real_from = from.parent().and_then(|d| std::fs::canonicalize(d).ok()).zip(from.file_name());
        if let (Some((d, name)), Ok(real_to)) = (real_from, std::fs::canonicalize(p)) {
            if real_to.starts_with(d.join(name)) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "Ziel liegt im Ordner selbst"));
            }
        }
    }
    Ok(())
}

fn copy_rec(from: &Path, to: &Path) -> io::Result<()> {
    let ft = from.symlink_metadata()?.file_type();
    if ft.is_symlink() {
        std::os::unix::fs::symlink(std::fs::read_link(from)?, to)
    } else if ft.is_dir() {
        std::fs::create_dir(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_rec(&e.path(), &to.join(e.file_name()))?;
        }
        // After the content (a read-only folder could not be filled): a private folder stays private.
        std::fs::set_permissions(to, from.symlink_metadata()?.permissions())
    } else if ft.is_file() {
        std::fs::copy(from, to).map(|_| ())
    } else {
        // Pipes, sockets and devices: opening a pipe would block until someone writes to it.
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} ist keine normale Datei (Pipe/Gerät) und kann nicht kopiert werden", from.display()),
        ))
    }
}

/// `copy_rec` to a `to` that did not exist: on an error (unreadable file, full disk) the part
/// already copied is removed again, so no half copy stays behind (in the trash it would count
/// against the size limit and push out entries an undo step needs).
fn copy_new(from: &Path, to: &Path) -> io::Result<()> {
    copy_rec(from, to).inspect_err(|_| remove_partial(to))
}

/// Removes what `copy_rec` made at `p`; its read-only folders are made writable first.
fn remove_partial(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(m) = p.symlink_metadata() else { return };
    if m.is_dir() {
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                remove_partial(&e.path());
            }
        }
        let _ = std::fs::remove_dir(p);
    } else {
        let _ = std::fs::remove_file(p);
    }
}

/// Copies a file, folder or symlink; never overwrites.
pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
    check_target(from, to)?;
    copy_new(from, to)
}

/// Moves (rename; across file systems copy, then delete); never overwrites.
pub fn move_to(from: &Path, to: &Path) -> io::Result<()> {
    check_target(from, to)?;
    match std::fs::rename(from, to) {
        Err(e) if e.raw_os_error() == Some(EXDEV) => {
            // Copy then delete: a source that cannot go completely would stay half deleted next to
            // a full copy (in the trash: one no undo step knows). Check before copying.
            if !removable(from, true) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("{} kann nicht vollständig entfernt werden (schreibgeschützt)", from.display()),
                ));
            }
            copy_new(from, to)?;
            if from.symlink_metadata()?.is_dir() { std::fs::remove_dir_all(from) } else { std::fs::remove_file(from) }
        }
        r => r,
    }
}

/// Whether `path` and everything below it can be deleted: every folder that loses an entry
/// must be writable (and readable, to find the entries).
fn removable(path: &Path, top: bool) -> bool {
    let may = |p: &Path, mode| {
        std::ffi::CString::new(p.as_os_str().as_encoded_bytes())
            .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), mode) } == 0)
    };
    if top
        && !may(path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")), libc::W_OK | libc::X_OK)
    {
        return false;
    }
    let Ok(m) = path.symlink_metadata() else { return false };
    !m.is_dir()
        || (may(path, libc::R_OK | libc::W_OK | libc::X_OK)
            && std::fs::read_dir(path).is_ok_and(|rd| rd.flatten().all(|e| removable(&e.path(), false))))
}

/// Bytes below `path` (symlinks not followed).
pub fn size(path: &Path) -> u64 {
    let Ok(m) = path.symlink_metadata() else { return 0 };
    if !m.is_dir() {
        return m.len();
    }
    std::fs::read_dir(path).map_or(0, |rd| rd.flatten().map(|e| size(&e.path())).sum())
}

/// Tab in a path field: completes the last segment to the folder names that start with it.
pub fn complete_dir(root: &Path, text: &str) -> String {
    let (dir, prefix) = text.rsplit_once('/').map_or(("", text), |(d, p)| (d, p));
    let base = if dir.is_empty() { Ok(root.to_path_buf()) } else { resolve(root, dir) };
    let Ok(base) = base else { return text.to_string() };
    let Ok(rd) = std::fs::read_dir(base) else { return text.to_string() };
    let names: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(prefix))
        .collect();
    let head = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    match names.as_slice() {
        [] => text.to_string(),
        [one] => format!("{head}{one}/"),
        many => {
            let first: Vec<char> = many[0].chars().collect();
            let len = (0..first.len()).take_while(|&i| many.iter().all(|n| n.chars().nth(i) == Some(first[i]))).count();
            format!("{head}{}", first[..len].iter().collect::<String>())
        }
    }
}

/// `list.c` → `list_2.c`; names without extension (or dot files) get `_2` at the end.
pub fn second_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}_2.{ext}"),
        _ => format!("{name}_2"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    pub original: PathBuf,
    pub stored: PathBuf,
}

pub struct Trash {
    dir: PathBuf,
    max: u64,
}

impl Trash {
    pub fn new(dir: PathBuf, max: u64) -> Self {
        Self { dir, max }
    }

    pub fn fits(&self, p: &Path) -> bool {
        size(p) <= self.max
    }

    /// Moves `p` into the trash (`<dir>/<time>-<name>/<name>`), then drops the oldest entries above the
    /// limit, except those in `keep` (stored paths an undo step still needs).
    pub fn put(&self, p: &Path, now_ms: u64, keep: &[PathBuf]) -> io::Result<Trashed> {
        crate::paths::create_private_dir(&self.dir)?;
        let name = p.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        // The entry's own name only shows what it holds: cut, so that the time in front never
        // makes it longer than a name may be (255 bytes).
        let mut shown = name.to_string_lossy().into_owned();
        while shown.len() > 200 {
            shown.pop();
        }
        let mut entry = self.dir.join(format!("{now_ms:013}-{shown}"));
        let mut n = 1;
        while exists(&entry) {
            n += 1;
            entry = self.dir.join(format!("{now_ms:013}-{n}-{shown}"));
        }
        std::fs::create_dir(&entry)?;
        let stored = entry.join(name);
        if let Err(e) = move_to(p, &stored) {
            let _ = std::fs::remove_dir(&entry);
            return Err(e);
        }
        self.prune(&entry, keep);
        Ok(Trashed { original: p.to_path_buf(), stored })
    }

    /// Moves an entry back; fails when its place is taken again.
    pub fn restore(&self, t: &Trashed) -> io::Result<()> {
        move_to(&t.stored, &t.original)?;
        if let Some(e) = t.stored.parent() {
            let _ = std::fs::remove_dir(e);
        }
        Ok(())
    }

    fn prune(&self, new: &Path, keep: &[PathBuf]) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        let mut entries: Vec<(PathBuf, u64)> = rd.flatten().map(|e| (e.path(), size(&e.path()))).collect();
        entries.sort();
        let mut total: u64 = entries.iter().map(|e| e.1).sum();
        for (p, s) in entries {
            if total <= self.max {
                break;
            }
            if p != new && !keep.iter().any(|k| k.starts_with(&p)) {
                let _ = std::fs::remove_dir_all(&p);
                total -= s;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-fileops-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn resolve_rejects_escapes() {
        let r = Path::new("/p");
        assert_eq!(resolve(r, "src/a.c").unwrap(), PathBuf::from("/p/src/a.c"));
        assert_eq!(resolve(r, "./b/").unwrap(), PathBuf::from("/p/b"));
        assert!(resolve(r, "").is_err());
        assert!(resolve(r, "/etc/passwd").is_err());
        assert!(resolve(r, "src/../../x").is_err());
    }

    #[test]
    fn create_files_folders_and_parents_without_overwriting() {
        let d = tmp("create");
        let f = create(&d, "lib/deep/util.c").unwrap();
        assert!(f.is_file() && f == d.join("lib/deep/util.c"));
        assert!(create(&d, "out/").unwrap().is_dir());
        fs::write(&f, "keep").unwrap();
        assert!(create(&d, "lib/deep/util.c").unwrap_err().contains("existiert schon"));
        assert_eq!(fs::read_to_string(&f).unwrap(), "keep");
    }

    #[test]
    fn create_with_umlauts_and_spaces() {
        let d = tmp("umlaut");
        assert!(create(&d, "Übung 1/a b.c").unwrap().is_file());
    }

    #[test]
    fn copy_and_move_keep_links_and_never_overwrite() {
        let d = tmp("copy");
        fs::create_dir_all(d.join("src")).unwrap();
        fs::write(d.join("src/a.c"), "A").unwrap();
        std::os::unix::fs::symlink("a.c", d.join("src/link")).unwrap();
        copy(&d.join("src"), &d.join("bak/src")).unwrap();
        assert_eq!(fs::read_to_string(d.join("bak/src/a.c")).unwrap(), "A");
        assert!(fs::symlink_metadata(d.join("bak/src/link")).unwrap().file_type().is_symlink());
        assert_eq!(copy(&d.join("src"), &d.join("bak/src")).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert!(copy(&d.join("src"), &d.join("src/inner")).is_err(), "into itself");
        move_to(&d.join("src/a.c"), &d.join("b.c")).unwrap();
        assert!(!d.join("src/a.c").exists() && d.join("b.c").is_file());
        fs::write(d.join("c.c"), "C").unwrap();
        assert!(move_to(&d.join("c.c"), &d.join("b.c")).is_err());
        assert_eq!(fs::read_to_string(d.join("b.c")).unwrap(), "A");
    }

    #[test]
    fn trash_roundtrip_and_limit() {
        let d = tmp("trash");
        let t = Trash::new(d.join("trash"), 10);
        fs::write(d.join("a.c"), "12345").unwrap();
        let x = t.put(&d.join("a.c"), 1, &[]).unwrap();
        assert!(!d.join("a.c").exists() && x.stored.is_file());
        t.restore(&x).unwrap();
        assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), "12345");
        let a = t.put(&d.join("a.c"), 2, &[]).unwrap();
        fs::write(d.join("b.c"), "123456789").unwrap();
        let b = t.put(&d.join("b.c"), 3, &[]).unwrap();
        assert!(!a.stored.exists(), "oldest dropped above the limit");
        assert!(b.stored.exists());
        fs::write(d.join("b.c"), "new").unwrap();
        assert!(t.restore(&b).is_err(), "never overwrites");
        assert!(!t.fits(&{
            fs::write(d.join("big"), "x".repeat(11)).unwrap();
            d.join("big")
        }));
    }

    #[test]
    fn completion_and_second_names() {
        let d = tmp("complete");
        fs::create_dir_all(d.join("src/util")).unwrap();
        fs::create_dir_all(d.join("scripts")).unwrap();
        assert_eq!(complete_dir(&d, "sr"), "src/");
        assert_eq!(complete_dir(&d, "s"), "s");
        assert_eq!(complete_dir(&d, "src/u"), "src/util/");
        assert_eq!(complete_dir(&d, "../"), "../");
        assert_eq!(second_name("list.c"), "list_2.c");
        assert_eq!(second_name("Makefile"), "Makefile_2");
        assert_eq!(second_name(".gitignore"), ".gitignore_2");
    }

    #[test]
    fn trash_keeps_entries_that_undo_still_needs() {
        let d = tmp("trash-keep");
        let t = Trash::new(d.join("trash"), 10);
        fs::write(d.join("a.c"), "12345").unwrap();
        let a = t.put(&d.join("a.c"), 1, &[]).unwrap();
        fs::write(d.join("b.c"), "123456789").unwrap();
        t.put(&d.join("b.c"), 2, std::slice::from_ref(&a.stored)).unwrap();
        assert!(a.stored.exists(), "still on the undo stack");
        t.restore(&a).unwrap();
    }

    #[test]
    fn copy_into_itself_through_a_symlink_is_refused() {
        // Without the check the copy recursed into its own output until the path got too long.
        let d = tmp("selfcopy");
        fs::create_dir_all(d.join("src")).unwrap();
        fs::write(d.join("src/a.c"), "A").unwrap();
        std::os::unix::fs::symlink("src", d.join("alias")).unwrap();
        assert!(copy(&d.join("src"), &d.join("alias/inner")).is_err());
        assert!(!d.join("src/inner").exists());
        assert!(move_to(&d.join("src"), &d.join("alias/inner")).is_err());
        assert_eq!(fs::read_to_string(d.join("src/a.c")).unwrap(), "A");
        // A link itself may go into the folder it points to: it is copied as a link.
        copy(&d.join("alias"), &d.join("src/alias")).unwrap();
        assert!(fs::symlink_metadata(d.join("src/alias")).unwrap().file_type().is_symlink());
    }

    #[test]
    fn copied_folders_keep_their_permissions() {
        // Also what a move across file systems (e.g. into the trash) does.
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("dirperm");
        fs::create_dir_all(d.join("private/sub")).unwrap();
        fs::set_permissions(d.join("private"), fs::Permissions::from_mode(0o700)).unwrap();
        copy(&d.join("private"), &d.join("copy")).unwrap();
        assert_eq!(fs::metadata(d.join("copy")).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn special_files_are_refused_instead_of_blocking() {
        let d = tmp("fifo");
        fs::create_dir_all(d.join("src")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(d.join("src/pipe")).status().unwrap().success());
        let e = copy(&d.join("src"), &d.join("bak")).unwrap_err();
        assert!(e.to_string().contains("Pipe"), "{e}");
        assert!(copy(&d.join("src/pipe"), &d.join("p2")).is_err());
    }

    #[test]
    fn a_move_across_file_systems_that_cannot_remove_the_source_leaves_it_whole() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let d = tmp("exdev");
        let shm = Path::new("/dev/shm");
        if unsafe { libc::geteuid() } == 0
            || !shm.is_dir()
            || shm.metadata().unwrap().dev() == d.metadata().unwrap().dev()
        {
            return; // needs a second file system and no root rights
        }
        let src = d.join("proj");
        fs::create_dir_all(src.join("ro")).unwrap();
        fs::write(src.join("a.c"), "a").unwrap();
        fs::write(src.join("ro/b.c"), "b").unwrap();
        fs::set_permissions(src.join("ro"), fs::Permissions::from_mode(0o555)).unwrap();
        let to = shm.join(format!("myde-exdev-{}-{}", std::process::id(), d.file_name().unwrap().to_string_lossy()));
        for k in 0..20 {
            fs::write(src.join(format!("f{k}.c")), "x").unwrap();
        }
        let r = move_to(&src, &to);
        let copied = to.exists();
        fs::set_permissions(src.join("ro"), fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(&to);
        assert!(r.is_err(), "ro/b.c cannot be removed");
        assert!(!copied, "no second copy outside the undo history");
        let left = fs::read_dir(&src).unwrap().count();
        assert_eq!(left, 22, "the source stays whole when it cannot go completely");
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-qa-fileops-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn root() -> bool {
        unsafe { libc::geteuid() == 0 }
    }

    #[test]
    fn failed_copy_leaves_no_half_copy() {
        if root() {
            return; // root reads mode 000 files
        }
        let d = tmp("halfcopy");
        fs::create_dir_all(d.join("src")).unwrap();
        fs::write(d.join("src/a.c"), "a").unwrap();
        fs::write(d.join("src/b.c"), "b").unwrap();
        fs::set_permissions(d.join("src/b.c"), fs::Permissions::from_mode(0o000)).unwrap();
        assert!(copy(&d.join("src"), &d.join("dst")).is_err());
        fs::set_permissions(d.join("src/b.c"), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(d.join("dst").symlink_metadata().is_err(), "a partial copy must not stay behind");
        assert_eq!(fs::read_to_string(d.join("src/a.c")).unwrap(), "a", "the source is untouched");
    }

    #[test]
    fn failed_move_across_file_systems_keeps_source_and_leaves_no_copy() {
        let shm = Path::new("/dev/shm");
        if root() || !shm.is_dir() {
            return;
        }
        let d = tmp("exdev");
        let other = shm.join(format!("myde-qa-exdev-{}", std::process::id()));
        let _ = fs::remove_dir_all(&other);
        fs::create_dir_all(&other).unwrap();
        fs::create_dir_all(d.join("src")).unwrap();
        fs::write(d.join("src/a.c"), "a").unwrap();
        fs::write(d.join("src/b.c"), "b").unwrap();
        fs::set_permissions(d.join("src/b.c"), fs::Permissions::from_mode(0o000)).unwrap();
        let r = move_to(&d.join("src"), &other.join("dst"));
        fs::set_permissions(d.join("src/b.c"), fs::Permissions::from_mode(0o644)).unwrap();
        let left = other.join("dst").symlink_metadata().is_ok();
        let _ = fs::remove_dir_all(&other);
        assert!(r.is_err());
        assert!(!left, "a partial copy must not stay behind");
        assert_eq!(fs::read_to_string(d.join("src/b.c")).unwrap(), "b");
    }

    #[test]
    fn trash_put_that_fails_leaves_no_entry() {
        if root() {
            return;
        }
        let d = tmp("trashfail");
        let shm = Path::new("/dev/shm");
        if !shm.is_dir() {
            return;
        }
        let tdir = shm.join(format!("myde-qa-trash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tdir);
        let trash = Trash::new(tdir.clone(), TRASH_MAX);
        fs::create_dir_all(d.join("p")).unwrap();
        fs::write(d.join("p/x.c"), "x").unwrap();
        fs::set_permissions(d.join("p/x.c"), fs::Permissions::from_mode(0o000)).unwrap();
        let r = trash.put(&d.join("p"), 1, &[]);
        fs::set_permissions(d.join("p/x.c"), fs::Permissions::from_mode(0o644)).unwrap();
        let entries = fs::read_dir(&tdir).map(|rd| rd.count()).unwrap_or(0);
        let _ = fs::remove_dir_all(&tdir);
        assert!(r.is_err());
        assert_eq!(entries, 0, "no half entry in the trash");
        assert_eq!(fs::read_to_string(d.join("p/x.c")).unwrap(), "x");
    }

    #[test]
    fn a_file_with_the_longest_allowed_name_goes_to_the_trash_and_back() {
        let d = tmp("trash-longname");
        let p = d.join(format!("{}.c", "ü".repeat(126)));
        fs::write(&p, "x").unwrap();
        let trash = Trash::new(d.join("trash"), TRASH_MAX);
        let t = trash.put(&p, 1, &[]).unwrap();
        assert!(!p.exists());
        trash.restore(&t).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "x");
    }

    #[test]
    fn a_failed_copy_leaves_no_half_copy_behind() {
        // A pipe deep in the folder stops the copy after other entries were copied: the partial
        // target would block the next try with "existiert schon" and show up in the tree.
        let d = tmp("fifo");
        fs::create_dir_all(d.join("src/a")).unwrap();
        fs::write(d.join("src/a/x.c"), "x").unwrap();
        fs::create_dir_all(d.join("src/z")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(d.join("src/z/pipe")).status().unwrap().success());
        assert!(copy(&d.join("src"), &d.join("bak/src")).is_err());
        assert!(!d.join("bak/src").exists(), "half copy left behind");
        assert!(d.join("src/a/x.c").is_file(), "the source stays");
        let _ = fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod qa7_mut_data_tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    fn tmp_in(base: &Path, name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = base.join(format!("myde-qa7-fileops-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_trash_takes_up_to_fifty_megabytes() {
        let d = tmp_in(&std::env::temp_dir(), "limit");
        let t = Trash::new(d.join("trash"), TRASH_MAX);
        let f = d.join("big.bin");
        fs::File::create(&f).unwrap().set_len(50 << 20).unwrap(); // sparse
        assert!(t.fits(&f));
        fs::File::options().write(true).open(&f).unwrap().set_len((50 << 20) + 1).unwrap();
        assert!(!t.fits(&f));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn files_of_one_name_trashed_in_the_same_millisecond_all_come_back() {
        let d = tmp_in(&std::env::temp_dir(), "same-ms");
        let t = Trash::new(d.join("trash"), TRASH_MAX);
        let mut stored = Vec::new();
        for text in ["1", "2", "3"] {
            fs::write(d.join("a.c"), text).unwrap();
            stored.push(t.put(&d.join("a.c"), 7, &[]).unwrap());
        }
        for (s, text) in stored.iter().zip(["1", "2", "3"]).rev() {
            t.restore(s).unwrap();
            assert_eq!(fs::read_to_string(d.join("a.c")).unwrap(), text);
            fs::remove_file(d.join("a.c")).unwrap();
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_full_trash_drops_only_as_many_old_entries_as_needed() {
        let d = tmp_in(&std::env::temp_dir(), "prune");
        let t = Trash::new(d.join("trash"), 10);
        let mut stored = Vec::new();
        for (i, name) in ["a.c", "b.c", "c.c"].iter().enumerate() {
            fs::write(d.join(name), "12345").unwrap();
            stored.push(t.put(&d.join(name), i as u64, &[]).unwrap());
        }
        assert!(!stored[0].stored.exists(), "15 bytes above the limit of 10: the oldest goes");
        assert!(stored[1].stored.exists() && stored[2].stored.exists());
        // 2 + 2 + 4 bytes, limit 5: dropping one is not enough, the two oldest go.
        let t = Trash::new(d.join("trash2"), 5);
        let mut stored = Vec::new();
        for (i, (name, text)) in [("a.c", "12"), ("b.c", "12"), ("c.c", "1234")].iter().enumerate() {
            fs::write(d.join(name), text).unwrap();
            stored.push(t.put(&d.join(name), i as u64, &[]).unwrap());
        }
        assert!(!stored[0].stored.exists() && !stored[1].stored.exists());
        assert!(stored[2].stored.exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn moving_to_another_file_system_copies_then_deletes() {
        // /dev/shm is a tmpfs; skipped where it is missing or on the same file system.
        let (a, b) = (std::env::temp_dir(), Path::new("/dev/shm"));
        let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
        if dev(b).is_none() || dev(&a) == dev(b) {
            return;
        }
        let (src, dst) = (tmp_in(&a, "exdev-src"), tmp_in(b, "exdev-dst"));
        fs::write(src.join("a.c"), "A").unwrap();
        fs::create_dir_all(src.join("dir/sub")).unwrap();
        fs::write(src.join("dir/sub/b.c"), "B").unwrap();
        move_to(&src.join("a.c"), &dst.join("a.c")).unwrap();
        move_to(&src.join("dir"), &dst.join("dir")).unwrap();
        assert_eq!(fs::read_to_string(dst.join("a.c")).unwrap(), "A");
        assert_eq!(fs::read_to_string(dst.join("dir/sub/b.c")).unwrap(), "B");
        assert!(!src.join("a.c").exists() && !src.join("dir").exists());
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn a_source_that_cannot_go_completely_is_not_moved_to_another_file_system() {
        // Copy then delete would leave it half deleted next to a full copy: refused before copying.
        use std::os::unix::fs::PermissionsExt;
        let (a, b) = (std::env::temp_dir(), Path::new("/dev/shm"));
        let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
        if dev(b).is_none() || dev(&a) == dev(b) || unsafe { libc::geteuid() } == 0 {
            return; // root may delete anything
        }
        let (src, dst) = (tmp_in(&a, "exdev-ro-src"), tmp_in(b, "exdev-ro-dst"));
        fs::create_dir_all(src.join("dir/locked")).unwrap();
        fs::write(src.join("dir/locked/b.c"), "B").unwrap();
        fs::set_permissions(src.join("dir/locked"), fs::Permissions::from_mode(0o555)).unwrap();
        let r = move_to(&src.join("dir"), &dst.join("dir"));
        // A file in a write-protected folder: the folder cannot lose it.
        let file = move_to(&src.join("dir/locked/b.c"), &dst.join("b.c"));
        fs::set_permissions(src.join("dir/locked"), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(r.is_err() && file.is_err());
        assert!(!dst.join("dir").exists() && !dst.join("b.c").exists(), "nothing copied");
        assert_eq!(fs::read_to_string(src.join("dir/locked/b.c")).unwrap(), "B");
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }
}
