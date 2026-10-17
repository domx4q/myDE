//! Scratch files (Spec 14.3): throwaway files outside the project, `Ctrl+Alt+Shift+Insert`;
//! `Shift+F10` builds and runs them beside themselves.

use crate::app::App;
use crate::overlay::{ConfirmKind, ConfirmState, Overlay, PickKind, PickState};
use myde_core::Selections;
use std::path::PathBuf;

const TEXT: &str = "Text";

/// Shown name and file extension of the languages a scratch file can have; "Text" last.
pub fn kinds() -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&'static str, &'static str)> =
        myde_core::lang::all().iter().filter_map(|l| Some((l.name, *l.extensions.first()?))).collect();
    v.push((TEXT, "txt"));
    v
}

/// First content and the caret in it.
fn template(ext: &str) -> (&'static str, usize) {
    const C: &str = "#include <stdio.h>\n\nint main(void)\n{\n    \n    return 0;\n}\n";
    const CPP: &str = "#include <iostream>\n\nint main()\n{\n    \n    return 0;\n}\n";
    const SH: &str = "#!/bin/sh\n\n";
    let inside = |t: &str| t.find("    \n").map_or(0, |i| t[..i + 4].chars().count());
    match ext {
        "c" => (C, inside(C)),
        "cpp" | "cc" | "cxx" => (CPP, inside(CPP)),
        "sh" => (SH, SH.len()),
        _ => ("", 0),
    }
}

impl App {
    pub(crate) fn scratch_dir(&self) -> PathBuf {
        // Cleaned like the paths of open documents, so that `is_scratch` matches them.
        myde_core::paths::clean(&self.config_dir.join("scratches"))
    }

    #[cfg(feature = "run")]
    pub(crate) fn is_scratch(&self, path: &std::path::Path) -> bool {
        path.starts_with(self.scratch_dir())
    }

    /// Where a build of `path` puts `build/` and runs: the scratch folder or the project.
    #[cfg(feature = "run")]
    pub(crate) fn build_root(&self, path: &std::path::Path) -> PathBuf {
        if self.is_scratch(path) { self.scratch_dir() } else { self.root.clone() }
    }

    /// `NewScratchFile` (Ctrl+Alt+Shift+Insert): asks for the language.
    pub fn new_scratch_menu(&mut self) {
        let kinds = kinds();
        self.overlay = Overlay::Pick(PickState {
            title: "Neue Scratch-Datei".into(),
            rows: kinds.iter().map(|(n, _)| n.to_string()).collect(),
            selected: 0,
            kind: PickKind::NewScratch(kinds.into_iter().map(|(_, e)| e).collect()),
        });
    }

    /// Creates `scratch_<n>.<ext>` and opens it.
    pub(crate) fn new_scratch(&mut self, ext: &str) {
        let dir = self.scratch_dir();
        let path = (1..).map(|n| dir.join(format!("scratch_{n}.{ext}"))).find(|p| !p.exists()).expect("a free name");
        let (text, caret) = template(ext);
        let made = std::fs::create_dir_all(&dir).and_then(|()| {
            std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
            std::fs::write(&path, text)
        });
        if let Err(e) = made {
            return self.set_error(format!("Scratch-Datei: {e}"));
        }
        self.open(&path);
        if let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == path) {
            dv.doc.set_sels(Selections::caret(caret));
            dv.view.follow = true;
        }
    }

    /// `ShowScratchFiles`: all scratch files, newest first.
    pub fn show_scratches(&mut self) {
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(self.scratch_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
            .collect();
        if files.is_empty() {
            return self.set_status("Noch keine Scratch-Dateien (Ctrl+Alt+Shift+Einfg legt eine an)");
        }
        files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let paths: Vec<PathBuf> = files.into_iter().map(|(_, p)| p).collect();
        self.overlay = Overlay::Pick(PickState {
            title: "Scratch-Dateien".into(),
            rows: paths.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect(),
            selected: 0,
            kind: PickKind::Scratches(paths),
        });
    }

    /// Delete in the list: to the trash after asking.
    pub(crate) fn delete_scratch(&mut self, path: PathBuf) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.overlay = Overlay::Confirm(ConfirmState {
            text: format!("{name} in den Papierkorb verschieben?\n\nEnter: ja · Esc: nein"),
            kind: ConfirmKind::Trash(path),
        });
    }
}
