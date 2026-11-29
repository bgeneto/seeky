//! `seeky-notices` binary: the internal, non-shipping third-party notices
//! generator (SPEC-0013-R26). It reads a published asset manifest and the JSON
//! `cargo metadata --format-version 1` emits, validates every licence under
//! ADR-0022, and writes the deterministic notices document.
//!
//! This crate is never a dependency of the application and never ships
//! (ADR-0008, ADR-0022).

#![allow(clippy::print_stdout, clippy::print_stderr)]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match seeky_publish::run_notices(&args) {
        Ok(outcome) => {
            if outcome.wrote_file {
                println!(
                    "wrote third-party notices for {} assets and {} dependencies",
                    outcome.assets, outcome.dependencies
                );
            } else {
                print!("{}", outcome.text);
            }
        }
        Err(failure) => {
            eprintln!("seeky-notices: {}", failure.message);
            std::process::exit(failure.code);
        }
    }
}
