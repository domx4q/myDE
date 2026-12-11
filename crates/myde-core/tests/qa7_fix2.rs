//! QA round 7 (fix2): regression tests for the owner's decisions on open findings in myde-core.

use myde_core::fileio::save_atomic;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-fix2-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

const OLD: &str = "int main(void) { return 0; }\n";

/// D5: saving in place (folder not writable, file writable) with too little room for the new
/// text (here the file size limit, as a full disk would) fails before the file is cut: the old
/// text stays whole instead of a truncated half of the new one.
#[test]
fn an_in_place_save_without_room_keeps_the_old_file() {
    if let Ok(path) = std::env::var("MYDE_QA7_FSIZE_CHILD") {
        // The child: at most 100 bytes per file, the signal for exceeding it ignored (as a
        // write error, like ENOSPC on a full disk).
        let lim = libc::rlimit { rlim_cur: 100, rlim_max: 100 };
        // SAFETY: plain syscalls on this process with valid arguments.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &lim), 0);
        }
        let r = save_atomic(std::path::Path::new(&path), "x".repeat(300).as_bytes());
        std::process::exit(if r.is_err() { 0 } else { 1 });
    }
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return; // root writes into the read-only folder anyway
    }
    let d = tmp("fsize");
    let p = d.join("a.c");
    fs::write(&p, OLD).unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
    let st = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "an_in_place_save_without_room_keeps_the_old_file", "--test-threads=1"])
        .env("MYDE_QA7_FSIZE_CHILD", &p)
        .output()
        .unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
    let after = fs::read_to_string(&p).unwrap();
    let _ = fs::remove_dir_all(&d);
    assert!(st.status.success(), "the save reports the failure: {st:?}");
    assert_eq!(after, OLD, "the file is not cut");
}

/// The in-place path itself still works: shrinking and growing (the reservation must not leave
/// the old length or zeros behind).
#[test]
fn an_in_place_save_still_shrinks_and_grows() {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let d = tmp("inplace");
    let p = d.join("a.c");
    fs::write(&p, OLD).unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
    let short = save_atomic(&p, b"int x;\n").map(|s| s.len);
    let short_text = fs::read(&p).unwrap();
    let long = save_atomic(&p, "y".repeat(10_000).as_bytes()).map(|s| s.len);
    let long_text = fs::read(&p).unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
    let _ = fs::remove_dir_all(&d);
    assert_eq!((short.unwrap(), short_text), (7, b"int x;\n".to_vec()));
    assert_eq!((long.unwrap(), long_text), (10_000, vec![b'y'; 10_000]));
}
