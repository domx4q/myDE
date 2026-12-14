//! Feature switches (Spec 11.1): which functions are built into this program and which the
//! settings turn off. The single source for `myde --features`, the key handling, Find Action,
//! the fallback keys and `--check`.

use crate::config::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    Lsp,
    Format,
    Templates,
    Run,
    Terminal,
    FindInPath,
    Notes,
    Media,
    EmbeddedNotes,
    Debugger,
    Git,
    Vim,
}

/// Whether a feature works in this program with these settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    On,
    /// Left out when the program was built.
    NotBuilt,
    /// Turned off in `config.toml`, `[features]`.
    Disabled,
    /// Its prerequisite is off.
    Needs(Feature),
}

impl State {
    /// Status bar text when an action of `f` is used.
    pub fn message(self, f: Feature) -> String {
        match self {
            State::On => format!("{} ist eingeschaltet", f.label()),
            State::NotBuilt => format!("{} ist in diesem Programm nicht enthalten", f.label()),
            State::Disabled => format!("{} ist abgeschaltet (config.toml, [features])", f.label()),
            State::Needs(n) => format!("{} ist abgeschaltet, weil {} aus ist", f.label(), n.label()),
        }
    }
}

impl Feature {
    pub const ALL: &[Feature] = &[
        Feature::Lsp,
        Feature::Format,
        Feature::Templates,
        Feature::Run,
        Feature::Terminal,
        Feature::FindInPath,
        Feature::Notes,
        Feature::Media,
        Feature::EmbeddedNotes,
        Feature::Debugger,
        Feature::Git,
        Feature::Vim,
    ];

    /// Cargo feature name.
    pub fn name(self) -> &'static str {
        match self {
            Feature::Lsp => "lsp",
            Feature::Format => "format",
            Feature::Templates => "templates",
            Feature::Run => "run",
            Feature::Terminal => "terminal",
            Feature::FindInPath => "find-in-path",
            Feature::Notes => "notes",
            Feature::Media => "media",
            Feature::EmbeddedNotes => "embedded-notes",
            Feature::Debugger => "debugger",
            Feature::Git => "git",
            Feature::Vim => "vim",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Feature::Lsp => "Sprachserver",
            Feature::Format => "Formatieren",
            Feature::Templates => "Live Templates",
            Feature::Run => "Bauen und Ausführen",
            Feature::Terminal => "Terminal",
            Feature::FindInPath => "Suchen in Dateien",
            Feature::Notes => "Notizen",
            Feature::Media => "PDFs und Bilder",
            Feature::EmbeddedNotes => "Eingebettete Notizen",
            Feature::Debugger => "Debugger",
            Feature::Git => "Git",
            Feature::Vim => "Vim-Modus",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Feature::Lsp => "Completion, Parameter-Info, Go-to, Usages, Rename, Alt+Enter, Fehleranzeige",
            Feature::Format => "Ctrl+Alt+L (clang-format, rustfmt, black, gofmt, prettier, shfmt)",
            Feature::Templates => "Kürzel + Tab, Ctrl+J",
            Feature::Run => "Shift+F10, Ctrl+F9, Run-Fenster Alt+4",
            Feature::Terminal => "Alt+F12",
            Feature::FindInPath => "Ctrl+Shift+F / Ctrl+Shift+R",
            Feature::Notes => "Notizbaum Alt+2, Notizbereich Alt+3, Markdown-Leseansicht",
            Feature::Media => "PDFs als Text, Bilder in kitty, PBM/XBM als Blockgrafik, externer Betrachter",
            Feature::EmbeddedNotes => "Notizen im Programm (release.sh --embed-notes)",
            Feature::Debugger => "Shift+F9, Haltepunkt Ctrl+F8, F7/F8/F9, Debug-Fenster Alt+5 (gdb ≥ 14)",
            Feature::Git => "Änderungen am Rand, Commit Ctrl+K, Push Ctrl+Shift+K, Diff, Annotate",
            Feature::Vim => "Vim-Bedienung im Editor; an/aus: Ctrl+Shift+A „Vim“, beim Start: [editor] vim = true",
        }
    }

    pub fn needs(self) -> Option<Feature> {
        match self {
            Feature::Media | Feature::EmbeddedNotes => Some(Feature::Notes),
            Feature::Debugger => Some(Feature::Run),
            _ => None,
        }
    }

    /// Built into this program.
    pub fn built(self) -> bool {
        match self {
            Feature::Lsp => cfg!(feature = "lsp"),
            Feature::Format => cfg!(feature = "format"),
            Feature::Templates => cfg!(feature = "templates"),
            Feature::Run => cfg!(feature = "run"),
            Feature::Terminal => cfg!(feature = "terminal"),
            Feature::FindInPath => cfg!(feature = "find-in-path"),
            Feature::Notes => cfg!(feature = "notes"),
            Feature::Media => cfg!(feature = "media"),
            Feature::EmbeddedNotes => cfg!(feature = "embedded-notes"),
            Feature::Debugger => cfg!(feature = "debugger"),
            Feature::Git => cfg!(feature = "git"),
            Feature::Vim => cfg!(feature = "vim"),
        }
    }

    /// The JetBrains actions that belong to this feature.
    pub fn actions(self) -> &'static [&'static str] {
        match self {
            Feature::Lsp => &[
                "CodeCompletion",
                "SmartTypeCompletion",
                "ParameterInfo",
                "GotoDeclaration",
                "GotoImplementation",
                "GotoTypeDeclaration",
                "FindUsages",
                "ShowUsages",
                "RenameElement",
                "ShowIntentionActions",
                "IntroduceVariable",
                "CallHierarchy",
                "ExpressionTypeInfo",
                "OptimizeImports",
                "HighlightUsagesInFile",
                "SafeDelete",
                "Inline",
                "ExtractMethod",
                "ChangeSignature",
                "ToggleInlayHints",
                "ActivateProblemsViewToolWindow",
                "GotoNextError",
                "GotoPreviousError",
                "myDE.RestartLanguageServer",
            ],
            Feature::Format => &["ReformatCode"],
            Feature::Templates => &["ExpandLiveTemplateByTab", "InsertLiveTemplate"],
            Feature::Run => &[
                "ActivateRunToolWindow",
                "CompileDirty",
                "Run",
                "Rerun",
                "ChooseRunConfiguration",
                "myDE.BuildOptions",
                "myDE.RunPlain",
                "Stop",
                "NextOccurence",
                "PreviousOccurence",
            ],
            Feature::Terminal => &["ActivateTerminalToolWindow"],
            Feature::FindInPath => &["FindInPath", "ReplaceInPath"],
            Feature::Notes => &[
                "ActivateBookmarksToolWindow",
                "ActivateFindToolWindow",
                "ResizeToolWindowLeft",
                "ResizeToolWindowRight",
            ],
            Feature::Media => &["myDE.ImagePreview"],
            Feature::EmbeddedNotes => &[],
            Feature::Debugger => &[
                "Debug",
                "ToggleLineBreakpoint",
                "StepOver",
                "StepInto",
                "StepOut",
                "Resume",
                "RunToCursor",
                "EvaluateExpression",
                "ActivateDebugToolWindow",
            ],
            Feature::Git => &[
                "CheckinProject",
                "ActivateCommitToolWindow",
                "Vcs.Push",
                "Vcs.ShowDiff",
                "Annotate",
                "Vcs.RollbackChangedLines",
                "VcsShowNextChangeMarker",
                "VcsShowPrevChangeMarker",
                "Vcs.QuickListPopupAction",
            ],
            Feature::Vim => &["VimPluginToggle"],
        }
    }

    pub(crate) fn enabled_in(self, cfg: &Config) -> bool {
        let f = &cfg.features;
        match self {
            Feature::Lsp => f.lsp,
            Feature::Format => f.format,
            Feature::Templates => f.templates,
            Feature::Run => f.run,
            Feature::Terminal => f.terminal,
            Feature::FindInPath => f.find_in_path,
            Feature::Notes => f.notes,
            Feature::Media => f.media,
            Feature::EmbeddedNotes => f.embedded_notes,
            Feature::Debugger => f.debugger,
            Feature::Git => f.git,
            Feature::Vim => f.vim,
        }
    }
}

/// The feature an action belongs to; `None` for the core.
pub fn feature_of(action: &str) -> Option<Feature> {
    Feature::ALL.iter().copied().find(|f| f.actions().contains(&action))
}

pub fn state(f: Feature, cfg: &Config) -> State {
    if !f.built() {
        return State::NotBuilt;
    }
    if !f.enabled_in(cfg) {
        return State::Disabled;
    }
    match f.needs() {
        Some(n) if state(n, cfg) != State::On => State::Needs(n),
        _ => State::On,
    }
}

/// The action is built into this program (its feature, if any, was not left out).
pub fn built_action(id: &str) -> bool {
    feature_of(id).is_none_or(Feature::built)
}

pub fn on(f: Feature, cfg: &Config) -> bool {
    state(f, cfg) == State::On
}

/// Text of `myde --features`.
pub fn overview(cfg: &Config, config_file: &std::path::Path) -> String {
    let mut out = format!(
        "myDE {} – Funktionen\nEinstellungen: {}\n\n{:<16}{:<11}{:<7}Funktion\n",
        env!("CARGO_PKG_VERSION"),
        config_file.display(),
        "Feature",
        "eingebaut",
        "aktiv"
    );
    for f in Feature::ALL {
        let st = state(*f, cfg);
        let built = if f.built() { "ja" } else { "nein" };
        let on = match st {
            State::On => "ja",
            State::NotBuilt => "–",
            _ => "nein",
        };
        let why = match st {
            State::Needs(n) => format!(" (braucht {})", n.name()),
            State::Disabled => " (abgeschaltet)".to_string(),
            _ => String::new(),
        };
        out += &format!("{:<16}{:<11}{:<7}{}: {}{why}\n", f.name(), built, on, f.label(), f.about());
    }
    out += &format!("\n{:<16}{:<11}{:<7}Sprachen (C ist immer dabei)\n", "Sprache", "eingebaut", "");
    for (f, name) in myde_core::lang::CATALOG {
        let built = if myde_core::lang::built(f) { "ja" } else { "nein" };
        out += &format!("{f:<16}{built:<11}{:<7}{name}\n", "");
    }
    out += "\nAbschalten: config.toml, Abschnitt [features], z. B. terminal = false\n";
    out += "Weglassen beim Bauen: cargo build --release --no-default-features --features \"lsp run …\"\n";
    out += "(Voreinstellungen: klausur, alltag; Größen: docs/features.md)\n";
    out
}

impl crate::app::App {
    pub fn feature_on(&self, f: Feature) -> bool {
        on(f, &self.config)
    }

    /// False when the action belongs to a feature that is not built or switched off.
    pub fn action_on(&self, id: &str) -> bool {
        feature_of(id).is_none_or(|f| self.feature_on(f))
    }

    /// Why the action does nothing, for the status bar.
    pub(crate) fn action_off_message(&self, id: &str) -> Option<String> {
        let f = feature_of(id)?;
        let st = state(f, &self.config);
        (st != State::On).then(|| st.message(f))
    }
}
