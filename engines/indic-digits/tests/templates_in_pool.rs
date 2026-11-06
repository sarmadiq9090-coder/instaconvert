//! The templates are built once, inside a `OnceLock`, from a job on the rayon pool. The build must
//! not wait for that pool: its thread could steal another job that wants the same lock, and hang
//! forever (a page of Arabic-Indic text lines did, every time). This shows the build needs no pool
//! thread at all: it finishes while every one of them is held. Synthetic glyphs.

use std::sync::mpsc;
use std::time::Duration;

use engine_indic_digits::{Templates, template_fonts};

#[test]
fn building_the_templates_does_not_wait_for_the_rayon_pool() {
    let fonts = template_fonts();
    if fonts.is_empty() {
        eprintln!("skip: no template fonts on this machine");
        return;
    }
    // Every pool thread sits here until the test ends.
    let (hold, held) = mpsc::channel::<()>();
    let held = std::sync::Arc::new(std::sync::Mutex::new(held));
    let (ready, all_ready) = mpsc::channel();
    let threads = rayon::current_num_threads();
    for _ in 0..threads {
        let (held, ready) = (held.clone(), ready.clone());
        rayon::spawn(move || {
            ready.send(()).unwrap();
            let _ = held.lock().map(|h| h.recv());
        });
    }
    for _ in 0..threads {
        all_ready.recv_timeout(Duration::from_secs(30)).expect("the pool started");
    }
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || done.send(Templates::build(&fonts, 200, 7)));
    let built = finished.recv_timeout(Duration::from_secs(60));
    drop(hold);
    assert!(built.is_ok(), "the build waited for the rayon pool");
}
