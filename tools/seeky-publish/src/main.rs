//! `seeky-publish` binary. Internal tooling; never shipped (ADR-0008,
//! SPEC-0013-R5). It writes only to the directory the maintainer names and
//! never contacts a network.

#![allow(clippy::print_stdout, clippy::print_stderr)]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match seeky_publish::run(&args) {
        Ok(outcome) => {
            println!(
                "published {} assets ({} files) as {}; signature {}; manifest sha256 {}",
                outcome.assets,
                outcome.files,
                outcome.manifest_key,
                outcome.signature_key,
                outcome
                    .manifest_sha256
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            );
            if !outcome.reused_keys.is_empty() {
                println!(
                    "reused {} identical immutable keys",
                    outcome.reused_keys.len()
                );
            }
        }
        Err(failure) => {
            eprintln!("seeky-publish: {}", failure.message);
            std::process::exit(failure.code);
        }
    }
}
