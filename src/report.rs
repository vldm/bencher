use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::bench::BENCH_ROOT;
use crate::collector::RawSpan;
use crate::stats::{SpanStats, fmt_ns};

/// A complete benchmark report: per-span statistics across all iterations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchReport {
    pub name: String,
    pub iterations: usize,
    /// Unix timestamp (seconds) of when this report was produced.
    pub timestamp_unix_secs: u64,
    pub spans: HashMap<String, SpanStats>,
}

impl BenchReport {
    pub(crate) fn from_iters(name: String, all_iters: Vec<Vec<RawSpan>>) -> Self {
        let n = all_iters.len();
        let mut per_span: HashMap<String, Vec<u64>> = HashMap::new();

        for iter in all_iters {
            // Within a single iteration, sum durations for same-named spans
            // (handles phases called multiple times per iteration).
            let mut totals: HashMap<String, u64> = HashMap::new();
            for raw in iter {
                let display = if raw.name == BENCH_ROOT {
                    name.clone()
                } else {
                    raw.name
                };
                *totals.entry(display).or_default() += raw.duration_ns;
            }
            for (span_name, dur) in totals {
                per_span.entry(span_name).or_default().push(dur);
            }
        }

        let spans: HashMap<String, SpanStats> = per_span
            .into_iter()
            .map(|(k, v)| {
                let stats = SpanStats::compute(k.clone(), v);
                (k, stats)
            })
            .collect();

        let timestamp_unix_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        BenchReport { name, iterations: n, timestamp_unix_secs, spans }
    }

    /// Print a formatted table of span statistics to stdout.
    pub fn print(&self) {
        let name_w = self
            .spans
            .keys()
            .map(|k| k.len())
            .max()
            .unwrap_or(0)
            .max(4)
            + 2;
        let col_w: usize = 12;
        let sep = "─".repeat(name_w + col_w * 4 + 10);

        println!();
        println!("Benchmark: {} ({} iterations)", self.name, self.iterations);
        println!("{sep}");
        println!(
            " {:<nw$}  {:>cw$}  {:>cw$}  {:>cw$}  {:>cw$}",
            "span", "min", "mean", "p95", "max",
            nw = name_w,
            cw = col_w,
        );
        println!("{sep}");

        for name in sorted_names(self.spans.keys().map(|s| s.as_str()), &self.name) {
            let s = &self.spans[name];
            println!(
                " {:<nw$}  {:>cw$}  {:>cw$}  {:>cw$}  {:>cw$}",
                name,
                fmt_ns(s.min_ns as f64),
                fmt_ns(s.mean_ns),
                fmt_ns(s.p95_ns),
                fmt_ns(s.max_ns as f64),
                nw = name_w,
                cw = col_w,
            );
        }
        println!("{sep}");
        println!();
    }

    /// Serialize the report to a JSON file for later comparison.
    pub fn save(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(path, json)
    }

    /// Load a previously saved report from a JSON file.
    pub fn load(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        serde_json::from_str(&text)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
    }

    /// Build a [`Comparison`] against a baseline report.
    ///
    /// `self` is the *current* (new) result; `baseline` is the reference.
    pub fn compare<'a>(&'a self, baseline: &'a BenchReport) -> Comparison<'a> {
        Comparison { baseline, current: self }
    }
}

/// Side-by-side comparison of a current report against a baseline.
pub struct Comparison<'a> {
    pub baseline: &'a BenchReport,
    pub current: &'a BenchReport,
}

impl Comparison<'_> {
    /// Print a formatted comparison table to stdout.
    pub fn print(&self) {
        let b = self.baseline;
        let c = self.current;

        let all_names: BTreeSet<&str> = b
            .spans
            .keys()
            .chain(c.spans.keys())
            .map(|s| s.as_str())
            .collect();

        let name_w = all_names
            .iter()
            .map(|k| k.len())
            .max()
            .unwrap_or(0)
            .max(4)
            + 2;
        let col_w: usize = 12;
        let diff_w: usize = 20;
        let sep = "─".repeat(name_w + col_w * 2 + diff_w + 12);

        println!();
        println!("Comparison: {}", b.name);
        println!("  baseline: {} iterations", b.iterations);
        println!("  current:  {} iterations", c.iterations);
        println!("{sep}");
        println!(
            " {:<nw$}  {:>cw$}  {:>cw$}  {:<dw$}",
            "span", "baseline", "current", "change (mean)",
            nw = name_w,
            cw = col_w,
            dw = diff_w,
        );
        println!("{sep}");

        for name in sorted_names(all_names.iter().copied(), &b.name) {
            let bs = b.spans.get(name);
            let cs = c.spans.get(name);

            let base_str = bs
                .map(|s| fmt_ns(s.mean_ns))
                .unwrap_or_else(|| "n/a".into());
            let curr_str = cs
                .map(|s| fmt_ns(s.mean_ns))
                .unwrap_or_else(|| "n/a".into());

            let diff_str = match (bs, cs) {
                (Some(bs), Some(cs)) => {
                    let pct = (cs.mean_ns - bs.mean_ns) / bs.mean_ns * 100.0;
                    if pct <= -1.0 {
                        format!("{:+.1}% ↓  faster", pct)
                    } else if pct >= 1.0 {
                        format!("{:+.1}% ↑  slower", pct)
                    } else {
                        format!("{:+.2}%    unchanged", pct)
                    }
                }
                (None, Some(_)) => "new".to_string(),
                (Some(_), None) => "removed".to_string(),
                (None, None) => unreachable!(),
            };

            println!(
                " {:<nw$}  {:>cw$}  {:>cw$}  {:<dw$}",
                name,
                base_str,
                curr_str,
                diff_str,
                nw = name_w,
                cw = col_w,
                dw = diff_w,
            );
        }
        println!("{sep}");
        println!();
    }
}

/// Return span names sorted: benchmark total first, then alphabetical.
fn sorted_names<'a>(
    names: impl Iterator<Item = &'a str>,
    bench_name: &str,
) -> Vec<&'a str> {
    let mut v: Vec<&str> = names.collect();
    v.sort_by(|a, b| {
        match (a == &bench_name, b == &bench_name) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.cmp(b),
        }
    });
    v
}
