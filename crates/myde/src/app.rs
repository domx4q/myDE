//! Application state: open documents, overlays, saving, journal and recovery.

use crate::clipboard::Clipboard;
use crate::config::Config;
use crate::docview::DocView;
use crate::health::Part;
use crate::lsp::Lsp;
use crate::overlay::{HistoryState, Overlay, RecoveryState};
use crate::templates::Templates;
use myde_core::diff::diff_lines;
use myde_core::journal::{self, Journal};
use myde_core::local_history::LocalHistory;
use myde_core::paths::{hash_path, project_root};
use myde_core::search::Query;
use myde_core::{Assoc, map_through};
use myde_core::{Document, Selections, Settings, fileio};
use myde_keymap::{KeyStroke, Keymap};
use myde_tui::theme::Theme;
use ratatui::layout::Rect;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Options {
    pub files: Vec<PathBuf>,
    pub state_dir: PathBuf,
    pub config_dir: PathBuf,
    pub system_clipboard: bool,
}

#[derive(Default)]
pub(crate) struct Layout {
    pub tabs: Rect,
    pub editor: Rect,
    pub gutter: u16,
    pub tab_hits: Vec<(u16, u16, usize)>,
    /// Hit rows of the search popup and the index shown in its first row.
    pub goto_rows: Option<(Rect, usize)>,
    /// The same for a choice list and for the completion popup.
    pub pick_rows: Option<(Rect, usize)>,
    pub lookup_rows: Option<(Rect, usize)>,
    /// Hit rows of Find in Path and the index shown in its first row.
    pub find_rows: Option<(Rect, usize)>,
    /// Text area of the documentation popup (Ctrl+Q, Ctrl+F1); row 0 shows its `scroll` line.
    pub doc_text: Option<Rect>,
    /// Problems panel (mouse wheel under the pointer).
    pub problems: Rect,
    /// Project tree panel.
    pub tree: Rect,
    /// Run window or terminal panel.
    pub console: Rect,
    /// Notes tree in the left column.
    pub notes: Rect,
    /// The picture window (`myDE.ImagePreview`): clicks stop there, the caret under it is not drawn.
    pub preview: Rect,
    /// Rows and columns of the bottom slot's screen (last frame).
    pub console_size: Option<(u16, u16)>,
    /// The whole frame of the last draw.
    pub screen: Rect,
    /// Code area and notes panel (Spec 7.7); `tabs`/`editor`/`gutter`/`tab_hits` above are the focused one's.
    pub code: Pane,
    pub side: Pane,
}

/// One editor area: tab bar, text, gutter width, tab hits (`docs` indices).
#[derive(Default, Clone)]
pub(crate) struct Pane {
    pub tabs: Rect,
    pub body: Rect,
    pub gutter: u16,
    pub tab_hits: Vec<(u16, u16, usize)>,
}

#[derive(Default)]
pub(crate) struct Mouse {
    pub last_click: Option<(Instant, u16, u16)>,
    pub clicks: u8,
    pub drag_anchor: Option<usize>,
    /// The word or line of a double or triple click: dragging on adds whole ones.
    pub drag_unit: Option<(usize, usize)>,
    /// A press in the doc popup marks text while it is dragged.
    pub doc_drag: bool,
    /// The notes panel's border is being dragged (Spec 7.7).
    pub resizing: bool,
    /// Last click on a Find in Path row (double click opens it).
    #[cfg(feature = "find-in-path")]
    pub last_find_click: Option<(Instant, usize)>,
}

pub struct App {
    pub docs: Vec<DocView>,
    pub active: usize,
    pub keymap: Keymap,
    pub settings: Settings,
    pub config: Config,
    /// Where `config.toml` and the other settings files are (Spec 7.4).
    pub config_dir: PathBuf,
    /// `config.toml` as last read or written; `config` keeps the functions and the language
    /// server it started with (they change after a restart).
    pub saved_config: Config,
    pub templates: Templates,
    /// Glossary entries of the last Shift+F1 (read anew each time: own entries show at once).
    pub glossary: Vec<crate::glossary::Entry>,
    pub theme: Theme,
    pub overlay: Overlay,
    pub clipboard: Clipboard,
    pub last_query: Query,
    pub last_path_query: Query,
    pub hint: Option<String>,
    /// A key was pressed since the start: the hint only fills free room.
    pub(crate) hint_read: bool,
    /// The terminal has no kitty keyboard protocol: fallback keys are bound (Spec 7.11).
    pub legacy_keys: bool,
    pub crash_log: PathBuf,
    /// Project root (Spec 4.1): search and file lists start here.
    pub root: PathBuf,
    pub(crate) symbols: crate::symindex::SymbolIndex,
    pub(crate) recent: Vec<PathBuf>,
    pub(crate) recent_file: PathBuf,
    /// Time of a lone Shift press: a second one within 300 ms opens Search Everywhere.
    pub last_shift: Option<Instant>,
    pub(crate) mru: Vec<PathBuf>,
    pub(crate) pending: Option<KeyStroke>,
    pub(crate) status: Option<(String, bool)>,
    pub(crate) journal_dir: PathBuf,
    pub(crate) history: LocalHistory,
    pub(crate) quit: bool,
    pub(crate) quit_armed: bool,
    /// File whose tab closes on the next close request although saving failed (its journal keeps the text).
    pub(crate) close_armed: Option<PathBuf>,
    /// File whose conflict is resolved on the next R/K although Local History could not keep
    /// the version that gets replaced.
    pub(crate) unbacked_armed: Option<(PathBuf, char)>,
    pub(crate) last_sync: Instant,
    pub(crate) last_stamp_check: Instant,
    pub(crate) layout: Layout,
    pub(crate) mouse: Mouse,
    pub lsp: Lsp,
    /// Wakes the event loop from background work (project search).
    pub waker: Option<Waker>,
    pub completion: Option<crate::completion::CompletionState>,
    pub signature: Option<crate::completion::SignatureState>,
    pub problems: Option<crate::overlay::ProblemsState>,
    /// Project tree tool window (Alt+1).
    pub tree: crate::overlay::TreeState,
    pub notes: crate::notes::NotesState,
    /// Notes panel on the right (Spec 7.7).
    pub side: crate::side::SideState,
    /// The terminal shows pictures (kitty graphics protocol).
    pub graphics: bool,
    /// Picture wanted by the last frame and picture on screen: note path and cell area.
    pub(crate) image_want: Option<(PathBuf, ratatui::layout::Rect)>,
    pub(crate) image_shown: Option<(PathBuf, ratatui::layout::Rect)>,
    /// PBM/XBM block graphics: the picture window and the shown picture note.
    #[cfg(feature = "media")]
    pub(crate) pictures: crate::media::Pictures,
    /// Terminal tool window (Alt+F12).
    pub term: crate::terminal::TermState,
    /// Run window (Alt+4), build and program.
    pub run: crate::run::RunState,
    /// Breakpoints, debug session and Debug window (Alt+5).
    pub debug: crate::debug::DebugState,
    /// Repository, file states, running commit or push (Spec 11.5).
    pub git: crate::git::GitState,
    /// Vim mode (Spec 11.6).
    pub vim: crate::vim::VimState,
    /// Own actions (`[tools.<name>]`): the one running in the background.
    pub tools: crate::tools::ToolState,
    pub(crate) file_undo: Vec<crate::fileops::FileUndo>,
    /// Tree clipboard: path and whether it was cut.
    pub(crate) tree_clip: Option<(PathBuf, bool)>,
    pub(crate) trash: myde_core::fileops::Trash,
    /// Document versions when a server command (code action) was sent; its edits must match them.
    #[cfg(feature = "lsp")]
    pub(crate) command_versions: Option<Vec<(PathBuf, u64)>>,
    /// Introduce Variable: the server's edit is pending; once applied, rename the new name.
    #[cfg(feature = "lsp")]
    pub(crate) rename_after_edit: bool,
    /// Shift+F6 waits for the server: keys typed meanwhile, replayed once the rename starts.
    #[cfg(feature = "lsp")]
    pub(crate) rename_wait: Option<crate::refactor::RenameWait>,
    /// Usage highlighting: caret place (file, position, version), since when, already asked.
    #[cfg(feature = "lsp")]
    pub(crate) usage_rest: Option<((PathBuf, usize, u64), Instant, bool)>,
    /// Safe Delete found uses at this place (file, position, version): pressed again, it deletes.
    #[cfg(feature = "lsp")]
    pub(crate) safe_delete_armed: Option<(PathBuf, usize, u64)>,
    /// gcc checking a file without clangd (Spec 15.2): file, version, its output once done.
    #[cfg(feature = "lsp")]
    pub(crate) syntax_job: Option<(PathBuf, u64, std::sync::mpsc::Receiver<crate::offline::Checked>)>,
    /// Problems of `[lint.<id>]` checkers already shown (each only once).
    #[cfg(feature = "lsp")]
    pub(crate) lint_noted: std::collections::HashSet<String>,
    /// Parameter name hints shown (setting, switchable for the session).
    pub(crate) inlay_hints: bool,
    pub(crate) back: Vec<(PathBuf, usize)>,
    pub(crate) forward: Vec<(PathBuf, usize)>,
    /// Bookmarks of files without a tab and the project's list file (Spec 12.1).
    pub(crate) bookmarks: crate::bookmarks::BookmarkState,
    /// Recent jump and edit places (Spec 12.1).
    pub(crate) places: crate::places::PlacesState,
    /// A running Alt+/ cycle.
    pub(crate) hippie: Option<crate::hippie::Cycle>,
    /// Failures and switched-off components (crate::health).
    pub health: crate::health::Health,
}

/// Wakes the event loop from a background thread.
pub type Waker = std::sync::Arc<dyn Fn() + Send + Sync>;

/// The language server command of each built-in language that has one (Spec 11.2): `[lsp] command`
/// for C and C++, `[lsp.<id>] command` or the table's default for the others. An empty command
/// keeps that server off, as does the switched-off `lsp` feature.
/// A server that may run project code and is not named in the settings stays off (`gated`).
fn server_commands(config: &Config) -> (Vec<(&'static str, Vec<String>)>, Vec<&'static str>) {
    let on = crate::features::on(crate::features::Feature::Lsp, config);
    let mut gated = Vec::new();
    let cmds = myde_core::lang::all()
        .into_iter()
        .filter(|l| !l.server.is_empty())
        .map(|l| {
            let own = config.lsp.languages.get(l.id).map(|c| c.command.clone());
            let cmd = match own {
                _ if !on => Vec::new(),
                Some(c) => c,
                None if l.id == "c" || l.id == "cpp" => config.lsp.command.clone(),
                None if l.server_runs_code => {
                    gated.push(l.id);
                    Vec::new()
                }
                None => l.server.iter().map(|s| s.to_string()).collect(),
            };
            (l.id, cmd)
        })
        .collect();
    (cmds, gated)
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn age(ms: u64, now: u64) -> String {
    let s = now.saturating_sub(ms) / 1000;
    match s {
        0..60 => format!("vor {s} s"),
        60..3600 => format!("vor {} min", s / 60),
        3600..86400 => format!("vor {} h", s / 3600),
        _ => format!("vor {} Tagen", s / 86400),
    }
}

const JOURNAL_SYNC: Duration = Duration::from_millis(200);
const STAMP_CHECK: Duration = Duration::from_secs(1);

impl App {
    pub fn new(opts: Options) -> Self {
        let state_err =
            (!myde_core::paths::writable(&opts.state_dir)).then(|| myde_core::paths::NO_BACKUPS.to_string());
        let (config, cfg_err) = Config::load(&opts.config_dir);
        // Before any file is opened: decides the language of every path from now on.
        myde_core::lang::set_associations(config.files.associations.iter().map(|(p, l)| (p.as_str(), l.as_str())));
        let inlay_hints = config.editor.inlay_hints;
        let theme = Theme::darcula().with_overrides(&config.theme.colors).0;
        let (keymap, km_err) = Keymap::load_file(&opts.config_dir.join("keymap.xml"));
        let use_templates = crate::features::on(crate::features::Feature::Templates, &config);
        let (templates, tpl_err) =
            if use_templates { Templates::load(&opts.config_dir) } else { (Templates::default(), None) };
        // `a.c:12:5` copied from a compiler message opens a.c there.
        let places: Vec<_> = opts.files.iter().map(|f| myde_core::paths::file_place(f)).collect();
        let files: Vec<PathBuf> = places.iter().map(|(f, _)| myde_core::paths::clean(f)).collect();
        let root = match files.first() {
            Some(f) => project_root(f),
            None => std::env::current_dir().unwrap_or_default(),
        };
        let (cmds, gated) = server_commands(&config);
        let lsp = Lsp::new(cmds, gated, root.clone());
        let history = LocalHistory::new(
            opts.state_dir.join("history").join(hash_path(&root)),
            config.history.max_versions,
            config.history.max_mb.saturating_mul(1024 * 1024),
        );
        let now = Instant::now();
        let tree_open = opts.files.is_empty() || opts.files.iter().any(|f| f.is_dir());
        let recent_file = opts.state_dir.join("recent").join(format!("{}.txt", hash_path(&root)));
        let bookmarks_file = opts.state_dir.join("bookmarks").join(format!("{}.txt", hash_path(&root)));
        let places_file = opts.state_dir.join("places").join(format!("{}.txt", hash_path(&root)));
        #[cfg(feature = "run")]
        let auto_builds = opts.state_dir.join("autobuilds").join(format!("{}.txt", hash_path(&root)));
        let clipboard = Clipboard::new(opts.system_clipboard).with_commands(&config.clipboard);
        let mut app = App {
            docs: Vec::new(),
            active: 0,
            keymap,
            settings: config.settings(),
            saved_config: config.clone(),
            config,
            config_dir: opts.config_dir.clone(),
            templates,
            glossary: Vec::new(),
            theme,
            overlay: Overlay::None,
            clipboard,
            last_query: Query::default(),
            last_path_query: Query::default(),
            hint: None,
            hint_read: false,
            legacy_keys: false,
            crash_log: opts.state_dir.join("crash.log"),
            mru: Vec::new(),
            pending: None,
            status: None,
            journal_dir: opts.state_dir.join("journal"),
            history,
            lsp,
            waker: None,
            completion: None,
            signature: None,
            problems: None,
            tree: crate::overlay::TreeState {
                tree: myde_core::tree::FileTree::new(root.clone()),
                open: tree_open,
                focused: false,
                selected: 0,
                speed: String::new(),
                first: 0,
                refreshed: now,
                last_click: None,
            },
            notes: crate::notes::NotesState::new(&opts.config_dir, Some(&root)),
            side: Default::default(),
            graphics: false,
            image_want: None,
            image_shown: None,
            #[cfg(feature = "media")]
            pictures: Default::default(),
            term: Default::default(),
            run: Default::default(),
            debug: Default::default(),
            git: Default::default(),
            vim: Default::default(),
            tools: Default::default(),
            file_undo: Vec::new(),
            tree_clip: None,
            trash: myde_core::fileops::Trash::new(opts.state_dir.join("trash"), myde_core::fileops::TRASH_MAX),
            #[cfg(feature = "lsp")]
            command_versions: None,
            #[cfg(feature = "lsp")]
            rename_after_edit: false,
            #[cfg(feature = "lsp")]
            rename_wait: None,
            #[cfg(feature = "lsp")]
            usage_rest: None,
            #[cfg(feature = "lsp")]
            safe_delete_armed: None,
            #[cfg(feature = "lsp")]
            syntax_job: None,
            #[cfg(feature = "lsp")]
            lint_noted: Default::default(),
            inlay_hints,
            back: Vec::new(),
            forward: Vec::new(),
            quit: false,
            quit_armed: false,
            close_armed: None,
            unbacked_armed: None,
            last_sync: now,
            last_stamp_check: now,
            layout: Layout::default(),
            mouse: Mouse::default(),
            root,
            symbols: Default::default(),
            recent: crate::goto::load_recent(&recent_file),
            recent_file,
            bookmarks: crate::bookmarks::BookmarkState::load(bookmarks_file),
            places: crate::places::PlacesState::load(places_file),
            hippie: None,
            last_shift: None,
            health: Default::default(),
        };
        // Switched off in the settings: the built-in notes are not shown.
        #[cfg(feature = "embedded-notes")]
        if !app.feature_on(crate::features::Feature::EmbeddedNotes) {
            app.notes.notes.set_embedded(Vec::new());
        }
        for (f, (_, place)) in files.iter().zip(&places).filter(|(f, _)| !f.is_dir()) {
            app.open(f);
            if let Some((line, col)) = *place {
                let at = |n: usize| u32::try_from(n.saturating_sub(1)).unwrap_or(u32::MAX);
                let pos = (at(line), at(col));
                app.go_to_place_in(f.clone(), pos, myde_core::textpos::Enc::Utf32);
            }
        }
        let ignored_err = std::env::var_os("MYDE_CONFIG_DIR")
            .is_none()
            .then(myde_core::paths::exe_dir)
            .flatten()
            .and_then(|d| myde_core::paths::ignored_bundled_config(Some(&d)))
            .map(|bad| format!("{} wird ignoriert (für andere beschreibbar) – myde --check", bad.display()));
        #[cfg(feature = "run")]
        {
            app.run.auto_builds = auto_builds;
        }
        app.bind_tools();
        if let Some(e) = state_err.or(ignored_err).or(cfg_err).or(km_err).or(tpl_err) {
            app.set_error(e);
        }
        app.lsp.ensure_started(&app.docs);
        app.git_start();
        app.vim_start();
        app.check_recovery();
        app
    }

    // ---- documents ----

    pub fn open(&mut self, path: &Path) {
        let path = myde_core::paths::clean(path);
        let path = path.as_path();
        if let Some(i) = self.docs.iter().position(|d| d.doc.path == path) {
            self.activate(i);
            return;
        }
        // Notes open as notes (read-only), also from Recent Files; notes inside the project are
        // ordinary files when opened from the project tree (Spec 7.7).
        if !path.starts_with(self.root.join("notes")) {
            if let Some(rel) = self.note_rel(path) {
                self.open_note(&rel);
                return;
            }
        }
        match fileio::load(path) {
            Ok(l) => {
                if let Some(dv) = l.binary.then(|| self.binary_view(path)).flatten() {
                    self.docs.push(dv);
                    self.activate(self.docs.len() - 1);
                    return;
                }
                let mixed = l.mixed_endings;
                let doc = Document::from_loaded(path.to_path_buf(), l);
                if let Some(r) = &doc.read_only {
                    self.set_status(format!("{}: {r}", path.display()));
                } else if mixed {
                    let le = doc.line_ending.label();
                    self.set_status(format!(
                        "{}: gemischte Zeilenenden – Speichern schreibt alle als {le}",
                        path.display()
                    ));
                }
                self.docs.push(DocView::new(doc));
                self.restore_breakpoints(self.docs.len() - 1);
                self.restore_bookmarks(self.docs.len() - 1);
                self.isolate(Part::Lsp, |a| a.lsp.ensure_started(&a.docs));
                self.activate(self.docs.len() - 1);
            }
            Err(e) => self.set_error(format!("{}: {e}", path.display())),
        }
    }

    /// Loads `path` as a tab without switching to it (Replace in Path); returns its index.
    pub fn open_background(&mut self, path: &Path) -> Option<usize> {
        let path = myde_core::paths::clean(path);
        let path = path.as_path();
        if let Some(i) = self.docs.iter().position(|d| d.doc.path == path) {
            return Some(i);
        }
        match fileio::load(path) {
            Ok(l) => {
                self.docs.push(DocView::new(Document::from_loaded(path.to_path_buf(), l)));
                self.restore_breakpoints(self.docs.len() - 1);
                self.restore_bookmarks(self.docs.len() - 1);
                self.isolate(Part::Lsp, |a| a.lsp.ensure_started(&a.docs));
                Some(self.docs.len() - 1)
            }
            Err(e) => {
                self.set_error(format!("{}: {e}", path.display()));
                None
            }
        }
    }

    pub fn activate(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        if i != self.active {
            self.save_doc(self.active);
        }
        if i != self.active {
            self.completion = None;
            self.signature = None;
        }
        // A file shown in the editor takes the keys back from the terminal, the Run window and the notes.
        self.term.focused = false;
        self.run.focused = false;
        self.debug.focused = false;
        self.notes.focused = false;
        if self.docs[i].side {
            self.side.hidden = false;
        }
        self.active = i;
        let p = self.docs[i].doc.path.clone();
        self.mru.retain(|x| *x != p);
        self.mru.insert(0, p);
        self.note_recent(self.docs[i].doc.path.clone());
        self.docs[i].view.follow = true;
    }

    pub fn close_active(&mut self) {
        self.finish_inplace_renames();
        if self.docs.is_empty() {
            return;
        }
        let saved = self.save_doc(self.active);
        if !saved {
            // A save that keeps failing (folder gone, disk full) must not pin the tab forever: the
            // second close request closes it, the journal keeps the text for recovery at the next start.
            let dv = &self.docs[self.active];
            if dv.journal.is_none() {
                if self.status.is_none() {
                    let msg = format!("{} ist nicht gespeichert und nur im Speicher – erst Ctrl+S", dv.title());
                    self.set_error(msg);
                }
                return;
            }
            if self.close_armed.as_ref() != Some(&dv.doc.path) {
                self.close_armed = Some(dv.doc.path.clone());
                let msg = self.status.take().map_or_else(|| "Nicht gespeichert".to_string(), |s| s.0);
                // The way out first: a narrow status bar cuts the end.
                self.set_error(format!("Nochmals schließen: trotzdem schließen (Journal behält den Text) – {msg}"));
                return;
            }
        }
        self.close_armed = None;
        let dv = self.docs.remove(self.active);
        self.remember_breakpoints(&dv);
        self.remember_bookmarks(&dv);
        self.mru.retain(|p| *p != dv.doc.path);
        if let Some(j) = dv.journal {
            if saved {
                let _ = j.discard();
            }
        }
        self.overlay = Overlay::None;
        self.completion = None;
        self.signature = None;
        // The same area keeps the focus while it has tabs (Spec 7.7).
        self.active = self.shown_in(dv.side).or_else(|| self.shown_in(!dv.side)).unwrap_or(0);
        if let Some(dv) = self.docs.get_mut(self.active) {
            dv.view.follow = true;
            if dv.side {
                self.side.hidden = false;
            }
        }
    }

    /// Next or previous tab of the focused area.
    pub fn cycle_tab(&mut self, delta: isize) {
        let Some(side) = self.active_doc().map(|d| d.side) else { return };
        let area: Vec<usize> = (0..self.docs.len()).filter(|&i| self.docs[i].side == side).collect();
        let Some(at) = area.iter().position(|&i| i == self.active) else { return };
        let n = area.len() as isize;
        self.activate(area[(at as isize + delta).rem_euclid(n) as usize]);
    }

    /// Ctrl+Tab: the previously used tab of the focused area.
    pub fn switch_recent(&mut self) {
        let Some(cur) = self.active_doc().map(|d| (d.side, d.doc.path.clone())) else { return };
        let target = self
            .mru
            .iter()
            .filter(|p| **p != cur.1)
            .find_map(|p| self.docs.iter().position(|d| d.doc.path == *p && d.side == cur.0));
        if let Some(i) = target {
            self.activate(i);
        }
    }

    pub fn active_doc(&self) -> Option<&DocView> {
        self.docs.get(self.active)
    }

    /// The editor settings for the active file (`DocView::settings`): its `.editorconfig`, tabs in
    /// Makefiles, Go and files already indented with tabs, whatever `use_tabs` says.
    pub fn doc_settings(&self) -> Settings {
        self.active_doc().map_or_else(|| self.settings.clone(), |d| d.settings(&self.settings))
    }

    // ---- status ----

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into().replace('\n', " "), false));
    }

    pub fn set_error(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into().replace('\n', " "), true));
    }

    /// Puts `text` (a message, documentation, console output) on the clipboard; the status names `what`.
    pub(crate) fn copy_text(&mut self, text: String, what: &str) {
        if text.trim().is_empty() {
            self.set_status("Nichts zu kopieren");
            return;
        }
        self.clipboard.set(text, false);
        self.set_status(format!("{what} kopiert"));
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_ref().map(|s| s.0.as_str())
    }

    /// "clangd nicht bereit" with the server of the active file.
    pub(crate) fn not_ready(&self) -> String {
        let name = self.active_doc().map_or_else(|| "Sprachserver".into(), |d| self.lsp.name_for(&d.doc.path));
        format!("{name} nicht bereit")
    }

    /// The C/C++ check without a server (gcc, offline.rs) reads compile_flags.txt anew on each
    /// run but runs only after an edit: once the flags changed, every C/C++ file is checked again.
    pub(crate) fn recheck_c_files(&mut self) {
        for dv in self.docs.iter_mut().filter(|dv| matches!(dv.doc.lang.id, "c" | "cpp")) {
            dv.syntax_version = None;
        }
    }

    // ---- saving, journal, external changes ----

    /// Saves document `i` if dirty. Returns false on failure or conflict.
    pub fn save_doc(&mut self, i: usize) -> bool {
        let Some(dv) = self.docs.get_mut(i) else { return true };
        if !dv.doc.is_dirty() || dv.doc.read_only.is_some() {
            return true;
        }
        if dv.conflict {
            return false;
        }
        if fileio::stamp(&dv.doc.path).ok() != dv.doc.stamp {
            dv.conflict = true;
            self.raise_conflict(i);
            return false;
        }
        // `.editorconfig` read per save (not per key): it may have changed since the file was opened.
        if crate::editorconfig::final_newline(&dv.doc.path) {
            dv.doc.ensure_final_newline();
        }
        let content = dv.doc.contents();
        let path = dv.doc.path.clone();
        // The text on disk goes to Local History before the first save of this tab overwrites
        // it (later saves are snapshots already): an accidental edit that autosave wrote must
        // stay recoverable after the session, not only through undo. A failure here must not
        // block saving; the snapshot of the new text below reports a broken history.
        if !dv.disk_kept && dv.doc.stamp.is_some() {
            if let Ok(l) = fileio::load(&path) {
                if l.stamp.is_some() && l.read_only.is_none() {
                    let _ = self.history.snapshot(&path, &l.line_ending.apply(&l.text), now_ms());
                }
            }
        }
        let make = dv.doc.lang.syntax == myde_core::lang::Syntax::Make;
        // A char Latin-1 cannot hold (e.g. €): UTF-8 keeps every char, and says so. The document
        // switches only once that save worked, else a later save would convert silently.
        let encoded = dv.doc.encoding.encode(&content);
        let to_utf8 = encoded.is_none();
        let bytes = encoded.unwrap_or_else(|| content.clone().into_bytes());
        match fileio::save_atomic(&path, &bytes) {
            Ok(stamp) => {
                let mut note = None;
                if to_utf8 {
                    dv.doc.encoding = fileio::Encoding::Utf8;
                    note = Some(format!(
                        "{} enthält Zeichen außerhalb von ISO-8859-1 – jetzt als UTF-8 gespeichert",
                        dv.title()
                    ));
                }
                // An earlier failure of this file (disk full, write-protected) must not stay on
                // screen as if saving still failed once autosave got it written.
                let failed = format!(" – {}", path.display());
                if self
                    .status
                    .as_ref()
                    .is_some_and(|s| s.1 && s.0.starts_with("Speichern fehlgeschlagen") && s.0.ends_with(&failed))
                {
                    self.status = Some((format!("{} gespeichert", dv.title()), false));
                }
                dv.doc.mark_saved(stamp);
                dv.disk_kept = true;
                if let Some(j) = dv.journal.take() {
                    let _ = j.discard();
                }
                for p in dv.orphans.drain(..) {
                    let _ = std::fs::remove_file(p);
                }
                if let Err(e) = self.history.snapshot(&path, &content, now_ms()) {
                    self.set_error(format!("Local History: {e}"));
                }
                // Spaces before a recipe (pasted, or from another editor): make would stop there.
                let note = note.or_else(|| {
                    let lines =
                        make.then(|| myde_core::edit::make_space_recipes(&content)).filter(|l| !l.is_empty())?;
                    let list: Vec<String> = lines.iter().take(5).map(usize::to_string).collect();
                    Some(format!(
                        "Makefile: Zeile {}{} beginnt mit Leerzeichen statt Tab – make bricht dort ab \
                         (Tab am Zeilenanfang setzen)",
                        list.join(", "),
                        if lines.len() > 5 { " …" } else { "" }
                    ))
                });
                if let Some(n) = note {
                    self.set_error(n);
                }
                // Isolated: a panic in the language server part must not stop saving the others.
                self.isolate(Part::Lsp, |a| a.lsp.saved(&path, &a.docs));
                if path.file_name().is_some_and(|n| n == "compile_flags.txt") {
                    self.recheck_c_files();
                }
                self.git_saved();
                self.save_bookmarks();
                self.save_places();
                if self.is_config_file(&path) {
                    self.reload_config();
                } else {
                    self.reload_other_settings(&path);
                }
                if path.file_name().is_some_and(|n| n == ".editorconfig") {
                    for dv in &mut self.docs {
                        dv.editorconfig = crate::editorconfig::Indent::of(&dv.doc.path);
                    }
                }
                true
            }
            Err(e) => {
                self.set_error(format!("Speichern fehlgeschlagen: {e} – {}", path.display()));
                false
            }
        }
    }

    /// Asks how to resolve an external change, unless another dialog is open.
    pub fn raise_conflict(&mut self, i: usize) {
        if matches!(self.overlay, Overlay::None | Overlay::Find(_)) {
            self.overlay = Overlay::ExternalChange(i);
        } else if let Some(dv) = self.docs.get(i) {
            let msg = format!("{} wurde extern geändert – Ctrl+S entscheidet", dv.title());
            self.set_error(msg);
        }
    }

    pub fn save_all(&mut self) -> bool {
        let mut ok = true;
        for i in 0..self.docs.len() {
            ok &= self.save_doc(i);
        }
        ok
    }

    /// Ctrl+S on a tab without a file (a new empty one, or deleted by another program) creates it,
    /// also when nothing was typed: "saved" must mean that the file is there.
    pub fn create_missing(&mut self) -> bool {
        let Some(dv) = self.docs.get_mut(self.active) else { return true };
        let missing = fileio::stamp(&dv.doc.path).is_err_and(|e| fileio::is_missing(&e));
        if !missing || dv.doc.is_dirty() || dv.doc.read_only.is_some() {
            return true;
        }
        dv.doc.mark_missing();
        let saved = self.save_doc(self.active);
        if !saved {
            // Without a journal an unsaved tab cannot be closed.
            self.docs[self.active].doc.unmark_missing();
        }
        saved
    }

    /// Writes pending changes to the journals and invalidates highlighting. Call after every event.
    pub fn after_event(&mut self) {
        // Keys go to the focused tab: it must never sit in a hidden panel (Spec 7.7).
        if self.active_doc().is_some_and(|d| d.side) {
            self.side.hidden = false;
        }
        let mut errors = Vec::new();
        let mut changed = false;
        let mut renamed = Vec::new();
        let mut edited = Vec::new();
        let active = self.active;
        for (i, dv) in self.docs.iter_mut().enumerate() {
            let log = dv.doc.drain_log();
            // An in-place rename follows its session; once that ended (another tab, the caret left
            // the name, a click, an edit elsewhere) it is committed below.
            if let (Some(r), Some(s)) = (dv.rename.as_mut(), &dv.template) {
                r.places = s.places().to_vec();
                r.name = crate::fields::place_text(dv.doc.rope(), r.places[0]);
                if i != self.active {
                    dv.template = None;
                }
            }
            // `actions::edit_op` maps the session per edit; other edits (undo, reload, formatting) end it.
            if let Some(s) = &dv.template {
                let p = dv.doc.sels().primary();
                if !s.contains(p.from()) || !s.contains(p.to()) {
                    // The caret left the field: end the session and drop its extra carets.
                    dv.template = None;
                    dv.doc.set_sels(Selections::single(p));
                }
            }
            if dv.rename.is_some() && dv.template.is_none() {
                renamed.push(i);
            }
            if log.is_empty() {
                continue;
            }
            changed = true;
            self.vim.map_marks(&dv.doc.path, &log);
            edited.push((i, dv.doc.path.clone(), log.clone(), i == active));
            let min_from = log.iter().flatten().map(|c| c.from).min().unwrap_or(0);
            let rope = dv.doc.rope();
            dv.hl.invalidate_from(rope.char_to_line(min_from.min(rope.len_chars())));
            for d in &mut dv.diags {
                d.from = map_through(&log, d.from, Assoc::After);
                d.to = map_through(&log, d.to, Assoc::Before).max(d.from);
            }
            for s in &mut dv.sem {
                s.0 = map_through(&log, s.0, Assoc::After);
                s.1 = map_through(&log, s.1, Assoc::Before).max(s.0);
            }
            dv.sem.retain(|s| s.1 > s.0);
            if !dv.doc.is_dirty() {
                continue;
            }
            let failed = match dv.journal.as_mut() {
                Some(j) => log.iter().try_for_each(|c| j.append(c)).err(),
                // A new journal starts from the current text, so it already contains `log`.
                None => match Journal::create(&self.journal_dir, &dv.doc.path, &dv.doc.rope().to_string()) {
                    Ok(j) => {
                        dv.journal = Some(j);
                        for p in dv.orphans.drain(..) {
                            let _ = std::fs::remove_file(p);
                        }
                        None
                    }
                    Err(e) => Some(e),
                },
            };
            if let Some(e) = failed {
                // Keep the old file: its valid prefix is still the best recovery we have.
                if let Some(j) = dv.journal.take() {
                    dv.orphans.push(j.path().to_path_buf());
                }
                errors.push(e.to_string());
            }
        }
        // Any buffer change (edit, undo, revert, restore) needs a fresh quit confirmation.
        if changed {
            self.quit_armed = false;
        }
        if let Some(e) = errors.pop() {
            self.set_error(format!("Journal: {e}"));
        }
        for i in 0..self.docs.len() {
            let log = edited.iter().find(|e| e.0 == i).map_or(&[][..], |e| e.2.as_slice());
            self.folds_after_event(i, log);
            #[cfg(feature = "lsp")]
            self.usages_after_event(i, log);
            #[cfg(feature = "lsp")]
            self.inlays_after_event(i, log);
        }
        #[cfg(feature = "lsp")]
        self.safe_delete_after_event();
        #[cfg(feature = "lsp")]
        self.signature_after_event();
        for (_, path, log, active) in edited {
            self.places_after_edit(&path, &log, active);
        }
        if !renamed.is_empty() {
            for i in renamed {
                self.commit_inplace_rename(i);
            }
            return self.after_event();
        }
        self.vim_sync();
        self.isolate(Part::Lsp, |a| a.lsp.sync(&a.docs));
    }

    /// Background work of every component; each runs isolated (crate::health), so a failing one
    /// never stops autosave, the journal or the others.
    pub fn tick(&mut self, now: Instant) {
        self.isolate(Part::Lsp, |a| {
            a.lsp.tick(now);
            #[cfg(feature = "lsp")]
            a.drop_lost_requests();
            #[cfg(feature = "lsp")]
            a.tick_rename_wait(now);
            a.lsp.ensure_started(&a.docs);
            a.request_semantic(now);
            #[cfg(feature = "lsp")]
            a.tick_usages(now);
            #[cfg(feature = "lsp")]
            a.request_inlays(now);
            #[cfg(feature = "lsp")]
            a.tick_syntax(now);
        });
        let idle = self.config.editor.autosave_idle();
        for i in 0..self.docs.len() {
            let due = self.docs[i].last_edit.is_some_and(|t| now.saturating_duration_since(t) >= idle);
            if due {
                let ok = self.save_doc(i);
                self.docs[i].last_edit = if ok { None } else { Some(now) };
            }
        }
        if now.saturating_duration_since(self.last_sync) >= JOURNAL_SYNC {
            for dv in &mut self.docs {
                if let Some(j) = &mut dv.journal {
                    let _ = j.sync();
                }
            }
            self.last_sync = now;
        }
        if now.saturating_duration_since(self.last_stamp_check) >= STAMP_CHECK {
            self.last_stamp_check = now;
            self.check_external(now);
        }
        self.isolate(Part::Tree, |a| a.tick_tree(now));
        self.isolate(Part::Notes, |a| a.tick_notes(now));
        #[cfg(feature = "media")]
        self.isolate(Part::Notes, |a| a.tick_preview(now));
        #[cfg(feature = "find-in-path")]
        self.isolate(Part::FindInPath, |a| a.poll_find_path(now));
        self.poll_consoles(now);
        self.isolate(Part::Tools, App::tick_tools);
        self.isolate(Part::Git, |a| a.tick_git(now));
        // A commit or push started before Git was switched off still ends (and quitting stops waiting).
        if self.health.is_disabled(Part::Git) {
            self.poll_git_task();
        }
    }

    fn check_external(&mut self, now: Instant) {
        let (mut gone, mut hint) = (Vec::new(), "");
        for i in 0..self.docs.len() {
            let dv = &mut self.docs[i];
            // A PDF or image tab shows derived text: the file itself is never loaded into it.
            if dv.conflict || dv.note == Some(crate::notes::NoteLock::Derived) {
                continue;
            }
            let disk = match fileio::stamp(&dv.doc.path) {
                Ok(s) => Some(s),
                Err(e) if fileio::is_missing(&e) => None,
                Err(_) => continue,
            };
            if disk == dv.doc.stamp {
                dv.lost = None;
                // `chmod +w` changes neither time nor size.
                if dv.doc.read_only.as_deref() == Some(fileio::PROTECTED) && !fileio::write_protected(&dv.doc.path) {
                    dv.doc.read_only = None;
                    let msg = format!("{} ist nicht mehr schreibgeschützt", dv.title());
                    self.set_status(msg);
                }
                continue;
            }
            if dv.lost == Some(disk) {
                continue;
            }
            if dv.doc.is_dirty() {
                // A dialog popping up while typing would take the next letter (r, k) as its answer.
                // A deleted file is asked about by the next save.
                let typing = dv.last_edit.is_some_and(|t| now.saturating_duration_since(t) < STAMP_CHECK);
                if disk.is_none() || typing {
                    continue;
                }
                dv.conflict = true;
                self.raise_conflict(i);
                return;
            }
            if disk.is_none() {
                gone.push(dv.title());
                dv.lost = Some(disk);
                if dv.doc.read_only.is_none() {
                    hint = " – Ctrl+S legt neu an";
                }
            } else if !self.reload(i) {
                self.docs[i].lost = Some(disk);
            }
        }
        if !gone.is_empty() {
            self.set_error(format!("Extern gelöscht oder verschoben: {}{hint}", gone.join(", ")));
        }
    }

    /// Replaces the buffer with the disk version; unsaved edits go to Local History first. `false`
    /// when the buffer stays as it is.
    pub fn reload(&mut self, i: usize) -> bool {
        if self.docs.get(i).is_some_and(|d| d.hex.is_some()) {
            return self.reload_hex(i);
        }
        let Some(dv) = self.docs.get_mut(i) else { return false };
        let l = match fileio::load(&dv.doc.path) {
            Ok(l) => l,
            Err(e) => {
                self.set_error(format!("Neu laden fehlgeschlagen: {e}"));
                return false;
            }
        };
        let Some(stamp) = l.stamp else {
            // Deleted on disk: "reloading" would empty the buffer, the only copy left.
            let msg = format!("{} wurde gelöscht – Ctrl+S und K legt sie mit diesem Text neu an", dv.title());
            self.set_error(msg);
            return false;
        };
        if dv.doc.is_dirty() {
            if let Err(e) = self.history.snapshot(&dv.doc.path, &dv.doc.contents(), now_ms()) {
                if !self.confirm_unbacked(i, &e, 'R') {
                    return false;
                }
            }
        }
        let Some(dv) = self.docs.get_mut(i) else { return false };
        dv.conflict = false;
        dv.end_sessions();
        dv.doc.read_only = None;
        let _ = dv.doc.replace_all(&l.text);
        dv.doc.line_ending = l.line_ending;
        dv.doc.encoding = l.encoding;
        dv.doc.read_only = l.read_only;
        if dv.note == Some(crate::notes::NoteLock::Locked) {
            dv.doc.read_only = Some(crate::notes::NOTE_RO.to_string());
        }
        dv.doc.mark_saved(stamp);
        dv.editorconfig = crate::editorconfig::Indent::of(&dv.doc.path);
        // Not in Local History yet: the next save keeps it first.
        dv.disk_kept = false;
        if let Some(j) = dv.journal.take() {
            let _ = j.discard();
        }
        dv.last_edit = None;
        let msg = format!("{} wurde extern geändert und neu geladen", dv.title());
        self.git_saved();
        self.set_status(msg);
        true
    }

    /// Conflict resolved in favour of the buffer: overwrite the file.
    pub fn keep_mine(&mut self, i: usize) {
        if let Some(dv) = self.docs.get_mut(i) {
            // The external version goes to Local History before it is overwritten.
            if let Ok(l) = fileio::load(&dv.doc.path) {
                if l.stamp.is_some() {
                    if let Err(e) = self.history.snapshot(&dv.doc.path, &l.line_ending.apply(&l.text), now_ms()) {
                        if !self.confirm_unbacked(i, &e, 'K') {
                            return;
                        }
                    }
                }
            }
            let Some(dv) = self.docs.get_mut(i) else { return };
            dv.conflict = false;
            dv.doc.stamp = fileio::stamp(&dv.doc.path).ok();
        }
        self.save_doc(i);
    }

    /// Local History could not keep the version a conflict resolution replaces: the first try
    /// only warns (the conflict stays open), the same choice again goes ahead.
    fn confirm_unbacked(&mut self, i: usize, e: &std::io::Error, choice: char) -> bool {
        let armed = (self.docs[i].doc.path.clone(), choice);
        if self.unbacked_armed.as_ref() == Some(&armed) {
            self.unbacked_armed = None;
            return true;
        }
        self.unbacked_armed = Some(armed);
        self.set_error(format!(
            "Abgebrochen – Local History kann die ersetzte Version nicht sichern ({e}); Ctrl+S, dann nochmals {choice}: trotzdem"
        ));
        false
    }

    // ---- quitting ----

    pub fn request_quit(&mut self) {
        self.finish_inplace_renames();
        // Always try to save again: an earlier failure may be fixed by now.
        let saved = self.save_all();
        if self.quit_armed || saved && !self.git_busy() {
            self.save_places();
            self.quit = true;
            return;
        }
        self.quit_armed = true;
        if saved {
            self.overlay = Overlay::Message(
                "Git arbeitet noch (Commit oder Push).\nBeim Beenden kann er abbrechen.\n\nErneut Ctrl+Shift+Q: trotzdem beenden · Esc: zurück"
                    .to_string(),
            );
            return;
        }
        let unprotected: Vec<String> =
            self.docs.iter().filter(|d| d.doc.is_dirty() && d.journal.is_none()).map(DocView::title).collect();
        let quit = self.key_hint("Exit", "Ctrl+Shift+Q");
        let text = if unprotected.is_empty() {
            format!(
                "Nicht alle Dateien konnten gespeichert werden.\nDie Änderungen bleiben im Journal und werden beim\nnächsten Start zur Wiederherstellung angeboten.\n\nErneut {quit}: trotzdem beenden · Esc: zurück"
            )
        } else {
            format!(
                "ACHTUNG: Änderungen an {} sind NUR im Speicher\n(Speichern und Journal sind fehlgeschlagen, z. B. Platte voll).\nBitte nicht beenden: Ursache beheben und erneut speichern.\n\nErneut {quit}: trotzdem beenden (Änderungen gehen verloren) · Esc: zurück",
                unprotected.join(", ")
            )
        };
        let git = if self.git_busy() { "Git arbeitet noch (Commit oder Push).\n" } else { "" };
        self.overlay = Overlay::Message(format!("{git}{text}"));
    }

    /// Signal or lost terminal: save what we can, flush journals, exit.
    pub fn force_quit(&mut self) {
        self.finish_inplace_renames();
        self.after_event();
        self.save_all();
        for dv in &mut self.docs {
            if let Some(j) = &mut dv.journal {
                let _ = j.sync();
            }
        }
        self.save_places();
        self.quit = true;
    }

    pub fn should_exit(&self) -> bool {
        self.quit
    }

    // ---- recovery and local history ----

    fn check_recovery(&mut self) {
        let mut st = RecoveryState { items: Vec::new(), disk: Vec::new(), selected: 0, diff: Vec::new() };
        for r in journal::scan(&self.journal_dir) {
            let current = fileio::load(&r.doc_path).map(|l| l.text).unwrap_or_default();
            if current == r.text {
                let _ = std::fs::remove_file(&r.journal);
                continue;
            }
            st.disk.push(current);
            st.items.push(r);
        }
        if !st.items.is_empty() {
            st.diff = diff_lines(&st.disk[0], &st.items[0].text);
            self.overlay = Overlay::Recovery(st);
        }
    }

    /// Restores (`true`) or discards (`false`) the selected recovery entry.
    pub fn resolve_recovery(&mut self, restore: bool) {
        let Overlay::Recovery(st) = &mut self.overlay else { return };
        if st.items.is_empty() {
            self.overlay = Overlay::None;
            return;
        }
        let item = st.items.remove(st.selected);
        st.disk.remove(st.selected);
        st.selected = st.selected.min(st.items.len().saturating_sub(1));
        st.diff = match (st.disk.get(st.selected), st.items.get(st.selected)) {
            (Some(d), Some(r)) => diff_lines(d, &r.text),
            _ => Vec::new(),
        };
        if st.items.is_empty() {
            self.overlay = Overlay::None;
        }
        if !restore {
            let _ = std::fs::remove_file(&item.journal);
            return;
        }
        // The old journal is deleted only once the text is back in a buffer with its own journal.
        let name = item.doc_path.display().to_string();
        self.open(&item.doc_path);
        let Some(i) = self.docs.iter().position(|d| d.doc.path == item.doc_path) else {
            self.set_error(format!("{name} konnte nicht geöffnet werden – Journal bleibt erhalten"));
            return;
        };
        // A note opens locked; restored edits need it unlocked like F4 does.
        if self.docs[i].note == Some(crate::notes::NoteLock::Locked) && !self.unlock_note(i) {
            return;
        }
        // The disk version may be newer than the journal's base: keep it in Local History, like
        // the text of an older journal of the same file that was just restored.
        let doc = &self.docs[i].doc;
        if doc.read_only.is_none() && (doc.stamp.is_some() || doc.is_dirty()) {
            if let Err(e) = self.history.snapshot(&doc.path, &doc.contents(), now_ms()) {
                self.set_error(format!("Wiederherstellen abgebrochen, Local History: {e} – Journal bleibt erhalten"));
                return;
            }
        }
        self.docs[i].end_sessions();
        if let Err(r) = self.docs[i].doc.replace_all(&item.text) {
            self.set_error(format!("Wiederherstellen nicht möglich ({}) – Journal bleibt erhalten", r.0));
            return;
        }
        self.docs[i].last_edit = Some(Instant::now());
        self.after_event();
        if self.docs[i].journal.is_some() {
            let _ = std::fs::remove_file(&item.journal);
        }
        self.set_status(format!("{name} wiederhergestellt"));
    }

    pub fn open_history(&mut self) {
        let i = self.active;
        let Some(path) = self.docs.get(i).map(|d| d.doc.path.clone()) else { return };
        self.save_doc(i);
        match self.history.list(&path) {
            Ok(entries) if !entries.is_empty() => {
                let mut st = HistoryState { doc: i, entries, selected: 0, snapshot: None, diff: Vec::new() };
                self.load_history_entry(&mut st);
                self.overlay = Overlay::History(st);
            }
            Ok(_) => self.set_status("Noch keine Local History für diese Datei"),
            Err(e) => self.set_error(format!("Local History: {e}")),
        }
    }

    pub(crate) fn load_history_entry(&self, st: &mut HistoryState) {
        let Some(dv) = self.docs.get(st.doc) else { return };
        // Snapshots hold the file as saved; the buffer has LF only (CRLF is added again on save).
        st.snapshot = self.history.load(&dv.doc.path, st.entries[st.selected]).ok().map(|s| s.replace("\r\n", "\n"));
        st.diff = st.snapshot.as_deref().map(|s| diff_lines(&dv.doc.rope().to_string(), s)).unwrap_or_default();
    }
}
