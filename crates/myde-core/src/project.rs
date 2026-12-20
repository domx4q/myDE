//! Project files: a recursive listing that honours `.gitignore` and skips build output.

use std::path::{Path, PathBuf};

pub const MAX_FILES: usize = 20_000;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct FileList {
    /// Paths relative to the root, sorted.
    pub files: Vec<PathBuf>,
    /// The listing stopped at the limit.
    pub truncated: bool,
}

const MAX_DEPTH: usize = 20;
const SKIP_DIRS: [&str; 3] = ["build", "target", "node_modules"];

/// Folders the file listing skips and the tree dims: hidden, build output, dependencies.
pub fn skipped_dir(name: &str) -> bool {
    name.starts_with('.') || name.starts_with("cmake-build-") || SKIP_DIRS.contains(&name)
}

#[derive(Debug)]
struct Rule {
    base: PathBuf,
    /// Path segments; `**` matches any number of segments.
    segs: Vec<String>,
    anchored: bool,
    dir_only: bool,
    negate: bool,
}

/// `.gitignore` rules collected while walking; the last matching rule wins.
#[derive(Debug, Default)]
pub struct Ignore {
    rules: Vec<Rule>,
}

/// Wildcard match without exponential backtracking: on a mismatch only the most recent star
/// takes one more item. `star` tells which pattern items are stars, `eq` compares the others.
fn wildcard<P, S>(p: &[P], s: &[S], star: impl Fn(&P) -> bool, eq: impl Fn(&P, &S) -> bool) -> bool {
    let (mut pi, mut si) = (0, 0);
    let mut back: Option<(usize, usize)> = None;
    while si < s.len() {
        if pi < p.len() && star(&p[pi]) {
            back = Some((pi, si));
            pi += 1;
        } else if pi < p.len() && eq(&p[pi], &s[si]) {
            pi += 1;
            si += 1;
        } else if let Some((bp, bs)) = back {
            back = Some((bp, bs + 1));
            pi = bp + 1;
            si = bs + 1;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(star)
}

enum Glob {
    Star,
    Any,
    Char(char),
    /// `[a-z_]`, `[!0-9]`: the ranges and whether they are excluded.
    Class(Vec<(char, char)>, bool),
}

/// The class after a `[` and the characters it takes; `None` without a closing `]` (then `[` is
/// an ordinary character).
fn class(c: &[char]) -> Option<(Glob, usize)> {
    let not = matches!(c.first(), Some('!' | '^'));
    let start = usize::from(not);
    // A `]` right at the start belongs to the class.
    let end = (start + 1..c.len()).find(|&i| c[i] == ']')?;
    let mut ranges = Vec::new();
    let mut i = start;
    while i < end {
        let to = if i + 2 < end && c[i + 1] == '-' { i + 2 } else { i };
        ranges.push((c[i], c[to]));
        i = to + 1;
    }
    Some((Glob::Class(ranges, not), end + 1))
}

/// `*` (any run without `/`), `?` (one character), `[abc]`, `\x` (x itself); else literal.
fn glob_str(p: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (p.chars().collect(), s.chars().collect());
    let mut globs = Vec::new();
    let mut i = 0;
    while i < p.len() {
        let (g, n) = match p[i] {
            '*' => (Glob::Star, 1),
            '?' => (Glob::Any, 1),
            '\\' if i + 1 < p.len() => (Glob::Char(p[i + 1]), 2),
            '[' => class(&p[i + 1..]).map_or((Glob::Char('['), 1), |(g, n)| (g, n + 1)),
            c => (Glob::Char(c), 1),
        };
        globs.push(g);
        i += n;
    }
    wildcard(
        &globs,
        &s,
        |g| matches!(g, Glob::Star),
        |g, c| match g {
            Glob::Star | Glob::Any => true,
            Glob::Char(x) => x == c,
            Glob::Class(ranges, not) => ranges.iter().any(|(a, b)| (a..=b).contains(&c)) != *not,
        },
    )
}

/// Path segments; a `**` segment matches any number of segments.
fn match_segs(p: &[String], s: &[String]) -> bool {
    wildcard(p, s, |x| x == "**", |pat, seg| glob_str(pat, seg))
}

impl Ignore {
    /// Adds the rules of the `.gitignore` in `base` (relative to the root).
    pub fn add(&mut self, base: &Path, text: &str) {
        for line in text.lines() {
            let mut pat = line.trim_end();
            if pat.is_empty() || pat.starts_with('#') {
                continue;
            }
            let negate = pat.starts_with('!');
            if negate {
                pat = &pat[1..];
            }
            let dir_only = pat.ends_with('/');
            let pat = pat.trim_end_matches('/');
            let anchored = pat.contains('/');
            let mut segs: Vec<String> = pat.trim_start_matches('/').split('/').map(str::to_string).collect();
            if segs.iter().all(|s| s.is_empty()) {
                continue;
            }
            // A trailing `/**` matches everything inside, not the directory itself (git): else
            // the directory is skipped and `!dir/keep.c` can never apply.
            if anchored && segs.last().is_some_and(|s| s == "**") {
                segs.insert(segs.len() - 1, "*".to_string());
            }
            self.rules.push(Rule { base: base.to_path_buf(), segs, anchored, dir_only, negate });
        }
    }

    /// Whether `rel` (relative to the root) is ignored.
    pub fn ignored(&self, rel: &Path, is_dir: bool) -> bool {
        let mut ignored = false;
        for r in &self.rules {
            if r.dir_only && !is_dir {
                continue;
            }
            let Ok(inner) = rel.strip_prefix(&r.base) else { continue };
            let segs: Vec<String> = inner.iter().map(|s| s.to_string_lossy().into_owned()).collect();
            let hit = if r.anchored {
                match_segs(&r.segs, &segs)
            } else {
                segs.last().is_some_and(|last| glob_str(&r.segs[0], last))
            };
            if hit {
                ignored = !r.negate;
            }
        }
        ignored
    }
}

/// The `.gitignore` of `dir`, when it is a regular file: a planted pipe would block the open,
/// a link to `/dev/zero` would fill the memory. More than 1 MiB is cut.
pub(crate) fn read_gitignore(dir: &Path) -> Option<String> {
    use std::io::Read;
    let path = dir.join(".gitignore");
    if !std::fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(1 << 20).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Files below `root` as relative paths. Skips hidden directories, `build`, `cmake-build-*`,
/// `target`, `node_modules`, ignored entries and symlinks; stops after `limit` files.
pub fn list_files(root: &Path, limit: usize) -> FileList {
    let mut out = FileList::default();
    let mut ignore = Ignore::default();
    walk(root, Path::new(""), 0, limit, &mut ignore, &mut out);
    out.files.sort();
    out
}

fn walk(root: &Path, rel: &Path, depth: usize, limit: usize, ignore: &mut Ignore, out: &mut FileList) {
    if depth > MAX_DEPTH || out.truncated {
        return;
    }
    let dir = root.join(rel);
    if let Some(text) = read_gitignore(&dir) {
        ignore.add(rel, &text);
    }
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        // `file_type` does not follow symlinks: links are skipped, so loops cannot happen.
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name();
        let name_s = name.to_string_lossy();
        let child = rel.join(&name);
        if ft.is_dir() {
            let skip = skipped_dir(&name_s);
            if !skip && !ignore.ignored(&child, true) {
                walk(root, &child, depth + 1, limit, ignore, out);
            }
        } else if ft.is_file() && !ignore.ignored(&child, false) {
            if out.files.len() >= limit {
                out.truncated = true;
            } else {
                out.files.push(child);
            }
        }
        if out.truncated {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-project-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "x").unwrap();
    }

    fn rels(l: &FileList) -> Vec<String> {
        l.files.iter().map(|p| p.display().to_string()).collect()
    }

    #[test]
    fn gitignore_patterns() {
        let mut ig = Ignore::default();
        ig.add(Path::new(""), "# comment\n*.o\n!keep.o\n/out/\ndocs/**/*.tmp\nsecret?.txt\n\n");
        ig.add(Path::new("sub"), "local.c\n");
        let yes = |p: &str, dir: bool| ig.ignored(Path::new(p), dir);
        assert!(yes("x.o", false) && yes("deep/y.o", false));
        assert!(!yes("keep.o", false), "negation");
        assert!(yes("out", true) && !yes("out", false), "trailing slash: directories only");
        assert!(!yes("sub/out", true), "leading slash anchors to the .gitignore's directory");
        assert!(yes("docs/a/b/c.tmp", false) && yes("docs/c.tmp", false) && !yes("c.tmp", false));
        assert!(yes("secret1.txt", false) && !yes("secret12.txt", false));
        assert!(yes("sub/local.c", false) && yes("sub/deeper/local.c", false) && !yes("local.c", false));
    }

    #[test]
    fn trailing_double_star_matches_only_inside() {
        let mut ig = Ignore::default();
        ig.add(Path::new(""), "foo/**\n!foo/keep.c\n");
        let yes = |p: &str, dir: bool| ig.ignored(Path::new(p), dir);
        assert!(!yes("foo", true), "the directory itself stays");
        assert!(yes("foo/other.c", false) && yes("foo/a/b.c", false) && yes("foo/.hidden", false));
        assert!(!yes("foo/keep.c", false));
        let d = tmp("dstar");
        for f in ["foo/keep.c", "foo/other.c", "bar.c"] {
            touch(&d, f);
        }
        fs::write(d.join(".gitignore"), "foo/**\n!foo/keep.c\n").unwrap();
        assert_eq!(rels(&list_files(&d, 100)), [".gitignore", "bar.c", "foo/keep.c"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn character_classes_and_escapes() {
        let hit = |pat: &str, name: &str| {
            let mut ig = Ignore::default();
            ig.add(Path::new(""), pat);
            ig.ignored(Path::new(name), false)
        };
        assert!(hit("*.py[cod]", "m.pyc") && hit("*.py[cod]", "m.pyo") && !hit("*.py[cod]", "m.py"));
        assert!(hit("[Dd]ebug", "debug") && hit("*.[0-9]", "x.7") && !hit("*.[!0-9]", "x.7"));
        assert!(hit("a[]]", "a]") && hit("a[", "a[") && hit("a[-x]", "a-"));
        assert!(hit("\\#x", "#x") && hit("\\!x", "!x") && hit("a\\*", "a*") && !hit("a\\*", "ab"));
    }

    #[test]
    fn hostile_patterns_finish_quickly() {
        // A planted .gitignore must not hang the editor (exponential backtracking).
        let mut ig = Ignore::default();
        ig.add(Path::new(""), &format!("{}b\n{}x\n", "*a".repeat(30), "**/".repeat(30)));
        let start = std::time::Instant::now();
        assert!(!ig.ignored(Path::new(&"a".repeat(60)), false));
        let deep: PathBuf = (0..40).map(|_| "d").collect();
        assert!(!ig.ignored(&deep, false));
        assert!(start.elapsed() < std::time::Duration::from_secs(1), "{:?}", start.elapsed());
    }

    #[test]
    fn listing_skips_hidden_build_ignored_and_symlinks() {
        let d = tmp("list");
        for f in [
            "src/a.c",
            "src/b.h",
            "notes.txt",
            ".clang-format",
            "build/x.c",
            ".git/HEAD",
            "cmake-build-debug/y.c",
            "target/z.c",
            "node_modules/m.js",
            "out/gen.c",
            "x.o",
            "keep.o",
            "sub/local.c",
            "local.c",
        ] {
            touch(&d, f);
        }
        fs::write(d.join(".gitignore"), "*.o\n!keep.o\n/out/\n").unwrap();
        fs::write(d.join("sub/.gitignore"), "local.c\n").unwrap();
        std::os::unix::fs::symlink(&d, d.join("src/loop")).unwrap();
        std::os::unix::fs::symlink(d.join("notes.txt"), d.join("link.txt")).unwrap();
        let l = list_files(&d, MAX_FILES);
        assert_eq!(
            rels(&l),
            vec![
                ".clang-format",
                ".gitignore",
                "keep.o",
                "local.c",
                "notes.txt",
                "src/a.c",
                "src/b.h",
                "sub/.gitignore"
            ]
        );
        assert!(!l.truncated);
    }

    #[test]
    fn listing_stops_at_the_limit_and_survives_unreadable_dirs() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("limit");
        for i in 0..5 {
            touch(&d, &format!("f{i}.c"));
        }
        touch(&d, "locked/x.c");
        fs::set_permissions(d.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
        let l = list_files(&d, 3);
        fs::set_permissions(d.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(l.files.len(), 3);
        assert!(l.truncated);
        assert!(list_files(&d.join("missing"), 10).files.is_empty());
    }

    #[test]
    fn a_planted_gitignore_that_is_no_file_is_skipped() {
        // A pipe would block the open forever, a link to /dev/zero would fill the memory.
        let d = tmp("fifo");
        touch(&d, "a.c");
        let c = std::ffi::CString::new(d.join(".gitignore").into_os_string().into_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        touch(&d, "sub/b.c");
        std::os::unix::fs::symlink("/dev/zero", d.join("sub/.gitignore")).unwrap();
        assert_eq!(rels(&list_files(&d, MAX_FILES)), vec!["a.c", "sub/b.c"]);
        let mut t = crate::tree::FileTree::new(d.clone());
        t.set_expanded(Path::new("sub"), true);
        assert!(t.rows.iter().any(|e| e.name == "b.c"));
    }
}
