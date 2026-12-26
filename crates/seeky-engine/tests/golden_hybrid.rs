mod common;

/// SPEC-0002-R3, SPEC-0002-R15: the order of the application, with a model on
/// the CPU.
#[test]
#[cfg_attr(
    not(feature = "hw-tests"),
    ignore = "needs the default model, ONNX Runtime, and PDFium; run with --features hw-tests"
)]
fn golden_hybrid_cpu() -> common::TestResult {
    common::run_golden(common::Mode::HybridCpu)
}
