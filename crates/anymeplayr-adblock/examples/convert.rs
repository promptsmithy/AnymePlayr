//! Convert filter list files and write the rule lists next to each other:
//! `cargo run --release -p anymeplayr-adblock --example convert -- OUT_DIR LIST...`
use std::{fs, path::Path, time::Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("output folder");
    let lists: Vec<String> = args.map(|p| fs::read_to_string(p).unwrap()).collect();
    let t = Instant::now();
    let parts = anymeplayr_adblock::content_rules(&lists, &[], anymeplayr_adblock::MAX_RULES);
    println!("{} rule lists in {:?}", parts.len(), t.elapsed());
    for (i, json) in parts.iter().enumerate() {
        fs::write(Path::new(&out).join(format!("rules{i}.json")), json).unwrap();
    }
}
