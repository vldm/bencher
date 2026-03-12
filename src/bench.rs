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
    name: Option<String>,
    group: Option<String>,
    iterations: usize,
    min_run_seconds: usize,
    warmup_seconds: usize,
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
            name: Some(name.into()),
            group: None,
            iterations: 1000,
            min_run_seconds: 3,
            warmup_seconds: 1,
            auto_save: true,
        }
    }

    /// Assign a group, mirroring criterion's `criterion_group!` path layout.
    ///
    /// Results are stored at `target/bencher/<group>/<name>/baseline.json`.
    pub fn group(&mut self, group: impl Into<String>) -> &mut Self {
        self.group = Some(group.into());
        self
    }

    /// Number of timed iterations (default: 1000).
    /// The measurement will run for at least this many iterations,
    /// but not less than `min_run_seconds`.
    pub fn iterations(&mut self, n: usize) -> &mut Self {
        self.iterations = n;
        self
    }

    /// Run measurement for at least `n` seconds (default: 3).
    /// The measurement will run for at least this many seconds, but not less than `iterations`.
    pub fn run_seconds(&mut self, n: usize) -> &mut Self {
        self.min_run_seconds = n;
        self
    }

    /// Warmup before measurement for min `n` seconds (default: 1).
    /// This is lower bound, and if iteration is still running after the warmup time,
    /// it will be allowed to finish before starting the timed iterations.
    pub fn warmup(&mut self, n: usize) -> &mut Self {
        self.warmup_seconds = n;
        self
    }

    /// Disable the automatic load / compare / print / save behaviour.
    ///
    /// With this set, `run()` only returns the [`BenchReport`] and performs no
    /// I/O or printing. Useful when calling bencher from tests or when you
    /// want to handle persistence yourself.
    pub fn no_auto_save(&mut self) -> &mut Self {
        self.auto_save = false;
        self
    }
    /// Set the benchmark name (default: fn name).
    pub fn name(&mut self, name: impl Into<String>) -> &mut Self {
        self.name = Some(name.into());
        self
    }

    /// Run the benchmark.
    ///
    /// Unless [`Bench::no_auto_save`] was called, this will:
    /// - Print a comparison if a previous baseline exists, otherwise print
    ///   the stats directly.
    /// - Save the result as the new baseline for the next run.
    pub fn run<F, R>(&mut self, mut f: F) -> BenchReport
    where
        F: FnMut() -> R,
    {
        assert!(self.iterations > 0, "bencher: iterations must be > 0");
        let name = self.name.take().expect("bencher: called run() twice on the same Bench, call `name()` to create a new fn with same bench params.");
        collector::init();

        // Warmup — discard spans
        let warmup_end =
            std::time::Instant::now() + std::time::Duration::from_secs(self.warmup_seconds as u64);
        while std::time::Instant::now() < warmup_end {
            run_iter(&mut f);
            collector::drain();
        }

        let end_run =
            std::time::Instant::now() + std::time::Duration::from_secs(self.min_run_seconds as u64);
        let mut results = Vec::new();
        for iter in 0.. {
            run_iter(&mut f);
            results.push(collector::drain());

            if iter > self.iterations && std::time::Instant::now() >= end_run {
                break;
            }
        }
        let report = BenchReport::from_iters(name.clone(), results);

        if self.auto_save {
            let path = self.baseline_path(&name);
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
    pub fn baseline_path(&self, name: &str) -> PathBuf {
        let base = std::env::current_dir().unwrap_or_default();
        let mut path = base.join("target").join("bencher");
        if let Some(ref group) = self.group {
            path = path.join(group);
        }
        path.join(name).join("baseline.json")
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
