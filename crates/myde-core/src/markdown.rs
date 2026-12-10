//! Markdown reading view: pulldown-cmark events → styled lines wrapped at a width (Spec 7.5).

use crate::lexer::{Lang, LexState, Tok, lex_line};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
    /// Inline code (grey background).
    pub code: bool,
    /// Grey text: quotes, link addresses, image placeholders, `↪`.
    pub dim: bool,
    /// Heading level 1–6, 0 for none.
    pub heading: u8,
    /// Token color inside C code blocks.
    pub tok: Option<Tok>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub spans: Vec<(String, Look)>,
    /// Index into `Rendered::blocks` for lines of a code block.
    pub block: Option<usize>,
    /// Code-block background over the whole width.
    pub fill: bool,
    /// Text for copying; `None` for the continuation of a wrapped code line.
    pub copy: Option<String>,
    /// Continues the previous line of the same paragraph: copied with a space, not a line break.
    pub joins: bool,
    /// Level and text on the first line of a heading.
    pub heading: Option<(u8, String)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rendered {
    pub lines: Vec<Line>,
    /// Raw code of every code block.
    pub blocks: Vec<String>,
    /// Level, text and line of every heading.
    pub headings: Vec<(u8, String, usize)>,
}

impl Rendered {
    pub fn texts(&self) -> Vec<String> {
        self.lines.iter().map(|l| l.spans.iter().map(|(t, _)| t.as_str()).collect()).collect()
    }

    /// Copy text of lines `from..=to`.
    pub fn copy(&self, from: usize, to: usize) -> String {
        let mut out = String::new();
        let mut first = true;
        for l in self.lines.iter().take(to.saturating_add(1)).skip(from) {
            let Some(c) = &l.copy else { continue };
            if !first {
                out.push(if l.joins { ' ' } else { '\n' });
            }
            out.push_str(c);
            first = false;
        }
        out
    }
}

type Inl = Vec<(char, Look)>;

enum Block {
    Heading(u8, Inl),
    Para(Inl),
    /// Code block; `lang` colors it (unknown or not built in: plain).
    Code {
        lang: Option<Lang>,
        text: String,
    },
    List {
        start: Option<u64>,
        tight: bool,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    Table {
        head: Vec<Inl>,
        rows: Vec<Vec<Inl>>,
    },
    Rule,
}

enum Frame {
    Blocks(Vec<Block>),
    Quote(Vec<Block>),
    List { start: Option<u64>, tight: bool, items: Vec<Vec<Block>> },
    Item(Vec<Block>),
    Table { head: Vec<Inl>, rows: Vec<Vec<Inl>>, row: Vec<Inl> },
}

#[derive(PartialEq)]
enum InlKind {
    Para,
    Heading(u8),
    Cell,
}

#[derive(Default)]
struct Styles {
    bold: usize,
    italic: usize,
    strike: usize,
    underline: usize,
}

/// Lists, items and quotes deeper than this are flattened into the level above: layout and drop
/// recurse once per level, and no note needs more.
const MAX_NEST: usize = 32;

struct Builder {
    stack: Vec<Frame>,
    /// Lists, items and quotes opened beyond `MAX_NEST` and not closed yet.
    deep: usize,
    inl: Option<(InlKind, Inl)>,
    styles: Styles,
    links: Vec<(String, usize)>,
    /// Alternative text and address of the image being read.
    image: Option<(String, String)>,
    code: Option<(Option<Lang>, String)>,
}

impl Builder {
    fn look(&self) -> Look {
        let heading = match &self.inl {
            Some((InlKind::Heading(l), _)) => *l,
            _ => 0,
        };
        Look {
            bold: self.styles.bold > 0 || heading > 0,
            italic: self.styles.italic > 0,
            strike: self.styles.strike > 0,
            underline: self.styles.underline > 0 || heading == 1,
            heading,
            ..Look::default()
        }
    }

    fn push_block(&mut self, b: Block) {
        match self.stack.last_mut().expect("root frame") {
            Frame::Blocks(v) | Frame::Quote(v) | Frame::Item(v) => v.push(b),
            Frame::List { items, .. } => items.push(vec![b]),
            Frame::Table { .. } => {}
        }
    }

    /// Text that is not in a paragraph (tight list items, HTML) becomes one.
    fn flush(&mut self) {
        if let Some((InlKind::Para, inl)) = self.inl.take() {
            self.push_block(Block::Para(inl));
        }
    }

    fn text(&mut self, t: &str, extra: Look) {
        if let Some((_, code)) = &mut self.code {
            code.push_str(t);
            return;
        }
        if let Some((alt, _)) = &mut self.image {
            alt.push_str(t);
            return;
        }
        let mut look = self.look();
        look.code |= extra.code;
        look.dim |= extra.dim;
        let inl = &mut self.inl.get_or_insert((InlKind::Para, Vec::new())).1;
        // The terminal drops control chars (a tab would glue two words): blanks, which wrap.
        inl.extend(t.chars().map(|c| (if c.is_control() && c != '\n' { ' ' } else { c }, look)));
    }

    fn start(&mut self, tag: Tag) {
        if matches!(tag, Tag::List(_) | Tag::Item | Tag::BlockQuote(_)) && self.stack.len() > MAX_NEST {
            self.flush();
            self.deep += 1;
            return;
        }
        match tag {
            Tag::Paragraph => {
                self.flush();
                let n = self.stack.len();
                if n >= 2 && matches!(self.stack[n - 1], Frame::Item(_)) {
                    if let Frame::List { tight, .. } = &mut self.stack[n - 2] {
                        *tight = false;
                    }
                }
                self.inl = Some((InlKind::Para, Vec::new()));
            }
            Tag::Heading { level, .. } => {
                self.flush();
                self.inl = Some((InlKind::Heading(level as u8), Vec::new()));
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                // Notes are mostly C: a block without a name is C too.
                let lang = match kind {
                    CodeBlockKind::Indented => Some(Lang::C),
                    // Also `rust,ignore` and pandoc's `{.c .numberLines}`.
                    CodeBlockKind::Fenced(name) => match name
                        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}'))
                        .find(|s| !s.is_empty())
                        .map_or("", |n| n.trim_start_matches('.'))
                    {
                        "" => Some(Lang::C),
                        n => Lang::from_name(n),
                    },
                };
                self.code = Some((lang, String::new()));
            }
            Tag::HtmlBlock => self.flush(),
            Tag::List(start) => {
                self.flush();
                self.stack.push(Frame::List { start, tight: true, items: Vec::new() });
            }
            Tag::Item => {
                self.flush();
                self.stack.push(Frame::Item(Vec::new()));
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.stack.push(Frame::Quote(Vec::new()));
            }
            Tag::Table(_) => {
                self.flush();
                self.stack.push(Frame::Table { head: Vec::new(), rows: Vec::new(), row: Vec::new() });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(Frame::Table { row, .. }) = self.stack.last_mut() {
                    row.clear();
                }
            }
            Tag::TableCell => self.inl = Some((InlKind::Cell, Vec::new())),
            Tag::Emphasis => self.styles.italic += 1,
            Tag::Strong => self.styles.bold += 1,
            Tag::Strikethrough => self.styles.strike += 1,
            Tag::Link { dest_url, .. } => {
                self.styles.underline += 1;
                let at = self.inl.as_ref().map_or(0, |(_, i)| i.len());
                self.links.push((dest_url.to_string(), at));
            }
            Tag::Image { dest_url, .. } => self.image = Some((String::new(), dest_url.to_string())),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        if matches!(tag, TagEnd::List(_) | TagEnd::Item | TagEnd::BlockQuote(_)) && self.deep > 0 {
            self.flush();
            self.deep -= 1;
            return;
        }
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => {
                if let Some((_, inl)) = &mut self.inl {
                    while inl.last().is_some_and(|(c, _)| *c == '\n') {
                        inl.pop();
                    }
                }
                self.flush();
            }
            TagEnd::Heading(_) => {
                if let Some((InlKind::Heading(l), inl)) = self.inl.take() {
                    self.push_block(Block::Heading(l, inl));
                }
            }
            TagEnd::CodeBlock => {
                if let Some((c, mut text)) = self.code.take() {
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    self.push_block(Block::Code { lang: c, text });
                }
            }
            TagEnd::List(_) => {
                self.flush();
                if let Some(Frame::List { start, tight, items }) = self.stack.pop() {
                    self.push_block(Block::List { start, tight, items });
                }
            }
            TagEnd::Item => {
                self.flush();
                if let Some(Frame::Item(blocks)) = self.stack.pop() {
                    if let Some(Frame::List { items, .. }) = self.stack.last_mut() {
                        items.push(blocks);
                    }
                }
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                if let Some(Frame::Quote(blocks)) = self.stack.pop() {
                    self.push_block(Block::Quote(blocks));
                }
            }
            TagEnd::TableCell => {
                let cell = self.inl.take().map(|(_, i)| i).unwrap_or_default();
                if let Some(Frame::Table { row, .. }) = self.stack.last_mut() {
                    row.push(cell);
                }
            }
            TagEnd::TableHead => {
                if let Some(Frame::Table { head, row, .. }) = self.stack.last_mut() {
                    *head = std::mem::take(row);
                    for (_, l) in head.iter_mut().flatten() {
                        l.bold = true;
                    }
                }
            }
            TagEnd::TableRow => {
                if let Some(Frame::Table { rows, row, .. }) = self.stack.last_mut() {
                    rows.push(std::mem::take(row));
                }
            }
            TagEnd::Table => {
                if let Some(Frame::Table { head, rows, .. }) = self.stack.pop() {
                    self.push_block(Block::Table { head, rows });
                }
            }
            TagEnd::Emphasis => self.styles.italic = self.styles.italic.saturating_sub(1),
            TagEnd::Strong => self.styles.bold = self.styles.bold.saturating_sub(1),
            TagEnd::Strikethrough => self.styles.strike = self.styles.strike.saturating_sub(1),
            TagEnd::Link => {
                self.styles.underline = self.styles.underline.saturating_sub(1);
                if let Some((url, at)) = self.links.pop() {
                    let shown: String = self
                        .inl
                        .as_ref()
                        .map_or(String::new(), |(_, i)| i[at.min(i.len())..].iter().map(|(c, _)| c).collect());
                    if !url.is_empty() && url != shown && format!("mailto:{shown}") != url {
                        self.text(&format!(" ({url})"), Look { dim: true, ..Look::default() });
                    }
                }
            }
            TagEnd::Image => {
                if let Some((alt, url)) = self.image.take() {
                    // `![](netz.png)`: the file name at least says which one.
                    let alt = if alt.trim().is_empty() { url.rsplit('/').next().unwrap_or("") } else { &alt };
                    self.text(&format!("[Bild: {alt}]"), Look { dim: true, ..Look::default() });
                }
            }
            _ => {}
        }
    }
}

fn parse(src: &str) -> Vec<Block> {
    let mut b = Builder {
        stack: vec![Frame::Blocks(Vec::new())],
        deep: 0,
        inl: None,
        styles: Styles::default(),
        links: Vec::new(),
        image: None,
        code: None,
    };
    for ev in Parser::new_ext(src, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH) {
        match ev {
            Event::Start(t) => b.start(t),
            Event::End(t) => b.end(t),
            Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => b.text(&t, Look::default()),
            Event::Code(t) => b.text(&t, Look { code: true, ..Look::default() }),
            Event::SoftBreak => b.text(" ", Look::default()),
            Event::HardBreak => b.text("\n", Look::default()),
            Event::Rule => {
                b.flush();
                b.push_block(Block::Rule);
            }
            Event::TaskListMarker(done) => b.text(if done { "[x] " } else { "[ ] " }, Look::default()),
            _ => {}
        }
    }
    b.flush();
    while b.stack.len() > 1 {
        // Unclosed containers cannot happen with pulldown-cmark; keep their content anyway.
        if let Some(Frame::Blocks(v) | Frame::Quote(v) | Frame::Item(v)) = b.stack.pop() {
            b.push_block(Block::Quote(v));
        }
    }
    match b.stack.pop() {
        Some(Frame::Blocks(v)) => v,
        _ => Vec::new(),
    }
}

/// Columns of `c` as the reading view draws it: a tab or other control character becomes one
/// cell (a space or U+FFFD), so it must count as one here too.
fn cw(c: char) -> usize {
    if c.is_control() { 1 } else { c.width().unwrap_or(0) }
}

fn spans(chars: &[(char, Look)]) -> Vec<(String, Look)> {
    let mut out: Vec<(String, Look)> = Vec::new();
    for &(c, l) in chars {
        match out.last_mut() {
            Some((t, last)) if *last == l => t.push(c),
            _ => out.push((c.to_string(), l)),
        }
    }
    out
}

/// Word wrap; returns the visual lines and whether each continues the previous one.
fn wrap(inl: &[(char, Look)], w: usize) -> Vec<(Inl, bool)> {
    let w = w.max(1);
    let mut out = Vec::new();
    for seg in inl.split(|(c, _)| *c == '\n') {
        let mut words: Vec<(Look, Inl)> = Vec::new();
        let mut space = Look::default();
        let mut cur: Inl = Vec::new();
        for &(c, l) in seg {
            if c == ' ' {
                if !cur.is_empty() {
                    words.push((space, std::mem::take(&mut cur)));
                }
                space = l;
            } else {
                cur.push((c, l));
            }
        }
        if !cur.is_empty() {
            words.push((space, cur));
        }
        let mut lines: Vec<Inl> = Vec::new();
        let mut line: Inl = Vec::new();
        let mut lw = 0;
        for (sp, word) in words {
            let ww: usize = word.iter().map(|(c, _)| cw(*c)).sum();
            if !line.is_empty() && lw + 1 + ww <= w {
                line.push((' ', sp));
                line.extend(word);
                lw += 1 + ww;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            lw = 0;
            for (c, l) in word {
                if lw + cw(c) > w && !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    lw = 0;
                }
                line.push((c, l));
                lw += cw(c);
            }
        }
        if !line.is_empty() || lines.is_empty() {
            lines.push(line);
        }
        // Lines after a hard break start fresh; soft-wrapped ones continue.
        out.extend(lines.into_iter().enumerate().map(|(i, l)| (l, i > 0)));
    }
    out
}

fn text_lines(inl: &[(char, Look)], w: usize) -> Vec<Line> {
    wrap(inl, w)
        .into_iter()
        .map(|(chars, joins)| {
            let copy: String = chars.iter().map(|(c, _)| c).collect();
            Line { spans: spans(&chars), copy: Some(copy), joins, ..Line::default() }
        })
        .collect()
}

fn blank() -> Line {
    Line { copy: Some(String::new()), ..Line::default() }
}

/// Puts `first` before the first line and `rest` before the others; too narrow: no prefix.
fn prefixed(lines: Vec<Line>, first: (&str, Look), rest: (&str, Look)) -> Vec<Line> {
    lines
        .into_iter()
        .enumerate()
        .map(|(i, mut l)| {
            let (p, look) = if i == 0 { first } else { rest };
            if !p.is_empty() {
                let p = if l.spans.is_empty() { p.trim_end() } else { p };
                l.spans.insert(0, (p.to_string(), look));
            }
            l
        })
        .collect()
}

fn width_of(s: &str) -> usize {
    s.chars().map(cw).sum()
}

fn layout(blocks: &[Block], w: usize, tight: bool, depth: usize, codes: &mut Vec<String>) -> Vec<Line> {
    let mut out = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 && !tight {
            out.push(blank());
        }
        out.extend(layout_block(b, w, depth, codes));
    }
    out
}

fn layout_block(b: &Block, w: usize, depth: usize, codes: &mut Vec<String>) -> Vec<Line> {
    match b {
        Block::Heading(level, inl) => {
            let mut lines = text_lines(inl, w);
            if let Some(first) = lines.first_mut() {
                first.heading = Some((*level, inl.iter().map(|(c, _)| c).collect()));
            }
            lines
        }
        Block::Para(inl) => text_lines(inl, w),
        Block::Code { lang, text } => code_lines(*lang, text, w, codes),
        Block::List { start, tight, items } => {
            let mut out = Vec::new();
            for (k, item) in items.iter().enumerate() {
                if k > 0 && !tight {
                    out.push(blank());
                }
                let marker = match start {
                    Some(n) => format!("{}. ", n + k as u64),
                    None if depth == 0 => "• ".to_string(),
                    None => "◦ ".to_string(),
                };
                let pw = width_of(&marker);
                // The item keeps two columns: room for any char (CJK and emoji take two).
                let (marker, pw) = if pw + 2 > w { (String::new(), 0) } else { (marker, pw) };
                let pad = " ".repeat(pw);
                let mut sub = layout(item, w - pw, *tight, depth + 1, codes);
                if sub.is_empty() {
                    sub.push(blank());
                }
                out.extend(prefixed(sub, (&marker, Look::default()), (&pad, Look::default())));
            }
            out
        }
        Block::Quote(blocks) => {
            let dim = Look { dim: true, ..Look::default() };
            if w < 4 {
                return layout(blocks, w, false, depth, codes);
            }
            let mut sub = layout(blocks, w - 2, false, depth, codes);
            for l in &mut sub {
                for (_, look) in &mut l.spans {
                    look.dim = true;
                }
            }
            prefixed(sub, ("│ ", dim), ("│ ", dim))
        }
        Block::Table { head, rows } => table_lines(head, rows, w),
        Block::Rule => vec![Line {
            spans: vec![("─".repeat(w), Look { dim: true, ..Look::default() })],
            copy: Some(String::new()),
            ..Line::default()
        }],
    }
}

fn code_lines(lang: Option<Lang>, text: &str, w: usize, codes: &mut Vec<String>) -> Vec<Line> {
    let idx = codes.len();
    codes.push(text.to_string());
    let margin = usize::from(w >= 3);
    let avail = w - margin;
    // Continued lines keep two columns besides the arrow (CJK and emoji take two).
    let arrow = avail >= 3;
    let dim = Look { dim: true, ..Look::default() };
    let mut state = LexState::default();
    let mut out = Vec::new();
    for raw in text.split('\n') {
        let line = raw.replace('\t', "    ");
        let mut chars: Inl = line.chars().map(|ch| (ch, Look::default())).collect();
        if let Some(lang) = lang {
            let (toks, next) = lex_line(lang, &line, state);
            state = next;
            for s in toks {
                for ch in chars.iter_mut().take(s.end).skip(s.start) {
                    ch.1.tok = Some(s.tok);
                }
            }
        }
        let mut first = true;
        let mut rest: &[(char, Look)] = &chars;
        loop {
            let room = if first || !arrow { avail } else { avail - 1 };
            let mut used = 0;
            let mut n = 0;
            while n < rest.len() && (used + cw(rest[n].0) <= room || n == 0) {
                used += cw(rest[n].0);
                n += 1;
            }
            let mut spans_ = Vec::new();
            if margin == 1 {
                spans_.push((" ".to_string(), Look::default()));
            }
            if !first && arrow {
                spans_.push(("↪".to_string(), dim));
            }
            spans_.extend(spans(&rest[..n]));
            out.push(Line {
                spans: spans_,
                block: Some(idx),
                fill: true,
                copy: first.then(|| raw.to_string()),
                ..Line::default()
            });
            rest = &rest[n..];
            first = false;
            if rest.is_empty() {
                break;
            }
        }
    }
    out
}

fn cell_text(inl: &Inl) -> usize {
    inl.iter().map(|(c, _)| cw(*c)).sum()
}

fn table_lines(head: &[Inl], rows: &[Vec<Inl>], w: usize) -> Vec<Line> {
    let n = head.len().max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if n == 0 {
        return Vec::new();
    }
    let sep = 3 * (n - 1);
    let all = std::iter::once(head).chain(rows.iter().map(Vec::as_slice));
    // A column is never narrower than its widest character (2 for CJK and emoji).
    let mut least = vec![1usize; n];
    for row in all.clone() {
        for (i, cell) in row.iter().enumerate() {
            least[i] = least[i].max(cell.iter().map(|(c, _)| cw(*c)).max().unwrap_or(1));
        }
    }
    if w < sep + least.iter().sum::<usize>() {
        // Too narrow for columns: every row as one wrapped line.
        let mut out = Vec::new();
        for row in all {
            let mut inl: Inl = Vec::new();
            for (i, cell) in row.iter().enumerate() {
                if i > 0 {
                    inl.extend(" │ ".chars().map(|c| (c, Look::default())));
                }
                inl.extend(cell.iter().copied());
            }
            out.extend(text_lines(&inl, w));
        }
        return out;
    }
    let mut widths = vec![1usize; n];
    for row in std::iter::once(head).chain(rows.iter().map(Vec::as_slice)) {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell_text(cell));
        }
    }
    let total: usize = widths.iter().sum();
    let avail = w - sep;
    if total > avail {
        // Nor than its longest word, if there is room: a column of text must not break "Name".
        let mut words = least.clone();
        for row in std::iter::once(head).chain(rows.iter().map(Vec::as_slice)) {
            for (i, cell) in row.iter().enumerate() {
                let longest = cell.split(|(c, _)| *c == ' ').map(|word| word.iter().map(|(c, _)| cw(*c)).sum());
                words[i] = words[i].max(longest.max().unwrap_or(0));
            }
        }
        if words.iter().sum::<usize>() <= avail {
            least = words;
        }
        let mut shrunk: Vec<usize> = (0..n).map(|i| (widths[i] * avail / total).max(least[i])).collect();
        while shrunk.iter().sum::<usize>() > avail {
            let i = (0..n).filter(|&i| shrunk[i] > least[i]).max_by_key(|&i| shrunk[i]).expect("room checked");
            shrunk[i] -= 1;
        }
        let left = avail - shrunk.iter().sum::<usize>();
        shrunk[n - 1] += left;
        widths = shrunk;
    }
    let row_lines = |row: &[Inl]| -> Vec<Line> {
        let cells: Vec<Vec<Inl>> = (0..n)
            .map(|i| wrap(row.get(i).map_or(&[][..], Vec::as_slice), widths[i]).into_iter().map(|(l, _)| l).collect())
            .collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);
        (0..height)
            .map(|r| {
                let mut chars: Inl = Vec::new();
                for i in 0..n {
                    if i > 0 {
                        chars.extend(" │ ".chars().map(|c| (c, Look::default())));
                    }
                    let part = cells[i].get(r).cloned().unwrap_or_default();
                    let pw = cell_text(&part);
                    chars.extend(part);
                    chars.extend(std::iter::repeat_n((' ', Look::default()), widths[i] - pw.min(widths[i])));
                }
                while chars.last().is_some_and(|(c, _)| *c == ' ') {
                    chars.pop();
                }
                let copy: String = chars.iter().map(|(c, _)| c).collect();
                Line { spans: spans(&chars), copy: Some(copy), ..Line::default() }
            })
            .collect()
    };
    let mut out = row_lines(head);
    let rule: Vec<String> = widths.iter().map(|&c| "─".repeat(c)).collect();
    let rule = rule.join("─┼─");
    out.push(Line { spans: vec![(rule, Look::default())], copy: Some(String::new()), ..Line::default() });
    for row in rows {
        out.extend(row_lines(row));
    }
    out
}

pub fn render(src: &str, width: usize) -> Rendered {
    let width = width.max(1);
    // A byte order mark (Windows editors) would hide a heading, list or table in the first line.
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut blocks = Vec::new();
    let lines = layout(&parse(src), width, false, 0, &mut blocks);
    let headings =
        lines.iter().enumerate().filter_map(|(i, l)| l.heading.as_ref().map(|(lv, t)| (*lv, t.clone(), i))).collect();
    Rendered { lines, blocks, headings }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::Tok;

    fn look_of(r: &Rendered, line: usize, word: &str) -> Look {
        r.lines[line]
            .spans
            .iter()
            .find(|(t, _)| t.contains(word))
            .unwrap_or_else(|| panic!("{word} in {:?}", r.lines[line]))
            .1
    }

    #[test]
    fn headings_paragraphs_and_wrap() {
        let r = render("# Titel\n\nEin langer Absatz mit vielen Wörtern.\n\n## Zwei\n\nkurz\n", 20);
        assert_eq!(r.texts(), ["Titel", "", "Ein langer Absatz", "mit vielen Wörtern.", "", "Zwei", "", "kurz"]);
        let h1 = look_of(&r, 0, "Titel");
        assert!(h1.bold && h1.underline && h1.heading == 1);
        let h2 = look_of(&r, 5, "Zwei");
        assert!(h2.bold && !h2.underline && h2.heading == 2);
        assert_eq!(r.headings, [(1, "Titel".to_string(), 0), (2, "Zwei".to_string(), 5)]);
    }

    #[test]
    fn inline_styles_drop_markers() {
        let r = render("Das ist **fett**, *kursiv*, ~~weg~~ und `code`.", 80);
        assert_eq!(r.texts(), ["Das ist fett, kursiv, weg und code."]);
        assert!(look_of(&r, 0, "fett").bold);
        assert!(look_of(&r, 0, "kursiv").italic);
        assert!(look_of(&r, 0, "weg").strike);
        assert!(look_of(&r, 0, "code").code);
        assert_eq!(look_of(&r, 0, "Das"), Look::default());
    }

    #[test]
    fn nested_lists_hang() {
        let r = render("- eins\n- zwei ist ein langer Punkt\n  - innen\n\n1. erste\n2. zweite\n", 16);
        assert_eq!(r.texts(), ["• eins", "• zwei ist ein", "  langer Punkt", "  ◦ innen", "", "1. erste", "2. zweite"]);
        assert_eq!(r.copy(0, 0), "eins", "markers are not copied");
    }

    #[test]
    fn code_block_colors_wrap_and_copy() {
        let r = render("```c\nint main(void) { return 0; }\n```\n", 20);
        assert_eq!(r.texts(), [" int main(void) { re", " ↪turn 0; }"]);
        assert_eq!(r.blocks, ["int main(void) { return 0; }"]);
        assert!(r.lines.iter().all(|l| l.block == Some(0) && l.fill));
        assert_eq!(r.lines[0].copy.as_deref(), Some("int main(void) { return 0; }"));
        assert_eq!(r.lines[1].copy, None);
        assert_eq!(r.copy(0, 1), "int main(void) { return 0; }");
        assert!(matches!(look_of(&r, 0, "int").tok, Some(Tok::Keyword | Tok::Type)));
        let py = render("```python\nx = 1\n```\n", 20);
        assert_eq!(py.texts(), [" x = 1"]);
        // Colored when the language is built in, plain otherwise.
        let python = crate::lang::Lang::from_name("python").is_some();
        assert_eq!(look_of(&py, 0, "1").tok.is_some(), python);
        let unknown = render("```brainfuck\n+-\n```\n", 20);
        assert!(unknown.lines[0].spans.iter().all(|(_, l)| l.tok.is_none()));
        let plain = render("    eingerückt\n", 20);
        assert_eq!(plain.texts(), [" eingerückt"]);
    }

    #[test]
    fn table_aligns_and_shrinks() {
        let r = render("| A | Bee |\n|---|---|\n| 1 | 2 |\n", 40);
        assert_eq!(r.texts(), ["A │ Bee", "──┼────", "1 │ 2"]);
        assert!(look_of(&r, 0, "Bee").bold);
        let n = render("| Spalte eins | Zwei |\n|---|---|\n| a b c d e f g | h |\n", 14);
        assert_eq!(n.texts(), ["Spalte  │ Zwei", "eins    │", "────────┼─────", "a b c d │ h", "e f g   │"]);
    }

    #[test]
    fn a_wide_column_does_not_break_the_words_of_the_others() {
        let src = format!("| Name | Wert | Text |\n|---|---|---|\n| foo | 1 | {} |\n", "wort ".repeat(40));
        let r = render(&src, 40);
        assert!(r.texts()[0].starts_with("Name │ Wert │ Text"), "{:?}", r.texts());
        assert!(r.texts().iter().all(|l| l.chars().count() <= 40), "{:?}", r.texts());
        // No room for the words: they are broken as before, nothing gets lost or too wide.
        let r = render(&src, 12);
        assert!(r.texts().iter().all(|l| l.chars().count() <= 12), "{:?}", r.texts());
    }

    #[test]
    fn quote_rule_link_image() {
        let r = render("> Zitat hier\n\n---\n\n[Seite](https://x.de) und <https://y.de> ![Logo](l.png)\n", 30);
        assert_eq!(
            r.texts(),
            ["│ Zitat hier", "", &"─".repeat(30), "", "Seite (https://x.de) und", "https://y.de [Bild: Logo]"]
        );
        assert!(look_of(&r, 0, "Zitat").dim);
        assert!(look_of(&r, 4, "Seite").underline);
        assert!(look_of(&r, 4, "x.de").dim);
        assert!(look_of(&r, 5, "Bild").dim);
    }

    #[test]
    fn very_deep_nesting_is_flattened() {
        // Run on a small stack: the renderer must not recurse once per level.
        let src = format!("{}tief\n\n{}unten\n", ">".repeat(20_000), "- ".repeat(5_000));
        let r = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || render(&src, 120).texts())
            .unwrap()
            .join()
            .expect("no stack overflow");
        assert!(r.iter().any(|l| l.contains("tief")) && r.iter().any(|l| l.contains("unten")), "{r:?}");
    }

    #[test]
    fn copy_joins_paragraph_lines() {
        let r = render("# Titel\n\nEin langer Absatz mit vielen Wörtern.\n", 20);
        assert_eq!(r.copy(0, 3), "Titel\n\nEin langer Absatz mit vielen Wörtern.");
        assert_eq!(r.copy(3, 3), "mit vielen Wörtern.");
    }

    #[test]
    fn no_line_is_wider_than_the_width() {
        let doc = "# Eine sehr lange Überschrift\n\nText mit **fett** und `code` und einem Wortungetümdasnichtpasst.\n\n\
                   - Liste\n  - innen mit Text\n    1. tief\n\n> Zitat > mit Text\n\n```c\nint x = 1; // Kommentar\n\tif (x) {}\n```\n\n\
                   | Kopf | Zweiter Kopf |\n|---|---|\n| Zelle | lange Zelle mit Text |\n\n---\n\n[Link](http://example.org/sehr/lang)\n";
        for w in 1..=40 {
            for t in render(doc, w).texts() {
                assert!(unicode_width::UnicodeWidthStr::width(t.as_str()) <= w, "width {w}: {t:?}");
            }
        }
    }

    #[test]
    fn wide_characters_in_tables_stay_inside_the_width() {
        let doc = "| 名前 | 😀 | x |\n|---|---|---|\n| 漢字漢字 | 😀😀 | 日本 |\n";
        for w in 2..=40 {
            for t in render(doc, w).texts() {
                assert!(unicode_width::UnicodeWidthStr::width(t.as_str()) <= w, "width {w}: {t:?}");
            }
        }
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn images_without_a_text_show_their_file() {
        assert_eq!(render("![](bilder/netz.png) ![ ](a.svg)", 60).texts(), ["[Bild: netz.png] [Bild: a.svg]"]);
    }

    #[test]
    fn code_blocks_with_attributes_keep_their_language() {
        for name in ["c", "C title=\"x\"", "c,ignore", "{.c .numberLines}", "{c}", "h"] {
            let r = render(&format!("~~~{name}\nint x;\n~~~\n"), 20);
            assert!(r.lines[0].spans.iter().any(|(_, l)| l.tok.is_some()), "{name}");
        }
    }

    #[test]
    fn tabs_in_text_are_blanks() {
        // The terminal drops control chars: a tab between two words glued them together, and it
        // counted no width, so lines with tabs could get wider than the view.
        assert_eq!(render("Name:\tWert", 40).texts(), ["Name: Wert"]);
        assert_eq!(render("| a\tb | c |\n|---|---|\n| 1 | 2 |\n", 40).texts()[0], "a b │ c");
        for t in render("<<<<\taaaa", 4).texts() {
            assert!(unicode_width::UnicodeWidthStr::width(t.as_str()) <= 4, "{t:?}");
        }
    }

    #[test]
    fn wide_characters_in_lists_quotes_and_code_stay_inside_the_width() {
        // A prefix may leave one column, too narrow for 😀: the line got wider than the view.
        let doc = "- 😀 漢字\n  - 😀\n\n> 😀 > 漢\n\n```\n😀😀😀😀\n```\n\n1. 漢字漢字\n";
        for w in 2..=40 {
            for t in render(doc, w).texts() {
                assert!(unicode_width::UnicodeWidthStr::width(t.as_str()) <= w, "width {w}: {t:?}");
            }
        }
    }

    /// Pieces that open and close every construct the renderer knows, in any order.
    fn piece() -> impl Strategy<Value = &'static str> {
        prop::sample::select(vec![
            "# ",
            "## ",
            "###### ",
            "- ",
            "* ",
            "1. ",
            "9. ",
            "  ",
            "    ",
            "\t",
            "> ",
            "```",
            "```c",
            "~~~",
            "`",
            "``",
            "**",
            "*",
            "_",
            "~~",
            "[",
            "]",
            "(",
            ")",
            "![",
            "<",
            ">",
            "http://x.de",
            "|",
            "|---|",
            ":-:",
            "---",
            "***",
            "\n",
            "\n\n",
            "\r\n",
            "\\",
            "&amp;",
            "<b>",
            "</b>",
            "<!--",
            "-->",
            "[ ] ",
            "[x] ",
            "wort",
            "Größe",
            "e\u{301}",
            "\u{200b}",
            "\u{0}",
            "x",
        ])
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 3000, ..ProptestConfig::default() })]
        #[test]
        fn any_markdown_renders_within_the_width(src in prop::collection::vec(piece(), 0..60), w in 2usize..50) {
            let src = src.concat();
            let r = render(&src, w);
            for t in r.texts() {
                // As myde-tui draws it: control characters take one cell.
                let shown: usize = t.chars().map(|c| if c.is_control() { 1 } else { c.width().unwrap_or(0) }).sum();
                prop_assert!(shown <= w, "width {}: {:?} from {:?}", w, t, src);
            }
            for (_, _, line) in &r.headings {
                prop_assert!(*line < r.lines.len());
            }
            for l in &r.lines {
                if let Some(b) = l.block {
                    prop_assert!(b < r.blocks.len());
                }
            }
            let _ = r.copy(0, usize::MAX);
        }
    }
}
