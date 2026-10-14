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

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

fn dir_from(override_var: &str, xdg_var: &str, fallback: &str) -> PathBuf {
    if let Some(p) = std::env::var_os(override_var) {
        return PathBuf::from(p);
    }
    match std::env::var_os(xdg_var) {
        Some(p) if !p.is_empty() => PathBuf::from(p).join("myde"),
        _ => home().join(fallback).join("myde"),
    }
}

pub fn state_dir() -> PathBuf {
    dir_from("MYDE_STATE_DIR", "XDG_STATE_HOME", ".local/state")
}

pub fn config_dir() -> PathBuf {
    dir_from("MYDE_CONFIG_DIR", "XDG_CONFIG_HOME", ".config")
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
}
