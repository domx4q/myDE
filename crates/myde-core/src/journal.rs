//! Append-only crash journal: base text plus every applied transaction.

use crate::crc32::crc32;
use crate::paths::{create_private_dir, hash_path};
use crate::transaction::{Change, Transaction};
use ropey::Rope;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const KIND_BASE: u8 = 0;
const KIND_EDIT: u8 = 1;

pub struct Journal {
    file: File,
    path: PathBuf,
    unsynced: bool,
}

pub struct Recovered {
    pub doc_path: PathBuf,
    pub text: String,
    pub journal: PathBuf,
    /// When the journal was last written (ms since 1970).
    pub edited_ms: u64,
}

/// Journals of one document start with its path hash; every session gets its own file.
fn prefix(doc_path: &Path) -> String {
    format!("{}-", hash_path(doc_path))
}

fn new_journal_path(dir: &Path, doc_path: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    dir.join(format!("{}{}-{nanos}.log", prefix(doc_path), std::process::id()))
}

/// All journal files (live or orphaned) that belong to `doc_path`.
pub fn journals_for(dir: &Path, doc_path: &Path) -> Vec<PathBuf> {
    let pre = prefix(doc_path);
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(&pre) && n.ends_with(".log")))
        .map(|e| e.path())
        .collect()
}

fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn put_bytes(buf: &mut Vec<u8>, b: &[u8]) {
    put_u32(buf, b.len() as u32);
    buf.extend_from_slice(b);
}

fn put_str(buf: &mut Vec<u8>, s: &str) {
    put_bytes(buf, s.as_bytes());
}

impl Journal {
    pub fn create(dir: &Path, doc_path: &Path, base: &str) -> io::Result<Self> {
        create_private_dir(dir)?;
        // A fresh, exclusively created file: an older journal (e.g. a recovery the user
        // postponed) is never truncated. The lock marks it as in use for other instances.
        let path = new_journal_path(dir, doc_path);
        let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        try_lock(&file)?;
        let mut j = Self { file, path, unsynced: false };
        let mut p = vec![KIND_BASE];
        // Raw bytes: a lossy path would restore into a different file.
        put_bytes(&mut p, doc_path.as_os_str().as_bytes());
        put_str(&mut p, base);
        match j.write_record(&p).and_then(|_| j.sync()) {
            Ok(()) => Ok(j),
            Err(e) => {
                let _ = j.discard();
                Err(e)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&mut self, changes: &[Change]) -> io::Result<()> {
        let mut p = vec![KIND_EDIT];
        put_u32(&mut p, changes.len() as u32);
        for c in changes {
            put_u32(&mut p, c.from as u32);
            put_u32(&mut p, c.to as u32);
            put_str(&mut p, &c.text);
        }
        self.write_record(&p)
    }

    fn write_record(&mut self, payload: &[u8]) -> io::Result<()> {
        let mut rec = Vec::with_capacity(payload.len() + 8);
        put_u32(&mut rec, payload.len() as u32);
        put_u32(&mut rec, crc32(payload));
        rec.extend_from_slice(payload);
        self.file.write_all(&rec)?;
        self.unsynced = true;
        Ok(())
    }

    pub fn sync(&mut self) -> io::Result<()> {
        if self.unsynced {
            self.file.sync_data()?;
            self.unsynced = false;
        }
        Ok(())
    }

    pub fn discard(self) -> io::Result<()> {
        let path = self.path.clone();
        drop(self);
        fs::remove_file(path)
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.buf.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes(b.try_into().ok()?))
    }
    fn bytes(&mut self) -> Option<&[u8]> {
        let n = self.u32()? as usize;
        let b = self.buf.get(self.pos..self.pos + n)?;
        self.pos += n;
        Some(b)
    }
    fn str(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }
    fn changes(&mut self) -> Option<Vec<Change>> {
        let n = self.u32()?;
        (0..n)
            .map(|_| Some(Change { from: self.u32()? as usize, to: self.u32()? as usize, text: self.str()? }))
            .collect()
    }
}

fn valid(changes: &[Change], len: usize) -> bool {
    let mut last = 0;
    for c in changes {
        if c.from < last || c.from > c.to || c.to > len {
            return false;
        }
        last = c.to;
    }
    true
}

/// Replays the journal; stops at the first truncated, corrupt or invalid record.
pub fn read(path: &Path) -> io::Result<Option<Recovered>> {
    let data = fs::read(path)?;
    let mut off = 0;
    let mut doc_path = None;
    let mut rope = Rope::new();
    while off + 8 <= data.len() {
        let len = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        let crc = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap());
        let Some(payload) = data.get(off + 8..off + 8 + len) else { break };
        if crc32(payload) != crc {
            break;
        }
        let mut r = Reader { buf: payload, pos: 0 };
        match r.u8() {
            Some(KIND_BASE) => {
                let Some(p) = r.bytes().map(|b| PathBuf::from(OsStr::from_bytes(b))) else { break };
                let Some(base) = r.str() else { break };
                doc_path = Some(p);
                rope = Rope::from_str(&base);
            }
            Some(KIND_EDIT) if doc_path.is_some() => {
                let Some(changes) = r.changes() else { break };
                if !valid(&changes, rope.len_chars()) {
                    break;
                }
                Transaction::new(&rope, changes).apply(&mut rope);
            }
            _ => break,
        }
        off += 8 + len;
    }
    let edited_ms = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    Ok(doc_path.map(|p| Recovered { doc_path: p, text: rope.to_string(), journal: path.to_path_buf(), edited_ms }))
}

/// A journal locked by a running myDE instance is not a crash leftover.
fn in_use(path: &Path) -> bool {
    File::open(path).is_ok_and(|f| try_lock(&f).is_err())
}

/// Exclusive, non-blocking flock, as `File::try_lock` (Rust 1.89) takes it.
fn try_lock(file: &File) -> io::Result<()> {
    // SAFETY: flock on a descriptor `file` keeps open for the call; no memory is touched.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The crash leftovers in `dir`, by file; several of one file from old to new, so that restoring
/// them all ends with the newest text.
pub fn scan(dir: &Path) -> Vec<Recovered> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Recovered> = entries
        .flatten()
        // Opening a FIFO would wait for a writer forever (a device would never end).
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "log"))
        .filter(|p| !in_use(p))
        .filter_map(|p| read(&p).ok().flatten())
        .collect();
    out.sort_by(|a, b| a.doc_path.cmp(&b.doc_path).then(a.edited_ms.cmp(&b.edited_ms)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;

    fn dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("myde-journal-{name}-{}-{nanos}", std::process::id()))
    }

    fn ch(from: usize, to: usize, text: &str) -> Change {
        Change { from, to, text: text.into() }
    }

    #[test]
    fn write_and_recover() {
        let d = dir("ok");
        let mut j = Journal::create(&d, Path::new("/p/a.c"), "hello").unwrap();
        j.append(&[ch(5, 5, " world")]).unwrap();
        j.append(&[ch(0, 1, "H"), ch(6, 11, "Welt")]).unwrap();
        j.sync().unwrap();
        let r = read(j.path()).unwrap().unwrap();
        assert_eq!(r.doc_path, PathBuf::from("/p/a.c"));
        assert_eq!(r.text, "Hello Welt");
    }

    #[test]
    fn non_utf8_path_is_recovered_exactly() {
        use std::os::unix::ffi::OsStrExt;
        let d = dir("bytes");
        let p = Path::new(std::ffi::OsStr::from_bytes(b"/p/caf\xe9.c"));
        let mut j = Journal::create(&d, p, "x").unwrap();
        j.append(&[ch(1, 1, "y")]).unwrap();
        assert_eq!(read(j.path()).unwrap().unwrap().doc_path, p);
    }

    #[test]
    fn truncated_journal_recovers_prefix() {
        let d = dir("trunc");
        let mut j = Journal::create(&d, Path::new("/p/b.c"), "ab").unwrap();
        j.append(&[ch(2, 2, "c")]).unwrap();
        j.append(&[ch(3, 3, "d")]).unwrap();
        let p = j.path().to_path_buf();
        drop(j);
        let len = fs::metadata(&p).unwrap().len();
        OpenOptions::new().write(true).open(&p).unwrap().set_len(len - 3).unwrap();
        assert_eq!(read(&p).unwrap().unwrap().text, "abc");
    }

    #[test]
    fn corrupt_record_stops_replay() {
        let d = dir("corrupt");
        let mut j = Journal::create(&d, Path::new("/p/c.c"), "x").unwrap();
        j.append(&[ch(1, 1, "y")]).unwrap();
        let p = j.path().to_path_buf();
        drop(j);
        let mut data = fs::read(&p).unwrap();
        let last = data.len() - 1;
        data[last] ^= 0xff;
        fs::write(&p, data).unwrap();
        assert_eq!(read(&p).unwrap().unwrap().text, "x");
    }

    #[test]
    fn out_of_range_change_is_rejected() {
        let d = dir("range");
        let mut j = Journal::create(&d, Path::new("/p/d.c"), "x").unwrap();
        j.append(&[ch(5, 9, "zz")]).unwrap();
        assert_eq!(read(j.path()).unwrap().unwrap().text, "x");
    }

    #[test]
    fn journal_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("private");
        let j = Journal::create(&d, Path::new("/p/s.c"), "secret").unwrap();
        assert_eq!(fs::metadata(j.path()).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn existing_loose_dir_is_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("loose");
        fs::create_dir_all(&d).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        let j = Journal::create(&d, Path::new("/p/l.c"), "secret").unwrap();
        assert_eq!(fs::metadata(j.path()).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn create_never_truncates_an_existing_journal() {
        let d = dir("twice");
        let mut a = Journal::create(&d, Path::new("/p/t.c"), "orig").unwrap();
        a.append(&[ch(0, 0, "QQ")]).unwrap();
        let a_path = a.path().to_path_buf();
        drop(a);
        let b = Journal::create(&d, Path::new("/p/t.c"), "orig").unwrap();
        assert_ne!(b.path(), a_path);
        assert_eq!(read(&a_path).unwrap().unwrap().text, "QQorig");
        assert_eq!(journals_for(&d, Path::new("/p/t.c")).len(), 2);
    }

    /// `scan` once it found `n` journals (at most 2 s): a process another test thread forks
    /// holds a copy of a journal's lock until its exec, so a lock can outlive its drop briefly.
    fn scan_settles(d: &Path, n: usize) -> usize {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let found = scan(d).len();
            if found == n || std::time::Instant::now() > end {
                return found;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn scan_skips_journals_in_use() {
        let d = dir("live");
        let j = Journal::create(&d, Path::new("/p/live.c"), "x").unwrap();
        assert!(scan(&d).is_empty());
        drop(j);
        assert_eq!(scan_settles(&d, 1), 1);
    }

    #[test]
    fn scan_and_discard() {
        let d = dir("scan");
        Journal::create(&d, Path::new("/p/1.c"), "1").unwrap();
        let j2 = Journal::create(&d, Path::new("/p/2.c"), "2").unwrap();
        fs::write(d.join("garbage.log"), b"nonsense").unwrap();
        assert_eq!(scan_settles(&d, 1), 1, "the live journal of 2.c is skipped");
        j2.discard().unwrap();
        assert_eq!(scan_settles(&d, 1), 1);
        assert!(journals_for(&d, Path::new("/p/2.c")).is_empty());
        assert!(scan(&dir("missing")).is_empty());
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;
    use proptest::prelude::*;

    fn dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("myde-qa-journal-{name}-{}-{nanos}", std::process::id()))
    }

    /// Random edits as (position fraction, delete length, inserted text) on the current text.
    fn edits() -> impl Strategy<Value = Vec<(u16, u8, String)>> {
        proptest::collection::vec((any::<u16>(), 0u8..6, "[a-zä😀\\n\\r\\t]{0,5}"), 0..25)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// Whatever was applied comes back exactly, also with emoji, CR and umlauts, and every
        /// truncation of the file recovers a prefix of the edits (never garbage, never a panic).
        #[test]
        fn replay_matches_and_truncation_recovers_a_prefix(base in "[a-z😀\\n]{0,20}", list in edits()) {
            let d = dir("prop");
            let mut j = Journal::create(&d, Path::new("/p/prop.c"), &base).unwrap();
            let mut rope = Rope::from_str(&base);
            let mut states = vec![rope.to_string()];
            for (at, del, text) in list {
                let len = rope.len_chars();
                let from = if len == 0 { 0 } else { at as usize % (len + 1) };
                let to = (from + del as usize).min(len);
                let changes = vec![Change { from, to, text }];
                j.append(&changes).unwrap();
                Transaction::new(&rope, changes).apply(&mut rope);
                states.push(rope.to_string());
            }
            let p = j.path().to_path_buf();
            drop(j);
            prop_assert_eq!(&read(&p).unwrap().unwrap().text, states.last().unwrap());
            let data = fs::read(&p).unwrap();
            for cut in [data.len() / 3, data.len() / 2, data.len().saturating_sub(1)] {
                fs::write(&p, &data[..cut]).unwrap();
                if let Some(r) = read(&p).unwrap() {
                    prop_assert!(states.contains(&r.text), "cut at {} gave {:?}", cut, r.text);
                }
            }
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn garbage_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..300)) {
            let d = dir("garbage");
            fs::create_dir_all(&d).unwrap();
            let p = d.join("x.log");
            fs::write(&p, &bytes).unwrap();
            let _ = read(&p);
            let _ = fs::remove_dir_all(&d);
        }
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;

    #[test]
    fn a_fifo_among_the_journals_does_not_block_the_scan() {
        // Opening a FIFO for reading waits for a writer: the start of myDE hung before its screen.
        let d = std::env::temp_dir().join(format!("myde-qa7-journal-fifo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        Journal::create(&d, Path::new("/p/a.c"), "text").unwrap();
        let c = std::ffi::CString::new(d.join("ffff-1-2.log").as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let dir = d.clone();
        std::thread::spawn(move || tx.send(scan(&dir).len()));
        let found = rx.recv_timeout(std::time::Duration::from_secs(3));
        // Unblock a hanging scan so the thread ends: a writer lets the open return.
        let _ = OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(d.join("ffff-1-2.log"));
        assert_eq!(found, Ok(1), "the scan must skip the FIFO and still find the real journal");
    }
}

#[cfg(test)]
mod qa7_mut_data_tests {
    use super::*;

    fn record(payload: &[u8]) -> Vec<u8> {
        let mut rec = Vec::new();
        put_u32(&mut rec, payload.len() as u32);
        put_u32(&mut rec, crc32(payload));
        rec.extend_from_slice(payload);
        rec
    }

    #[test]
    fn a_journal_must_start_with_its_base_text() {
        // Edits without the text they apply to cannot be replayed: everything after them is
        // ignored, also a base record further on (it would restore a text missing those edits).
        let d = std::env::temp_dir().join(format!("myde-qa7-journal-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let mut edit = vec![KIND_EDIT];
        put_u32(&mut edit, 1);
        put_u32(&mut edit, 0);
        put_u32(&mut edit, 0);
        put_str(&mut edit, "lost ");
        let mut base = vec![KIND_BASE];
        put_bytes(&mut base, b"/p/a.c");
        put_str(&mut base, "text");
        let p = d.join("edit-first.log");
        fs::write(&p, [record(&edit), record(&base)].concat()).unwrap();
        assert!(read(&p).unwrap().is_none());
        // The same records in the right order are a journal.
        fs::write(&p, [record(&base), record(&edit)].concat()).unwrap();
        assert_eq!(read(&p).unwrap().unwrap().text, "lost text");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn edits_that_overlap_or_run_backwards_end_the_replay_instead_of_panicking() {
        // A record with a valid checksum can still hold such changes (a bug, a planted file):
        // applying them would panic in the recovery at startup.
        let d = std::env::temp_dir().join(format!("myde-qa7-journal-bad-{}", std::process::id()));
        for (name, changes) in [
            ("backwards", vec![Change { from: 3, to: 1, text: String::new() }]),
            ("overlap", vec![Change { from: 2, to: 4, text: "x".into() }, Change { from: 1, to: 3, text: "y".into() }]),
        ] {
            let mut j = Journal::create(&d, Path::new("/p/a.c"), "abcdef").unwrap();
            j.append(&changes).unwrap();
            j.append(&[Change { from: 0, to: 0, text: "later ".into() }]).unwrap();
            assert_eq!(read(j.path()).unwrap().unwrap().text, "abcdef", "{name}");
            j.discard().unwrap();
        }
        let _ = fs::remove_dir_all(&d);
    }
}
