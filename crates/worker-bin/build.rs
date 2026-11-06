//! Keep the worker's import table minimal: drop unreferenced code even in debug
//! builds, so nothing pulls USER32/GDI32 into instaconvert-worker.exe
//! (tests/imports.rs checks the import table).
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/OPT:REF");
    }
}
