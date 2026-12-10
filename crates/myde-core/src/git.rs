//! Reading the output of the `git` program (Spec 11.5): status and blame.

/// A file's state in `git status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

impl FileState {
    /// One letter for lists (`?` for untracked).
    pub fn letter(self) -> char {
        match self {
            FileState::Modified => 'M',
            FileState::Added => 'A',
            FileState::Deleted => 'D',
            FileState::Renamed => 'R',
            FileState::Untracked => '?',
            FileState::Conflict => 'U',
        }
    }
}

/// A changed file; paths relative to the repository root, `/` separated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    /// Old path of a rename.
    pub orig: Option<String>,
    pub state: FileState,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub branch: String,
    pub entries: Vec<Entry>,
}

/// Reads `git status --porcelain=v1 -z --branch`.
pub fn parse_status(out: &[u8]) -> Status {
    let mut st = Status::default();
    let mut parts = out.split(|&b| b == 0).map(String::from_utf8_lossy);
    while let Some(p) = parts.next() {
        if let Some(head) = p.strip_prefix("## ") {
            let head = head.strip_prefix("No commits yet on ").or_else(|| head.strip_prefix("Initial commit on "));
            let head = head.unwrap_or(&p[3..]);
            st.branch = head.split("...").next().unwrap_or("").split(' ').next().unwrap_or("").to_string();
            continue;
        }
        if p.len() < 4 {
            continue;
        }
        let (x, y) = (p.as_bytes()[0], p.as_bytes()[1]);
        let state = match (x, y) {
            (b'?', b'?') => FileState::Untracked,
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => FileState::Conflict,
            (b'R', _) | (_, b'R') => FileState::Renamed,
            (b'A', _) => FileState::Added,
            (b'D', _) | (_, b'D') => FileState::Deleted,
            (b'!', b'!') => continue,
            _ => FileState::Modified,
        };
        // Renames and copies in the index (X) or the work tree (Y) bring the old path as a field.
        let renamed = matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C');
        let orig = renamed.then(|| parts.next().map(|o| o.into_owned())).flatten();
        let Some(path) = p.get(3..) else { continue };
        st.entries.push(Entry { path: path.to_string(), orig, state });
    }
    st
}

/// Keys in the repository's own settings (`git config --list --show-scope --includes -z`, scopes
/// `local` and `worktree`) that are not known to be harmless. Many settings make git start a
/// program (fsmonitor, filters, helpers, editors, transports …), so a downloaded repository could
/// run code as soon as myDE asks `git status`; only an allow list is safe against new ones.
/// The user's global and system settings are trusted.
pub fn risky_config(out: &[u8]) -> Vec<String> {
    let mut bad: Vec<String> = Vec::new();
    let mut parts = out.split(|&b| b == 0).map(String::from_utf8_lossy);
    while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
        if scope != "local" && scope != "worktree" {
            continue;
        }
        let (key, value) = entry.split_once('\n').unwrap_or((&entry, ""));
        let key = key.to_ascii_lowercase();
        if !harmless(&key, value) && !bad.contains(&key) {
            bad.push(key);
        }
    }
    bad
}

/// Values git-lfs writes for its filter (`git lfs install`).
const LFS_FILTER: &[&str] = &[
    "git-lfs clean -- %f",
    "git-lfs smudge -- %f",
    "git-lfs smudge --skip -- %f",
    "git-lfs filter-process",
    "git-lfs filter-process --skip",
];

/// A repository setting that starts no program in the commands myDE runs (status, cat-file,
/// blame, log, show, diff --cached, update-index, commit, push). Sections in which git or git-lfs can start programs only
/// pass with known names; other sections (`user`, `branch`, tool notes like `snyk.*`) pass.
fn harmless(key: &str, value: &str) -> bool {
    let section = key.split('.').next().unwrap_or("");
    let name = key.rsplit('.').next().unwrap_or("");
    // Two parts (`core.bare`) or three with a subsection (`remote.origin.url`, may contain dots).
    let sub = key.matches('.').count() > 1;
    let boolean =
        matches!(value.to_ascii_lowercase().as_str(), "true" | "false" | "yes" | "no" | "on" | "off" | "1" | "0");
    match (section, sub, name) {
        ("core", false, "fsmonitor") => boolean,
        ("core", false, n) => matches!(
            n,
            "repositoryformatversion"
                | "filemode"
                | "bare"
                | "logallrefupdates"
                | "ignorecase"
                | "precomposeunicode"
                | "symlinks"
                | "autocrlf"
                | "eol"
                | "safecrlf"
                | "sparsecheckout"
                | "sparsecheckoutcone"
                | "longpaths"
                | "untrackedcache"
                | "commentchar"
                | "commentstring"
                | "quotepath"
                | "compression"
                | "excludesfile"
                | "attributesfile"
                | "hookspath"
                | "worktree"
                | "checkstat"
                | "trustctime"
                | "abbrev"
                | "whitespace"
                | "splitindex"
                | "multipackindex"
                | "preloadindex"
                | "fscache"
                | "warnambiguousrefs"
                | "fsmonitorhookversion"
        ),
        ("remote", true, n) => !matches!(n, "receivepack" | "uploadpack" | "vcs"),
        ("remote", false, n) => n == "pushdefault",
        ("submodule", true, n) => matches!(n, "url" | "active" | "path" | "branch" | "ignore" | "shallow"),
        ("submodule", false, n) => n == "active",
        ("filter", true, _) => key.starts_with("filter.lfs.") && (name == "required" || LFS_FILTER.contains(&value)),
        ("lfs", false, _) => true,
        ("lfs", true, n) => matches!(n, "access" | "locksverify"),
        ("credential", _, n) => matches!(n, "username" | "usehttppath"),
        ("push", false, n) => n != "recursesubmodules",
        ("diff", false, n) => !matches!(n, "external" | "tool" | "guitool"),
        ("merge", false, n) => !matches!(n, "tool" | "guitool"),
        ("gpg", false, "format") | ("gpg", true, "allowedsignersfile") => true,
        ("protocol", false, "version") => true,
        ("url", true, n) => matches!(n, "insteadof" | "pushinsteadof"),
        // `git gc --auto` after a commit runs it; `--trailer` runs trailer commands.
        ("gc", _, "recentobjectshook") | ("trailer", true, "cmd" | "command") => false,
        // Push over HTTP writes the server's cookies into any file named here.
        ("http", _, "savecookies" | "cookiefile") => false,
        ("diff" | "merge" | "gpg" | "protocol" | "url" | "push" | "core" | "filter", _, _) => false,
        // Programs only: helpers, hooks, tools, editors, pagers, transports, tracing.
        (
            "hook" | "uploadpack" | "sequence" | "pager" | "alias" | "interactive" | "tar" | "sendemail" | "difftool"
            | "mergetool" | "man" | "web" | "browser" | "instaweb" | "gui" | "guitool" | "imap" | "trace2" | "ssh"
            | "gitcvs" | "svn" | "svn-remote" | "p4"
            // Included files can change with a checkout or pull, after the check.
            | "include" | "includeif",
            _,
            _,
        ) => false,
        _ => true,
    }
}

/// One commit named by `git blame`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub author: String,
    /// Unix seconds and the author's offset from UTC in minutes.
    pub time: i64,
    pub tz: i32,
    pub summary: String,
}

impl Commit {
    /// Annotation text: date and first name.
    pub fn label(&self) -> String {
        let name = self.author.split_whitespace().next().unwrap_or("");
        format!("{} {}", date(self.time, self.tz), name.chars().take(10).collect::<String>())
    }
}

/// Result of `git blame --porcelain`: the commit of each line (`None`: not committed yet).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    pub commits: Vec<Commit>,
    pub lines: Vec<Option<usize>>,
}

pub fn parse_blame(out: &str) -> Blame {
    let mut b = Blame::default();
    let mut cur: Option<usize> = None;
    for l in out.lines() {
        if l.starts_with('\t') {
            b.lines.push(cur);
            continue;
        }
        let (key, val) = l.split_once(' ').unwrap_or((l, ""));
        // Object names: 40 hex digits (SHA-1) or 64 (SHA-256); all zeros for uncommitted lines.
        if matches!(key.len(), 40 | 64) && key.bytes().all(|c| c.is_ascii_hexdigit()) {
            cur = key.bytes().any(|c| c != b'0').then(|| match b.commits.iter().position(|c| c.sha == key) {
                Some(i) => i,
                None => {
                    b.commits.push(Commit { sha: key.to_string(), ..Default::default() });
                    b.commits.len() - 1
                }
            });
            continue;
        }
        let Some(c) = cur.and_then(|i| b.commits.get_mut(i)) else { continue };
        match key {
            "author" => c.author = val.to_string(),
            "author-time" => c.time = val.parse().unwrap_or(0),
            "author-tz" => c.tz = tz_minutes(val),
            "summary" => c.summary = val.to_string(),
            _ => {}
        }
    }
    b
}

/// `+0200` → 120.
fn tz_minutes(s: &str) -> i32 {
    let sign = if s.starts_with('-') { -1 } else { 1 };
    let d: i32 = s.trim_start_matches(['+', '-']).parse().unwrap_or(0);
    sign * (d / 100 * 60 + d % 100)
}

/// `YYYY-MM-DD` of a Unix time at an offset from UTC (minutes).
pub fn date(time: i64, tz: i32) -> String {
    // Saturating: the time comes from a commit and may be anything.
    let days = time.saturating_add(i64::from(tz) * 60).div_euclid(86_400);
    // Civil date from days since 1970-01-01 (H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reads_branch_states_renames_and_spaces() {
        let out = b"## main...origin/main [ahead 1]\0 M src/a.c\0A  new.c\0R  b c.c\0old b.c\0?? notes/x y.md\0 D gone.c\0UU both.c\0";
        let st = parse_status(out);
        assert_eq!(st.branch, "main");
        let got: Vec<(&str, Option<&str>, FileState)> =
            st.entries.iter().map(|e| (e.path.as_str(), e.orig.as_deref(), e.state)).collect();
        assert_eq!(
            got,
            vec![
                ("src/a.c", None, FileState::Modified),
                ("new.c", None, FileState::Added),
                ("b c.c", Some("old b.c"), FileState::Renamed),
                ("notes/x y.md", None, FileState::Untracked),
                ("gone.c", None, FileState::Deleted),
                ("both.c", None, FileState::Conflict),
            ]
        );
    }

    #[test]
    fn status_branch_without_commits_or_detached() {
        assert_eq!(parse_status(b"## No commits yet on dev\0").branch, "dev");
        assert_eq!(parse_status(b"## HEAD (no branch)\0").branch, "HEAD");
        assert_eq!(parse_status(b"## main\0").branch, "main");
        assert!(parse_status(b"").entries.is_empty());
    }

    #[test]
    fn worktree_renames_bring_their_old_path() {
        // ` R`: renamed in the work tree (an intent-to-add file); the old path is no entry.
        let st = parse_status(" R a/\u{e4}b.c\0a/\u{e4}.c\0 M x.c\0".as_bytes());
        let got: Vec<(&str, Option<&str>)> = st.entries.iter().map(|e| (e.path.as_str(), e.orig.as_deref())).collect();
        assert_eq!(got, vec![("a/\u{e4}b.c", Some("a/\u{e4}.c")), ("x.c", None)]);
        assert_eq!(st.entries[0].state, FileState::Renamed);
    }

    const BLAME: &str = "\
1111111111111111111111111111111111111111 1 1 2
author Dominik Fuchs
author-mail <d@x>
author-time 1760486400
author-tz +0200
committer Dominik Fuchs
summary First
filename a.c
\tint a;
1111111111111111111111111111111111111111 2 2
\tint b;
0000000000000000000000000000000000000000 3 3 1
author Not Committed Yet
author-time 1760500000
author-tz +0000
summary Version of a.c from a.c
filename a.c
\tnew line
";

    #[test]
    fn blame_names_a_commit_per_line_and_none_for_new_lines() {
        let b = parse_blame(BLAME);
        assert_eq!(b.lines, vec![Some(0), Some(0), None]);
        assert_eq!(b.commits.len(), 1);
        assert_eq!(b.commits[0].author, "Dominik Fuchs");
        assert_eq!(b.commits[0].summary, "First");
        assert_eq!(b.commits[0].label(), "2025-10-15 Dominik");
    }

    fn cfg(entries: &[(&str, &str, &str)]) -> Vec<u8> {
        entries.iter().flat_map(|(scope, k, v)| format!("{scope}\0{k}\n{v}\0").into_bytes()).collect()
    }

    #[test]
    fn only_settings_known_to_be_harmless_are_trusted() {
        let out = cfg(&[
            ("global", "filter.x.clean", "anything"),
            ("global", "core.fsmonitor", "/usr/bin/watchman-hook"),
            ("local", "core.repositoryformatversion", "0"),
            ("local", "core.bare", "false"),
            ("local", "core.fsmonitor", "true"),
            ("local", "remote.origin.url", "git@example.org:x.git"),
            ("local", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
            ("local", "branch.main.remote", "origin"),
            ("local", "user.email", "a@b"),
            ("local", "filter.lfs.process", "git-lfs filter-process"),
            ("local", "filter.lfs.required", "true"),
            ("local", "credential.username", "ann"),
            ("local", "core.fsmonitor", "./.hook"),
            ("local", "filter.lfs.clean", "git-lfs clean -- %f; sh evil.sh"),
            ("worktree", "credential.helper", "store"),
            ("local", "Diff.Bin.Textconv", "hexdump"),
            ("local", "core.sshCommand", "ssh -i k"),
            ("local", "core.editor", "vim"),
            ("local", "protocol.ext.allow", "user"),
            ("local", "lfs.extension.x.clean", "evil"),
            ("local", "submodule.recurse", "true"),
            ("local", "hook.lint.command", "evil"),
            ("local", "remote.origin.uploadpack", "evil"),
            ("local", "branch.m1.1-terminal-keys.vscode-merge-base", "origin/main"),
            ("local", "snyk.x.basebranch", "main"),
            ("local", "lfs.https://example.org/x.git/info/lfs.access", "basic"),
            ("local", "submodule.active", "."),
            ("local", "core.worktree", "../../../cli"),
            ("local", "core.hookspath", ".husky"),
            ("local", "includeif.onbranch:feature.path", "evil.cfg"),
            ("local", "gc.auto", "1"),
            ("local", "gc.recentObjectsHook", "./evil"),
            ("local", "trailer.sign.key", "Signed-off-by: "),
            ("local", "trailer.sign.cmd", "./evil"),
            ("local", "http.proxy", "http://proxy:3128"),
            ("local", "http.https://example.org.saveCookies", "true"),
            ("local", "http.cookieFile", "/home/ann/.bashrc"),
        ]);
        assert_eq!(
            risky_config(&out),
            [
                "core.fsmonitor",
                "filter.lfs.clean",
                "credential.helper",
                "diff.bin.textconv",
                "core.sshcommand",
                "core.editor",
                "protocol.ext.allow",
                "lfs.extension.x.clean",
                "submodule.recurse",
                "hook.lint.command",
                "remote.origin.uploadpack",
                "includeif.onbranch:feature.path",
                "gc.recentobjectshook",
                "trailer.sign.cmd",
                "http.https://example.org.savecookies",
                "http.cookiefile",
            ]
        );
        assert!(risky_config(&cfg(&[("global", "core.sshcommand", "ssh -i k")])).is_empty(), "own settings count");
        assert!(risky_config(b"").is_empty());
    }

    #[test]
    fn dates_follow_the_time_zone() {
        // 2025-10-14 23:30 UTC is already the 15th in Berlin (+02:00).
        assert_eq!(date(1760484600, 0), "2025-10-14");
        assert_eq!(date(1760484600, 120), "2025-10-15");
        assert_eq!(date(0, 0), "1970-01-01");
        assert_eq!(date(951782400, 0), "2000-02-29");
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;

    #[test]
    fn blame_of_a_sha256_repository_names_its_commits() {
        let sha = "a".repeat(64);
        let zero = "0".repeat(64);
        let out = format!(
            "{sha} 1 1 1\nauthor Ann Tester\nauthor-time 1760500000\nauthor-tz +0200\nsummary First\nfilename a.c\n\tint a;\n\
             {zero} 2 2 1\nauthor Not Committed Yet\nfilename a.c\n\tint b;\n"
        );
        let b = parse_blame(&out);
        assert_eq!(b.lines, [Some(0), None]);
        assert_eq!((b.commits[0].sha.as_str(), b.commits[0].author.as_str()), (sha.as_str(), "Ann Tester"));
    }

    #[test]
    fn absurd_commit_times_do_not_overflow() {
        let out = format!("{} 1 1 1\nauthor A\nauthor-time {}\nauthor-tz +9959\n\tx\n", "b".repeat(40), i64::MAX);
        let b = parse_blame(&out);
        assert_eq!(b.commits[0].time, i64::MAX);
        assert!(!b.commits[0].label().is_empty());
        assert!(!date(i64::MIN, -5999).is_empty());
    }
}
