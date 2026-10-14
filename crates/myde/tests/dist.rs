//! The shipped kitty config must hand every shortcut to myDE.

const CONF: &str = include_str!("../../../dist/kitty/myde.conf");

#[test]
fn kitty_config_clears_all_terminal_shortcuts() {
    let lines: Vec<&str> = CONF.lines().map(str::trim).filter(|l| !l.starts_with('#') && !l.is_empty()).collect();
    assert!(lines.contains(&"clear_all_shortcuts yes"));
    assert!(lines.iter().all(|l| !l.starts_with("map ") && !l.starts_with("kitty_mod")), "no shortcut may be re-added");
}
