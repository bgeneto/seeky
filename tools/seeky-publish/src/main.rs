//! `seeky-publish` binary. Internal tooling; never shipped (ADR-0008,
//! SPEC-0013-R5). It writes only to the draft release the maintainer triggers
//! and to the manifest path it is given, and it never generates a key.

#![allow(clippy::print_stdout, clippy::print_stderr)]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match seeky_publish::run(&args) {
        Ok(outcome) => {
            println!(
                "published {} assets ({} files) to draft release {}; manifest {} sha256 {}",
                outcome.assets,
                outcome.files,
                outcome.tag,
                outcome.manifest_path,
                outcome
                    .manifest_sha256
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            );
            if !outcome.reused_names.is_empty() {
                println!(
                    "reused {} identical release assets",
                    outcome.reused_names.len()
                );
            }
        }
        Err(failure) => {
            eprintln!("seeky-publish: {}", failure.message);
            std::process::exit(failure.code);
        }
    }
}
