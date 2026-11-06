//! `fetch-models [--seed NAME=PATH]... [NAME... | core]`: make models present in the cache
//! (`INSTACONVERT_MODELS_DIR`), resuming partial downloads and checking every sha256.
//! `--seed` installs a file obtained elsewhere (e.g. a CI artefact) only if its hash matches.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut names: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--seed" {
            let Some(kv) = args.next() else { return usage() };
            let Some((n, p)) = kv.split_once('=') else { return usage() };
            match models::install_checked(n, Path::new(p)) {
                Ok(d) => println!("seeded {n} -> {}", d.display()),
                Err(e) => {
                    eprintln!("{n}: {e}");
                    return ExitCode::FAILURE;
                }
            }
        } else if a == "core" {
            names.extend(models::core_names().into_iter().map(String::from));
        } else if a.starts_with('-') {
            return usage();
        } else {
            names.push(a);
        }
    }
    println!("downloads: {}", models::download_dir().display());
    let mut ok = true;
    for n in names {
        match models::ensure(&n, &models::Curl) {
            Ok(p) => println!("ok {n} {}", p.display()),
            Err(e) => {
                eprintln!("FAILED {n}: {e}");
                ok = false;
            }
        }
    }
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn usage() -> ExitCode {
    eprintln!("usage: fetch-models [--seed NAME=PATH]... [NAME... | core]");
    ExitCode::from(2)
}
