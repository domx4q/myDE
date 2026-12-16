//! C exam material: data-structure, object, library, GTK and microcontroller templates expanded
//! by abbreviation + Tab, compiled with warnings as errors and run with exact expected output.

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
    assert!(!t.contains('$'), "{abbr}: a field marker is left:\n{t}");
    t
}

fn has(tool: &str) -> bool {
    std::process::Command::new(tool).arg("--version").output().is_ok_and(|o| o.status.success())
}

/// Compiles `src` with `cc args… t.c -o t libs…` in a fresh folder; None when `cc` is missing.
fn compile(cc: &str, args: &[&str], src: &str, libs: &[&str]) -> Option<PathBuf> {
    if !has(cc) {
        eprintln!("{cc} fehlt – übersprungen");
        return None;
    }
    let d = tmp("cc");
    fs::write(d.join("t.c"), src).unwrap();
    let out = std::process::Command::new(cc)
        .args(args)
        .args(["-Wall", "-Wextra", "-Werror", "t.c", "-o", "t"])
        .args(libs)
        .current_dir(&d)
        .output()
        .unwrap();
    assert!(out.status.success(), "{cc}:\n{}\n{src}", String::from_utf8_lossy(&out.stderr));
    Some(d)
}

/// The templates `abbrs` in this order, between the usual includes and `main`, compiled with
/// `-std=c99 -Wall -Wextra -Werror` and run; (stdout, stderr, exit code), None when gcc is missing.
fn run_any(abbrs: &[&str], main: &str) -> Option<(String, String, i32)> {
    let mut src = String::from("#include <stdio.h>\n#include <stdlib.h>\n\n");
    for abbr in abbrs {
        src += &expand(abbr);
        src += "\n\n";
    }
    src += main;
    let d = compile("gcc", &["-std=c99"], &src, &[])?;
    let r = std::process::Command::new(d.join("t")).current_dir(&d).output().unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
    Some((text(r.stdout), text(r.stderr), r.status.code().unwrap_or(-1)))
}

/// As `run_any`, but the program must succeed; its stdout.
fn run(abbrs: &[&str], main: &str) -> Option<String> {
    let (out, err, code) = run_any(abbrs, main)?;
    assert_eq!(code, 0, "{abbrs:?}: {err}");
    Some(out)
}

/// `push` / `pop`: stack in an array with `stack_pointer`; LIFO order, and both bounds end the
/// program with the usual message.
#[test]
fn stack_templates_push_pop_and_stop_at_both_bounds() {
    let main = r#"int main(void) {
    push(3);
    push(7);
    push(137);
    for (int i = 0; i < 4; i++)
        printf("%d\n", pop());
    return 0;
}
"#;
    let Some(out) = run_any(&["push", "pop"], main) else { return };
    assert_eq!(out, ("137\n7\n3\n".into(), "stack underflow\n".into(), 1));
    let full = "int main(void) {\n    for (int i = 0; i <= STACK_SIZE; i++)\n        push(i);\n    return 0;\n}\n";
    let out = run_any(&["push", "pop"], full).unwrap();
    assert_eq!((out.1.as_str(), out.2), ("stack overflow\n", 1));
}

/// `sins`: show, insert at a position and insert into the sorted stack.
#[test]
fn stack_insert_template_keeps_the_order() {
    let main = r#"int main(void) {
    push(3);
    push(7);
    push(137);
    show();
    insert(5, 1);
    show();
    insert_sorted(42);
    show();
    insert_sorted(2);
    show();
    while (stack_pointer > 0)
        pop();
    show();
    return 0;
}
"#;
    let Some(out) = run(&["push", "pop", "sins"], main) else { return };
    assert_eq!(
        out,
        "stack content: 3 7 137\nstack content: 3 5 7 137\nstack content: 3 5 7 42 137\n\
         stack content: 2 3 5 7 42 137\nstack content: (empty)\n"
    );
}

/// `fifo`: ring buffer with read and write pointer; FIFO order across the wrap, one slot stays free.
#[test]
fn fifo_template_wraps_around_and_reports_overflow() {
    let main = r#"int main(void) {
    push(3);
    push(7);
    push(137);
    printf("%d ", pop()); /* one pop per statement: argument order is unspecified */
    printf("%d", pop());
    for (int i = 0; i < FIFO_SIZE - 2; i++)
        push(i);
    while (fifo_read_pointer != fifo_write_pointer)
        printf(" %d", pop());
    printf("\n");
    for (int i = 0; i < FIFO_SIZE; i++)
        push(i);
    return 0;
}
"#;
    let Some(out) = run_any(&["fifo"], main) else { return };
    assert_eq!(out, ("3 7 137 0 1 2 3 4 5 6 7\n".into(), "fifo overflow\n".into(), 1));
}

/// `list`, `ldel`, `lrev`, `forl`: insert behind an element, delete the middle, the first and the
/// last element through `node **`, reverse.
#[test]
fn list_templates_insert_delete_and_reverse() {
    let main = format!(
        r#"int main(void) {{
    node *element3 = new_node(3), *element7 = new_node(7), *element137 = new_node(137);
    node *first = element3;
    element3->next = element7;
    element7->next = element137;
    node *element5 = new_node(5);
    insert_into_list(element5, element3);
    output_list(first);
    delete_from_list(element5, &first);
    delete_from_list(element3, &first);
    output_list(first);
    insert_into_list(new_node(1), element7);
    reverse_list(&first);
    {}
    printf("\n");
    delete_from_list(element137, &first);
    output_list(first);
    return 0;
}}
"#,
        expand("forl").replace("\n}", "printf(\"[%d]\", p->content);\n}")
    );
    let Some(out) = run(&["list", "ldel", "lrev"], &main) else { return };
    assert_eq!(out, "3 5 7 137 \n7 137 \n[137][1][7]\n1 7 \n");
}

/// `ldelv`: delete by value, also the first element; a missing value deletes nothing.
#[test]
fn list_delete_by_content_template() {
    let main = "int main(void) {\n    node *first = new_node(3);\n    insert_into_list(new_node(5), first);\n    \
                insert_into_list(new_node(7), first->next);\n    printf(\"%d\", delete_by_content(5, &first));\n    \
                printf(\"%d\", delete_by_content(3, &first));\n    printf(\"%d \", delete_by_content(42, &first));\n    \
                output_list(first);\n    return 0;\n}\n";
    let Some(out) = run(&["list", "ldelv"], main) else { return };
    assert_eq!(out, "110 7 \n");
}

/// `node` alone gives the list node with `content` and `next`.
#[test]
fn node_template_has_content_and_next() {
    let main = "int main(void) {\n    node b = { 2, NULL }, a = { 1, &b };\n    printf(\"%d\\n\", a.next->content);\n    return 0;\n}\n";
    let Some(out) = run(&["node"], main) else { return };
    assert_eq!(out, "2\n");
}

/// `dlist`: next and prev stay consistent after inserting and deleting at both ends.
#[test]
fn doubly_linked_list_template_stays_consistent() {
    let main = r#"node *mk(int c) {
    node *n = malloc(sizeof *n);
    n->content = c;
    n->next = n->prev = NULL;
    return n;
}
int main(void) {
    node *e3 = mk(3), *e7 = mk(7), *e137 = mk(137), *e5 = mk(5);
    node *first = e3;
    insert_into_list(e7, e3);
    insert_into_list(e137, e7);
    insert_into_list(e5, e3);
    output_list(first);
    check_list(first);
    delete_from_list(e3, &first);
    delete_from_list(e137, &first);
    output_list(first);
    check_list(first);
    printf("%d\n", first->next->prev == first);
    return 0;
}
"#;
    let Some((out, err, code)) = run_any(&["dlist"], main) else { return };
    assert_eq!((out.as_str(), err.as_str(), code), ("3 5 7 137 \n5 7 \n1\n", "", 0));
}

/// `tins` + `tpr`: `insert(&root, x)` (larger to the right), `output` prints sorted, one per line.
#[test]
fn tree_templates_insert_and_print_in_order() {
    let main = "int main(void) {\n    node *root = NULL;\n    int v[] = { 7, 137, 3, 5, 5 };\n    \
                for (int i = 0; i < 5; i++)\n        insert(&root, v[i]);\n    output(root);\n    \
                free_tree(root);\n    return 0;\n}\n";
    let Some(out) = run(&["tins", "tpr"], main) else { return };
    assert_eq!(out, "3\n5\n5\n7\n137\n");
}

/// `tern`: half-full nodes are filled first (values may move right), then new nodes hang left,
/// middle or right; output is sorted.
#[test]
fn ternary_tree_template_fills_nodes_first() {
    let main = r#"int main(void) {
    node *root = NULL;
    int v[] = { 7, 137, 3, 5, 6, 42, 1, 2, 12 };
    for (int i = 0; i < 9; i++)
        insert(&root, v[i]);
    output(root);
    printf("%d|%d %d|%d %d|%d %d %d|%d\n", root->content_left, root->content_right,
           root->left->content_left, root->left->content_right, root->left->left->content_left,
           root->left->left->content_right, root->left->right->content_left,
           root->middle->content_left, root->middle->content_right);
    return 0;
}
"#;
    let Some(out) = run(&["tern"], main) else { return };
    assert_eq!(out, "1\n2\n3\n5\n6\n7\n12\n42\n137\n7|137 3|5 1|2 6 12|42\n");
}

/// `obj`, `objt`, `vmt`: the three object styles print the same NULL-terminated object array.
#[test]
fn object_templates_print_through_their_method() {
    for (abbr, call) in [
        ("obj", "object[i]->base.print(object[i])"),
        ("objt", "print_object(object[i])"),
        ("vmt", "object[i]->base.vmt->print(object[i])"),
    ] {
        let main = format!(
            "int main(void) {{\n    t_object *object[] = {{ new_integer(42), new_string(\"Hello, world!\"), NULL }};\n    \
             for (int i = 0; object[i]; i++)\n        {call};\n    for (int i = 0; object[i]; i++)\n        \
             free(object[i]);\n    return 0;\n}}\n"
        );
        let Some(out) = run(&[abbr], &main) else { return };
        assert_eq!(out, "Integer: 42\nString: \"Hello, world!\"\n", "{abbr}");
    }
}

/// `bitarr`: set, flip, resize (old bits kept, new ones 0), and an index out of range stops with
/// a message instead of writing past the buffer.
#[test]
fn bit_array_template_sets_flips_resizes_and_checks() {
    let main = r#"int main(void) {
    bit_array_init(29);
    bit_array_set(12, 1);
    bit_array_flip(28);
    output();
    bit_array_set(12, 0);
    bit_array_resize(9);
    bit_array_set(8, 1);
    bit_array_resize(31);
    output();
    printf("%d %d\n", bit_array_get(8), bit_array_get(28));
    bit_array_flip(31);
    return 0;
}
"#;
    let Some(out) = run_any(&["bitarr"], main) else { return };
    let want = " 0000 0000 0000 1000 0000 0000 0000 1\n 0000 0000 1000 0000 0000 0000 0000 000\n1 0\n";
    assert_eq!(out, (want.into(), "index 31 out of range (0, ..., 30)\n".into(), 1));
}

/// `darr`: the statement block grows the array with realloc and prints every element.
#[test]
fn dynamic_array_template_grows_with_realloc() {
    let block = expand("darr").replace(
        "/* ein Element",
        "name[0] = \"Anna\";\nname[1] = \"Berthold\";\nname[2] = \"Caesar\";\n/* ein Element",
    );
    let main = format!("int main(void) {{\n{block}\nreturn 0;\n}}\n");
    let Some(out) = run(&[], &main) else { return };
    assert_eq!(out, "Anna\nBerthold\nCaesar\nDieter\n");
}

/// `gsort`: one sort function for strings and numbers via `void **` and a compare function.
#[test]
fn general_sort_template_sorts_strings_and_numbers() {
    let main = r#"int main(void) {
    char *strings[] = { "Thomas", "Dora", "Konrad", "Adalbert", "Sophie", NULL };
    sort((void **) strings, compare_strings);
    for (int i = 0; strings[i]; i++)
        printf("%s ", strings[i]);
    int two = 2, ten = 10, zero = 0, three = 3, one = 1;
    int *numbers[] = { &two, &ten, &zero, &three, &one, NULL };
    sort((void **) numbers, compare_numbers);
    for (int i = 0; numbers[i]; i++)
        printf("%d ", *numbers[i]);
    printf("\n");
    return 0;
}
"#;
    let Some(out) = run(&["gsort"], main) else { return };
    assert_eq!(out, "Adalbert Dora Konrad Sophie Thomas 0 1 2 3 10 \n");
}

/// `foreach`: calls the function for every number up to the negative end mark.
#[test]
fn foreach_template_calls_back_for_each_number() {
    let main = "int main(void) {\n    int numbers[] = { 12, 17, 32, 1, 3, 16, 19, 18, -1 };\n    \
                foreach(numbers, add_to_sum);\n    printf(\"%d\\n\", sum);\n    int two[] = { 4, 7, -1 };\n    \
                foreach(two, even_or_odd);\n    return 0;\n}\n";
    let Some(out) = run(&["foreach"], main) else { return };
    assert_eq!(out, "118\n4 ist gerade.\n7 ist ungerade.\n");
}

/// `strins`: insert at a position (the end too) and into a sorted string.
#[test]
fn string_insert_template_inserts_at_position_and_sorted() {
    let main = r#"int main(void) {
    char test[100] = "Halo Welt";
    insert_into_string('l', test, 2);
    printf("%s\n", test);
    char s[100] = "";
    insert_into_string_sorted('c', s);
    insert_into_string_sorted('a', s);
    insert_into_string_sorted('d', s);
    insert_into_string_sorted('b', s);
    insert_into_string('!', s, 4);
    printf("%s\n", s);
    return 0;
}
"#;
    let Some(out) = run(&["strins"], main) else { return };
    assert_eq!(out, "Hallo Welt\nabcd!\n");
}

/// `phex`: hexadecimal without `%x`, always 8 digits with leading zeros.
#[test]
fn print_hex_template_prints_without_x_format() {
    let main = "int main(void) {\n    print_hex(0xcafe42);\n    printf(\" \");\n    print_hex(0);\n    printf(\" \");\n    \
                print_hex(0xffffffff);\n    printf(\"\\n\");\n    return 0;\n}\n";
    let Some(out) = run(&["phex"], main) else { return };
    assert_eq!(out, "00cafe42 00000000 ffffffff\n");
}

/// `tgraf`: points land in the array, `display` prints it; points outside are refused.
#[test]
fn text_graphics_template_draws_and_refuses_points_outside() {
    let main = "int main(void) {\n    clear(' ');\n    put_point(1, 0, '*');\n    put_point(-5, 10, 'X');\n    \
                printf(\"%c\\n\", get_point(1, 0));\n    display();\n    return 0;\n}\n";
    let Some((out, err, code)) = run_any(&["tgraf"], main) else { return };
    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 1 + 24);
    assert_eq!(lines[1], format!(" *{}", " ".repeat(70)));
    assert_eq!(err, "put_point: (-5, 10) out of range\n");
}

/// `date`: validity with leap years, next day over month and year end.
#[test]
fn date_template_checks_and_advances() {
    let main = r#"void check(int day, int month, int year) {
    date d;
    if (date_set(&d, day, month, year)) {
        date_print(&d);
        printf(" --> ");
        date_next(&d);
        date_print(&d);
        printf("\n");
    } else
        printf("%02d.%02d.%04d: invalid date\n", day, month, year);
}
int main(void) {
    check(31, 12, 2018);
    check(31, 11, 2018);
    check(29, 2, 2016);
    check(29, 2, 2000);
    check(29, 2, 1900);
    return 0;
}
"#;
    let Some(out) = run(&["date"], main) else { return };
    assert_eq!(
        out,
        "31.12.2018 --> 01.01.2019\n31.11.2018: invalid date\n29.02.2016 --> 01.03.2016\n\
         29.02.2000 --> 01.03.2000\n29.02.1900: invalid date\n"
    );
}

/// `pbmx`: an included XBM (LSB first) becomes a P4 file (MSB first), rows padded to bytes.
#[test]
fn xbm_to_pbm_template_mirrors_the_bits() {
    let main = "#define bild_width 10\n#define bild_height 2\n\
                static unsigned char bild_bits[] = { 0x01, 0x02, 0x86, 0x01 };\n\
                int main(void) {\n    return write_pbm(\"t.pbm\", bild_width, bild_height, bild_bits);\n}\n";
    let mut src = String::from("#include <stdio.h>\n#include <stdlib.h>\n\n");
    src += &expand("pbmx");
    src += main;
    let Some(d) = compile("gcc", &["-std=c99"], &src, &[]) else { return };
    assert!(std::process::Command::new(d.join("t")).current_dir(&d).status().unwrap().success());
    let mut want = b"P4\n10 2\n".to_vec();
    want.extend([0x80, 0x40, 0x61, 0x80]);
    assert_eq!(fs::read(d.join("t.pbm")).unwrap(), want);
}

/// `gtk`, `gtk3`, `gtkb`: complete GTK programs compile against GTK 4 / GTK 3 (skipped without
/// the development files).
#[test]
fn gtk_templates_compile() {
    let pkg = |name: &str, what: &str| -> Option<Vec<String>> {
        let o = std::process::Command::new("pkg-config").args([what, name]).output().ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).split_whitespace().map(String::from).collect())
    };
    let gtk4 = expand("gtk");
    let with_button = gtk4.replace(
        "gtk_window_set_child(GTK_WINDOW(window), drawing_area);",
        &(expand("gtkb") + "\ngtk_box_append(GTK_BOX(vbox), drawing_area);"),
    );
    assert_ne!(with_button, gtk4, "the button goes where the drawing area was set");
    for (lib, src) in [("gtk4", gtk4), ("gtk4", with_button), ("gtk+-3.0", expand("gtk3"))] {
        let (Some(cflags), Some(libs)) = (pkg(lib, "--cflags"), pkg(lib, "--libs")) else {
            eprintln!("{lib} fehlt – übersprungen");
            continue;
        };
        let cflags: Vec<&str> = cflags.iter().map(String::as_str).collect();
        let libs: Vec<&str> = libs.iter().map(String::as_str).collect();
        compile("gcc", &cflags, &src, &libs);
    }
}

/// `avr`, `isr`: microcontroller programs compile with avr-gcc (skipped without it).
#[test]
fn avr_templates_compile_for_the_microcontroller() {
    for abbr in ["avr", "isr"] {
        let src = expand(abbr);
        if compile("avr-gcc", &["-Os", "-mmcu=atmega328p"], &src, &[]).is_none() {
            return;
        }
    }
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

/// Each template names what it is in its German description (shown next to it in Ctrl+J).
#[test]
fn new_c_templates_have_descriptions() {
    let d = tmp("desc");
    let (t, err) = myde::templates::Templates::load(&d.join("config"));
    assert_eq!(err, None);
    for (abbr, word) in [
        ("push", "stack"),
        ("pop", "stack"),
        ("sins", "insert_sorted"),
        ("fifo", "fifo"),
        ("list", "liste"),
        ("ldel", "delete_from_list"),
        ("ldelv", "delete_by_content"),
        ("lrev", "reverse_list"),
        ("dlist", "doppelt"),
        ("tins", "baum"),
        ("tpr", "baum"),
        ("tern", "ternär"),
        ("obj", "objekt"),
        ("objt", "typfeld"),
        ("vmt", "virtuell"),
        ("bitarr", "bit-array"),
        ("darr", "realloc"),
        ("gsort", "sort"),
        ("foreach", "funktionszeiger"),
        ("strins", "insert_into_string"),
        ("phex", "print_hex"),
        ("tgraf", "put_point"),
        ("date", "datum"),
        ("pbmx", "pbm"),
        ("avr", "_delay_ms"),
        ("isr", "interrupt"),
        ("gtk", "gtk 4"),
        ("gtkb", "knopf"),
        ("gtk3", "gtk 3"),
        ("bsort", "bubblesort"),
    ] {
        let tpl = t.get_in("c", abbr).unwrap_or_else(|| panic!("{abbr} missing"));
        assert!(tpl.description.to_lowercase().contains(word), "{abbr}: {}", tpl.description);
    }
}
