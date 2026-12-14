//! Modal and non-modal UI states on top of the editor.

use myde_core::diff::DiffLine;
use myde_core::journal::Recovered;
use myde_core::search::Query;
#[cfg(feature = "lsp")]
use myde_core::textpos::LspPos;
use myde_tui::field::TextField;
use std::path::PathBuf;

pub struct FindState {
    pub query: TextField,
    pub replace: Option<TextField>,
    pub focus_replace: bool,
    pub opts: Query,
    pub matches: Vec<(usize, usize)>,
    pub current: Option<usize>,
    pub error: Option<String>,
    /// (document index, document version) the matches belong to.
    pub computed_for: Option<(usize, u64)>,
    /// Width of the reading view the matches belong to (Markdown notes).
    pub reading_width: Option<usize>,
}

pub struct RecoveryState {
    pub items: Vec<Recovered>,
    /// Current disk content per item.
    pub disk: Vec<String>,
    pub selected: usize,
    pub diff: Vec<DiffLine>,
}

pub struct HistoryState {
    pub doc: usize,
    pub entries: Vec<u64>,
    pub selected: usize,
    /// None: the stored version cannot be read (damaged file).
    pub snapshot: Option<String>,
    pub diff: Vec<DiffLine>,
}

pub struct DocState {
    pub title: String,
    pub lines: Vec<String>,
    pub scroll: usize,
    /// Text marked with the mouse or Shift+arrows (Ctrl+C copies it instead of everything).
    pub sel: Option<myde_core::textsel::TextSel>,
}

impl DocState {
    pub fn new(title: impl Into<String>, lines: Vec<String>) -> Self {
        Self { title: title.into(), lines, scroll: 0, sel: None }
    }
}

pub enum Overlay {
    None,
    Find(FindState),
    GotoLine(TextField),
    Recovery(RecoveryState),
    History(HistoryState),
    ExternalChange(usize),
    Message(String),
    /// Ctrl+F11: waits for the bookmark's mnemonic.
    Mnemonic,
    Doc(DocState),
    /// „Handbuch öffnen…“: the page name.
    ManPage(TextField),
    Pick(PickState),
    #[cfg(feature = "lsp")]
    Rename(RenameState),
    /// Change Signature (Ctrl+F6).
    #[cfg(feature = "lsp")]
    Signature(Box<crate::signature::SignatureState>),
    Goto(crate::goto::GotoState),
    FileOp(FileOpState),
    Confirm(ConfirmState),
    #[cfg(feature = "find-in-path")]
    FindPath(FindPathState),
    /// Alt+F8 in a debug session: the expression to evaluate.
    #[cfg(feature = "debugger")]
    Evaluate(TextField),
    /// Commit dialog (Ctrl+K).
    #[cfg(feature = "git")]
    Commit(Box<crate::git::CommitState>),
    /// A diff in full screen.
    Diff(DiffState),
    /// Settings dialog (Ctrl+Alt+S).
    Settings(Box<crate::settings::SettingsState>),
    /// Form of a run configuration (Alt+Shift+F10, F4).
    #[cfg(feature = "run")]
    RunConfig(Box<crate::runconfig::Form>),
}

pub enum PickKind {
    /// Places in LSP coordinates (the file may not be open yet).
    #[cfg(feature = "lsp")]
    Usages(Vec<(PathBuf, LspPos)>),
    #[cfg(feature = "lsp")]
    /// Code actions of a file (its server runs their commands) and the versions of all open
    /// documents they were made for.
    Actions(PathBuf, Vec<(PathBuf, u64)>, Vec<myde_lsp::protocol::CodeAction>),
    /// Programs after a make/CMake build.
    #[cfg(feature = "run")]
    Program(Vec<PathBuf>),
    /// Run configurations (Alt+Shift+F10).
    #[cfg(feature = "run")]
    RunConfig(Vec<crate::runconfig::Entry>),
    /// The Git menu (Alt+`): action IDs.
    #[cfg(feature = "git")]
    Vcs(Vec<&'static str>),
    /// The clipboard history (Ctrl+Shift+V); rows match `Clipboard::history`.
    Paste,
    /// Surround With for lines `.0..=.1`; rows are `myde_core::surround::KINDS`. These three end
    /// in the document they were made for: its path and version (`App::menu_still_fits`).
    Surround(usize, usize, (PathBuf, u64)),
    /// Introduce Constant: the places per row (only this / all), where the caret's literal
    /// starts, the document.
    Constant(Vec<Vec<(usize, usize)>>, usize, (PathBuf, u64)),
    /// Unwrap: one change per row; the document.
    Unwrap(Vec<myde_core::Change>, (PathBuf, u64)),
    /// Languages for a new scratch file (their extensions).
    NewScratch(Vec<&'static str>),
    /// Scratch files.
    Scratches(Vec<PathBuf>),
    /// A menu of action IDs (Refactor menu).
    Menu(Vec<&'static str>),
    /// Call hierarchy (Ctrl+Alt+H): the file it was asked in (its server) and the tree.
    #[cfg(feature = "lsp")]
    Calls(PathBuf, Box<crate::calls::CallTree>),
}

pub struct PickState {
    pub title: String,
    pub rows: Vec<String>,
    pub selected: usize,
    pub kind: PickKind,
}

pub struct RenameState {
    pub field: TextField,
    pub doc: PathBuf,
    pub pos: usize,
    pub old: String,
}

pub struct ProblemsState {
    pub selected: usize,
    /// Keys go to the panel instead of the editor.
    pub focused: bool,
}

pub struct TreeState {
    pub tree: myde_core::tree::FileTree,
    pub open: bool,
    /// Keys go to the tree instead of the editor.
    pub focused: bool,
    pub selected: usize,
    pub speed: String,
    /// First visible row (stable scrolling, mouse hits).
    pub first: usize,
    pub refreshed: std::time::Instant,
    pub last_click: Option<(std::time::Instant, usize)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileOpKind {
    New,
    Rename(PathBuf),
    Copy(PathBuf),
    Move(PathBuf),
}

pub struct FileOpState {
    pub kind: FileOpKind,
    pub field: TextField,
}

pub enum ConfirmKind {
    Trash(PathBuf),
    Delete(PathBuf),
    /// Replace in Path: the popup comes back on Esc.
    #[cfg(feature = "find-in-path")]
    ReplaceAll(Box<FindPathState>),
    /// Create compile_flags.txt, then build (and run).
    #[cfg(feature = "run")]
    CompileFlags {
        run: bool,
    },
    /// Delete the run configuration with this name.
    #[cfg(feature = "run")]
    DeleteRunConfig(String),
}

/// A diff in full screen (Compare, Git).
pub struct DiffState {
    pub title: String,
    pub diff: Vec<DiffLine>,
    /// First diff line shown.
    pub top: usize,
    /// The file of the right (new) side: Enter opens it at the line shown.
    pub right: Option<PathBuf>,
    /// The commit dialog the diff came from: Esc and Enter go back to it.
    #[cfg(feature = "git")]
    pub back: Option<Box<crate::git::CommitState>>,
}

impl DiffState {
    /// Starts three lines above the first change.
    pub fn new(title: String, diff: Vec<DiffLine>, right: Option<PathBuf>) -> Self {
        let first = diff.iter().position(|l| l.tag != myde_core::diff::Tag::Equal).unwrap_or(0);
        DiffState {
            title,
            diff,
            top: first.saturating_sub(3),
            right,
            #[cfg(feature = "git")]
            back: None,
        }
    }
}

pub struct ConfirmState {
    pub text: String,
    pub kind: ConfirmKind,
}

#[cfg(feature = "find-in-path")]
pub struct FindPathState {
    pub query: TextField,
    pub replace: Option<TextField>,
    pub focus_replace: bool,
    pub opts: Query,
    /// Folder (relative to the root) the search is limited to.
    pub scope: Option<PathBuf>,
    /// Search the notes instead of the project (Alt+N; Spec 7.5).
    pub notes: bool,
    pub error: Option<String>,
    pub hits: Vec<myde_core::pathsearch::Hit>,
    pub selected: usize,
    pub more: bool,
    /// Files left out because of their size.
    pub skipped: usize,
    /// The file listing stopped at its limit.
    pub truncated: bool,
    pub done: bool,
    pub running: Option<crate::findpath::Running>,
    /// End of the text Enter just put in: the first hit from there on is selected next.
    pub after: Option<(PathBuf, usize, usize)>,
    /// The field changed: search again at this time (debounce).
    pub due: Option<std::time::Instant>,
    pub first: usize,
    /// (0-based line, text) around the selected hit.
    pub preview: Vec<(usize, String)>,
    pub preview_for: Option<(PathBuf, usize)>,
}
