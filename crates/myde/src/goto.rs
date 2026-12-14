//! The search popup (impl App): Search Everywhere, Goto File/Class/Symbol, Recent Files,
//! File Structure and Find Action share one list that is re-ranked on every key.

use crate::app::App;
#[cfg(feature = "lsp")]
use crate::lsp::Pending;
use crate::overlay::Overlay;
use myde_core::fuzzy;
use myde_core::project::{self, MAX_FILES};
use myde_core::symbols::{SymKind, Symbol};
#[cfg(feature = "lsp")]
use myde_lsp::protocol::{parse_document_symbols, path_to_uri};
#[cfg(feature = "lsp")]
use myde_lsp::serde_json::{Value, json};
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::path::{Path, PathBuf};

pub const MAX_SHOWN: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GotoTab {
    All,
    Types,
    Files,
    Symbols,
    Actions,
    Recent,
    Structure,
    Bookmarks,
    Locations,
    Changes,
    /// TODO and FIXME in comments of the project (Spec 14.5).
    Todo,
    /// Commands and syntax (Shift+F1), see `glossary`.
    Glossary,
}

impl GotoTab {
    /// The tabs of Search Everywhere in `Tab` order.
    pub const CYCLE: [GotoTab; 5] = [GotoTab::All, GotoTab::Types, GotoTab::Files, GotoTab::Symbols, GotoTab::Actions];

    pub fn title(self) -> &'static str {
        match self {
            GotoTab::All => "Alle",
            GotoTab::Types => "Typen",
            GotoTab::Files => "Dateien",
            GotoTab::Symbols => "Symbole",
            GotoTab::Actions => "Aktionen",
            GotoTab::Recent => "Zuletzt geöffnet",
            GotoTab::Structure => "Struktur",
            GotoTab::Bookmarks => "Lesezeichen",
            GotoTab::Locations => "Zuletzt besuchte Orte",
            GotoTab::Changes => "Zuletzt geänderte Orte",
            GotoTab::Todo => "TODO",
            GotoTab::Glossary => "Glossar",
        }
    }

    /// The neighbouring Search Everywhere tab; `None` for lists without tabs.
    pub fn next(self, forward: bool) -> Option<GotoTab> {
        let i = Self::CYCLE.iter().position(|&t| t == self)?;
        let n = Self::CYCLE.len();
        Some(Self::CYCLE[if forward { (i + 1) % n } else { (i + n - 1) % n }])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    File(PathBuf),
    /// 0-based line and character column.
    Place(PathBuf, usize, usize),
    Action(String),
    /// A note by its relative path (folder or embedded).
    Note(String),
    /// Line of the reading view of the active note (its headings).
    Line(usize),
    /// Entry of `App::glossary`.
    Glossary(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GotoItem {
    /// F file, T type, f function, M macro, v variable, e enum constant, A action.
    pub kind: char,
    pub name: String,
    /// Grey, right-aligned: folder, `file:line` or shortcut (of an action: the best match).
    pub detail: String,
    /// Matched instead of the name when the query contains `/` (relative path of a file).
    /// Of an action: its shortcuts, one per line, matched besides the name.
    pub key: String,
    pub target: Target,
}

pub struct GotoState {
    pub tab: GotoTab,
    pub field: TextField,
    pub items: Vec<GotoItem>,
    /// Indices into `items`, best first, at most `MAX_SHOWN`.
    pub shown: Vec<usize>,
    pub selected: usize,
    /// More than `MAX_SHOWN` hits.
    pub more: bool,
    /// The file listing stopped at its limit.
    pub truncated: bool,
    /// Line asked for with `name:12` (0-based).
    pub line: Option<usize>,
    /// Choosing a file compares this one with it (Compare Two Files).
    pub compare: Option<PathBuf>,
}

/// `main.c:12` → (`main.c`, line 11); other text unchanged.
pub fn split_line(text: &str) -> (&str, Option<usize>) {
    match text.rsplit_once(':') {
        Some((q, n)) if !q.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
            (q, n.parse::<usize>().ok().map(|n| n.saturating_sub(1)))
        }
        _ => (text, None),
    }
}

impl GotoState {
    pub fn new(tab: GotoTab, items: Vec<GotoItem>, truncated: bool) -> Self {
        let mut s = GotoState {
            tab,
            field: TextField::default(),
            items,
            shown: Vec::new(),
            selected: 0,
            more: false,
            truncated,
            line: None,
            compare: None,
        };
        s.refilter();
        s
    }

    /// Ranks the items for the field text; the best hit becomes selected.
    pub fn refilter(&mut self) {
        let (query, line) = split_line(self.field.text.trim());
        self.line = line;
        if self.tab == GotoTab::Glossary {
            // Ranked by words, not by letters in order: "zeilen zählen" finds `wc -l`.
            self.shown = crate::glossary::rank_items(query, &self.items);
            self.more = false;
            self.selected = 0;
            return;
        }
        let by_path = query.contains('/');
        let keys = self.items.iter().map(|i| match i.kind {
            'A' => std::iter::once(i.name.trim_start()).chain(i.key.lines()).collect(),
            _ if by_path && !i.key.is_empty() => vec![i.key.as_str()],
            _ => vec![i.name.trim_start()],
        });
        let mut shown = fuzzy::rank_any(query, keys);
        self.more = shown.len() > self.max_shown();
        shown.truncate(self.max_shown());
        for &i in &shown {
            let item = &mut self.items[i];
            if item.kind == 'A' {
                let best = item.key.lines().min_by_key(|k| std::cmp::Reverse(fuzzy::score(query, k)));
                item.detail = best.unwrap_or_default().to_string();
            }
        }
        self.shown = shown;
        self.selected = 0;
    }

    /// The TODO list shows every hit (they cannot be found by a symbol name).
    fn max_shown(&self) -> usize {
        if self.tab == GotoTab::Todo { 5000 } else { MAX_SHOWN }
    }

    pub fn current(&self) -> Option<&GotoItem> {
        self.shown.get(self.selected).and_then(|&i| self.items.get(i))
    }

    /// `places`: the key that switches between all and changed places.
    pub fn footer(&self, places: &str) -> String {
        let count = if self.more { format!("{}+", self.max_shown()) } else { self.shown.len().to_string() };
        let cut = if self.truncated { " (Dateiliste gekürzt)" } else { "" };
        let tabs = match self.tab {
            t if GotoTab::CYCLE.contains(&t) => " · Tab Reiter".into(),
            GotoTab::Bookmarks => " · Entf entfernen".into(),
            GotoTab::Locations => format!(" · {places} nur Änderungen"),
            GotoTab::Changes => format!(" · {places} alle Orte"),
            _ => String::new(),
        };
        if self.tab == GotoTab::Glossary {
            return format!(" {count} Treffer · Enter ganzer Text zum Kopieren · Esc schließen");
        }
        format!(" {count} Treffer{cut}{tabs} · Enter öffnen · Esc schließen")
    }
}

/// `src/util.c` → name `util.c`, detail `src`.
fn file_item(rel: &Path, abs: PathBuf) -> GotoItem {
    let name = rel.file_name().map_or_else(|| rel.display().to_string(), |n| n.to_string_lossy().into_owned());
    let detail = rel.parent().map(|p| p.display().to_string()).unwrap_or_default();
    GotoItem { kind: 'F', name, detail, key: rel.display().to_string(), target: Target::File(abs) }
}

pub fn kind_char(k: SymKind) -> char {
    match k {
        SymKind::Function | SymKind::Prototype => 'f',
        SymKind::Type => 'T',
        SymKind::Macro => 'M',
        SymKind::Global => 'v',
        SymKind::EnumConst => 'e',
    }
}

/// `ReformatCode` → `Reformat Code`; `.` and `_` become spaces.
pub fn action_name(id: &str) -> String {
    // JetBrains shows these under other names.
    let known = match id {
        "CheckinProject" => Some("Commit"),
        "ActivateCommitToolWindow" => Some("Commit Tool Window"),
        "Vcs.Push" => Some("Push"),
        "Vcs.ShowDiff" => Some("Show Diff (Git)"),
        "Annotate" => Some("Annotate with Git Blame"),
        "Vcs.RollbackChangedLines" => Some("Rollback Lines"),
        "VcsShowNextChangeMarker" => Some("Next Change"),
        "VcsShowPrevChangeMarker" => Some("Previous Change"),
        "Vcs.QuickListPopupAction" => Some("VCS Operations Popup"),
        "VimPluginToggle" => Some("Vim Emulator"),
        "ToggleInlayHints" => Some("Show Parameter Name Hints"),
        "myDE.BuildOptions" => Some("Compiler-Optionen (dieses Projekt, z. B. -m32)"),
        "myDE.RunPlain" => Some("Ausführen wie in der Aufgabe (gcc -Wall, ohne Sanitizer)"),
        "myDE.RestartLanguageServer" => Some("Sprachserver neu starten"),
        "myDE.RestartComponents" => Some("Komponenten neu starten (nach internen Fehlern abgeschaltete)"),
        "myDE.Glossary" => Some("Glossar (Befehle und Syntax: Bash, Netz, Krypto, SQL, C, Hardware, Make, gdb)"),
        "myDE.InspectValue" => Some("Wert untersuchen (Zahl, Bytes, IP)"),
        "myDE.ManPage" => Some("Handbuch öffnen… (man-Seite)"),
        "myDE.ImagePreview" => Some("Bildvorschau (PBM/PGM/PPM, XBM im Quelltext)"),
        "myDE.HexView" => Some("Hex-Ansicht (Datei wie gespeichert, schreibgeschützt; umschalten)"),
        _ => None,
    };
    if let Some(n) = known {
        return n.to_string();
    }
    if let Some(name) = id.strip_prefix(crate::tools::PREFIX) {
        return crate::tools::label(name);
    }
    let chars: Vec<char> = id.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == '.' || c == '_' {
            out.push(' ');
            continue;
        }
        let prev = i.checked_sub(1).map(|j| chars[j]);
        let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
        let hump = prev.is_some_and(char::is_lowercase) || (prev.is_some_and(char::is_uppercase) && next_lower);
        if c.is_uppercase() && hump && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

const MAX_RECENT: usize = 50;

/// Paths from the recent-files list; missing or unreadable list: empty.
pub fn load_recent(file: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(file)
        .map(|t| t.lines().filter(|l| !l.is_empty()).take(MAX_RECENT).map(PathBuf::from).collect())
        .unwrap_or_default()
}

/// Writes `text` readable only by the user, via a temporary file and rename.
pub(crate) fn save_private_atomic(file: &Path, text: &str) -> std::io::Result<()> {
    let dir = file.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    myde_core::paths::create_private_dir(dir)?;
    let tmp = file.with_extension("tmp");
    myde_core::paths::write_private(&tmp, text.as_bytes())?;
    std::fs::rename(&tmp, file)
}

/// LSP `SymbolKind` → kind letter of the popup.
#[cfg(feature = "lsp")]
fn lsp_kind_char(kind: u32) -> char {
    match kind {
        5 | 10 | 11 | 23 | 26 => 'T',
        6 | 9 | 12 => 'f',
        22 => 'e',
        _ => 'v',
    }
}

impl App {
    /// Opens the search popup on `tab`.
    pub fn open_goto(&mut self, tab: GotoTab) {
        self.completion = None;
        self.signature = None;
        if matches!(tab, GotoTab::All | GotoTab::Files) {
            #[cfg(feature = "notes")]
            self.notes.refresh();
        }
        let (items, truncated) = self.goto_items(tab);
        let mut st = GotoState::new(tab, items, truncated);
        if tab == GotoTab::Recent && st.shown.len() > 1 {
            st.selected = 1; // Ctrl+E Enter: back to the previous file
        }
        self.overlay = Overlay::Goto(st);
    }

    /// The entries of a tab and whether the file listing was cut.
    fn goto_items(&mut self, tab: GotoTab) -> (Vec<GotoItem>, bool) {
        match tab {
            GotoTab::Files => self.file_items(),
            GotoTab::Types => (self.symbol_items(true), false),
            GotoTab::Symbols => (self.symbol_items(false), false),
            GotoTab::Actions => (self.action_items(), false),
            GotoTab::Recent => (self.recent_items(), false),
            GotoTab::Bookmarks => (self.bookmark_items(), false),
            GotoTab::Locations => (self.location_items(false), false),
            GotoTab::Changes => (self.location_items(true), false),
            GotoTab::Todo => self.todo_items(),
            GotoTab::All => {
                let (mut items, truncated) = self.file_items();
                items.extend(self.symbol_items(false));
                items.extend(self.action_items());
                (items, truncated)
            }
            _ => (Vec::new(), false),
        }
    }

    /// TODO/FIXME comments of the project files (open tabs with their text), by file and line.
    fn todo_items(&self) -> (Vec<GotoItem>, bool) {
        let list = project::list_files(&self.root, MAX_FILES);
        let mut items = Vec::new();
        for rel in &list.files {
            let path = self.root.join(rel);
            let (text, lang) = match self.docs.iter().find(|d| d.doc.path == path) {
                Some(d) => (d.doc.rope().to_string(), d.doc.lang),
                None => {
                    // Like Find in Path: big and binary files are skipped.
                    let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= 1024 * 1024);
                    let Some(bytes) = small.then(|| std::fs::read(&path).ok()).flatten() else { continue };
                    // Most files have none: no lexing for them.
                    let has = |w: &[u8]| bytes.windows(w.len()).any(|x| x == w);
                    if bytes.contains(&0) || !(has(b"TODO") || has(b"FIXME")) {
                        continue;
                    }
                    (crate::places::decode(bytes), myde_core::Lang::from_path(&path))
                }
            };
            for t in myde_core::todo::find(&text, lang) {
                items.push(GotoItem {
                    kind: 'T',
                    name: t.text,
                    detail: format!("{}:{}", rel.display(), t.line + 1),
                    // With a `/` in the query the path filters.
                    key: rel.display().to_string(),
                    target: Target::Place(path.clone(), t.line, t.col),
                });
            }
        }
        (items, list.truncated)
    }

    /// Every implemented action and own tool with its shortcut, alphabetically.
    fn action_items(&self) -> Vec<GotoItem> {
        let tools = self.tool_ids();
        let mut items: Vec<GotoItem> = crate::actions::IMPLEMENTED
            .iter()
            .copied()
            .filter(|id| self.action_on(id))
            .chain(tools.iter().map(String::as_str))
            .map(|id| GotoItem {
                kind: 'A',
                name: action_name(id),
                detail: self.keymap.label(id).unwrap_or_default(),
                key: self.keymap.labels(id).join("\n"),
                target: Target::Action(id.to_string()),
            })
            .collect();
        items.sort_by(|a, b| a.name.cmp(&b.name));
        items
    }

    /// Project files: recently used first, the rest alphabetically.
    fn file_items(&self) -> (Vec<GotoItem>, bool) {
        let list = project::list_files(&self.root, MAX_FILES);
        let mut items: Vec<GotoItem> = list.files.iter().map(|rel| file_item(rel, self.root.join(rel))).collect();
        #[cfg(feature = "notes")]
        let notes: &[myde_core::notes::Note] =
            if self.feature_on(crate::features::Feature::Notes) { &self.notes.list } else { &[] };
        #[cfg(not(feature = "notes"))]
        let notes: &[myde_core::notes::Note] = &[];
        items.extend(notes.iter().map(|n| GotoItem {
            kind: 'F',
            name: n.rel.rsplit('/').next().unwrap_or(&n.rel).to_string(),
            detail: format!("Notiz: {}", n.rel),
            key: format!("notes/{}", n.rel),
            target: Target::Note(n.rel.clone()),
        }));
        items.sort_by_key(|it| match &it.target {
            Target::File(p) => self.recent.iter().position(|m| m == p).unwrap_or(usize::MAX),
            _ => usize::MAX,
        });
        (items, list.truncated)
    }

    /// Keys of the popup; everything is swallowed so nothing reaches the editor.
    pub(crate) fn goto_popup_key(&mut self, k: &KeyEvent) -> bool {
        if matches!(&self.overlay, Overlay::Goto(st) if matches!(st.tab, GotoTab::Locations | GotoTab::Changes))
            && self.key_actions(k).iter().any(|a| a == "RecentLocations")
        {
            self.toggle_changed_only();
            return true;
        }
        let Overlay::Goto(st) = &mut self.overlay else { return false };
        let n = st.shown.len();
        match k.code {
            KeyCode::Up if n > 0 => st.selected = st.selected.checked_sub(1).unwrap_or(n - 1),
            KeyCode::Down if n > 0 => st.selected = (st.selected + 1) % n,
            KeyCode::PageUp => st.selected = st.selected.saturating_sub(10),
            KeyCode::PageDown => st.selected = (st.selected + 10).min(n.saturating_sub(1)),
            // Choosing a file to compare with: only files, no other tab.
            KeyCode::Tab | KeyCode::BackTab if st.compare.is_some() => {}
            KeyCode::Tab | KeyCode::BackTab => {
                let back = k.code == KeyCode::BackTab || k.modifiers.contains(KeyModifiers::SHIFT);
                if let Some(tab) = st.tab.next(!back) {
                    let text = st.field.text.clone();
                    self.open_goto(tab);
                    if let Overlay::Goto(st) = &mut self.overlay {
                        st.field = TextField::new(&text);
                        st.refilter();
                    }
                }
            }
            KeyCode::Esc => self.overlay = Overlay::None,
            // At the end of the search text Entf has nothing to delete there: it removes the bookmark.
            KeyCode::Delete if st.tab == GotoTab::Bookmarks && st.field.cursor >= st.field.text.chars().count() => {
                self.delete_listed_bookmark()
            }
            KeyCode::Enter => {
                if let Overlay::Goto(st) = std::mem::replace(&mut self.overlay, Overlay::None) {
                    self.goto_choose(st);
                }
            }
            _ => {
                if let Some(fk) = input::field_key(k) {
                    if st.field.apply(fk) {
                        st.refilter();
                    }
                }
            }
        }
        true
    }

    /// Mouse click on hit `i`: open it.
    pub(crate) fn goto_click(&mut self, i: usize) {
        let Overlay::Goto(st) = &mut self.overlay else { return };
        if i >= st.shown.len() {
            return;
        }
        st.selected = i;
        if let Overlay::Goto(st) = std::mem::replace(&mut self.overlay, Overlay::None) {
            self.goto_choose(st);
        }
    }

    fn goto_choose(&mut self, st: GotoState) {
        let Some(item) = st.current().cloned() else { return };
        if matches!(item.target, Target::File(_) | Target::Place(..) | Target::Note(_) | Target::Line(_)) {
            // The opened place gets the keys, not a tool window that had them before.
            self.unfocus_tools();
        }
        match item.target {
            Target::File(p) if st.compare.is_some() => self.compare_files(st.compare.as_deref().unwrap_or(&p), &p),
            #[cfg(feature = "notes")]
            Target::Note(rel) if st.compare.is_some() => {
                let p = self.notes.notes.path(&rel);
                self.compare_files(st.compare.as_deref().unwrap_or(&p), &p)
            }
            Target::File(p) => self.goto_file(&p, st.line),
            Target::Place(p, line, col) => self.goto_place(&p, line, col),
            Target::Note(rel) => {
                let here = self.current_place();
                if self.open_note(&rel) {
                    if let Some(here) = here {
                        self.push_back(here);
                        self.forward.clear();
                    }
                    // `beispiel.c:12`; the reading view has no lines of the file.
                    if let (Some(line), Some(dv)) = (st.line, self.docs.get_mut(self.active)) {
                        let rope = dv.doc.rope();
                        let at = rope.line_to_char(line.min(rope.len_lines().saturating_sub(1)));
                        dv.doc.set_sels(myde_core::Selections::caret(at));
                        dv.view.follow = true;
                    }
                }
            }
            Target::Line(line) => {
                if let Some(r) = self.docs.get_mut(self.active).and_then(|d| d.reading.as_mut()) {
                    r.move_to(line, false);
                }
            }
            Target::Glossary(i) => self.show_glossary_entry(i),
            Target::Action(id) => {
                if !crate::actions::dispatch(self, &id) {
                    self.set_status(format!("„{}“ ist hier gerade nicht möglich", item.name));
                }
            }
        }
    }

    /// Opens `path` (at `line` if given); the current place goes on the Back stack.
    fn goto_file(&mut self, path: &Path, line: Option<usize>) {
        if !path.is_file() {
            return self.set_error(format!("{} gibt es nicht mehr", path.display()));
        }
        if let Some(l) = line {
            return self.goto_place(path, l, 0);
        }
        let here = self.current_place();
        self.open(path);
        let arrived = self.active_doc().is_some_and(|d| d.doc.path == path);
        if let Some(h) = here {
            if arrived && h.0 != path {
                self.push_back(h);
                self.forward.clear();
            }
        }
    }

    fn goto_place(&mut self, path: &Path, line: usize, col: usize) {
        if !path.is_file() {
            return self.set_error(format!("{} gibt es nicht mehr", path.display()));
        }
        // A typed `file.c:99999999999` means the end, not the line it wraps around to.
        let clip = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        self.go_to_lsp_place(path.to_path_buf(), (clip(line), clip(col)));
    }
}

impl App {
    /// Types (`types_only`) or all symbols of the project's C files and the open documents,
    /// alphabetically; open documents are scanned from the buffer, so unsaved code counts.
    fn symbol_items(&mut self, types_only: bool) -> Vec<GotoItem> {
        let syms = self.project_symbols();
        let mut items: Vec<GotoItem> = syms
            .into_iter()
            .filter(|(_, s)| !types_only || s.kind == SymKind::Type)
            .map(|(p, s)| self.symbol_item(p, s))
            .collect();
        items.sort_by(|a, b| a.name.cmp(&b.name).then(a.detail.cmp(&b.detail)));
        items
    }

    /// Symbols of the project's files and the open documents (unsaved text counts).
    pub(crate) fn project_symbols(&mut self) -> Vec<(PathBuf, Symbol)> {
        let list = project::list_files(&self.root, MAX_FILES);
        let mut files: Vec<PathBuf> = list.files.iter().map(|r| self.root.join(r)).collect();
        for d in &self.docs {
            if !files.contains(&d.doc.path) {
                files.push(d.doc.path.clone());
            }
        }
        let docs = &self.docs;
        // A hex view holds a dump: its file is read from disk.
        let open =
            |p: &Path| docs.iter().find(|d| d.doc.path == p && d.hex.is_none()).map(|d| d.doc.rope().to_string());
        self.symbols.collect(&files, &open)
    }

    /// `area` → detail `geo.c:2`.
    fn symbol_item(&self, path: PathBuf, s: Symbol) -> GotoItem {
        let shown = path.strip_prefix(&self.root).unwrap_or(&path).display().to_string();
        GotoItem {
            kind: kind_char(s.kind),
            detail: format!("{shown}:{}", s.line + 1),
            name: s.name,
            key: String::new(),
            target: Target::Place(path, s.line, s.col),
        }
    }
}

impl App {
    /// `p` becomes the most recent file; the list is written right away (a crash keeps it).
    pub(crate) fn note_recent(&mut self, p: PathBuf) {
        if self.recent.first() == Some(&p) {
            return;
        }
        self.recent.retain(|x| *x != p);
        self.recent.insert(0, p);
        self.recent.truncate(MAX_RECENT);
        let text: String = self
            .recent
            .iter()
            .map(|p| p.to_string_lossy())
            .filter(|s| !s.contains('\n'))
            .map(|s| format!("{s}\n"))
            .collect();
        let _ = save_private_atomic(&self.recent_file, &text);
    }

    /// Recent files that still exist, most recent first.
    fn recent_items(&self) -> Vec<GotoItem> {
        self.recent
            .iter()
            .filter(|p| p.is_file())
            .map(|p| file_item(p.strip_prefix(&self.root).unwrap_or(p), p.clone()))
            .collect()
    }
}

impl App {
    /// `FileStructurePopup` (Ctrl+F12): clangd's outline of the file, without clangd the scanner's.
    pub fn file_structure(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        #[cfg(not(any(feature = "notes", feature = "lsp")))]
        let _ = dv;
        #[cfg(feature = "notes")]
        if let Some(r) = &dv.reading {
            let items: Vec<GotoItem> = r
                .out
                .headings
                .iter()
                .map(|(level, text, line)| GotoItem {
                    kind: 'H',
                    name: format!("{}{text}", "  ".repeat(usize::from(*level).saturating_sub(1))),
                    detail: String::new(),
                    key: text.clone(),
                    target: Target::Line(*line),
                })
                .collect();
            let cursor = r.cursor;
            let mut st = GotoState::new(GotoTab::Structure, items, false);
            st.selected = st
                .shown
                .iter()
                .rposition(|&i| matches!(st.items[i].target, Target::Line(l) if l <= cursor))
                .unwrap_or(0);
            self.overlay = Overlay::Goto(st);
            return;
        }
        #[cfg(feature = "lsp")]
        if crate::lsp::lsp_doc(dv) && self.lsp.is_ready_for(&dv.doc.path) {
            let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}});
            let pending = Pending::Structure { doc: dv.doc.path.clone(), version: dv.doc.version() };
            self.lsp.sync(&self.docs);
            if self.lsp.request("textDocument/documentSymbol", params, pending).is_some() {
                return;
            }
        }
        let items = self.scanned_structure();
        self.show_structure(items);
    }

    /// clangd's answer (`Null` after an error: the scanner instead). Dropped when the user went on.
    #[cfg(feature = "lsp")]
    pub(crate) fn on_structure(&mut self, result: Value, doc: PathBuf, version: u64) {
        let Some(dv) = self.active_doc() else { return };
        if dv.doc.path != doc || dv.doc.version() != version || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let syms = parse_document_symbols(&result);
        let items = if syms.is_empty() {
            self.scanned_structure()
        } else {
            syms.into_iter()
                .map(|s| GotoItem {
                    kind: lsp_kind_char(s.kind),
                    name: format!("{}{}", "  ".repeat(s.depth), s.name),
                    detail: s.detail,
                    key: String::new(),
                    target: Target::Place(doc.clone(), s.pos.0 as usize, s.pos.1 as usize),
                })
                .collect()
        };
        self.show_structure(items);
    }

    fn scanned_structure(&self) -> Vec<GotoItem> {
        let Some(dv) = self.active_doc() else { return Vec::new() };
        myde_core::symbols::scan_lang(dv.doc.lang, &dv.doc.rope().to_string())
            .into_iter()
            .map(|s| GotoItem {
                kind: kind_char(s.kind),
                detail: format!("Zeile {}", s.line + 1),
                name: s.name,
                key: String::new(),
                target: Target::Place(dv.doc.path.clone(), s.line, s.col),
            })
            .collect()
    }

    /// Shows the outline with the last entry at or before the caret selected.
    fn show_structure(&mut self, items: Vec<GotoItem>) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let line = rope.char_to_line(head);
        let caret = (line, head - rope.line_to_char(line));
        let mut st = GotoState::new(GotoTab::Structure, items, false);
        st.selected = st
            .shown
            .iter()
            .rposition(|&i| matches!(&st.items[i].target, Target::Place(_, l, c) if (*l, *c) <= caret))
            .unwrap_or(0);
        self.overlay = Overlay::Goto(st);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_suffix() {
        assert_eq!(split_line("main.c:12"), ("main.c", Some(11)));
        assert_eq!(split_line("main.c:"), ("main.c:", None));
        assert_eq!(split_line(":3"), (":3", None));
        assert_eq!(split_line("a:b"), ("a:b", None));
        assert_eq!(split_line("main.c:0"), ("main.c", Some(0)));
    }

    #[test]
    fn tabs_cycle_only_in_search_everywhere() {
        assert_eq!(GotoTab::Actions.next(true), Some(GotoTab::All));
        assert_eq!(GotoTab::All.next(false), Some(GotoTab::Actions));
        assert_eq!(GotoTab::Recent.next(true), None);
    }

    #[test]
    fn at_most_200_hits_are_shown() {
        let items = (0..250)
            .map(|i| GotoItem {
                kind: 'F',
                name: format!("f{i}.c"),
                detail: String::new(),
                key: String::new(),
                target: Target::File(PathBuf::from(format!("/p/f{i}.c"))),
            })
            .collect();
        let st = GotoState::new(GotoTab::Files, items, false);
        assert_eq!((st.shown.len(), st.more), (MAX_SHOWN, true));
        assert!(st.footer("").contains("200+ Treffer"));
    }

    #[test]
    fn action_names_split_camel_case() {
        assert_eq!(action_name("ReformatCode"), "Reformat Code");
        assert_eq!(action_name("LocalHistory.ShowHistory"), "Local History Show History");
        assert_eq!(action_name("GotoNextError"), "Goto Next Error");
        assert_eq!(action_name("EditorSelectWord"), "Editor Select Word");
        assert_eq!(action_name("ShowIntentionActions"), "Show Intention Actions");
    }
}
