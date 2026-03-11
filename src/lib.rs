//! # bencher
//!
//! An instrumented benchmarking library for Rust, powered by [`fastrace`].
//!
//! Unlike traditional benchmark tools that only measure total function time,
//! `bencher` collects span-level timing from your `fastrace`-instrumented code,
//! letting you see how each named phase performs across hundreds of iterations
//! and compare results between runs.
//!
//! ## Quick start
//!
//! Instrument your code with `fastrace` spans:
//!
//! ```rust,no_run
//! fn phase1(data: &[u8]) -> Vec<u8> {
//!     let _s = fastrace::Span::enter_with_local_parent("phase1");
//!     // ... your work
//!     # vec![]
//! }
//!
//! fn phase2(data: Vec<u8>) -> Vec<u8> {
//!     let _s = fastrace::Span::enter_with_local_parent("phase2");
//!     // ... your work
//!     # data
//! }
//!
//! fn process(input: &[u8]) -> Vec<u8> {
//!     phase2(phase1(input))
//! }
//! ```
//!
//! Then benchmark it:
//!
//! ```rust,no_run
//! use bencher::Bench;
//!
//! # let input = vec![0u8; 1024];
//! let report = Bench::new("process")
//!     .iterations(1000)
//!     .warmup(100)
//!     .run(|| process(&input));
//!
//! report.print();
//!
//! // Save as the new baseline
//! report.save("baseline.json").unwrap();
//! # fn process(_: &[u8]) -> Vec<u8> { vec![] }
//! ```
//!
//! Compare against the saved baseline:
//!
//! ```rust,no_run
//! use bencher::{Bench, BenchReport};
//!
//! # let input = vec![0u8; 1024];
//! let baseline = BenchReport::load("baseline.json").unwrap();
//!
//! let current = Bench::new("process")
//!     .iterations(1000)
//!     .run(|| process(&input));
//!
//! current.compare(&baseline).print();
//! # fn process(_: &[u8]) -> Vec<u8> { vec![] }
//! ```
//!
//! ## How it works
//!
//! `bencher` registers a global [`fastrace`] reporter on first use. For each
//! timed iteration it creates a root span (making fastrace active on the
//! current thread), calls your closure, then flushes and drains all recorded
//! spans. Spans with the same name within one iteration are *summed* — so if
//! `phase1` is called five times, the stat represents the total time in
//! `phase1` per iteration.
//!
//! The root span itself is reported under the benchmark name and represents
//! total end-to-end time.
//!
//! ## Concurrency
//!
//! Bencher uses a global reporter. Do not run multiple `Bench::run` calls
//! concurrently (e.g. from parallel test threads). Use
//! `cargo test -- --test-threads=1` when running benchmarks as tests.

mod bench;
mod collector;
mod report;
mod stats;

pub use bench::Bench;
pub use report::{BenchReport, Comparison};
pub use stats::SpanStats;
