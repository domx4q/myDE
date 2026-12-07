//! Minimal parser for JetBrains keymap XML (keymap/action/keyboard-shortcut only).

use crate::Shortcut;
use crate::keystroke::KeyStroke;

#[derive(Debug, Default)]
pub struct Layer {
    pub name: String,
    pub parent: Option<String>,
    pub actions: Vec<(String, Vec<Shortcut>)>,
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn parse_attrs(s: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let eq = rest.find('=').ok_or_else(|| format!("ungültiges Attribut: {rest}"))?;
        let name = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        let q =
            after.chars().next().filter(|c| *c == '"' || *c == '\'').ok_or("Attributwert ohne Anführungszeichen")?;
        let close = after[1..].find(q).ok_or("Attributwert nicht abgeschlossen")?;
        out.push((name, unescape(&after[1..1 + close])));
        rest = after[close + 2..].trim_start();
    }
    Ok(out)
}

pub fn parse_layer(src: &str) -> Result<Layer, String> {
    let mut layer = Layer::default();
    let mut current: Option<(String, Vec<Shortcut>)> = None;
    let mut seen_keymap = false;
    let mut rest = src;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        if let Some(r) = rest.strip_prefix("<!--") {
            let end = r.find("-->").ok_or("Kommentar nicht abgeschlossen")?;
            rest = &r[end + 3..];
            continue;
        }
        let end = rest.find('>').ok_or("Tag nicht abgeschlossen")?;
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            if name.trim() == "action" {
                if let Some(a) = current.take() {
                    layer.actions.push(a);
                }
            }
            continue;
        }
        let self_closing = tag.ends_with('/');
        let tag = tag.trim_end_matches('/').trim();
        let (name, attrs) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
        let attrs = parse_attrs(attrs)?;
        let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        match name {
            "keymap" => {
                seen_keymap = true;
                layer.name = get("name").unwrap_or_default();
                layer.parent = get("parent");
            }
            "action" => {
                let id = get("id").ok_or("<action> ohne id")?;
                if self_closing {
                    layer.actions.push((id, Vec::new()));
                } else {
                    current = Some((id, Vec::new()));
                }
            }
            "keyboard-shortcut" => {
                let (Some(cur), Some(first)) = (current.as_mut(), get("first-keystroke")) else { continue };
                let Some(a) = KeyStroke::parse_java(&first) else { continue };
                match get("second-keystroke") {
                    None => cur.1.push((a, None)),
                    Some(s) => {
                        if let Some(b) = KeyStroke::parse_java(&s) {
                            cur.1.push((a, Some(b)));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if current.is_some() {
        return Err("<action> nicht geschlossen".into());
    }
    if !seen_keymap {
        return Err("kein <keymap>-Element".into());
    }
    Ok(layer)
}
