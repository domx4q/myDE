//! Well-known directories and stable hashes.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub fn fnv64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

pub fn hash_path(p: &Path) -> String {
    format!("{:016x}", fnv64(p.as_os_str().as_bytes()))
}

// Falls back to the passwd entry when $HOME is unset; never to a shared directory like /tmp.
fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// Creates `dir` (and missing parents) readable only by the user: it holds source code.
pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::fs::PermissionsExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    // Also tighten a directory that already existed with looser permissions.
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// Writes a file readable only by the user.
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::fs::PermissionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(data)
}

fn xdg_dir(xdg_var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(xdg_var) {
        Some(p) if !p.is_empty() => PathBuf::from(p).join("myde"),
        _ => home().join(fallback).join("myde"),
    }
}

/// Folder of the running program, symlinks resolved (`~/.local/bin` for an installed myde).
pub fn exe_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.parent().map(Path::to_path_buf)
}

/// `dir` and its parent belong to this user (or root) and nobody else may write them; a sticky
/// parent like /tmp is fine, others cannot replace entries there. Folders beside the program
/// must pass this: planted settings choose the commands myDE runs.
fn only_mine(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    let safe = |p: &Path, sticky_ok: bool| {
        std::fs::metadata(p).is_ok_and(|m| {
            (m.uid() == me || m.uid() == 0) && (m.mode() & 0o022 == 0 || sticky_ok && m.mode() & 0o1000 != 0)
        })
    };
    safe(dir, false) && dir.parent().is_none_or(|p| safe(p, true))
}

/// `config/` beside the program: an unpacked release archive brings its own settings (Spec 7.4).
pub fn bundled_config(exe_dir: Option<&Path>) -> Option<PathBuf> {
    exe_dir.map(|d| d.join("config")).filter(|c| c.is_dir() && only_mine(c))
}

/// Creates `dir` if needed and proves that a file can be written there.
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".myde-probe-{}", std::process::id()));
    let ok = create_private_dir(dir).is_ok() && write_private(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

pub const NO_BACKUPS: &str = "Sicherungen nicht möglich: kein beschreibbarer Ordner";

/// Where journal, local history and trash live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateDir {
    /// The usual folder (`~/.local/state/myde` or an override).
    Home(PathBuf),
    /// `state/` beside the program, because the usual folder is not writable.
    Beside(PathBuf),
    /// Nothing writable; the usual folder is reported.
    Unwritable(PathBuf),
}

impl StateDir {
    pub fn path(&self) -> &Path {
        match self {
            StateDir::Home(p) | StateDir::Beside(p) | StateDir::Unwritable(p) => p,
        }
    }
}

pub fn pick_state_dir(home: PathBuf, beside: Option<PathBuf>) -> StateDir {
    if writable(&home) {
        return StateDir::Home(home);
    }
    match beside {
        Some(b) if b.parent().is_some_and(only_mine) && writable(&b) => StateDir::Beside(b),
        _ => StateDir::Unwritable(home),
    }
}

pub fn state_choice() -> StateDir {
    let home = std::env::var_os("MYDE_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| xdg_dir("XDG_STATE_HOME", ".local/state"));
    pick_state_dir(home, exe_dir().map(|d| d.join("state")))
}

pub fn state_dir() -> PathBuf {
    state_choice().path().to_path_buf()
}

/// `MYDE_CONFIG_DIR`, else `config/` beside the program, else `~/.config/myde`.
pub fn config_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("MYDE_CONFIG_DIR") {
        return PathBuf::from(p);
    }
    bundled_config(exe_dir().as_deref()).unwrap_or_else(|| xdg_dir("XDG_CONFIG_HOME", ".config"))
}

const MARKERS: [&str; 4] = [".git", "CMakeLists.txt", "Makefile", "compile_commands.json"];

pub fn project_root(start: &Path) -> PathBuf {
    let start = std::path::absolute(start).unwrap_or_else(|_| start.to_path_buf());
    let dir = if start.is_dir() { start.clone() } else { start.parent().map_or(start.clone(), Path::to_path_buf) };
    dir.ancestors().find(|a| MARKERS.iter().any(|m| a.join(m).exists())).map_or(dir.clone(), Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv_is_stable() {
        assert_eq!(fnv64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash_path(Path::new("/a/b.c")).len(), 16);
    }

    #[test]
    fn project_root_finds_marker() {
        let d = std::env::temp_dir().join(format!("myde-root-{}", std::process::id()));
        std::fs::create_dir_all(d.join("src/deep")).unwrap();
        std::fs::write(d.join("Makefile"), "").unwrap();
        assert_eq!(project_root(&d.join("src/deep/x.c")), d);
        let lone = std::env::temp_dir().join(format!("myde-lone-{}", std::process::id()));
        std::fs::create_dir_all(&lone).unwrap();
        assert_eq!(project_root(&lone.join("x.c")), lone);
    }

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-paths-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn bundled_config_only_when_the_folder_exists() {
        let d = tmp("bundled");
        assert_eq!(bundled_config(Some(&d)), None);
        std::fs::create_dir(d.join("config")).unwrap();
        assert_eq!(bundled_config(Some(&d)), Some(d.join("config")));
        assert_eq!(bundled_config(None), None);
    }

    #[test]
    fn state_dir_falls_back_beside_the_program() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("state");
        let locked = d.join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        let home = locked.join("myde");
        assert_eq!(pick_state_dir(d.join("ok"), Some(d.join("beside"))), StateDir::Home(d.join("ok")));
        assert_eq!(pick_state_dir(home.clone(), Some(d.join("beside"))), StateDir::Beside(d.join("beside")));
        assert_eq!(pick_state_dir(home.clone(), Some(locked.join("state"))), StateDir::Unwritable(home.clone()));
        assert_eq!(pick_state_dir(home.clone(), None).path(), home.as_path());
        assert!(!d.join("ok").read_dir().unwrap().any(|_| true), "the probe file is removed");
    }

    #[test]
    fn bundled_folders_others_can_write_are_ignored() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("shared");
        std::fs::create_dir(d.join("config")).unwrap();
        std::fs::set_permissions(d.join("config"), std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(bundled_config(Some(&d)), None, "a planted config could run any command");
        std::fs::set_permissions(d.join("config"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(bundled_config(Some(&d)), None, "others could swap the folder");
        let locked = tmp("shared-locked");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        let home = locked.join("myde");
        assert_eq!(pick_state_dir(home.clone(), Some(d.join("state"))), StateDir::Unwritable(home));
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(bundled_config(Some(&d)), Some(d.join("config")));
    }
}
