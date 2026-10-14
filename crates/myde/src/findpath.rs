//! Find/Replace in Path: background search (worker) and the popup (impl App, Task 11).

use myde_core::pathsearch::{self, Hit, MAX_BYTES, MAX_HITS};
use myde_core::project::{self, MAX_FILES};
use myde_core::search::Regex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub type Waker = Arc<dyn Fn() + Send + Sync>;

pub struct SearchJob {
    pub root: PathBuf,
    /// Folder (relative to the root) the search is limited to.
    pub scope: Option<PathBuf>,
    /// Open documents: searched instead of the disk version.
    pub buffers: Vec<(PathBuf, String)>,
    pub re: Regex,
}

#[derive(Debug, Default)]
pub struct Progress {
    pub hits: Vec<Hit>,
    pub done: bool,
    pub more: bool,
}

pub struct Running {
    pub progress: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn start(job: SearchJob, wake: Option<Waker>) -> Running {
    let progress = Arc::new(Mutex::new(Progress::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (p, c) = (Arc::clone(&progress), Arc::clone(&cancel));
    std::thread::spawn(move || run(&job, &c, &p, &wake));
    Running { progress, cancel }
}

fn read_text(path: &Path) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    (!pathsearch::is_binary(&data)).then(|| String::from_utf8_lossy(&data).into_owned())
}

pub fn run(job: &SearchJob, cancel: &AtomicBool, progress: &Mutex<Progress>, wake: &Option<Waker>) {
    let in_scope = |rel: &Path| job.scope.as_ref().is_none_or(|s| rel.starts_with(s));
    let mut files: Vec<PathBuf> = if cancel.load(Ordering::Relaxed) {
        Vec::new()
    } else {
        project::list_files(&job.root, MAX_FILES)
            .files
            .into_iter()
            .filter(|r| in_scope(r))
            .map(|r| job.root.join(r))
            .collect()
    };
    for (p, _) in &job.buffers {
        let rel = p.strip_prefix(&job.root).unwrap_or(p);
        if p.starts_with(&job.root) && in_scope(rel) && !files.contains(p) {
            files.push(p.clone());
        }
    }
    files.sort();
    let mut total = 0;
    for f in files {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let text = match job.buffers.iter().find(|(p, _)| *p == f) {
            Some((_, t)) => Some(t.clone()),
            None => read_text(&f),
        };
        let Some(text) = text else { continue };
        let mut hits = pathsearch::search_text(&f, &text, &job.re, MAX_HITS + 1 - total);
        if hits.is_empty() {
            continue;
        }
        total += hits.len();
        let mut p = progress.lock().unwrap_or_else(|e| e.into_inner());
        if total > MAX_HITS {
            hits.truncate(hits.len() - (total - MAX_HITS));
            p.hits.extend(hits);
            p.more = true;
            break;
        }
        p.hits.extend(hits);
        drop(p);
        if let Some(w) = wake {
            w();
        }
    }
    progress.lock().unwrap_or_else(|e| e.into_inner()).done = true;
    if let Some(w) = wake {
        w();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use myde_core::search::Query;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-findpath-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn job(root: &Path, text: &str) -> SearchJob {
        SearchJob {
            root: root.into(),
            scope: None,
            buffers: Vec::new(),
            re: Query { text: text.into(), ..Default::default() }.compile().unwrap().unwrap(),
        }
    }

    fn run_sync(j: &SearchJob) -> Progress {
        let p = Mutex::new(Progress::default());
        run(j, &AtomicBool::new(false), &p, &None);
        p.into_inner().unwrap()
    }

    #[test]
    fn searches_project_files_buffers_first_skipping_binary_big_and_ignored() {
        let d = tmp("files");
        fs::create_dir_all(d.join("src")).unwrap();
        fs::create_dir_all(d.join("build")).unwrap();
        fs::write(d.join("src/a.c"), "malloc on disk\n").unwrap();
        fs::write(d.join("b.c"), "x = malloc(1);\n").unwrap();
        fs::write(d.join("build/o.c"), "malloc\n").unwrap();
        fs::write(d.join("bin.dat"), b"malloc\0").unwrap();
        fs::write(d.join("big.c"), format!("malloc\n{}", "x".repeat(1 << 20))).unwrap();
        let mut j = job(&d, "malloc");
        j.buffers.push((d.join("src/a.c"), "no hit here\nmalloc unsaved\n".into()));
        let p = run_sync(&j);
        let v: Vec<(String, usize)> =
            p.hits.iter().map(|h| (h.path.strip_prefix(&d).unwrap().display().to_string(), h.line)).collect();
        assert_eq!(v, vec![("b.c".into(), 0), ("src/a.c".into(), 1)]);
        assert!(p.done && !p.more);
        j.scope = Some(PathBuf::from("src"));
        assert_eq!(run_sync(&j).hits.len(), 1);
    }

    #[test]
    fn stops_at_the_hit_limit() {
        let d = tmp("limit");
        fs::write(d.join("a.c"), "x\n".repeat(MAX_HITS + 5)).unwrap();
        let p = run_sync(&job(&d, "x"));
        assert_eq!((p.hits.len(), p.more), (MAX_HITS, true));
    }

    #[test]
    fn cancelled_search_reports_nothing() {
        let d = tmp("cancel");
        for i in 0..50 {
            fs::write(d.join(format!("f{i}.c")), "hit\n").unwrap();
        }
        let p = Mutex::new(Progress::default());
        run(&job(&d, "hit"), &AtomicBool::new(true), &p, &None);
        assert!(p.lock().unwrap().hits.is_empty());
        let r = start(job(&d, "hit"), None);
        let t0 = std::time::Instant::now();
        while !r.progress.lock().unwrap().done {
            assert!(t0.elapsed().as_secs() < 5);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(r.progress.lock().unwrap().hits.len(), 50);
    }
}
