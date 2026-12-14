//! Semantic highlighting from the language server (impl App).

use crate::app::App;
use crate::lsp::{Pending, lsp_doc};
use myde_core::lexer::Sem;
use myde_core::text::last_line;
use myde_core::textpos::from_lsp_in;
use myde_lsp::protocol::{decode_semantic_tokens, path_to_uri};
use myde_lsp::serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Idle time after the last edit before colors are refreshed.
const IDLE: Duration = Duration::from_millis(300);
/// An unanswered request is repeated after this (e.g. the server restarted meanwhile).
const RETRY: Duration = Duration::from_secs(5);

pub fn sem_kind(legend: &(Vec<String>, Vec<String>), kind: u32, mods: u32) -> Option<Sem> {
    let has = |m: &str| legend.1.iter().position(|x| x == m).is_some_and(|b| b < 32 && mods & (1 << b) != 0);
    match legend.0.get(kind as usize)?.as_str() {
        "function" | "method" => Some(Sem::Function),
        "macro" => Some(Sem::Macro),
        "type" | "class" | "struct" | "enum" | "interface" | "typeParameter" => Some(Sem::Type),
        "property" => Some(Sem::Field),
        "enumMember" => Some(Sem::EnumMember),
        "variable" if has("globalScope") || has("fileScope") => Some(Sem::GlobalVar),
        "comment" => Some(Sem::Inactive),
        _ => None,
    }
}

impl App {
    /// Asks for fresh semantic tokens of the active C document once the user paused typing.
    pub fn request_semantic(&mut self, now: Instant) {
        let i = self.active;
        let Some(dv) = self.docs.get(i) else { return };
        if self.lsp.legend_of(&dv.doc.path).is_none() || !self.lsp.is_ready_for(&dv.doc.path) {
            return;
        }
        let v = dv.doc.version();
        let idle = dv.last_edit.is_none_or(|t| now.saturating_duration_since(t) >= IDLE);
        let asked = dv.sem_asked.is_some_and(|(av, t)| av == v && now.saturating_duration_since(t) < RETRY);
        if !lsp_doc(dv) || dv.sem_version == Some(v) || asked || !idle {
            return;
        }
        let path = dv.doc.path.clone();
        self.lsp.sync(&self.docs);
        let params = json!({"textDocument": {"uri": path_to_uri(&path)}});
        if self
            .lsp
            .request("textDocument/semanticTokens/full", params, Pending::Semantic { doc: path, version: v })
            .is_some()
        {
            self.docs[i].sem_asked = Some((v, now));
        }
    }

    pub(crate) fn on_semantic(&mut self, result: Value, doc: PathBuf, version: u64) {
        let Some(legend) = self.lsp.legend_of(&doc).cloned() else { return };
        let enc = self.lsp.enc_of(&doc);
        // Asked before the tab became a hex view: its dump has other places.
        let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == doc && d.hex.is_none()) else { return };
        dv.sem_asked = None;
        if dv.doc.version() != version {
            return; // stale: the next tick asks again
        }
        let rope = dv.doc.rope();
        let mut sem: Vec<(usize, usize, Sem)> = decode_semantic_tokens(&result)
            .into_iter()
            // Lines past the end would be clamped onto the last one.
            .filter(|t| t.line as usize <= last_line(rope))
            .filter_map(|t| {
                let k = sem_kind(&legend, t.kind, t.mods)?;
                let from = from_lsp_in(rope, (t.line, t.start), enc);
                let to = from_lsp_in(rope, (t.line, t.start.saturating_add(t.len)), enc);
                (to > from).then_some((from, to, k))
            })
            .collect();
        sem.sort_by_key(|s| (s.0, s.1));
        let mut last_end = 0;
        sem.retain(|s| {
            let keep = s.0 >= last_end;
            if keep {
                last_end = s.1;
            }
            keep
        });
        dv.sem = sem;
        dv.sem_version = Some(version);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clangd_legend() -> (Vec<String>, Vec<String>) {
        let types = [
            "variable",
            "variable",
            "parameter",
            "function",
            "method",
            "function",
            "property",
            "variable",
            "class",
            "interface",
            "enum",
            "enumMember",
            "type",
            "type",
            "unknown",
            "namespace",
            "typeParameter",
            "concept",
            "type",
            "macro",
            "modifier",
            "operator",
            "bracket",
            "label",
            "comment",
        ];
        let mods = [
            "declaration",
            "definition",
            "deprecated",
            "deduced",
            "readonly",
            "static",
            "abstract",
            "virtual",
            "dependentName",
            "defaultLibrary",
            "usedAsMutableReference",
            "usedAsMutablePointer",
            "constructorOrDestructor",
            "userDefined",
            "functionScope",
            "classScope",
            "fileScope",
            "globalScope",
        ];
        (types.map(String::from).to_vec(), mods.map(String::from).to_vec())
    }

    #[test]
    fn clangd_tokens_map_to_clion_categories() {
        let l = clangd_legend();
        assert_eq!(sem_kind(&l, 3, 0), Some(Sem::Function));
        assert_eq!(sem_kind(&l, 19, 0), Some(Sem::Macro));
        assert_eq!(sem_kind(&l, 12, 0), Some(Sem::Type));
        assert_eq!(sem_kind(&l, 10, 0), Some(Sem::Type));
        assert_eq!(sem_kind(&l, 6, 0), Some(Sem::Field));
        assert_eq!(sem_kind(&l, 11, 0), Some(Sem::EnumMember));
        assert_eq!(sem_kind(&l, 24, 0), Some(Sem::Inactive));
        assert_eq!(sem_kind(&l, 0, 1 << 17), Some(Sem::GlobalVar), "globalScope");
        assert_eq!(sem_kind(&l, 0, 1 << 16), Some(Sem::GlobalVar), "fileScope");
        assert_eq!(sem_kind(&l, 0, 1 << 14), None, "local variable");
        assert_eq!(sem_kind(&l, 2, 0), None, "parameter keeps the default color");
        assert_eq!(sem_kind(&l, 99, 0), None);
    }
}
