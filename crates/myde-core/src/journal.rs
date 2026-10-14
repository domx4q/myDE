//! Append-only crash journal: base text plus every applied transaction.

use crate::crc32::crc32;
use crate::paths::{create_private_dir, hash_path};
use crate::transaction::{Change, Transaction};
use ropey::Rope;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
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
}

pub fn journal_path(dir: &Path, doc_path: &Path) -> PathBuf {
    dir.join(format!("{}.log", hash_path(doc_path)))
}

fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn put_str(buf: &mut Vec<u8>, s: &str) {
    put_u32(buf, s.len() as u32);
    buf.extend_from_slice(s.as_bytes());
}

impl Journal {
    pub fn create(dir: &Path, doc_path: &Path, base: &str) -> io::Result<Self> {
        create_private_dir(dir)?;
        let path = journal_path(dir, doc_path);
        let file = OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&path)?;
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        let mut j = Self { file, path, unsynced: false };
        let mut p = vec![KIND_BASE];
        put_str(&mut p, &doc_path.to_string_lossy());
        put_str(&mut p, base);
        j.write_record(&p)?;
        j.sync()?;
        Ok(j)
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
    fn str(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        let b = self.buf.get(self.pos..self.pos + n)?;
        self.pos += n;
        String::from_utf8(b.to_vec()).ok()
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
                let (Some(p), Some(base)) = (r.str(), r.str()) else { break };
                doc_path = Some(PathBuf::from(p));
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
    Ok(doc_path.map(|p| Recovered { doc_path: p, text: rope.to_string(), journal: path.to_path_buf() }))
}

pub fn scan(dir: &Path) -> Vec<Recovered> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Recovered> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "log"))
        .filter_map(|p| read(&p).ok().flatten())
        .collect();
    out.sort_by(|a, b| a.doc_path.cmp(&b.doc_path));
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
    fn existing_loose_permissions_are_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("loose");
        fs::create_dir_all(&d).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        let p = journal_path(&d, Path::new("/p/l.c"));
        fs::write(&p, "old").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        Journal::create(&d, Path::new("/p/l.c"), "secret").unwrap();
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn scan_and_discard() {
        let d = dir("scan");
        Journal::create(&d, Path::new("/p/1.c"), "1").unwrap();
        let j2 = Journal::create(&d, Path::new("/p/2.c"), "2").unwrap();
        fs::write(d.join("garbage.log"), b"nonsense").unwrap();
        assert_eq!(scan(&d).len(), 2);
        j2.discard().unwrap();
        assert_eq!(scan(&d).len(), 1);
        assert!(scan(&dir("missing")).is_empty());
    }
}
