//! The parent process asks `installed` (`/info`): it must never load ONNX Runtime or open a
//! model. Alone in its test binary, so nothing else has loaded the runtime first.

use engine_ppocr as _;

#[test]
fn asking_what_is_installed_loads_nothing() {
    assert!(!model::ENGINES.is_empty());
    for e in model::ENGINES.iter() {
        let _ = e.installed();
    }
    assert!(!ocr_common::runtime_loaded());
}
