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
// Deprecated until Rust 1.86, which fixed the Windows behaviour behind that.
#[allow(deprecated)]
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

/// A folder from the environment; set but empty counts as not set.
fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// The XDG specification ignores relative paths: they would put a folder into every project.
fn xdg_dir(xdg_var: &str, fallback: &str) -> PathBuf {
    env_dir(xdg_var).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(fallback)).join("myde")
}

/// Folder of the running program, symlinks resolved (`~/.local/bin` for an installed myde).
pub fn exe_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.parent().map(Path::to_path_buf)
}

/// Owned by this user or root, and nobody else may write it (a sticky folder like /tmp is
/// fine where `sticky_ok`: others cannot rename or replace entries there).
fn safe_meta(m: &std::fs::Metadata, sticky_ok: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    (m.uid() == me || m.uid() == 0) && (m.mode() & 0o022 == 0 || sticky_ok && m.mode() & 0o1000 != 0)
}

/// `dir` is a real folder (no symlink) that only this user can change, and no folder above it
/// lets others swap it. Folders beside the program must pass this: planted settings choose the
/// commands myDE runs.
fn safe_chain(dir: &Path) -> bool {
    let Ok(dir) = std::path::absolute(dir) else { return false };
    std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && safe_meta(&m, false))
        && dir.ancestors().skip(1).all(|a| std::fs::metadata(a).is_ok_and(|m| safe_meta(&m, true)))
}

/// `config/` beside the program: an unpacked release archive brings its own settings (Spec 7.4).
pub fn bundled_config(exe_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = exe_dir?.join("config");
    let files_safe = |d: &Path| {
        std::fs::read_dir(d).is_ok_and(|rd| {
            rd.flatten().all(|e| e.path().symlink_metadata().is_ok_and(|m| !m.is_symlink() && safe_meta(&m, false)))
        })
    };
    (safe_chain(&dir) && files_safe(&dir)).then_some(dir)
}

/// `config/` beside the program that exists but fails the checks of [`bundled_config`].
pub fn ignored_bundled_config(exe_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = exe_dir?.join("config");
    (dir.symlink_metadata().is_ok() && bundled_config(exe_dir).is_none()).then_some(dir)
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
        Some(b)
            if b.parent().is_some_and(safe_chain)
                && (b.symlink_metadata().is_err() || safe_chain(&b))
                && writable(&b) =>
        {
            StateDir::Beside(b)
        }
        _ => StateDir::Unwritable(home),
    }
}

pub fn state_choice() -> StateDir {
    let home = env_dir("MYDE_STATE_DIR").unwrap_or_else(|| xdg_dir("XDG_STATE_HOME", ".local/state"));
    pick_state_dir(home, exe_dir().map(|d| d.join("state")))
}

pub fn state_dir() -> PathBuf {
    state_choice().path().to_path_buf()
}

/// `MYDE_CONFIG_DIR`, else `config/` beside the program, else `~/.config/myde`.
pub fn config_dir() -> PathBuf {
    env_dir("MYDE_CONFIG_DIR")
        .or_else(|| bundled_config(exe_dir().as_deref()))
        .unwrap_or_else(|| xdg_dir("XDG_CONFIG_HOME", ".config"))
}

const MARKERS: [&str; 4] = [".git", "CMakeLists.txt", "Makefile", "compile_commands.json"];
/// Build files of other languages: they mark the project where no folder above has one of
/// `MARKERS` (inside a repository its root stays the project, with all its subprojects), and never
/// from the home folder up: a `package.json` of `npm install` in `~` would take in every loose file.
const MANIFESTS: [&str; 4] = ["Cargo.toml", "go.mod", "package.json", "pyproject.toml"];

/// Absolute, with `.` and `..` resolved by name (symlinks are kept), so one file has one spelling:
/// `build/../a.c` and `./a.c` are both `<cwd>/a.c`.
pub fn clean(p: &Path) -> PathBuf {
    use std::path::Component;
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// The project of `start`: the closest folder (itself or above) with a marker, else its folder.
pub fn project_root(start: &Path) -> PathBuf {
    root_of(start, std::env::var_os("HOME").map(PathBuf::from).as_deref())
}

fn root_of(start: &Path, home: Option<&Path>) -> PathBuf {
    let start = clean(start);
    let dir = if start.is_dir() { start.clone() } else { start.parent().map_or(start.clone(), Path::to_path_buf) };
    if let Some(root) = dir.ancestors().find(|a| MARKERS.iter().any(|m| a.join(m).exists())) {
        return root.to_path_buf();
    }
    let manifest = |a: &Path, m: &str| a.join(m).is_file() && home.is_none_or(|h| !h.starts_with(a));
    let Some(root) = dir.ancestors().find(|a| MANIFESTS.iter().any(|m| manifest(a, m))) else { return dir };
    // A member of a Cargo workspace: the workspace is the project (as for cargo and rust-analyzer).
    let workspace = |a: &Path| {
        manifest(a, "Cargo.toml")
            && std::fs::read_to_string(a.join("Cargo.toml")).is_ok_and(|t| t.lines().any(|l| l.trim() == "[workspace]"))
    };
    let member = manifest(root, "Cargo.toml");
    root.ancestors().skip(1).find(|a| member && workspace(a)).unwrap_or(root).to_path_buf()
}

/// `a.c:12` or `a.c:12:5` as in compiler messages: the file and its 1-based line and column.
/// Unchanged when a file has that very name or the end is no line number.
pub fn file_place(arg: &Path) -> (PathBuf, Option<(usize, usize)>) {
    let num = |t: &str| t.bytes().all(|b| b.is_ascii_digit()).then(|| t.parse::<usize>().ok()).flatten();
    let split = |s: &str| -> Option<(String, usize, usize)> {
        let (rest, last) = s.rsplit_once(':')?;
        let last = num(last)?;
        let (file, line, col) = match rest.rsplit_once(':').and_then(|(f, l)| Some((f, num(l)?))) {
            Some((file, line)) => (file, line, last),
            None => (rest, last, 1),
        };
        (!file.is_empty()).then(|| (file.to_string(), line, col))
    };
    match arg.to_str().filter(|_| !arg.exists()).and_then(split) {
        Some((file, line, col)) => (PathBuf::from(file), Some((line, col))),
        None => (arg.to_path_buf(), None),
    }
}

/// `name` is an executable file in one of the PATH folders.
pub fn on_path(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p)
            .any(|d| std::fs::metadata(d.join(name)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
    })
}

/// The program to start for `name`: `name` itself when `$PATH` has it, else the newest versioned
/// build Debian installs without the plain name (`clangd-19`, `/usr/lib/llvm-19/bin/clangd`).
/// Unchanged when there is none, so starting it still fails with NotFound.
pub fn program(name: &str) -> PathBuf {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    versioned(name, &dirs, Path::new("/usr/lib")).unwrap_or_else(|| PathBuf::from(name))
}

/// An error line of a rustup proxy whose tool is not installed: `rust-analyzer` or `rustfmt` is
/// in PATH as a link to rustup, but the component is missing (newer and older rustup wording).
pub fn rustup_missing(line: &str) -> bool {
    line.contains("Unknown binary '") || line.contains("is not installed for the toolchain")
}

fn versioned(name: &str, dirs: &[PathBuf], lib: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let is_exe = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.is_empty() || name.contains('/') || dirs.iter().any(|d| is_exe(&d.join(name))) {
        return None;
    }
    // (version, path) of the directory entries whose name is `<prefix><number>`.
    let numbered = |dir: &Path, prefix: &str| -> Vec<(u32, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
        entries
            .flatten()
            .filter_map(|e| {
                let v = e.file_name().to_str()?.strip_prefix(prefix)?.parse().ok()?;
                Some((v, e.path()))
            })
            .collect()
    };
    let prefix = format!("{name}-");
    let on_path = dirs.iter().flat_map(|d| numbered(d, &prefix));
    let llvm = numbered(lib, "llvm-").into_iter().map(|(v, d)| (v, d.join("bin").join(name)));
    on_path.chain(llvm).filter(|(_, p)| is_exe(p)).max_by_key(|(v, _)| *v).map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rustup_proxy_without_component_is_recognised() {
        assert!(rustup_missing(
            "error: Unknown binary 'rust-analyzer' in official toolchain 'stable-x86_64-unknown-linux-gnu'."
        ));
        assert!(rustup_missing(
            "error: 'rustfmt' is not installed for the toolchain 'stable-x86_64-unknown-linux-gnu'"
        ));
        assert!(!rustup_missing("error: could not compile `foo`"));
    }

    #[test]
    fn build_files_of_other_languages_mark_a_project() {
        let d = tmp("manifests");
        let put = |f: &str, text: &str| {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        put("rs/Cargo.toml", "[package]\nname = \"a\"\n");
        put("go/go.mod", "module m\n");
        put("js/package.json", "{}\n");
        put("py/pyproject.toml", "[project]\n");
        for (file, root) in
            [("rs/src/main.rs", "rs"), ("go/cmd/x/main.go", "go"), ("js/src/a.js", "js"), ("py/pkg/m.py", "py")]
        {
            assert_eq!(root_of(&d.join(file), None), d.join(root), "{file}");
        }
        // A C project or a repository stays the project of everything inside, as before.
        put("c/Makefile", "");
        put("c/web/package.json", "{}\n");
        assert_eq!(root_of(&d.join("c/main.c"), None), d.join("c"));
        assert_eq!(root_of(&d.join("c/web/a.js"), None), d.join("c"));
        put("repo/.git/HEAD", "");
        put("repo/a/b/Cargo.toml", "[package]\n");
        assert_eq!(root_of(&d.join("repo/a/b/src/main.rs"), None), d.join("repo"));
        // A Cargo workspace is the project of its members.
        put("ws/Cargo.toml", "[workspace]\nmembers = [\"app\"]\n");
        put("ws/app/Cargo.toml", "[package]\nname = \"app\"\n");
        assert_eq!(root_of(&d.join("ws/app/src/main.rs"), None), d.join("ws"));
        assert_eq!(root_of(&d.join("ws/app"), None), d.join("ws"), "a folder too");
        put("ws/app/.git/HEAD", "");
        assert_eq!(root_of(&d.join("ws/app/src/main.rs"), None), d.join("ws/app"), "own repository");
        // A package.json from `npm install` in the home folder marks nothing.
        put("home/package.json", "{}\n");
        assert_eq!(root_of(&d.join("home/uni/a.c"), Some(&d.join("home"))), d.join("home/uni"));
        assert_eq!(root_of(&d.join("home/uni/a.c"), Some(&d.join("home/uni"))), d.join("home/uni"), "above ~");
        assert_eq!(root_of(&d.join("js/src/a.js"), Some(&d.join("home"))), d.join("js"), "outside ~");
    }

    #[test]
    fn file_place_reads_line_and_column_of_a_missing_name() {
        let p = |s: &str| file_place(Path::new(s));
        let at = |f: &str, l: usize, c: usize| (PathBuf::from(f), Some((l, c)));
        assert_eq!(p("/nix/a.c:12"), at("/nix/a.c", 12, 1));
        assert_eq!(p("/nix/a.c:12:5"), at("/nix/a.c", 12, 5));
        assert_eq!(p("/nix/x:y:3"), at("/nix/x:y", 3, 1));
        for same in ["/nix/a.c", "/nix/a.c:", "/nix/a.c:x", "/nix/a.c:-1", ":12", "/nix/a.c:12:"] {
            assert_eq!(p(same), (PathBuf::from(same), None), "{same}");
        }
    }

    #[test]
    fn clean_resolves_dots_by_name() {
        assert_eq!(clean(Path::new("/x/build/../a.c")), Path::new("/x/a.c"));
        assert_eq!(clean(Path::new("/x/./a.c")), Path::new("/x/a.c"));
        assert_eq!(clean(Path::new("/../a.c")), Path::new("/a.c"));
    }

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
        // Independent of the umask (Debian users have 002, which makes new folders group-writable).
        dir_755(&d);
        d
    }

    fn dir_755(d: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn versioned_program_when_the_plain_name_is_missing() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("versioned");
        let (bin, lib) = (d.join("bin"), d.join("lib"));
        let exe = |p: &Path| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        exe(&bin.join("clangd-9"));
        exe(&bin.join("clang-format-14"));
        exe(&lib.join("llvm-19/bin/clangd"));
        std::fs::create_dir_all(lib.join("llvm-20/bin")).unwrap(); // clangd not installed there
        let dirs = [bin.clone()];
        assert_eq!(versioned("clangd", &dirs, &lib), Some(lib.join("llvm-19/bin/clangd")));
        assert_eq!(versioned("clang-format", &dirs, &lib), Some(bin.join("clang-format-14")));
        assert_eq!(versioned("clang", &dirs, &lib), None, "clang-format-14 is no clang");
        exe(&bin.join("clangd"));
        assert_eq!(versioned("clangd", &dirs, &lib), None, "the plain name wins");
        assert_eq!(program("myde-gibt-es-nicht"), Path::new("myde-gibt-es-nicht"));
    }

    #[test]
    fn bundled_config_only_when_the_folder_exists() {
        let d = tmp("bundled");
        assert_eq!(bundled_config(Some(&d)), None);
        std::fs::create_dir(d.join("config")).unwrap();
        dir_755(&d.join("config"));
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

    #[test]
    fn bundled_config_rejects_symlinks_shared_ancestors_and_shared_files() {
        use std::os::unix::fs::PermissionsExt;
        let set = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        let d = tmp("chain");
        set(&d, 0o755);
        let exe = d.join("a/b/myde");
        std::fs::create_dir_all(exe.join("config")).unwrap();
        for p in ["a", "a/b", "a/b/myde", "a/b/myde/config"] {
            set(&d.join(p), 0o755);
        }
        std::fs::write(exe.join("config/config.toml"), "").unwrap();
        set(&exe.join("config/config.toml"), 0o644);
        assert_eq!(bundled_config(Some(&exe)), Some(exe.join("config")));
        set(&d.join("a"), 0o777);
        assert_eq!(bundled_config(Some(&exe)), None, "others could rename a/b and plant their own tree");
        set(&d.join("a"), 0o755);
        set(&exe.join("config/config.toml"), 0o666);
        assert_eq!(bundled_config(Some(&exe)), None, "others could edit the settings file");
        set(&exe.join("config/config.toml"), 0o644);
        let other = d.join("elsewhere");
        std::fs::rename(exe.join("config"), &other).unwrap();
        std::os::unix::fs::symlink(&other, exe.join("config")).unwrap();
        assert_eq!(bundled_config(Some(&exe)), None, "a symlink can be swapped after the check");
        std::fs::remove_file(exe.join("config")).unwrap();
        set(&d.join("a"), 0o777);
        let locked = tmp("chain-locked");
        set(&locked, 0o500);
        let home = locked.join("myde");
        assert_eq!(pick_state_dir(home.clone(), Some(exe.join("state"))), StateDir::Unwritable(home));
    }
}
