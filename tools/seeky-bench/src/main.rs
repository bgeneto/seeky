//! `seeky-bench` binary. Internal tooling; never shipped (ADR-0008).

#![allow(clippy::print_stdout, clippy::print_stderr)]

fn main() {
    if std::env::var_os("SEEKY_BENCH_INDEX_TRACE").is_some_and(|value| value == "1") {
        use tracing_subscriber::{filter::filter_fn, fmt::format::FmtSpan, prelude::*};
        let layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(std::io::stderr)
            .with_thread_ids(true)
            .with_span_events(FmtSpan::NEW | FmtSpan::CLOSE)
            .with_filter(filter_fn(|metadata| {
                metadata.is_span()
                    && matches!(
                        metadata.name(),
                        "index.fast.extract"
                            | "infer.indexing.tokenize"
                            | "infer.indexing.run"
                            | "store.write_batch"
                    )
            }));
        tracing_subscriber::registry().with(layer).init();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match seeky_bench::run(args) {
        Ok(()) => {}
        Err(failure) => {
            eprintln!("seeky-bench: {}", failure.message);
            std::process::exit(failure.code);
        }
    }
}
