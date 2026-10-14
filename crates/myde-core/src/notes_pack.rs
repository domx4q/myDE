// Pack format of embedded notes (Spec 7.5). Only `std`: `crates/myde/build.rs` includes this file.
// Per file: path length (u32 LE), path (UTF-8, `/`), data length (u64 LE), data; sorted by path.

/// A relative path with only normal components: safe to join to the notes folder and write.
pub fn safe_rel(rel: &str) -> bool {
    !rel.is_empty() && !rel.contains('\\') && rel.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

/// Files of a notes folder for embedding, sorted: hidden entries are skipped, except the prepared
/// PDF texts in the top-level `.text/` (Spec 7.6). Symlinks are not followed.
pub fn collect_dir(dir: &std::path::Path) -> std::io::Result<Vec<(String, Vec<u8>)>> {
    fn walk(dir: &std::path::Path, rel: &str, out: &mut Vec<(String, Vec<u8>)>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !(rel.is_empty() && name == ".text") {
                continue;
            }
            let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let t = e.file_type()?;
            if t.is_dir() {
                walk(&e.path(), &child, out)?;
            } else if t.is_file() && safe_rel(&child) {
                out.push((child, std::fs::read(e.path())?));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

pub fn pack(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    for (path, data) in sorted {
        out.extend_from_slice(&(path.len() as u32).to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(data);
    }
    out
}

pub fn unpack(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
        if rest.len() < n {
            return Err("Notizen: Daten abgeschnitten".into());
        }
        let (head, tail) = rest.split_at(n);
        *rest = tail;
        Ok(head)
    }
    let mut rest = data;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let plen = u32::from_le_bytes(take(&mut rest, 4)?.try_into().expect("4 bytes")) as usize;
        let path = String::from_utf8(take(&mut rest, plen)?.to_vec()).map_err(|_| "Notizen: Pfad kein UTF-8")?;
        if !safe_rel(&path) {
            return Err(format!("Notizen: unzulässiger Pfad {path:?}"));
        }
        let dlen = u64::from_le_bytes(take(&mut rest, 8)?.try_into().expect("8 bytes"));
        let dlen = usize::try_from(dlen).map_err(|_| "Notizen: Datei zu groß")?;
        out.push((path, take(&mut rest, dlen)?.to_vec()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(p: &str, d: &str) -> (String, Vec<u8>) {
        (p.to_string(), d.as_bytes().to_vec())
    }

    #[test]
    fn pack_unpack_round_trip() {
        let files = vec![f("a.md", "# A\n"), f("leer.txt", ""), f("sub/b.c", "int x;\n")];
        assert_eq!(unpack(&pack(&files)).unwrap(), files);
        assert_eq!(unpack(&pack(&[])).unwrap(), vec![]);
    }

    #[test]
    fn unpack_rejects_escaping_and_truncated_entries() {
        for bad in ["../x", "/abs", "a//b", "a/../b", "", "a/./b", "a\\b"] {
            assert!(unpack(&pack(&[f(bad, "x")])).is_err(), "{bad:?}");
            assert!(!safe_rel(bad), "{bad:?}");
        }
        assert!(safe_rel("sub/b.c") && safe_rel("ä.md"));
        let good = pack(&[f("a.md", "hallo")]);
        assert!(unpack(&good[..good.len() - 1]).is_err(), "truncated");
        assert!(unpack(&good[..3]).is_err(), "truncated length");
        let mut extra = good.clone();
        extra.push(0);
        assert!(unpack(&extra).is_err(), "trailing garbage");
    }

    #[test]
    fn collect_keeps_prepared_text_and_skips_other_hidden_entries() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-collect-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(d.join(".text/sub")).unwrap();
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::create_dir_all(d.join("sub/.cache")).unwrap();
        std::fs::write(d.join("a.md"), "A").unwrap();
        std::fs::write(d.join(".hidden.md"), "x").unwrap();
        std::fs::write(d.join(".git/config"), "x").unwrap();
        std::fs::write(d.join("sub/.cache/x"), "x").unwrap();
        std::fs::write(d.join("sub/s.pdf"), "%PDF").unwrap();
        std::fs::write(d.join(".text/sub/s.pdf.txt"), "Text").unwrap();
        let rels: Vec<String> = collect_dir(&d).unwrap().into_iter().map(|(r, _)| r).collect();
        assert_eq!(rels, [".text/sub/s.pdf.txt", "a.md", "sub/s.pdf"]);
    }
}
