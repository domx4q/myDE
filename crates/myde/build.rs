//! With the feature `embedded-notes`: packs the folder in `MYDE_EMBED_NOTES` into
//! `$OUT_DIR/notes.zst` (Spec 7.5). Without the feature it does nothing.

#[cfg(feature = "embedded-notes")]
#[allow(dead_code)]
mod pack {
    include!("../myde-core/src/notes_pack.rs");
}

#[cfg(feature = "embedded-notes")]
fn main() {
    use std::path::Path;
    fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, Vec<u8>)>) {
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut entries: Vec<_> = std::fs::read_dir(dir).expect("notes folder").flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let t = e.file_type().expect("file type");
            if t.is_dir() {
                walk(&e.path(), &child, out);
            } else if t.is_file() {
                println!("cargo:rerun-if-changed={}", e.path().display());
                out.push((child, std::fs::read(e.path()).expect("note")));
            }
        }
    }
    println!("cargo:rerun-if-env-changed=MYDE_EMBED_NOTES");
    let dir = std::env::var_os("MYDE_EMBED_NOTES").expect("MYDE_EMBED_NOTES must name the notes folder");
    let mut files = Vec::new();
    walk(Path::new(&dir), "", &mut files);
    files.retain(|(rel, _)| pack::safe_rel(rel));
    let packed = pack::pack(&files);
    let blob = zstd::encode_all(&packed[..], 19).expect("zstd");
    let out = Path::new(&std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("notes.zst");
    std::fs::write(out, blob).expect("write notes.zst");
}

#[cfg(not(feature = "embedded-notes"))]
fn main() {}
