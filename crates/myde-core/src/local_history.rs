//! Local History: compressed snapshots per file with count and size limits.

use crate::paths::{create_private_dir, hash_path, write_private};
use ruzstd::decoding::StreamingDecoder;
use ruzstd::encoding::{CompressionLevel, compress_to_vec};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Largest snapshot read back: an editable file (CRLF can double it) with room to spare.
const MAX_SNAPSHOT: u64 = 4 * crate::fileio::MAX_EDITABLE;

pub struct LocalHistory {
    root: PathBuf,
    max_per_file: usize,
    max_bytes: u64,
}

fn io_err(e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

impl LocalHistory {
    pub fn new(root: PathBuf, max_per_file: usize, max_bytes: u64) -> Self {
        Self { root, max_per_file, max_bytes }
    }

    /// New limits (settings changed); they apply from the next snapshot.
    pub fn set_limits(&mut self, max_per_file: usize, max_bytes: u64) {
        self.max_per_file = max_per_file;
        self.max_bytes = max_bytes;
    }

    fn file_dir(&self, doc: &Path) -> PathBuf {
        self.root.join(hash_path(doc))
    }

    pub fn snapshot(&self, doc: &Path, content: &str, now_ms: u64) -> io::Result<bool> {
        let last = self.list(doc)?.first().copied();
        // An unreadable newest entry (cut off by a crash) must not stop new snapshots.
        if let Some(last) = last {
            if self.load(doc, last).is_ok_and(|s| s == content) {
                return Ok(false);
            }
        }
        let dir = self.file_dir(doc);
        create_private_dir(&dir)?;
        write_private(&dir.join("path"), doc.as_os_str().as_bytes())?;
        // Newest content keeps the highest timestamp, even if the clock went back. A planted
        // `18446744073709551615.zst` has no successor: then the clock's time is taken.
        let mut ts = last.and_then(|l| l.checked_add(1)).map_or(now_ms, |l| now_ms.max(l));
        while dir.join(format!("{ts}.zst")).exists() {
            ts += 1;
        }
        // Temp file + rename: a crash or full disk never leaves a cut-off snapshot behind.
        let tmp = dir.join(format!("{ts}.zst.tmp"));
        let written = dir.join(format!("{ts}.zst"));
        let data = compress_to_vec(content.as_bytes(), CompressionLevel::Fastest);
        if let Err(e) = write_private(&tmp, &data).and_then(|()| fs::rename(&tmp, &written)) {
            // `list` and `prune` never see temp files: a failed one would stay forever.
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        self.prune(doc, &written)?;
        Ok(true)
    }

    pub fn list(&self, doc: &Path) -> io::Result<Vec<u64>> {
        let entries = match fs::read_dir(self.file_dir(doc)) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut v: Vec<u64> =
            entries.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".zst")?.parse().ok()).collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        Ok(v)
    }

    pub fn load(&self, doc: &Path, ts: u64) -> io::Result<String> {
        let data = fs::read(self.file_dir(doc).join(format!("{ts}.zst")))?;
        let dec = StreamingDecoder::new(&data[..]).map_err(io_err)?;
        let mut out = Vec::new();
        // A few bytes of zstd can claim gigabytes (ruzstd 0.8 checks nothing): snapshots are
        // editable files, so anything far beyond that size is a broken or planted entry. The cap
        // limits the output only: a crafted block can still make the decoder allocate a lot
        // inside one call (RUSTSEC-2026-0344, fixed in ruzstd 0.9.1, which needs Rust 1.87).
        // The snapshots lie in the user's private state folder, written by myDE alone.
        dec.take(MAX_SNAPSHOT + 1).read_to_end(&mut out)?;
        if out.len() as u64 > MAX_SNAPSHOT {
            return Err(io_err("Eintrag zu groß"));
        }
        String::from_utf8(out).map_err(io_err)
    }

    /// Never deletes `written`, the snapshot just taken.
    fn prune(&self, doc: &Path, written: &Path) -> io::Result<()> {
        let dir = self.file_dir(doc);
        for ts in self.list(doc)?.into_iter().skip(self.max_per_file.max(1)) {
            let _ = fs::remove_file(dir.join(format!("{ts}.zst")));
        }
        let mut all: Vec<(u64, PathBuf, u64)> = Vec::new();
        // Stray files in the root and snapshots pruned meanwhile by another instance are skipped.
        for d in fs::read_dir(&self.root)?.flatten() {
            let Ok(files) = fs::read_dir(d.path()) else { continue };
            for f in files.flatten() {
                let name = f.file_name();
                let Some(ts) = name.to_str().and_then(|n| n.strip_suffix(".zst")).and_then(|n| n.parse().ok()) else {
                    continue;
                };
                let Ok(meta) = f.metadata() else { continue };
                all.push((ts, f.path(), meta.len()));
            }
        }
        let mut total: u64 = all.iter().map(|x| x.2).sum();
        all.sort_unstable_by_key(|x| x.0);
        all.retain(|x| x.1 != written);
        for (_, path, size) in all {
            if total <= self.max_bytes {
                break;
            }
            let _ = fs::remove_file(path);
            total -= size;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("myde-lh-{name}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn snapshot_list_load_dedupe() {
        let h = LocalHistory::new(root("basic"), 50, 1 << 20);
        let p = Path::new("/x/a.c");
        assert!(h.snapshot(p, "v1", 1000).unwrap());
        assert!(!h.snapshot(p, "v1", 2000).unwrap());
        assert!(h.snapshot(p, "v2 ünïcödé", 3000).unwrap());
        assert_eq!(h.list(p).unwrap(), vec![3000, 1000]);
        assert_eq!(h.load(p, 3000).unwrap(), "v2 ünïcödé");
        assert!(h.list(Path::new("/other.c")).unwrap().is_empty());
    }

    #[test]
    fn damaged_newest_snapshot_does_not_block_new_ones() {
        let r = root("damaged");
        let h = LocalHistory::new(r.clone(), 50, 1 << 20);
        let p = Path::new("/x/a.c");
        h.snapshot(p, "v1", 1).unwrap();
        // Crash or full disk while writing: a cut-off file.
        fs::write(r.join(crate::paths::hash_path(p)).join("2.zst"), [0x28, 0xb5]).unwrap();
        assert!(h.snapshot(p, "v2", 3).unwrap());
        assert_eq!(h.load(p, 3).unwrap(), "v2");
    }

    #[test]
    fn decompression_bomb_is_refused() {
        let r = root("bomb");
        let h = LocalHistory::new(r.clone(), 50, 1 << 20);
        let p = Path::new("/x/a.c");
        h.snapshot(p, "v1", 1).unwrap();
        // A zstd frame of RLE blocks: 2 bytes per 128 KiB, just past the limit in ~1 KB.
        let mut bomb = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x38];
        let blocks = MAX_SNAPSHOT / (128 << 10) + 1;
        for i in 0..blocks {
            // Block header: size << 3, type RLE (1) << 1, last-block bit.
            let head = ((128u32 << 10) << 3) | (1 << 1) | u32::from(i + 1 == blocks);
            bomb.extend_from_slice(&head.to_le_bytes()[..3]);
            bomb.push(b'x');
        }
        fs::write(r.join(crate::paths::hash_path(p)).join("2.zst"), bomb).unwrap();
        assert_eq!(h.load(p, 2).unwrap_err().to_string(), "Eintrag zu groß");
        assert_eq!(h.load(p, 1).unwrap(), "v1");
    }

    #[test]
    fn snapshots_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let r = root("private");
        let h = LocalHistory::new(r.clone(), 50, 1 << 20);
        let p = Path::new("/x/s.c");
        h.snapshot(p, "secret", 1).unwrap();
        let file_dir = r.join(crate::paths::hash_path(p));
        assert_eq!(fs::metadata(&r).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(file_dir.join("1.zst")).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn largest_timestamp_does_not_overflow() {
        let r = root("maxts");
        let h = LocalHistory::new(r.clone(), 50, 1 << 20);
        let p = Path::new("/x/a.c");
        h.snapshot(p, "v1", 1).unwrap();
        fs::rename(
            r.join(crate::paths::hash_path(p)).join("1.zst"),
            r.join(crate::paths::hash_path(p)).join(format!("{}.zst", u64::MAX)),
        )
        .unwrap();
        assert!(h.snapshot(p, "v2", 7).unwrap());
        assert_eq!(h.load(p, 7).unwrap(), "v2");
    }

    #[test]
    fn same_millisecond_does_not_overwrite() {
        let h = LocalHistory::new(root("ms"), 50, 1 << 20);
        let p = Path::new("/x/a.c");
        h.snapshot(p, "a", 5).unwrap();
        h.snapshot(p, "b", 5).unwrap();
        assert_eq!(h.list(p).unwrap(), vec![6, 5]);
    }

    #[test]
    fn stray_entries_in_root_are_ignored() {
        let r = root("stray");
        fs::create_dir_all(&r).unwrap();
        fs::write(r.join("notes.txt"), "not a snapshot dir").unwrap();
        let h = LocalHistory::new(r, 50, 1 << 20);
        assert!(h.snapshot(Path::new("/x/a.c"), "v1", 1).unwrap());
    }

    #[test]
    fn clock_going_back_keeps_the_newest_content_first() {
        let h = LocalHistory::new(root("clock"), 1, 1 << 20);
        let p = Path::new("/x/a.c");
        h.snapshot(p, "old", 5000).unwrap();
        h.snapshot(p, "new", 1000).unwrap();
        let list = h.list(p).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(h.load(p, list[0]).unwrap(), "new");
    }

    #[test]
    fn zero_limits_keep_the_snapshot_just_written() {
        // Reload and "keep mine" rely on the snapshot as their safety net.
        let h = LocalHistory::new(root("zero"), 0, 0);
        let p = Path::new("/x/a.c");
        h.snapshot(p, "v1", 1).unwrap();
        h.snapshot(p, "v2", 2).unwrap();
        assert_eq!(h.list(p).unwrap(), vec![2]);
    }

    #[test]
    fn prunes_per_file_and_total() {
        let h = LocalHistory::new(root("prune"), 3, 1 << 20);
        let p = Path::new("/x/a.c");
        for i in 0..5 {
            h.snapshot(p, &format!("v{i}"), i).unwrap();
        }
        assert_eq!(h.list(p).unwrap(), vec![4, 3, 2]);

        // Incompressible content so the byte budget is hit regardless of compression ratio.
        let noise = |seed: u64| -> String {
            let mut x = seed;
            (0..2000)
                .map(|_| {
                    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    char::from(b'!' + (x >> 58) as u8)
                })
                .collect()
        };
        let tiny = LocalHistory::new(root("total"), 50, 3000);
        tiny.snapshot(Path::new("/a"), &noise(1), 1).unwrap();
        tiny.snapshot(Path::new("/b"), &noise(2), 2).unwrap();
        tiny.snapshot(Path::new("/c"), &noise(3), 3).unwrap();
        let remaining: usize = ["/a", "/b", "/c"].iter().map(|f| tiny.list(Path::new(f)).unwrap().len()).sum();
        assert!(remaining < 3, "oldest snapshots must be pruned when over budget");
        assert_eq!(tiny.list(Path::new("/c")).unwrap(), vec![3]);
    }
}

#[cfg(test)]
mod qa7_mut_data_tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("myde-qa7-lh-{name}-{}-{nanos}", std::process::id()))
    }

    /// Incompressible text: its snapshot size does not depend on the compression ratio.
    fn noise(seed: u64) -> String {
        let mut x = seed;
        (0..2000)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                char::from(b'!' + (x >> 58) as u8)
            })
            .collect()
    }

    /// A zstd frame of `n` 128 KiB RLE blocks of 'x' (see `decompression_bomb_is_refused`).
    fn rle_frame(n: u64) -> Vec<u8> {
        let mut f = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x38];
        for i in 0..n {
            let head = ((128u32 << 10) << 3) | (1 << 1) | u32::from(i + 1 == n);
            f.extend_from_slice(&head.to_le_bytes()[..3]);
            f.push(b'x');
        }
        f
    }

    #[test]
    fn the_largest_editable_file_with_crlf_comes_back() {
        // An editable file is at most 10 MB; CRLF line ends can double it on disk. Such a
        // snapshot must load, the size cap is meant for broken entries only.
        let r = root("big");
        let h = LocalHistory::new(r.clone(), 50, 1 << 30);
        let p = Path::new("/x/big.c");
        h.snapshot(p, "v1", 1).unwrap();
        let limit = 4 * crate::fileio::MAX_EDITABLE;
        fs::write(r.join(hash_path(p)).join("2.zst"), rle_frame(limit / (128 << 10))).unwrap();
        assert_eq!(h.load(p, 2).unwrap().len() as u64, limit);
    }

    #[test]
    fn new_limits_apply_to_the_next_snapshot() {
        let mut h = LocalHistory::new(root("limits"), 50, 1 << 20);
        let p = Path::new("/x/a.c");
        for i in 0..4 {
            h.snapshot(p, &format!("v{i}"), i).unwrap();
        }
        h.set_limits(2, 1 << 20);
        h.snapshot(p, "v4", 4).unwrap();
        assert_eq!(h.list(p).unwrap(), vec![4, 3]);
    }

    #[test]
    fn the_size_limit_removes_only_as_many_old_snapshots_as_needed() {
        let r = root("budget");
        let mut h = LocalHistory::new(r.clone(), 50, 1 << 30);
        let size = |doc: &str, ts: u64| {
            fs::metadata(r.join(hash_path(Path::new(doc))).join(format!("{ts}.zst"))).unwrap().len()
        };
        for (i, doc) in ["/a", "/b", "/c"].iter().enumerate() {
            h.snapshot(Path::new(doc), &noise(i as u64), i as u64 + 1).unwrap();
        }
        let next = compress_to_vec(noise(9).as_bytes(), CompressionLevel::Fastest).len() as u64;
        // Room for /c and the new snapshot: /a and /b (the oldest) go, /c stays.
        h.set_limits(50, size("/c", 3) + next);
        h.snapshot(Path::new("/d"), &noise(9), 4).unwrap();
        let left: Vec<usize> = ["/a", "/b", "/c", "/d"].iter().map(|d| h.list(Path::new(d)).unwrap().len()).collect();
        assert_eq!(left, [0, 0, 1, 1]);
    }

    #[test]
    fn an_unreadable_history_folder_is_an_error_not_an_empty_history() {
        // "No Local History yet" would hide that the safety net is broken.
        let r = root("broken");
        fs::create_dir_all(&r).unwrap();
        let p = Path::new("/x/a.c");
        fs::write(r.join(hash_path(p)), "a file where the folder belongs").unwrap();
        let h = LocalHistory::new(r, 50, 1 << 20);
        assert!(h.list(p).is_err());
        assert!(h.snapshot(p, "v1", 1).is_err());
    }
}
