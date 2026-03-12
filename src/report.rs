use std::collections::HashMap;
use std::path::Path;

use fastrace::collector::SpanId;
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
        // First-seen parent name for each display span name.
        // NOTE: if the same span name appears at multiple depths (e.g. `validate`
        // called from both `phase1` and `phase2`), the parent of its first
        // occurrence wins. Use unique span names for accurate tree rendering.
        let mut parent_names: HashMap<String, Option<String>> = HashMap::new();

        for iter in all_iters {
            // Build span_id → display_name for this iteration so we can resolve
            // parent names. Must be a separate pass because spans can arrive in
            // any order.
            let id_to_name: HashMap<SpanId, String> = iter
                .iter()
                .map(|raw| {
                    let display = display_name(&raw.name, &name);
                    (raw.span_id, display)
                })
                .collect();

            // Sum durations per display name within this iteration.
            let mut totals: HashMap<String, u64> = HashMap::new();
            for raw in &iter {
                *totals.entry(display_name(&raw.name, &name)).or_default() +=
                    raw.duration_ns;
            }
            for (span_name, dur) in totals {
                per_span.entry(span_name).or_default().push(dur);
            }

            // Record parent relationships — first observation per display name wins.
            for raw in &iter {
                let display = display_name(&raw.name, &name);
                parent_names.entry(display).or_insert_with(|| {
                    // If parent_id is not in this iteration's span set, the span
                    // is a root (its parent lives outside the trace — e.g. the
                    // random SpanContext we inject for __bencher_root__).
                    id_to_name.get(&raw.parent_id).cloned()
                });
            }
        }

        // Clear dangling parent references: a parent name that was never observed
        // as a span in any iteration (can happen if a span's parent was elided).
        for parent in parent_names.values_mut() {
            if let Some(ref p) = *parent {
                if !per_span.contains_key(p.as_str()) {
                    *parent = None;
                }
            }
        }

        let spans: HashMap<String, SpanStats> = per_span
            .into_iter()
            .map(|(k, v)| {
                let parent = parent_names.remove(&k).flatten();
                let stats = SpanStats::compute(k.clone(), v, parent);
                (k, stats)
            })
            .collect();

        let timestamp_unix_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        BenchReport { name, iterations: n, timestamp_unix_secs, spans }
    }

    /// Print a formatted tree of span statistics to stdout.
    pub fn print(&self) {
        let children = build_children(&self.spans);
        let order = dfs_order(&children, &self.name);

        let name_w = order
            .iter()
            .map(|(name, depth)| depth * 2 + name.len())
            .max()
            .unwrap_or(4)
            .max(4)
            + 2;
        let col_w: usize = 11;
        let pct_w: usize = 9;
        let sep = "─".repeat(name_w + col_w * 4 + pct_w + 12);

        println!();
        println!("Benchmark: {} ({} iterations)", self.name, self.iterations);
        println!("{sep}");
        println!(
            " {:<nw$}  {:>cw$}  {:>cw$}  {:>cw$}  {:>cw$}  {:>pw$}",
            "span", "min", "mean", "p95", "max", "% parent",
            nw = name_w,
            cw = col_w,
            pw = pct_w,
        );
        println!("{sep}");

        for (name, depth) in &order {
            let s = &self.spans[*name];
            let indented = format!("{}{}", "  ".repeat(*depth), name);

            let pct_str = pct_of_parent(s, &self.spans);

            println!(
                " {:<nw$}  {:>cw$}  {:>cw$}  {:>cw$}  {:>cw$}  {:>pw$}",
                indented,
                fmt_ns(s.min_ns as f64),
                fmt_ns(s.mean_ns),
                fmt_ns(s.p95_ns),
                fmt_ns(s.max_ns as f64),
                pct_str,
                nw = name_w,
                cw = col_w,
                pw = pct_w,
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

        // Build a unified parent map: current's parent info takes priority;
        // baseline fills in spans that no longer exist in current.
        let mut parent_of: HashMap<&str, Option<&str>> = HashMap::new();
        for (name, stats) in &c.spans {
            parent_of.insert(name.as_str(), stats.parent.as_deref());
        }
        for (name, stats) in &b.spans {
            parent_of.entry(name.as_str()).or_insert(stats.parent.as_deref());
        }

        // Build children map from the unified parent map.
        let mut children: HashMap<Option<&str>, Vec<&str>> = HashMap::new();
        for (&name, &parent) in &parent_of {
            children.entry(parent).or_default().push(name);
        }
        let bench_name = b.name.as_str();
        for kids in children.values_mut() {
            kids.sort_by(|a, b| sort_key(a, b, bench_name));
        }

        let order = dfs_from_children(&children, bench_name);

        let name_w = order
            .iter()
            .map(|(name, depth)| depth * 2 + name.len())
            .max()
            .unwrap_or(4)
            .max(4)
            + 2;
        let col_w: usize = 11;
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

        for (name, depth) in &order {
            let bs = b.spans.get(*name);
            let cs = c.spans.get(*name);

            let indented = format!("{}{}", "  ".repeat(*depth), name);
            let base_str =
                bs.map(|s| fmt_ns(s.mean_ns)).unwrap_or_else(|| "n/a".into());
            let curr_str =
                cs.map(|s| fmt_ns(s.mean_ns)).unwrap_or_else(|| "n/a".into());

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
                indented,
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

// ── helpers ──────────────────────────────────────────────────────────────────

/// Map `__bencher_root__` to the benchmark name; leave everything else as-is.
fn display_name<'a>(raw_name: &'a str, bench_name: &str) -> String {
    if raw_name == BENCH_ROOT {
        bench_name.to_owned()
    } else {
        raw_name.to_owned()
    }
}

/// Build a `children` map from the `parent` fields stored in each `SpanStats`.
fn build_children<'a>(
    spans: &'a HashMap<String, SpanStats>,
) -> HashMap<Option<&'a str>, Vec<&'a str>> {
    let bench_name: &str = spans
        .values()
        .find(|s| s.parent.is_none())
        .map(|s| s.name.as_str())
        .unwrap_or("");

    let mut children: HashMap<Option<&str>, Vec<&str>> = HashMap::new();
    for (name, stats) in spans {
        children.entry(stats.parent.as_deref()).or_default().push(name.as_str());
    }
    for (parent_key, kids) in children.iter_mut() {
        kids.sort_by(|a, b| sort_key(a, b, bench_name));
        let _ = parent_key; // suppress lint
    }
    children
}

/// Comparator: bench name (root) sorts first among siblings; others alphabetical.
fn sort_key(a: &&str, b: &&str, bench_name: &str) -> std::cmp::Ordering {
    match (a == &bench_name, b == &bench_name) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.cmp(b),
    }
}

/// DFS traversal starting from the span with no parent, returning `(name, depth)`.
fn dfs_order<'a>(
    children: &HashMap<Option<&'a str>, Vec<&'a str>>,
    bench_name: &'a str,
) -> Vec<(&'a str, usize)> {
    dfs_from_children(children, bench_name)
}

fn dfs_from_children<'a>(
    children: &HashMap<Option<&'a str>, Vec<&'a str>>,
    bench_name: &'a str,
) -> Vec<(&'a str, usize)> {
    let mut order = Vec::new();
    // Use an explicit stack; push in reverse order so front of sorted vec pops first.
    let mut stack: Vec<(&str, usize)> = Vec::new();

    if let Some(roots) = children.get(&None) {
        for &r in roots.iter().rev() {
            stack.push((r, 0));
        }
    }

    let mut visited = std::collections::HashSet::new();
    while let Some((name, depth)) = stack.pop() {
        if !visited.insert(name) {
            continue; // guard against the (impossible in practice) cycle case
        }
        order.push((name, depth));
        if let Some(kids) = children.get(&Some(name)) {
            for &kid in kids.iter().rev() {
                if !visited.contains(kid) {
                    stack.push((kid, depth + 1));
                }
            }
        }
    }

    // Emit any orphans not reachable from the None root (e.g. if the bench-name
    // span is absent because the user had no spans at all).
    if let Some(roots) = children.get(&Some(bench_name)) {
        // already handled above if bench_name was reachable
        let _ = roots;
    }
    // Catch truly unreachable spans:
    let all_names: std::collections::HashSet<&str> =
        children.values().flatten().copied().collect();
    for name in all_names {
        if !visited.contains(name) {
            order.push((name, 0));
        }
    }

    order
}

/// Format the `% of parent` column value for a span.
fn pct_of_parent(s: &SpanStats, spans: &HashMap<String, SpanStats>) -> String {
    let Some(ref parent_name) = s.parent else {
        return "—".to_string();
    };
    let Some(parent) = spans.get(parent_name) else {
        return "—".to_string();
    };
    if parent.mean_ns <= 0.0 {
        return "—".to_string();
    }
    let pct = (s.mean_ns / parent.mean_ns * 100.0).round() as u64;
    format!("{pct}%")
}
