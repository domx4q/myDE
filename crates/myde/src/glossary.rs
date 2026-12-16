//! Glossary (Shift+F1): commands and syntax of Bash, networking, crypto, SQL, C, low-level C, Make
//! and gdb, found by a rough description ("zeilen zählen") or a part of the command; built in plus
//! `glossary.toml` from the config directory.

use crate::app::App;
use crate::goto::{GotoItem, GotoState, GotoTab, Target};
use crate::overlay::Overlay;
use serde::Deserialize;
use std::path::Path;

const BUILTIN: &str = include_str!("../glossary.toml");

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Entry {
    pub name: String,
    pub topic: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub keywords: String,
    #[serde(default)]
    pub text: String,
    /// `glossary.toml`: removes the built-in entry with this `topic` and `name`.
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    entry: Vec<Entry>,
}

/// Built-in entries plus `glossary.toml` (same topic and name replace a built-in one); a broken
/// file is reported, the built-in entries stay.
pub fn load(config_dir: &Path) -> (Vec<Entry>, Option<String>) {
    let mut list = toml::from_str::<File>(BUILTIN).expect("built-in glossary is valid TOML").entry;
    let own = match myde_core::fileio::read_text(&config_dir.join("glossary.toml"), myde_core::fileio::MAX_EDITABLE) {
        Ok(s) => toml::from_str::<File>(&s)
            .map(|f| f.entry)
            .map_err(|e| format!("glossary.toml: {}", crate::config::toml_error(&s, &e))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("glossary.toml: {e}")),
    };
    let err = match own {
        Ok(own) => {
            let mut empty = Vec::new();
            for e in own {
                // A forgotten text keeps the built-in entry (and is reported).
                if !e.disabled && e.text.trim().is_empty() {
                    empty.push(e.name);
                    continue;
                }
                list.retain(|o| !(o.topic == e.topic && o.name == e.name));
                if !e.disabled {
                    list.push(e);
                }
            }
            (!empty.is_empty())
                .then(|| format!("glossary.toml: ohne text: {} (abschalten: disabled = true)", empty.join(", ")))
        }
        Err(e) => Some(e),
    };
    (list, err)
}

/// Lower case, umlauts as their base letter: `Zählen` and `zahlen` meet.
fn norm(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ä' => 'a',
            'ö' => 'o',
            'ü' => 'u',
            c => c,
        })
        .collect::<String>()
        .replace('ß', "ss")
}

/// Words of a text: letters, digits and `_`; `-r`, `%d` and `<<` count by their letters.
fn words(s: &str) -> Vec<String> {
    norm(s).split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Filler of a question ("wie zähle ich …"): never needed to match.
const FILLER: &[&str] = &[
    "wie", "was", "ich", "man", "kann", "ein", "eine", "einen", "der", "die", "das", "den", "dem", "des", "in", "im",
    "mit", "von", "vom", "und", "oder", "zu", "zum", "zur", "auf", "aus", "fur", "bei", "ob", "es", "the", "a", "an",
    "how", "to", "of", "in", "with", "and", "or",
];

/// At most one typo (swap, missing, extra or wrong letter) between `a` and `b`.
fn one_typo(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let p = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (ra, rb) = (&a[p..], &b[p..]);
    let tail = |x: &[char], y: &[char]| x == y;
    match (ra.len(), rb.len()) {
        (0, 0) => true,
        (n, m) if n == m => {
            tail(&ra[1..], &rb[1..]) || (n >= 2 && ra[0] == rb[1] && ra[1] == rb[0] && tail(&ra[2..], &rb[2..]))
        }
        (n, m) if n > m => tail(&ra[1..], rb),
        _ => tail(ra, &rb[1..]),
    }
}

/// How well query word `q` fits entry word `w`: 0 not at all.
fn word_score(q: &str, w: &str) -> i64 {
    let (ql, wl) = (q.chars().count(), w.chars().count());
    if q == w {
        100
    } else if w.starts_with(q) && ql >= 2 {
        // `zahl` → `zahlen`; the closer, the better.
        80 - (wl - ql).min(20) as i64
    } else if ql >= 3 && w.contains(q) {
        50
    } else if ql >= 3 && wl >= 3 && q.starts_with(w) && ql - wl <= 3 {
        // `zahlen` → `zahl`, `loops` → `loop`.
        60
    } else if ql >= 5 && one_typo(q, w) {
        45
    } else {
        0
    }
}

/// Indices of `entries` for `query`, best first; an empty query keeps the file order. An entry
/// fits when at least half of the query's words (fillers left out) fit one of its words; words of
/// the name count more than those of the summary, keywords and topic.
pub fn rank(query: &str, entries: &[Entry]) -> Vec<usize> {
    let q: Vec<String> = words(query).into_iter().filter(|w| !FILLER.contains(&w.as_str())).collect();
    if q.is_empty() {
        // A query of only symbols (`<<`, `->`, `%d`): their place in the name.
        let raw = query.trim();
        return (0..entries.len()).filter(|&i| raw.is_empty() || entries[i].name.contains(raw)).collect();
    }
    let raw = norm(query.trim());
    let mut hits: Vec<((usize, i64), usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let fields = [(words(&e.name), 3), (words(&e.summary), 2), (words(&e.keywords), 2), (words(&e.topic), 1)];
            let mut total = 0;
            let mut fit = 0;
            for qw in &q {
                let best = fields
                    .iter()
                    .flat_map(|(ws, weight)| ws.iter().map(move |w| word_score(qw, w) * weight))
                    .max()
                    .unwrap_or(0);
                if best > 0 {
                    fit += 1;
                    total += best;
                }
            }
            if fit * 2 < q.len() || fit == 0 {
                return None;
            }
            // The whole query in the name (`grep -r`, `left join`, `strcmp`).
            if norm(&e.name).contains(&raw) {
                total += 400;
            }
            Some(((fit, total), i))
        })
        .collect();
    // More query words fitting first, then how well.
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, i)| i).collect()
}

/// A glossary entry as a row of the search popup; `key` keeps what `rank_items` searches.
fn item(i: usize, e: &Entry) -> GotoItem {
    let name = if e.summary.is_empty() { e.name.clone() } else { format!("{}  –  {}", e.name, e.summary) };
    let key = [e.name.as_str(), &e.summary, &e.keywords, &e.topic].map(|s| s.replace('\n', " ")).join("\n");
    GotoItem { kind: 'G', name, detail: e.topic.clone(), key, target: Target::Glossary(i) }
}

/// `rank` over the rows of the search popup.
pub fn rank_items(query: &str, items: &[GotoItem]) -> Vec<usize> {
    let entries: Vec<Entry> = items
        .iter()
        .map(|it| {
            let mut f = it.key.split('\n').map(String::from);
            let mut next = || f.next().unwrap_or_default();
            Entry {
                name: next(),
                summary: next(),
                keywords: next(),
                topic: next(),
                text: String::new(),
                disabled: false,
            }
        })
        .collect();
    rank(query, &entries)
}

impl App {
    /// Shift+F1: the glossary in the search popup.
    pub fn open_glossary(&mut self) {
        let (entries, err) = load(&self.config_dir);
        if let Some(e) = err {
            self.set_error(e);
        }
        let items = entries.iter().enumerate().map(|(i, e)| item(i, e)).collect();
        self.glossary = entries;
        self.completion = None;
        self.signature = None;
        self.overlay = Overlay::Goto(GotoState::new(GotoTab::Glossary, items, false));
    }

    /// The text of entry `i` for the preview below the list.
    pub(crate) fn glossary_preview(&self, i: usize) -> Vec<String> {
        self.glossary.get(i).map(|e| e.text.trim_end().lines().map(String::from).collect()).unwrap_or_default()
    }

    /// Enter on an entry: its whole text in a window that marks and copies (Ctrl+C).
    pub(crate) fn show_glossary_entry(&mut self, i: usize) {
        let Some(e) = self.glossary.get(i) else { return };
        let title = format!("{} · {}", e.topic, e.name);
        let mut lines: Vec<String> = Vec::new();
        if !e.summary.is_empty() {
            lines.push(e.summary.clone());
            lines.push(String::new());
        }
        lines.extend(e.text.trim_end().lines().map(String::from));
        self.overlay = Overlay::Doc(crate::overlay::DocState::new(title, lines));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builtin() -> Vec<Entry> {
        toml::from_str::<File>(BUILTIN).unwrap().entry
    }

    fn top(q: &str, entries: &[Entry]) -> Vec<String> {
        rank(q, entries).into_iter().take(3).map(|i| format!("{}/{}", entries[i].topic, entries[i].name)).collect()
    }

    #[test]
    fn builtin_entries_are_complete_and_unique() {
        let e = builtin();
        assert!(e.len() >= 100, "{}", e.len());
        for x in &e {
            assert!(
                ["Bash", "Netz", "Krypto", "SQL", "C", "Hardware", "Make", "gdb"].contains(&x.topic.as_str()),
                "{}",
                x.topic
            );
            assert!(!x.name.is_empty() && !x.summary.is_empty() && !x.text.trim().is_empty(), "{}", x.name);
            assert!(!x.text.contains('\t'), "{}: tab in the text", x.name);
            let same = e.iter().filter(|o| o.topic == x.topic && o.name == x.name).count();
            assert_eq!(same, 1, "{}/{} twice", x.topic, x.name);
        }
    }

    /// "Vorlage: Kürzel x" in an entry names a built-in template (one was renamed once).
    #[test]
    fn named_template_abbreviations_exist() {
        let templates = include_str!("../templates.toml");
        for x in builtin() {
            for part in x.text.split("Kürzel ").skip(1) {
                let abbr: String = part.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                assert!(templates.contains(&format!("abbr = \"{abbr}\"")), "{}: no template {abbr:?}", x.name);
            }
        }
    }

    #[test]
    fn rough_descriptions_find_the_command() {
        let e = builtin();
        let has = |q: &str, want: &str| {
            let t = top(q, &e);
            assert!(t.iter().any(|n| n.to_lowercase().contains(&want.to_lowercase())), "{q:?} → {t:?}");
        };
        has("zeilen zählen", "wc");
        has("zeilen zahlen", "wc");
        has("wie zähle ich zeilen", "wc");
        has("grep", "grep");
        has("left join", "left join");
        has("strcmp", "string");
        has("speicher reservieren", "malloc");
        has("breakpoint", "break");
        has("dateien suchen", "find");
        has("zeilen zaehlen", "wc");
        has("linke tabelle alle", "left join");
        has("verlgeichen strings", "string");
        has("zeichenkette in zahl", "atoi");
        has("anzahl pro gruppe", "group by");
    }

    /// The exam topics of the shell/network/crypto and hardware courses, found by how a student
    /// would describe them in German.
    #[test]
    fn exam_topics_are_found_by_german_phrases() {
        let e = builtin();
        let has = |q: &str, want: &str| {
            let t = top(q, &e);
            assert!(t.iter().any(|n| n.to_lowercase().contains(&want.to_lowercase())), "{q:?} → {t:?}");
        };
        // Bash
        has("dateien umbenennen mit muster", "mmv");
        has("datei minus löschen", "rm --");
        has("datei mit minus am anfang", "rm --");
        has("sed injection", "injection");
        has("bytes ausschneiden", "dd");
        has("hexdump", "xxd");
        has("text aus binärdatei", "strings");
        has("dateityp erkennen", "file");
        has("zahlensystem umrechnen", "bc");
        has("harter link inode", "ln");
        has("standardrechte neue dateien", "umask");
        has("dateisystem einhängen", "mount");
        has("inode größe zeitstempel", "stat");
        has("programm im aktuellen ordner starten", "path");
        has("zeichensatz umwandeln", "iconv");
        has("jpeg verlustfrei", "jpegtran");
        has("bild umwandeln", "convert");
        has("sitzung abkoppeln", "tmux");
        has("netcat", "nc");
        // Netz
        has("netzmaske", "cidr");
        has("broadcast berechnen", "cidr");
        has("private adressen", "privat");
        has("ip adresse anzeigen", "ip addr");
        has("standardgateway", "ip route");
        has("mac adresse arp", "ip neigh");
        has("ifconfig", "ifconfig");
        has("offene ports anzeigen", "ss");
        has("bekannte ports", "port");
        has("erreichbar prüfen", "ping");
        has("port weiterleiten", "ssh -l");
        has("dateien kopieren über ssh", "scp");
        has("webseite von hand abrufen", "http");
        has("mail von hand senden", "smtp");
        has("pakete mitschneiden", "tcpdump");
        has("tcp flags lesen", "tcpdump");
        has("drei wege handshake", "tcp");
        has("firewall regel", "iptables");
        has("masquerade", "nat");
        has("namensauflösung", "dns");
        has("ipv6 kürzen", "ipv6");
        has("vpn", "vpn");
        // Krypto
        has("öffentlicher schlüssel", "asymmetrisch");
        has("rsa schlüssel berechnen", "rsa");
        has("modulare potenz schnell", "square");
        has("schlüsselaustausch", "diffie");
        has("digitale signatur", "signatur");
        has("authentifizierung autorisierung", "authenti");
        has("passwort speichern", "salt");
        has("prüfsumme datei", "sha256sum");
        has("verschlüsseln openssl", "openssl");
        has("gpg", "gpg");
        // Hardware
        has("byte reihenfolge", "endian");
        has("zahl als string ausgeben", "als string");
        has("struct größe padding", "padding");
        has("m32", "m32");
        has("negative zahl binär", "zweierkomplement");
        has("gleitkomma bits", "ieee");
        has("volatile", "volatile");
        has("interrupt", "interrupt");
        has("portregister bit setzen", "port");
        has("pull up widerstand", "pull");
        has("laufzeit komplexität", "landau");
        has("türme von hanoi", "rekursion");
        has("pbm bild", "pbm");
        has("xbm", "xbm");
        has("hex mit führender null", "%02x");
        has("zeile einlesen fgets", "fgets");
        has("gtk kompilieren", "pkg-config");
    }

    /// Database exam topics (PostgreSQL dialect first), found by German phrases.
    #[test]
    fn sql_exam_topics_are_found_by_german_phrases() {
        let e = builtin();
        let has = |q: &str, want: &str| {
            let t = top(q, &e);
            assert!(t.iter().any(|n| n.to_lowercase().contains(&want.to_lowercase())), "{q:?} → {t:?}");
        };
        has("normalform", "normalformen");
        has("dritte normalform", "normalformen");
        has("redundanz vermeiden", "normalformen");
        has("funktion plpgsql", "create function");
        has("überweisung konto", "create function");
        has("prozedur call", "create procedure");
        has("trigger protokoll tabelle", "create trigger (postgresql)");
        has("trigger sqlite", "create trigger (sqlite)");
        has("sql injection", "sql-injection");
        has("prepared statement", "prepared");
        has("datenbank sichern", "pg_dump");
        has("dump einspielen", "pg_dump");
        has("restrict", "pg_dump");
        has("rechte vergeben", "grant");
        has("rechte entziehen", "revoke");
        has("materialisierte sicht", "materialized");
        has("refresh", "materialized");
        has("kürzester weg", "graph");
        has("kontakte zählen", "graph");
        has("serial null", "serial");
        has("transaktion isolation", "commit");
        has("log_change", "create trigger (postgresql)");
        has("account_log balance", "create trigger (postgresql)");
        has("transfer sender receiver", "create procedure");
    }

    /// Objects, data structures, side effects and pointer casts in C, found the same way.
    #[test]
    fn c_objects_data_structures_and_side_effects_are_found() {
        let e = builtin();
        let has = |q: &str, want: &str| {
            let t = top(q, &e);
            assert!(t.iter().any(|n| n.to_lowercase().contains(&want.to_lowercase())), "{q:?} → {t:?}");
        };
        has("objekte in c", "objekte in c");
        has("methode funktionszeiger im struct", "objekte in c");
        has("konstruktor malloc", "objekte in c");
        has("vererbung in c", "vererbung");
        has("virtuelle funktion", "vererbung");
        has("stack push pop", "stack");
        has("stapel", "stack");
        has("warteschlange fifo", "ringpuffer");
        has("ringpuffer", "ringpuffer");
        has("verkettete liste einfügen", "verkettete liste");
        has("element aus liste löschen", "verkettete liste");
        has("zeiger auf zeiger liste", "verkettete liste");
        has("liste umdrehen", "umdrehen");
        has("doppelt verkettete liste", "doppelt");
        has("binärbaum einfügen", "baum");
        has("baum ausgeben rekursiv", "baum");
        has("aufwand datenstruktur", "aufwand");
        has("seiteneffekt", "seiteneffekte");
        has("sequenzpunkt", "seiteneffekte");
        has("i++ + ++i", "seiteneffekte");
        has("reihenfolge der argumente", "seiteneffekte");
        has("kurzschluss auswertung", "seiteneffekte");
        has("pointer to int cast", "zeiger und int");
        has("int-to-pointer-cast", "zeiger und int");
        has("printf ohne format", "format-security");
        // Names and messages as exercises print them.
        has("stack_pointer", "stack");
        has("stack overflow", "stack");
        has("fifo_write_pointer", "ringpuffer");
        has("delete_from_list", "verkettete liste");
        has("insert_into_list", "verkettete liste");
        has("reverse_list", "umdrehen");
        has("content_left middle", "baum");
        has("t_object", "objekte in c");
        has("has no member named", "vererbung");
        has("with_wings", "vererbung");
        has("compare_strings void **", "funktionszeiger");
        has("foreach", "funktionszeiger");
        has("bit_array_flip", "bit-array");
        has("gtk zeichnen timer", "gtk 4");
        has("gtk_main", "gtk 3");
        has("_delay_ms", "avr");
        has("uint64_t union", "union");
    }

    /// Terminal tricks, ports, X forwarding, web quoting, trust and classic attacks on ciphers.
    #[test]
    fn shell_network_and_crypto_attacks_are_found() {
        let e = builtin();
        let has = |q: &str, want: &str| {
            let t = top(q, &e);
            assert!(t.iter().any(|n| n.to_lowercase().contains(&want.to_lowercase())), "{q:?} → {t:?}");
        };
        has("escape sequenz", "ansi");
        has("bildschirm löschen printf", "ansi");
        has("versteckte zeile signierter text", "ansi");
        has("steuerzeichen sichtbar cat -v", "ansi");
        has("port belegt", "lsof");
        has("address already in use", "lsof");
        has("welcher prozess benutzt port", "lsof");
        has("konfiguration neu laden kill -hup", "lsof");
        has("display variable", "display");
        has("x11 weiterleiten", "display");
        has("xss", "xss");
        has("html quoting", "xss");
        has("htmlspecialchars", "xss");
        has("paketquelle vertrauen", "paket");
        has("curl pipe sh", "paket");
        has("cäsar knacken", "brechen");
        has("buchstabenhäufigkeit", "brechen");
        has("substitution brechen", "brechen");
        has("iv wiederverwendet", "stromchiffre");
        has("xor zweier geheimtexte", "stromchiffre");
        has("verschlüsseln für mehrere empfänger", "gruppe");
        has("sitzungsschlüssel gruppe", "gruppe");
        has("web of trust", "web of trust");
        has("fingerabdruck vergleichen", "web of trust");
    }

    #[test]
    fn matching_and_typos() {
        assert!(one_typo("vergleichen", "verlgeichen"));
        assert!(one_typo("zahlen", "zahle"));
        assert!(!one_typo("zahlen", "zeigen"));
        assert_eq!(words("grep -r \"x\""), ["grep", "r", "x"]);
        assert_eq!(norm("Größe Zählen"), "grosse zahlen");
        let e = vec![Entry {
            name: "wc -l".into(),
            topic: "Bash".into(),
            summary: "Zeilen zählen".into(),
            keywords: "anzahl".into(),
            text: "wc -l datei".into(),
            disabled: false,
        }];
        assert_eq!(rank("zeilen völlig ganz anders", &e), Vec::<usize>::new(), "half the words at least");
        assert_eq!(rank("", &e), [0]);
        assert_eq!(rank("wc -l", &e), [0]);
    }

    #[test]
    fn own_entries_replace_and_extend() {
        let d = std::env::temp_dir().join(format!("myde-glossary-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let first = builtin().remove(0);
        std::fs::write(
            d.join("glossary.toml"),
            format!(
                "[[entry]]\nname = \"{}\"\ntopic = \"{}\"\nsummary = \"eigen\"\ntext = \"x\"\n\n[[entry]]\nname = \"bitinv\"\ntopic = \"C\"\ntext = \"~x\"\n",
                first.name, first.topic
            ),
        )
        .unwrap();
        let (list, err) = load(&d);
        assert_eq!(err, None);
        assert_eq!(list.len(), builtin().len() + 1);
        assert_eq!(list.iter().filter(|x| x.name == first.name && x.topic == first.topic).count(), 1);
        assert!(list.iter().any(|x| x.summary == "eigen") && list.iter().any(|x| x.name == "bitinv"));
        // Switched off; a forgotten text keeps the built-in entry and is reported.
        let second = builtin().remove(1);
        std::fs::write(
            d.join("glossary.toml"),
            format!(
                "[[entry]]\nname = \"{}\"\ntopic = \"{}\"\ndisabled = true\n\n[[entry]]\nname = \"{}\"\ntopic = \"{}\"\n",
                first.name, first.topic, second.name, second.topic
            ),
        )
        .unwrap();
        let (list, err) = load(&d);
        assert_eq!(list.len(), builtin().len() - 1);
        assert!(!list.iter().any(|x| x.name == first.name && x.topic == first.topic));
        assert!(list.contains(&second));
        assert!(err.unwrap().contains(&format!("ohne text: {}", second.name)));
        std::fs::write(d.join("glossary.toml"), "[[entry]\n").unwrap();
        let (list, err) = load(&d);
        assert!(err.unwrap().starts_with("glossary.toml:"));
        assert_eq!(list.len(), builtin().len());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
