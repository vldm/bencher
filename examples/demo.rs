use bencher::{Bench, BenchReport};
use fastrace::Span;

fn parse(data: &[u8]) -> Vec<u32> {
    let _s = Span::enter_with_local_parent("parse");
    data.chunks(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap_or([0; 4])))
        .collect()
}

fn subprocess(items: &[u32]) -> u64 {
    let _s = Span::enter_with_local_parent("subprocess");
    items.iter().map(|&x| x as u64 * 31).sum()
}

fn process(items: Vec<u32>) -> u64 {
    // Call set_local_parent() so that child spans (subprocess) are recorded
    // as children of this span, not siblings. Equivalent to #[fastrace::trace].
    let span = Span::enter_with_local_parent("process");
    let _guard = span.set_local_parent();
    subprocess(&items)
}

fn serialize(result: u64) -> Vec<u8> {
    let _s = Span::enter_with_local_parent("serialize");
    result.to_le_bytes().to_vec()
}

fn pipeline(data: &[u8]) -> Vec<u8> {
    serialize(process(parse(data)))
}

fn main() {
    let data: Vec<u8> = (0..1024u16).flat_map(|x| x.to_le_bytes()).collect();

    // Run baseline
    let baseline = Bench::new("pipeline")
        .iterations(500)
        .warmup(50)
        .run(|| pipeline(&data));

    baseline.print();
    baseline.save("/tmp/bencher-baseline.json").unwrap();

    // Simulate a second run and compare
    let current = Bench::new("pipeline")
        .iterations(500)
        .warmup(50)
        .run(|| pipeline(&data));

    current.compare(&baseline).print();

    // Also show how to load and compare from disk
    let loaded = BenchReport::load("/tmp/bencher-baseline.json").unwrap();
    current.compare(&loaded).print();
}
