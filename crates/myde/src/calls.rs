//! Call hierarchy (`Ctrl+Alt+H`, Spec 13.1): who calls the function at the caret, or whom it
//! calls, as a tree whose entries the server fills in when they are expanded.

use crate::app::App;
use crate::lsp::Pending;
use crate::overlay::{Overlay, PickKind, PickState};
use myde_core::textpos::to_lsp_in;
use myde_lsp::protocol::{LspPos, parse_range, path_to_uri, pos_json, uri_to_path};
use myde_lsp::serde_json::{Value, json};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::path::PathBuf;

pub struct CallTree {
    /// Callers (`true`) or callees.
    pub incoming: bool,
    /// Rows in display order; the root first.
    pub nodes: Vec<CallNode>,
    /// Raised when the tree is rebuilt: answers for an older tree are dropped.
    pub generation: u64,
}

pub struct CallNode {
    pub depth: usize,
    /// The server's `CallHierarchyItem`, sent back to expand this entry.
    pub item: Value,
    pub name: String,
    /// Where `Enter` goes and the place the row shows.
    pub target: (PathBuf, LspPos),
    /// Call sites of this entry in its parent (0 for the root).
    pub count: usize,
    pub expanded: bool,
    /// Its children were asked for and have not arrived.
    pub loading: bool,
    /// Already an ancestor: shown with `↻`, never expanded.
    pub repeat: bool,
}

fn item_place(item: &Value) -> Option<(String, PathBuf, LspPos)> {
    let name = item["name"].as_str()?.to_string();
    let path = uri_to_path(item["uri"].as_str()?)?;
    let r = parse_range(&item["selectionRange"]).or_else(|| parse_range(&item["range"]))?;
    Some((name, path, r.0))
}

/// Same function: name and file.
fn same(a: &Value, b: &Value) -> bool {
    a["name"] == b["name"] && a["uri"] == b["uri"]
}

impl CallTree {
    pub fn title(&self) -> String {
        let root = self.nodes.first().map_or("", |n| n.name.as_str());
        if self.incoming { format!("Aufrufer von {root}") } else { format!("Von {root} aufgerufen") }
    }

    pub fn rows(&self) -> Vec<String> {
        self.nodes
            .iter()
            .map(|n| {
                let file = n.target.0.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                let count = if n.count > 1 { format!(" ({}×)", n.count) } else { String::new() };
                let repeat = if n.repeat { " ↻" } else { "" };
                format!("{}{}  {file}:{}{count}{repeat}", "  ".repeat(n.depth), n.name, u64::from(n.target.1.0) + 1)
            })
            .collect()
    }

    /// Index of the parent of row `i`.
    fn parent(&self, i: usize) -> Option<usize> {
        let d = self.nodes.get(i)?.depth;
        (0..i).rev().find(|&j| self.nodes[j].depth < d)
    }

    /// Removes the rows below `i` (its subtree).
    fn collapse(&mut self, i: usize) {
        let d = self.nodes[i].depth;
        let end = (i + 1..self.nodes.len()).find(|&j| self.nodes[j].depth <= d).unwrap_or(self.nodes.len());
        self.nodes.drain(i + 1..end);
        self.nodes[i].expanded = false;
    }
}

impl App {
    /// `CallHierarchy` (Ctrl+Alt+H): asks the server for the function at the caret.
    pub fn call_hierarchy(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let head = dv.doc.sels().primary().head;
        let pos = to_lsp_in(dv.doc.rope(), head, self.lsp.enc_of(&dv.doc.path));
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(pos)});
        let pending = Pending::PrepareCalls { from: (dv.doc.path.clone(), head) };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/prepareCallHierarchy", params, pending).is_none() {
            self.set_status(self.not_ready());
        }
    }

    pub(crate) fn on_prepare_calls(&mut self, result: Value, from: (PathBuf, usize)) {
        if self.current_place().as_ref() != Some(&from) || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let Some((item, (name, path, pos))) =
            result.as_array().and_then(|l| l.first()).and_then(|i| Some((i.clone(), item_place(i)?)))
        else {
            return self.set_status("Hier steht keine Funktion");
        };
        let root = CallNode {
            depth: 0,
            item,
            name,
            target: (path.clone(), pos),
            count: 0,
            expanded: false,
            loading: false,
            repeat: false,
        };
        let tree = CallTree { incoming: true, nodes: vec![root], generation: 0 };
        self.show_calls(tree, path);
    }

    fn show_calls(&mut self, tree: CallTree, path: PathBuf) {
        self.overlay = Overlay::Pick(PickState {
            title: tree.title(),
            rows: tree.rows(),
            selected: 0,
            kind: PickKind::Calls(path, Box::new(tree)),
        });
        self.expand_call(0);
    }

    /// Asks the server for the children of row `i`. A row still loading may ask again: its answer
    /// may be lost with a crashed server, and a second answer finds the row expanded and is dropped.
    fn expand_call(&mut self, i: usize) {
        let Overlay::Pick(PickState { kind: PickKind::Calls(path, tree), .. }) = &self.overlay else { return };
        let Some(n) = tree.nodes.get(i).filter(|n| !n.expanded && !n.repeat) else { return };
        // `A::f` is called as `f`.
        let name = n.name.rsplit("::").next().unwrap_or_default().to_string();
        let asked = path.clone();
        let files = self.unread_files(&asked, &name);
        let Overlay::Pick(PickState { kind: PickKind::Calls(path, tree), .. }) = &mut self.overlay else { return };
        let Some(n) = tree.nodes.get_mut(i) else { return };
        let method = if tree.incoming { "callHierarchy/incomingCalls" } else { "callHierarchy/outgoingCalls" };
        let pending = Pending::Calls { incoming: tree.incoming, item: n.item.clone(), generation: tree.generation };
        let (path, params) = (path.clone(), json!({"item": n.item}));
        // Loading only once asked: a row marked without a question could never be opened.
        n.loading = self.lsp.request_reading(&path, files, method, params, pending).is_some();
        if !n.loading {
            self.set_status(self.not_ready());
        }
    }

    pub(crate) fn on_calls(&mut self, result: Result<Value, String>, incoming: bool, item: Value, generation: u64) {
        let Overlay::Pick(p) = &mut self.overlay else { return };
        let PickKind::Calls(_, tree) = &mut p.kind else { return };
        if tree.incoming != incoming || tree.generation != generation {
            return;
        }
        // The entry that asked; gone when it was collapsed away meanwhile.
        let Some(row) = tree.nodes.iter().position(|n| n.loading && n.item == item) else { return };
        tree.nodes[row].loading = false;
        let result = match result {
            Ok(v) => v,
            Err(e) if !incoming => {
                // C and C++ go to clangd, whose call hierarchy needs version 20.
                let clangd = self.active_doc().is_some_and(|d| matches!(d.doc.lang.id, "c" | "cpp"));
                return self.set_error(if clangd {
                    format!("Aufgerufene Funktionen braucht clangd 20 oder neuer ({e})")
                } else {
                    format!("Aufgerufene Funktionen nicht abrufbar: {e}")
                });
            }
            Err(e) => return self.set_error(format!("Aufrufer nicht abrufbar: {e}")),
        };
        let depth = tree.nodes[row].depth + 1;
        let ancestors: Vec<Value> = {
            let mut list = vec![tree.nodes[row].item.clone()];
            let mut j = row;
            while let Some(k) = tree.parent(j) {
                list.push(tree.nodes[k].item.clone());
                j = k;
            }
            list
        };
        let key = if incoming { "from" } else { "to" };
        let children: Vec<CallNode> = result
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|c| {
                let item = c[key].clone();
                let (name, path, def) = item_place(&item)?;
                let sites: Vec<LspPos> = c["fromRanges"]
                    .as_array()
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .filter_map(parse_range)
                    .map(|r| r.0)
                    .collect();
                // Callers: the call site in the caller; callees: the function itself.
                let target = match sites.first() {
                    Some(&s) if incoming => (path, s),
                    _ => (path, def),
                };
                let repeat = ancestors.iter().any(|a| same(a, &item));
                Some(CallNode {
                    depth,
                    item,
                    name,
                    target,
                    count: sites.len(),
                    expanded: false,
                    loading: false,
                    repeat,
                })
            })
            .collect();
        let empty = children.is_empty();
        tree.nodes[row].expanded = true;
        tree.nodes.splice(row + 1..row + 1, children);
        p.rows = tree.rows();
        if empty && row == 0 {
            let what = if incoming { "Keine Aufrufer gefunden" } else { "Keine Aufrufe gefunden" };
            self.set_status(what);
        }
    }

    /// Keys of the call tree that a plain list does not have; `false`: not handled here.
    pub(crate) fn calls_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::Pick(p) = &mut self.overlay else { return false };
        let PickKind::Calls(_, tree) = &mut p.kind else { return false };
        let i = p.selected;
        match k.code {
            KeyCode::Right if tree.nodes[i].expanded => {
                if tree.nodes.get(i + 1).is_some_and(|n| n.depth > tree.nodes[i].depth) {
                    p.selected = i + 1;
                }
            }
            KeyCode::Right => self.expand_call(i),
            KeyCode::Left if tree.nodes[i].expanded => {
                tree.collapse(i);
                p.rows = tree.rows();
            }
            KeyCode::Left => {
                if let Some(j) = tree.parent(i) {
                    p.selected = j;
                }
            }
            KeyCode::Char('h') if k.modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                self.switch_calls()
            }
            KeyCode::Backspace if k.modifiers.contains(KeyModifiers::ALT) => self.switch_calls(),
            _ => return false,
        }
        true
    }

    /// Callers ↔ callees, from the root again.
    fn switch_calls(&mut self) {
        let Overlay::Pick(p) = &mut self.overlay else { return };
        let PickKind::Calls(_, tree) = &mut p.kind else { return };
        tree.incoming = !tree.incoming;
        tree.generation += 1;
        tree.collapse(0);
        if let Overlay::Pick(PickState { kind: PickKind::Calls(path, tree), .. }) =
            std::mem::replace(&mut self.overlay, Overlay::None)
        {
            self.show_calls(*tree, path);
        }
    }

    /// `Enter` on row `i`.
    pub(crate) fn call_chosen(&mut self, tree: &CallTree, i: usize) {
        if let Some(n) = tree.nodes.get(i) {
            self.go_to_lsp_place(n.target.0.clone(), n.target.1);
        }
    }
}

#[cfg(test)]
mod qa7_tests {
    use super::*;

    /// A server may name any u32 line; the row shows it without overflowing.
    #[test]
    fn row_of_the_last_u32_line() {
        let node = |name: &str, line: u32| CallNode {
            depth: 0,
            item: Value::Null,
            name: name.into(),
            target: (PathBuf::from("/p/a.c"), (line, 0)),
            count: 0,
            expanded: false,
            loading: false,
            repeat: false,
        };
        let tree = CallTree { incoming: true, nodes: vec![node("f", u32::MAX), node("g", 0)], generation: 0 };
        assert_eq!(tree.rows(), ["f  a.c:4294967296", "g  a.c:1"]);
    }
}
