//! C exam material (round ex2): data-structure and object templates expanded by abbreviation +
//! Tab, compiled with warnings as errors and run with exact expected output.

#![cfg(feature = "templates")]

use myde::app::{App, Options};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers as M};
use std::fs;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-ex2c-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(d.join("config")).unwrap();
    fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
    d
}

fn key(a: &mut App, code: KeyCode, mods: M) {
    a.handle_event(Event::Key(KeyEvent::new(code, mods)));
    a.after_event();
}

/// Expands `abbr` + Tab in an empty C file and returns the text (fields at their defaults).
fn expand(abbr: &str) -> String {
    let d = tmp(abbr);
    fs::write(d.join("t.c"), "").unwrap();
    let mut a = App::new(Options {
        files: vec![d.join("t.c")],
        state_dir: d.join("state"),
        config_dir: d.join("config"),
        system_clipboard: false,
    });
    for c in abbr.chars() {
        key(&mut a, KeyCode::Char(c), M::NONE);
    }
    key(&mut a, KeyCode::Tab, M::NONE);
    let t = a.docs[a.active].doc.rope().to_string();
    assert_ne!(t, abbr, "{abbr} did not expand");
    assert!(a.in_template(), "{abbr}: no field session");
    assert!(!t.contains('$'), "{abbr}: a field marker is left:\n{t}");
    t
}

/// The templates `abbrs` in this order, between the usual includes and `main`, compiled with
/// `-std=c99 -Wall -Wextra -Werror` and run; its stdout, or None when gcc is missing.
fn run(abbrs: &[&str], main: &str) -> Option<String> {
    let mut src = String::from("#include <stdio.h>\n#include <stdlib.h>\n\n");
    for abbr in abbrs {
        src += &expand(abbr);
        src += "\n\n";
    }
    src += main;
    let ok = std::process::Command::new("gcc").arg("--version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("gcc fehlt – übersprungen");
        return None;
    }
    let d = tmp("cc");
    fs::write(d.join("t.c"), &src).unwrap();
    let out = std::process::Command::new("gcc")
        .args(["-std=c99", "-Wall", "-Wextra", "-Werror", "t.c", "-o", "t"])
        .current_dir(&d)
        .output()
        .unwrap();
    assert!(out.status.success(), "gcc:\n{}\n{src}", String::from_utf8_lossy(&out.stderr));
    let r = std::process::Command::new(d.join("t")).current_dir(&d).output().unwrap();
    assert!(r.status.success(), "{}\n{src}", String::from_utf8_lossy(&r.stderr));
    Some(String::from_utf8(r.stdout).unwrap())
}

/// `push` / `pop`: an array stack that refuses a push when full and a pop when empty.
#[test]
fn stack_templates_check_both_bounds() {
    let main = "int main(void) {\n    int x, full = 0;\n    for (int i = 0; i < 100; i++)\n        \
                full |= push(i);\n    printf(\"%d %d\\n\", full, push(7));\n    while (pop(&x) == 0)\n        \
                if (x >= 98)\n            printf(\"%d \", x);\n    printf(\"%d\\n\", pop(&x));\n    return 0;\n}\n";
    let Some(out) = run(&["push", "pop"], main) else { return };
    assert_eq!(out, "0 -1\n99 98 -1\n");
}

/// `node`, `ldel`, `lrev`: delete via `Node **` (head, middle, missing value), then reverse.
#[test]
fn list_templates_delete_through_a_pointer_to_pointer_and_reverse() {
    let main = "int main(void) {\n    Node *head = NULL;\n    for (int i = 4; i >= 1; i--) {\n        \
                Node *n = malloc(sizeof *n);\n        n->value = i;\n        n->next = head;\n        \
                head = n;\n    }\n    printf(\"%d %d %d\\n\", list_delete(&head, 1), list_delete(&head, 3), \
                list_delete(&head, 9));\n    head = list_reverse(head);\n    \
                for (Node *p = head; p != NULL; p = p->next)\n        printf(\"%d \", p->value);\n    \
                while (head != NULL) {\n        Node *n = head->next;\n        free(head);\n        head = n;\n    }\n    \
                printf(\"\\n\");\n    return 0;\n}\n";
    let Some(out) = run(&["node", "ldel", "lrev"], main) else { return };
    assert_eq!(out, "1 1 0\n4 2 \n");
}

/// `tins` + `tpr`: recursive insert (smaller left), in-order print gives the sorted values.
#[test]
fn tree_templates_insert_and_print_in_order() {
    let main = "int main(void) {\n    Tree *root = NULL;\n    int v[] = { 5, 3, 8, 1, 4, 8 };\n    \
                for (int i = 0; i < 6; i++)\n        root = tree_insert(root, v[i]);\n    tree_print(root);\n    \
                printf(\"\\n\");\n    tree_free(root);\n    return 0;\n}\n";
    let Some(out) = run(&["tins", "tpr"], main) else { return };
    assert_eq!(out, "1 3 4 5 8 8 \n");
}

/// `obj`: a struct with a function-pointer method, built by a malloc constructor.
#[test]
fn object_template_calls_its_method_through_the_pointer() {
    let main = "int main(void) {\n    Obj *o = obj_new(42);\n    o->print(o);\n    free(o);\n    return 0;\n}\n";
    let Some(out) = run(&["obj"], main) else { return };
    assert_eq!(out, "Obj(42)\n");
}

/// `bsort`: sorts ascending; the early exit leaves a sorted array alone.
#[test]
fn bubble_sort_template_sorts() {
    let main = "int main(void) {\n    int a[] = { 5, 1, 4, 2, 3, -7 }, b[] = { 1, 2 };\n    bubble_sort(a, 6);\n    \
                bubble_sort(b, 2);\n    bubble_sort(b, 0);\n    for (int i = 0; i < 6; i++)\n        printf(\"%d \", a[i]);\n    \
                printf(\"%d %d\\n\", b[0], b[1]);\n    return 0;\n}\n";
    let Some(out) = run(&["bsort"], main) else { return };
    assert_eq!(out, "-7 1 2 3 4 5 1 2\n");
}

/// Each new template names what it is in its German description (shown next to it in Ctrl+J).
#[test]
fn new_c_templates_have_descriptions() {
    let d = tmp("desc");
    let (t, err) = myde::templates::Templates::load(&d.join("config"));
    assert_eq!(err, None);
    for (abbr, word) in [
        ("push", "stapel"),
        ("pop", "stapel"),
        ("ldel", "liste"),
        ("lrev", "liste"),
        ("tins", "baum"),
        ("tpr", "baum"),
        ("obj", "objekt"),
        ("bsort", "bubblesort"),
    ] {
        let tpl = t.get_in("c", abbr).unwrap_or_else(|| panic!("{abbr} missing"));
        assert!(tpl.description.to_lowercase().contains(word), "{abbr}: {}", tpl.description);
    }
}
