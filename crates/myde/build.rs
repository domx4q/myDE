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
    println!("cargo:rerun-if-env-changed=MYDE_EMBED_NOTES");
    let dir = std::env::var_os("MYDE_EMBED_NOTES").expect("MYDE_EMBED_NOTES must name the notes folder");
    // A directory path makes cargo watch everything below it.
    println!("cargo:rerun-if-changed={}", Path::new(&dir).display());
    let files = pack::collect_dir(Path::new(&dir)).expect("read the notes folder");
    let packed = pack::pack(&files);
    let blob = zstd::encode_all(&packed[..], 19).expect("zstd");
    let out = Path::new(&std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("notes.zst");
    std::fs::write(out, blob).expect("write notes.zst");
}

#[cfg(not(feature = "embedded-notes"))]
fn main() {}
