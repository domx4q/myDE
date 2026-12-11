//! QA round 7 (rev-libs): a language server must not be able to make myDE crash or hang.

use myde_lsp::client::LspClient;
use myde_lsp::serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

/// A server that never reads its input (hung in a long computation) would otherwise make
/// every message queue in memory: each change of a document sends its full text. Past a bound
/// the server counts as dead, so the app restarts it, and nothing more is queued.
#[test]
fn a_server_that_never_reads_cannot_fill_memory() {
    let mut c = LspClient::spawn(&["sleep".into(), "30".into()], Path::new("/"), |_| {}).unwrap();
    let text = "x".repeat(4 * 1024 * 1024);
    let t = Instant::now();
    for v in 0..200 {
        c.notify("textDocument/didChange", json!({"version": v, "contentChanges": [{"text": text}]}));
        if !c.is_alive() {
            break;
        }
    }
    let _ = c.request("shutdown", json!(null));
    assert!(!c.is_alive(), "800 MB queued for a server that reads nothing");
    assert!(c.backlog() <= 300 * 1024 * 1024, "{} bytes queued", c.backlog());
    assert!(t.elapsed() < Duration::from_secs(5), "sending never blocks: {:?}", t.elapsed());
}

/// A server that reads normally never hits the bound, however much goes to it in total.
#[test]
fn a_reading_server_stays_alive_under_much_traffic() {
    let c = LspClient::spawn(&["sh".into(), "-c".into(), "cat > /dev/null".into()], Path::new("/"), |_| {}).unwrap();
    let text = "y".repeat(1024 * 1024);
    for v in 0..400 {
        c.notify("textDocument/didChange", json!({"version": v, "contentChanges": [{"text": text}]}));
        if v % 50 == 0 {
            // Like the event loop: some time passes between changes.
            let end = Instant::now() + Duration::from_secs(5);
            while c.backlog() > 0 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
    assert!(c.is_alive());
}
