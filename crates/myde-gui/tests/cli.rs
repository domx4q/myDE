//! Command line of myde-gui (without opening a window).

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::process::Command;

#[test]
fn non_utf8_arguments_do_not_panic() {
    let out =
        Command::new(env!("CARGO_BIN_EXE_myde-gui")).arg(OsStr::from_bytes(b"a\xff.c")).arg("--help").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!out.stdout.is_empty());
}
