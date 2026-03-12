use std::path::PathBuf;

use fastrace::{Span, collector::SpanContext};

use crate::{collector, report::BenchReport};

/// The fixed name used for the synthetic root span bencher creates per iteration.
/// Renamed to the benchmark name in the final report.
pub(crate) const BENCH_ROOT: &str = "__bencher_root__";

/// Builder for a single benchmark.
///
/// By default, [`Bench::run`] automatically:
/// 1. Loads `target/bencher/[<group>/]<name>/baseline.json` if it exists.
/// 2. Prints a comparison against that baseline (or just the stats on first run).
/// 3. Saves the new result as the next baseline.
///
/// Call [`Bench::no_auto_save`] to disable this and get the raw [`BenchReport`]
/// back without any I/O or printing side-effects.
///
/// # Thread safety
///
/// Bencher registers a global [`fastrace`] reporter on first use. Running
/// multiple `Bench::run` calls concurrently from different threads will mix
/// their span data. Run benchmarks sequentially (or use
/// `cargo test -- --test-threads=1`).
pub struct Bench {
    name: String,
    group: Option<String>,
    iterations: usize,
    warmup: usize,
    auto_save: bool,
}

impl Bench {
    /// Create a new benchmark.
    ///
    /// Results are stored under
    /// `target/bencher/[<group>/]<name>/baseline.json` relative to the
    /// current working directory (set by cargo to the package/workspace root).
    pub fn new(name: impl Into<String>) -> Self {
        Bench {
            name: name.into(),
            group: None,
            iterations: 100,
            warmup: 10,
            auto_save: true,
        }
    }

    /// Assign a group, mirroring criterion's `criterion_group!` path layout.
    ///
    /// Results are stored at `target/bencher/<group>/<name>/baseline.json`.
    pub fn group(mut self, group: impl Into<String>) -> Self {
        self.group = Some(group.into());
        self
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

    /// Disable the automatic load / compare / print / save behaviour.
    ///
    /// With this set, `run()` only returns the [`BenchReport`] and performs no
    /// I/O or printing. Useful when calling bencher from tests or when you
    /// want to handle persistence yourself.
    pub fn no_auto_save(mut self) -> Self {
        self.auto_save = false;
        self
    }

    /// Run the benchmark.
    ///
    /// Unless [`Bench::no_auto_save`] was called, this will:
    /// - Print a comparison if a previous baseline exists, otherwise print
    ///   the stats directly.
    /// - Save the result as the new baseline for the next run.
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

        let report = BenchReport::from_iters(self.name.clone(), iters);

        if self.auto_save {
            let path = self.baseline_path();
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            if let Ok(previous) = BenchReport::load(&path) {
                report.compare(&previous).print();
            } else {
                report.print();
            }
            report.save(&path).ok();
        }

        report
    }

    /// Path where the baseline JSON is stored/loaded.
    ///
    /// Resolves to `<cwd>/target/bencher/[<group>/]<name>/baseline.json`.
    /// Cargo sets `cwd` to the package/workspace root when running benchmarks.
    pub fn baseline_path(&self) -> PathBuf {
        let base = std::env::current_dir().unwrap_or_default();
        let mut path = base.join("target").join("bencher");
        if let Some(ref group) = self.group {
            path = path.join(group);
        }
        path.join(&self.name).join("baseline.json")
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
