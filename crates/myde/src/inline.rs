//! Inline Variable (`Ctrl+Alt+N`, Spec 13.2): the start value of a local variable replaces its
//! uses, the declaration goes. The places come from clangd's `documentHighlight`; then clangd's
//! syntax tree of the function (`textDocument/ast`) tells what the text does not: what a macro
//! expands to, implicit conversions, side effects and what may change the value in between.
//! Anything that could change what the program does is refused.

use crate::app::App;
use crate::lsp::Pending;
use crate::overlay::Overlay;
use myde_core::Lang;
use myde_core::decl::{DeclError, InitError, decl_extent, fills_slot_in, function_body, initializer, needs_parens};
use myde_core::text::word_at;
use myde_core::textpos::{Enc, from_lsp_in, to_lsp_in};
use myde_core::{Change, Edit, Rope, Selections, Transaction};
use myde_lsp::protocol::{parse_range, path_to_uri, pos_json};
use myde_lsp::serde_json::{Value, json};

use std::path::PathBuf;

/// What the text check found; the syntax tree decides the rest.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    doc: PathBuf,
    version: u64,
    head: usize,
    name: String,
    /// The name in the declaration.
    decl: usize,
    /// What goes with the declaration.
    extent: (usize, usize),
    /// Right after the declaration's `;`.
    end: usize,
    /// The start value.
    value: (usize, usize),
    /// The reading places, in order.
    reads: Vec<(usize, usize)>,
}

impl App {
    /// `Inline` (Ctrl+Alt+N) on the variable at the caret.
    pub fn inline_variable(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        if a == b {
            return self.set_status("Kein Name am Caret");
        }
        let pos = to_lsp_in(rope, head, self.lsp.enc_of(&dv.doc.path));
        let params = json!({"textDocument": {"uri": path_to_uri(&dv.doc.path)}, "position": pos_json(pos)});
        let pending = Pending::Inline { doc: dv.doc.path.clone(), version: dv.doc.version(), head };
        self.lsp.sync(&self.docs);
        if self.lsp.request("textDocument/documentHighlight", params, pending).is_none() {
            self.set_status("clangd nicht bereit");
        }
    }

    pub(crate) fn on_inline(&mut self, result: Value, (doc, head, version): (PathBuf, usize, u64)) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some((doc.clone(), head, version)) || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let enc = self.lsp.enc_of(&doc);
        let Some(dv) = self.active_doc() else { return };
        let (rope, lang) = (dv.doc.rope(), dv.doc.lang);
        // (from, to, kind): 1 text (the declaration), 2 read, 3 write.
        let mut spots: Vec<(usize, usize, u64)> = result
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|h| {
                let r = parse_range(&h["range"])?;
                Some((from_lsp_in(rope, r.0, enc), from_lsp_in(rope, r.1, enc), h["kind"].as_u64().unwrap_or(1)))
            })
            .collect();
        spots.sort();
        // A place sent twice is one place (two changes there would overlap); any kind but
        // reading wins.
        spots.dedup_by(|b, a| {
            let same = (a.0, a.1) == (b.0, b.1);
            if same && a.2 == 2 {
                a.2 = b.2;
            }
            same
        });
        let (a, b) = word_at(rope, head);
        let name = rope.slice(a..b).to_string();
        // A local is declared before its uses: the first place is the declaration.
        let Some(&(decl, _, _)) = spots.first() else {
            return self.set_status(format!("„{name}“ ist hier keine Variable"));
        };
        // clangd reports a use inside a macro at the macro's name.
        if spots.iter().any(|s| rope.slice(s.0..s.1) != name.as_str() || word_at(rope, s.0) != (s.0, s.1)) {
            return self.set_status(format!("„{name}“ wird in einem Makro benutzt – nicht einbettbar"));
        }
        // Writes are kind 3; writes to a member or element (`p.x = 1`) come as kind 1.
        if spots[1..].iter().any(|s| s.2 != 2) {
            return self.set_status(format!("„{name}“ wird später geändert – nicht einbettbar"));
        }
        let extent = match decl_extent(rope, lang, decl) {
            Ok(e) => e,
            Err(DeclError::Parameter) => return self.set_status("Parameter lassen sich nicht einbetten"),
            Err(DeclError::Several) => {
                return self.set_status(format!(
                    "„{name}“ steht mit anderen Namen in einer Deklaration – bitte von Hand trennen"
                ));
            }
            Err(DeclError::Unknown) => return self.set_status(format!("Deklaration von „{name}“ nicht erkannt")),
        };
        if extent.top_level {
            return self.set_status("Nur lokale Variablen lassen sich einbetten");
        }
        let end = (extent.from..extent.to).rev().find(|&p| rope.char(p) == ';').map_or(extent.to, |p| p + 1);
        let value = match initializer(rope, lang, decl, end) {
            Ok((x, _)) if rope.slice(decl..x).chars().any(|c| c == '[') => {
                return self.set_status("Arrays lassen sich nicht einbetten");
            }
            Ok(v) => v,
            Err(InitError::None) => return self.set_status(format!("„{name}“ hat keinen Startwert")),
            Err(InitError::Braced) => return self.set_status("Ein {…}-Startwert lässt sich nicht einbetten"),
        };
        let reads: Vec<(usize, usize)> =
            spots.iter().filter(|s| s.0 < extent.from || s.0 >= extent.to).map(|s| (s.0, s.1)).collect();
        let address = |p: usize| {
            let amp = (0..p).rev().find(|&q| !rope.char(q).is_whitespace());
            amp.is_some_and(|q| {
                rope.char(q) == '&' && (q == 0 || rope.char(q - 1) != '&') && myde_core::text::unary_operator(rope, q)
            })
        };
        if reads.iter().any(|r| address(r.0)) {
            return self.set_status(format!("Von „{name}“ wird die Adresse genommen – nicht einbettbar"));
        }
        // The value must mean the same at every use: no name in it may change before.
        let last = reads.last().map_or(extent.to, |r| r.1);
        let between = rope.slice(extent.to.min(last)..last).to_string();
        let text = rope.slice(value.0..value.1).to_string();
        if let Some(n) = value_names(&text).into_iter().find(|n| changed_in(&between, n)) {
            return self.set_status(format!("„{n}“ ändert sich vor einer Verwendung von „{name}“ – nicht einbettbar"));
        }
        let Some(open) = function_body(rope, lang, decl) else {
            return self.set_status("Nur lokale Variablen lassen sich einbetten");
        };
        let range =
            json!({"start": pos_json(to_lsp_in(rope, open, enc)), "end": pos_json(to_lsp_in(rope, open + 1, enc))});
        let params = json!({"textDocument": {"uri": path_to_uri(&doc)}, "range": range});
        let plan = Plan { doc, version, head, name, decl, extent: (extent.from, extent.to), end, value, reads };
        if self.lsp.request("textDocument/ast", params, Pending::InlineAst(Box::new(plan))).is_none() {
            self.set_status("clangd nicht bereit");
        }
    }

    /// The syntax tree of the function body came: check and inline.
    pub(crate) fn on_inline_ast(&mut self, result: Result<Value, String>, p: Plan) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some((p.doc.clone(), p.head, p.version)) || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let enc = self.lsp.enc_of(&p.doc);
        let Some(dv) = self.active_doc() else { return };
        let (rope, lang) = (dv.doc.rope(), dv.doc.lang);
        let root = match result {
            Ok(v) if v.is_object() => tree(&v, rope, enc, (0, rope.len_chars())),
            _ => return self.set_status(format!("clangd liefert keinen Syntaxbaum – „{}“ nicht eingebettet", p.name)),
        };
        let (changes, status) = match check(rope, lang, &root, &p) {
            Ok(x) => x,
            Err(why) => return self.set_status(why),
        };
        let first = p.reads.first().map_or(p.extent.0, |r| r.0);
        let caret = Transaction::new(rope, changes.clone()).map_pos(first, myde_core::Assoc::After);
        let version = dv.doc.version();
        crate::actions::edit_op(self, |d, _| {
            let tx = Transaction::new(d.rope(), changes.clone());
            Some(Edit::new(tx, Selections::caret(caret)))
        });
        if self.active_doc().is_some_and(|d| d.doc.version() != version) {
            self.set_status(status); // else read-only: edit_op said so
        }
    }
}

/// A node of clangd's syntax tree, at char positions. A node from a macro's text has no range:
/// it gets its parent's, `spelled` is false.
struct Node {
    role: String,
    kind: String,
    detail: String,
    /// clangd's dump of the node (`DeclRefExpr 0x… 'int' lvalue Var 0x… 'x' 'int'`).
    arcana: String,
    from: usize,
    to: usize,
    spelled: bool,
    kids: Vec<Node>,
}

fn tree(v: &Value, rope: &Rope, enc: Enc, outer: (usize, usize)) -> Node {
    let own = parse_range(&v["range"]).map(|r| (from_lsp_in(rope, r.0, enc), from_lsp_in(rope, r.1, enc)));
    let (from, to) = own.unwrap_or(outer);
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let kids = v["children"].as_array().map_or(&[][..], Vec::as_slice);
    Node {
        role: text("role"),
        kind: text("kind"),
        detail: text("detail"),
        arcana: text("arcana"),
        from,
        to,
        spelled: own.is_some(),
        kids: kids.iter().map(|k| tree(k, rope, enc, (from, to))).collect(),
    }
}

impl Node {
    fn is(&self, kind: &str, detail: &str) -> bool {
        self.kind == kind && self.detail == detail
    }

    /// The id clangd gives a declaration (`VarDecl 0x…`).
    fn id(&self) -> Option<&str> {
        self.arcana.split_whitespace().nth(1).filter(|t| t.starts_with("0x"))
    }

    /// What a reference names: its kind (`Var`, `ParmVar`, `Function`, `EnumConstant` …) and id.
    fn target(&self) -> Option<(&str, &str)> {
        let quoted = format!("'{}'", self.detail);
        let t: Vec<&str> = self.arcana.split_whitespace().collect();
        (2..t.len().saturating_sub(1)).find(|&k| t[k].starts_with("0x") && t[k + 1] == quoted).map(|k| (t[k - 1], t[k]))
    }

    /// Can change something: a call, an assignment, `++`, `--`, a statement expression.
    fn effect(&self) -> bool {
        matches!(self.kind.as_str(), "Call" | "CompoundAssignOperator" | "Stmt" | "VAArg" | "GCCAsm" | "Recovery")
            || self.is("BinaryOperator", "=")
            || (self.kind == "UnaryOperator" && matches!(self.detail.as_str(), "++" | "--"))
    }

    /// Reads memory through a pointer or an index.
    fn memory(&self) -> bool {
        self.is("UnaryOperator", "*")
            || self.kind == "ArraySubscript"
            || (self.kind == "Member" && !self.arcana.split_whitespace().any(|t| t.starts_with('.')))
    }
}

/// The tree in preorder: a node's subtree is `i..end`.
struct Flat<'a> {
    n: &'a Node,
    up: Option<usize>,
    end: usize,
}

fn flatten<'a>(n: &'a Node, up: Option<usize>, out: &mut Vec<Flat<'a>>) {
    let i = out.len();
    out.push(Flat { n, up, end: 0 });
    for k in &n.kids {
        flatten(k, Some(i), out);
    }
    out[i].end = out.len();
}

/// The parents of `i`, nearest first.
fn ups(ast: &[Flat], i: usize) -> Vec<usize> {
    std::iter::successors(ast[i].up, |&a| ast[a].up).collect()
}

/// The children of `i`, in order.
fn kids(ast: &[Flat], i: usize) -> Vec<usize> {
    (i + 1..ast[i].end).filter(|&k| ast[k].up == Some(i)).collect()
}

/// Casts that do not change the value where a use stands: reading a variable, adding `const`,
/// an array or function becoming a pointer (a use in `sizeof` is no reading place).
const HARMLESS: [&str; 5] =
    ["LValueToRValue", "NoOp", "ArrayToPointerDecay", "FunctionToPointerDecay", "BuiltinFnToFnPtr"];

/// Expressions that bind tighter than any operator around them.
const PRIMARY: [&str; 13] = [
    "DeclRef",
    "IntegerLiteral",
    "FloatingLiteral",
    "CharacterLiteral",
    "StringLiteral",
    "Paren",
    "Call",
    "ArraySubscript",
    "Member",
    "CompoundLiteral",
    "PredefinedExpr",
    "GenericSelection",
    "Stmt",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Needs no parentheses anywhere.
    Primary,
    /// Needs them unless it fills a whole slot.
    Operators,
    /// `(T)x`: needs them only before `[`, `(`, `.`, `->`.
    Cast,
}

/// The changes and the message, or why not.
fn check(rope: &Rope, lang: Lang, root: &Node, p: &Plan) -> Result<(Vec<Change>, String), String> {
    let name = p.name.as_str();
    let mut ast = Vec::new();
    flatten(root, None, &mut ast);
    let mismatch = || format!("clangds Syntaxbaum passt nicht zum Text – „{name}“ nicht eingebettet");
    let var = (0..ast.len())
        .find(|&i| {
            let n = ast[i].n;
            n.role == "declaration"
                && n.kind == "Var"
                && n.detail == name
                && n.spelled
                && n.from <= p.decl
                && p.decl < n.to
        })
        .ok_or_else(mismatch)?;
    let vn = ast[var].n;
    let stmt = ast[var].up.filter(|&s| ast[s].n.kind == "Decl").ok_or_else(mismatch)?;
    let block = ast[stmt].up.filter(|&b| ast[b].n.kind == "Compound").ok_or_else(mismatch)?;
    let init = *kids(&ast, var).iter().rfind(|&&k| ast[k].n.role == "expression").ok_or_else(mismatch)?;
    let ty = kids(&ast, var).into_iter().map(|k| ast[k].n).find(|n| n.role == "type");
    let volatile = |n: &Node| n.arcana.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == "volatile");
    if volatile(vn) || ty.is_some_and(volatile) {
        return Err(format!("„{name}“ ist volatile – nicht einbettbar"));
    }
    let id = vn.id();
    let uses: Vec<usize> = (0..ast.len())
        .filter(|&i| {
            let n = ast[i].n;
            n.kind == "DeclRef"
                && n.detail == name
                && !(var..ast[var].end).contains(&i)
                && match (n.target(), id) {
                    (Some((_, a)), Some(b)) => a == b,
                    _ => n.from >= p.end,
                }
        })
        .collect();
    // Every reading place is a use in the tree and the other way round (a macro may use one twice).
    let at = |r: &(usize, usize)| uses.iter().any(|&u| ast[u].n.spelled && (ast[u].n.from, ast[u].n.to) == *r);
    if !p.reads.iter().all(at) || uses.iter().any(|&u| !p.reads.contains(&(ast[u].n.from, ast[u].n.to))) {
        return Err(mismatch());
    }
    let value = init..ast[init].end;
    if value.clone().any(|i| ast[i].n.kind == "Recovery") {
        return Err(format!("Der Startwert von „{name}“ enthält Fehler – nicht einbettbar"));
    }
    let effect = value.clone().any(|i| ast[i].n.effect());
    if effect && uses.is_empty() {
        return Err(format!("„{name}“ ist unbenutzt, sein Startwert hat aber Nebenwirkungen – bitte von Hand löschen"));
    }
    if effect && uses.len() > 1 {
        return Err(format!(
            "Der Startwert von „{name}“ hat Nebenwirkungen und liefe dann {}-mal – nicht einbettbar",
            uses.len()
        ));
    }
    // The names the value reads; what may change them.
    let names: Vec<&str> =
        value.clone().filter(|&i| ast[i].n.kind == "DeclRef").map(|i| ast[i].n.detail.as_str()).collect();
    let refs = |r: std::ops::Range<usize>| -> Vec<&str> {
        r.filter(|&i| ast[i].n.kind == "DeclRef").map(|i| ast[i].n.detail.as_str()).collect()
    };
    let escaped: Vec<&str> = (0..ast.len())
        .filter(|&i| ast[i].n.is("UnaryOperator", "&") || ast[i].n.is("ImplicitCast", "ArrayToPointerDecay"))
        .flat_map(|i| refs(i..ast[i].end))
        .collect();
    let locals: Vec<&str> = ast
        .iter()
        .filter(|f| f.n.role == "declaration" && f.n.kind == "Var")
        .filter(|f| !f.n.arcana.split_whitespace().any(|t| t == "static" || t == "extern"))
        .filter_map(|f| f.n.id())
        .collect();
    // A local whose address nobody has: only a statement naming it changes it.
    let private = |n: &Node| match n.target() {
        Some(("ParmVar", _)) => !escaped.contains(&n.detail.as_str()),
        Some(("Var", id)) => locals.contains(&id) && !escaped.contains(&n.detail.as_str()),
        _ => false,
    };
    // Only the address of it (`&x`, an array) is no reading.
    let address = |i: usize| {
        ast[i]
            .up
            .is_some_and(|a| ast[a].n.is("UnaryOperator", "&") || ast[a].n.is("ImplicitCast", "ArrayToPointerDecay"))
    };
    let pure = !effect
        && value.clone().all(|i| {
            let n = ast[i].n;
            !n.memory()
                && (n.kind != "DeclRef"
                    || matches!(n.target(), Some(("Function" | "EnumConstant", _)))
                    || private(n)
                    || address(i))
        });
    if effect {
        if let Some(&u) = uses.first() {
            once(&ast, u, stmt, block, &names, &private).map_err(|()| {
            format!(
                "Der Startwert von „{name}“ hat Nebenwirkungen, die nächste Anweisung bräuchte ihn zuerst und genau einmal – nicht einbettbar"
            )
        })?;
        }
    }
    // From the declaration to the last use; a loop around a use repeats all of itself, a label
    // may be jumped to from anywhere.
    let last = uses.iter().copied().max_by_key(|&u| ast[u].n.to);
    let mut wend = last.map_or(p.end, |u| ast[u].n.to);
    for &u in &uses {
        for a in ups(&ast, u) {
            if matches!(ast[a].n.kind.as_str(), "For" | "While" | "Do") && ast[a].n.from >= p.end {
                wend = wend.max(ast[a].n.to);
            }
        }
    }
    if ast
        .iter()
        .any(|f| matches!(f.n.kind.as_str(), "Label" | "Case" | "Default") && (p.end..wend).contains(&f.n.from))
    {
        wend = wend.max(ast[block].n.to);
    }
    let repeated = last.is_some_and(|u| wend > ast[u].n.to);
    let later = |e: &[usize]| last.is_some_and(|u| !repeated && ups(&ast, u).iter().any(|a| e.contains(a)));
    let changes_msg = || {
        format!(
            "Der Startwert von „{name}“ liest Speicher oder globale Variablen, die sich vor einer Verwendung ändern können – nicht einbettbar"
        )
    };
    for i in (0..ast.len()).filter(|&i| (p.end..wend).contains(&ast[i].n.from) && !uses.contains(&i)) {
        let n = ast[i].n;
        if n.role == "declaration" && n.kind == "Var" && names.contains(&n.detail.as_str()) {
            return Err(format!(
                "„{}“ wird vor einer Verwendung von „{name}“ neu deklariert – nicht einbettbar",
                n.detail
            ));
        }
        let write = n.is("BinaryOperator", "=")
            || n.kind == "CompoundAssignOperator"
            || (n.kind == "UnaryOperator" && matches!(n.detail.as_str(), "++" | "--" | "&"));
        if write {
            if let Some(&t) = kids(&ast, i).first() {
                if let Some(x) = refs(t..ast[t].end).into_iter().find(|x| names.contains(x)) {
                    return Err(format!("„{x}“ ändert sich vor einer Verwendung von „{name}“ – nicht einbettbar"));
                }
                // Through a pointer or into a global: it may be what the value reads.
                let plain = ast[t].n.kind == "DeclRef" && private(ast[t].n);
                if !pure && n.detail != "&" && !plain && !later(&[i]) {
                    return Err(changes_msg());
                }
            }
        }
        // A call (or assignment) the last use is part of runs after it.
        if !pure && ((n.kind == "Call" && !later(&[i])) || n.kind == "GCCAsm") {
            return Err(changes_msg());
        }
    }
    // The text that goes in. In `_Generic` or `sizeof` the type counts too, not only the value.
    let typed = uses.iter().any(|&u| {
        ups(&ast, u).iter().any(|&a| matches!(ast[a].n.kind.as_str(), "GenericSelection" | "UnaryExprOrTypeTrait"))
    });
    let mut core = init;
    let mut casts: Vec<&str> = Vec::new();
    while ast[core].n.kind == "ImplicitCast" && core + 1 < ast[core].end {
        let d = ast[core].n.detail.as_str();
        if !HARMLESS.contains(&d) || (typed && d != "LValueToRValue") {
            casts.push(d);
        }
        core += 1;
    }
    let cn = ast[core].n;
    let text = rope.slice(p.value.0..p.value.1).to_string();
    let primary = PRIMARY.contains(&cn.kind.as_str()) && !needs_parens(&text);
    let literal = if typed { None } else { typed_literal(cn, ty, &text, &casts) };
    let assigns = cn.is("BinaryOperator", "=") || cn.kind == "CompoundAssignOperator";
    let (text, shape, cast) = if casts.is_empty() {
        (text, if primary { Shape::Primary } else { Shape::Operators }, None)
    } else if let Some(t) = literal {
        (t, Shape::Primary, None)
    } else {
        let spelled = ty.filter(|t| t.spelled).map(|t| rope.slice(t.from..t.to).to_string());
        let t = spelled
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty() && !t.contains(['[', '(', '{', '=', ',', ';']))
            .ok_or_else(|| {
                format!("Der Typ von „{name}“ lässt sich nicht als Umwandlung schreiben – nicht einbettbar")
            })?;
        let unary = primary || matches!(cn.kind.as_str(), "UnaryOperator" | "UnaryExprOrTypeTrait" | "CStyleCast");
        let operand = if unary { text } else { format!("({text})") };
        (format!("({t}){operand}"), Shape::Cast, Some(t))
    };
    let mut changes: Vec<Change> = Vec::new();
    // Lexed once: per use it would be quadratic in long files.
    let structure = myde_core::decl::structure(rope, lang);
    for &(f, t) in &p.reads {
        let mut wrap = false;
        for &u in uses.iter().filter(|&&u| (ast[u].n.from, ast[u].n.to) == (f, t)) {
            let ups = ups(&ast, u);
            // Inside a macro call: a parent in the statement made partly from the macro's own text.
            let mut statement = ups.iter().copied().take_while(|&a| ast[a].n.kind != "Compound");
            let mac = statement.find(|&a| kids(&ast, a).iter().any(|&k| !ast[k].n.spelled));
            if mac.is_some_and(|m| (m..ast[m].end).any(|i| ast[i].n.kind == "StringLiteral" && !ast[i].n.spelled)) {
                return Err(format!("„{name}“ steht in einem Makro, das Text daraus machen könnte – nicht einbettbar"));
            }
            let mac = mac.is_some();
            let parent = ups.iter().copied().find(|&a| ast[a].n.kind != "ImplicitCast");
            let inside = |k: Option<&usize>| k.is_some_and(|&k| ast[k].n.from <= f && t <= ast[k].n.to);
            let slot = !mac
                && fills_slot_in(rope, lang, &structure, f, t)
                && parent.is_some_and(|a| match ast[a].n.kind.as_str() {
                    // An argument, not the called function; the index, not the array.
                    "Call" => !inside(kids(&ast, a).first()),
                    "ArraySubscript" => inside(kids(&ast, a).get(1)),
                    "BinaryOperator" => matches!(ast[a].n.detail.as_str(), "=" | ","),
                    // `if ((a = 3))`, as gcc wants an assignment there.
                    "If" | "While" | "Do" | "For" => !assigns,
                    k => matches!(
                        k,
                        "Paren" | "Var" | "Return" | "InitList" | "Switch" | "Compound" | "CompoundAssignOperator"
                    ),
                });
            // A cast binds tighter than any operator but `[]`, `()`, `.` and `->` after it.
            let operand = !mac
                && parent.is_some_and(|a| match ast[a].n.kind.as_str() {
                    "BinaryOperator" | "CompoundAssignOperator" | "ConditionalOperator" | "CStyleCast" => true,
                    "UnaryOperator" => matches!(ast[a].n.detail.as_str(), "-" | "+" | "!" | "~" | "*"),
                    _ => false,
                });
            wrap |= match shape {
                // `{1, 2}` of a compound literal would split a macro's arguments.
                Shape::Primary => mac && text.contains('{'),
                Shape::Operators => !slot,
                Shape::Cast => !slot && !operand,
            };
        }
        let text = if wrap { format!("({text})") } else { text.clone() };
        changes.push(Change { from: f, to: t, text });
    }
    changes.push(Change { from: p.extent.0, to: p.extent.1, text: String::new() });
    changes.sort_by_key(|c| c.from);
    let n = p.reads.len();
    let places = if n == 1 { "1 Stelle".to_string() } else { format!("{n} Stellen") };
    let status = match (n, cast) {
        (0, _) => format!("„{name}“ war unbenutzt – Deklaration gelöscht"),
        (_, Some(t)) => format!("„{name}“ eingebettet ({places}, mit Umwandlung ({t}) wie in der Deklaration)"),
        _ => format!("„{name}“ eingebettet ({places})"),
    };
    Ok((changes, status))
}

/// A start value with side effects at its one use `u`: the statement right after the
/// declaration `stmt` must evaluate it first and exactly once – nothing else may run or be read
/// in the same expression that it could change.
fn once(
    ast: &[Flat],
    u: usize,
    stmt: usize,
    block: usize,
    names: &[&str],
    private: &dyn Fn(&Node) -> bool,
) -> Result<(), ()> {
    let chain: Vec<usize> = ups(ast, u).into_iter().take_while(|&a| a != block).collect();
    let st = *chain.last().ok_or(())?;
    let order = kids(ast, block);
    if order.iter().position(|&k| k == stmt).map(|i| i + 1) != order.iter().position(|&k| k == st) {
        return Err(());
    }
    let mut below = u;
    for &a in &chain {
        let n = ast[a].n;
        let first = kids(ast, a).first() == Some(&below);
        let ok = match n.kind.as_str() {
            "For" | "While" | "Do" | "Label" | "Case" | "Default" | "Compound" | "BinaryConditionalOperator" => false,
            "UnaryExprOrTypeTrait" | "GenericSelection" => false,
            "If" | "Switch" | "ConditionalOperator" => first,
            "BinaryOperator" if matches!(n.detail.as_str(), "&&" | "||") => first,
            _ => true,
        };
        if !ok {
            return Err(());
        }
        below = a;
    }
    // The whole expression the use is part of.
    let full = chain.iter().copied().take_while(|&a| ast[a].n.role == "expression").last().unwrap_or(u);
    let full = if ast[st].n.role == "expression" { st } else { full };
    let mut i = full;
    while i < ast[full].end {
        let n = ast[i].n;
        if i == u || chain.contains(&i) {
            i += 1;
            continue;
        }
        // Not evaluated.
        if n.kind == "UnaryExprOrTypeTrait" || n.role == "type" {
            i = ast[i].end;
            continue;
        }
        let inert = match n.kind.as_str() {
            "IntegerLiteral"
            | "FloatingLiteral"
            | "CharacterLiteral"
            | "StringLiteral"
            | "ImplicitCast"
            | "Paren"
            | "CStyleCast"
            | "ConditionalOperator"
            | "Constant" => true,
            "BinaryOperator" => n.detail != "=",
            "UnaryOperator" => matches!(n.detail.as_str(), "-" | "+" | "!" | "~"),
            "DeclRef" => {
                matches!(n.target(), Some(("Function" | "EnumConstant", _)))
                    || (private(n) && !names.contains(&n.detail.as_str()))
            }
            _ => false,
        };
        if !inert {
            return Err(());
        }
        i += 1;
    }
    Ok(())
}

/// A literal start value that needs no cast for type `ty`: it keeps its value and is promoted
/// to `int` anyway (`'a'` for a `char`), or it can carry the type itself (`5L`, `2.0`).
fn typed_literal(core: &Node, ty: Option<&Node>, value: &str, casts: &[&str]) -> Option<String> {
    let ty = ty.filter(|t| t.kind == "Builtin")?.detail.as_str();
    let lit: u64 = match core.kind.as_str() {
        "IntegerLiteral" => core.detail.parse().ok()?,
        "CharacterLiteral" => core.arcana.split_whitespace().last()?.parse().ok()?,
        _ => return None,
    };
    let digits = !value.is_empty() && value.chars().all(|c| c.is_ascii_digit());
    let decimal = digits && (value == "0" || !value.starts_with('0'));
    let hex = value.len() > 2
        && (value.starts_with("0x") || value.starts_with("0X"))
        && value[2..].chars().all(|c| c.is_ascii_hexdigit());
    // Up to `INT_MAX` a suffix gives exactly its type.
    let suffix = |s: &str| ((digits || hex) && lit <= i32::MAX as u64).then(|| format!("{value}{s}"));
    let same = |max: u64| (lit <= max).then(|| value.to_string());
    match (casts, ty) {
        (["IntegralCast"], "char" | "signed char") => same(127),
        (["IntegralCast"], "unsigned char") => same(255),
        (["IntegralCast"], "short") => same(32767),
        (["IntegralCast"], "unsigned short") => same(65535),
        (["IntegralToBoolean"], "_Bool" | "bool") => same(1),
        (["IntegralCast"], "unsigned int") => suffix("U"),
        (["IntegralCast"], "long") => suffix("L"),
        (["IntegralCast"], "unsigned long") => suffix("UL"),
        (["IntegralCast"], "long long") => suffix("LL"),
        (["IntegralCast"], "unsigned long long") => suffix("ULL"),
        // Exactly representable.
        (["IntegralToFloating"], "double") if decimal && value.len() <= 15 => Some(format!("{value}.0")),
        (["IntegralToFloating"], "float") if decimal && value.len() <= 6 => Some(format!("{value}.0f")),
        _ => None,
    }
}

/// The names a value reads (not the called functions' names, not keywords like `sizeof`).
fn value_names(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_alphabetic() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let member = start > 0
                && (chars[start - 1] == '.' || (start > 1 && chars[start - 2] == '-' && chars[start - 1] == '>'));
            if word != "sizeof" && !member && !out.contains(&word) {
                out.push(word);
            }
        } else if chars[i] == '"' || chars[i] == '\'' {
            let q = chars[i];
            i += 1;
            while i < chars.len() && chars[i] != q {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    out
}

/// `text` assigns `name`, steps it (`++`/`--`) or takes its address.
fn changed_in(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(i) = text[from..].find(name).map(|i| i + from) {
        from = i + name.len();
        let before = text[..i].trim_end();
        let after = text[i + name.len()..].trim_start();
        if text[..i].chars().last().is_some_and(word) || text[i + name.len()..].chars().next().is_some_and(word) {
            continue;
        }
        let assign = after.starts_with('=') && !after.starts_with("==");
        let compound = ["+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "++", "--"]
            .iter()
            .any(|op| after.starts_with(op));
        let pre = before.ends_with("++") || before.ends_with("--");
        let addr = before.ends_with('&') && !before.ends_with("&&");
        if assign || compound || pre || addr {
            return true;
        }
    }
    false
}
