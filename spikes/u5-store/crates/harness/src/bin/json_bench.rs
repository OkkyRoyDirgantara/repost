//! Speed and memory on 50 MB. One case per process, so the peak is its own.
//! Usage: json_bench (collection|bodies|values) (ours|serde)
use harness::{generate, peak_memory};
use std::time::Instant;

fn best<T>(runs: usize, mut work: impl FnMut() -> T) -> f64 {
    (0..runs).map(|_| { let t = Instant::now(); let r = work(); let ms = t.elapsed().as_secs_f64() * 1e3; drop(r); ms }).fold(f64::MAX, f64::min)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = match args[1].as_str() {
        "collection" => generate::collection("Big", 57_200, 0),
        "bodies" => generate::collection("Big", 2_000, 25_000),
        "values" => generate::small_values(50 << 20),
        _ => panic!("unknown"),
    };
    let mb = text.len() as f64 / (1 << 20) as f64;
    let base = peak_memory();
    let (parse, first, write, drop_ms);
    if args[2] == "ours" {
        let t = Instant::now();
        let tree = json_tree::from_bytes(text.as_bytes()).expect("valid");
        first = t.elapsed().as_secs_f64() * 1e3;
        let peak = peak_memory();
        println!("  tree memory: {:.0} MB", (peak - base) as f64 / (1 << 20) as f64);
        assert!(json_tree::parse(&json_tree::to_string(&tree)).unwrap() == tree);
        write = best(5, || json_tree::to_string(&tree));
        let t = Instant::now(); drop(tree); drop_ms = t.elapsed().as_secs_f64() * 1e3;
        parse = best(5, || json_tree::from_bytes(text.as_bytes()).expect("valid"));
    } else {
        let t = Instant::now();
        let tree: serde_json::Value = serde_json::from_str(&text).expect("valid");
        first = t.elapsed().as_secs_f64() * 1e3;
        println!("  tree memory: {:.0} MB", (peak_memory() - base) as f64 / (1 << 20) as f64);
        write = best(5, || serde_json::to_string(&tree).unwrap());
        let t = Instant::now(); drop(tree); drop_ms = t.elapsed().as_secs_f64() * 1e3;
        parse = best(5, || serde_json::from_str::<serde_json::Value>(&text).expect("valid"));
    }
    println!("{} {}: {mb:.1} MB, parse first {first:.0} ms, best {parse:.0} ms ({:.0} MB/s), write {write:.0} ms, drop {drop_ms:.0} ms", args[1], args[2], mb * 1e3 / parse);
}
