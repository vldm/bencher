use fastrace::{Span, collector::SpanContext};

use crate::{collector, report::BenchReport};

/// The fixed name used for the synthetic root span bencher creates per iteration.
/// Renamed to the benchmark name in the final report.
pub(crate) const BENCH_ROOT: &str = "__bencher_root__";

/// Builder for a single benchmark.
///
/// # Thread safety
///
/// Bencher registers a global [`fastrace`] reporter on first use. Running
/// multiple `Bench::run` calls concurrently from different threads will mix
/// their span data. Run benchmarks sequentially (or use
/// `cargo test -- --test-threads=1`).
pub struct Bench {
    name: String,
    iterations: usize,
    warmup: usize,
}

impl Bench {
    /// Create a new benchmark with the given name.
    pub fn new(name: impl Into<String>) -> Self {
        Bench {
            name: name.into(),
            iterations: 100,
            warmup: 10,
        }
    }

    /// Number of timed iterations (default: 100).
    pub fn iterations(mut self, n: usize) -> Self {
        self.iterations = n;
        self
    }

    /// Number of un-timed warmup iterations run before measurement (default: 10).
    pub fn warmup(mut self, n: usize) -> Self {
        self.warmup = n;
        self
    }

    /// Run the benchmark and return the collected report.
    ///
    /// The closure receives no arguments. Instrument the code you want to
    /// measure with [`fastrace::Span::enter_with_local_parent`] (or the
    /// `#[fastrace::trace]` macro); bencher sets up the root span context
    /// automatically each iteration.
    pub fn run<F, R>(self, mut f: F) -> BenchReport
    where
        F: FnMut() -> R,
    {
        assert!(self.iterations > 0, "bencher: iterations must be > 0");
        collector::init();

        // Warmup — discard spans
        for _ in 0..self.warmup {
            run_iter(&mut f);
            collector::drain();
        }

        // Timed iterations
        let iters: Vec<_> = (0..self.iterations)
            .map(|_| {
                run_iter(&mut f);
                collector::drain()
            })
            .collect();

        BenchReport::from_iters(self.name, iters)
    }
}

fn run_iter<F, R>(f: &mut F)
where
    F: FnMut() -> R,
{
    let root = Span::root(BENCH_ROOT, SpanContext::random());
    let _guard = root.set_local_parent();
    f();
    // _guard dropped first (restores thread-local), then root (completes trace)
}
