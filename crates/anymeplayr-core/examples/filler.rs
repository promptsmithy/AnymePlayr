//! Makes `data/filler.txt` from the list's `anime.json`
//! (github.com/animecannonhunter-hash/anime-filler-list-data) and a file of
//! other names, `name|other name` a line:
//! `cargo run -p anymeplayr-core --example filler -- anime.json names.txt DATE > data/filler.txt`

use anymeplayr_core::filler::code;
use serde_json::Value;

fn ranges(episodes: &[Value], kind: &str) -> String {
    let mut numbers: Vec<u64> = episodes
        .iter()
        .filter(|e| e["type"] == kind)
        .filter_map(|e| e["number"].as_u64())
        .collect();
    numbers.sort();
    numbers.dedup();
    let mut out: Vec<(u64, u64)> = Vec::new();
    for n in numbers {
        match out.last_mut() {
            Some(r) if r.1 + 1 == n => r.1 = n,
            _ => out.push((n, n)),
        }
    }
    if out.is_empty() {
        return "-".into();
    }
    let text = |(a, b): &(u64, u64)| {
        if a == b {
            a.to_string()
        } else {
            format!("{a}-{b}")
        }
    };
    out.iter().map(text).collect::<Vec<_>>().join(",")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let read = |n: usize| std::fs::read_to_string(&args[n]).expect("file");
    let shows: Vec<Value> = serde_json::from_str(&read(0)).expect("JSON");
    println!(
        "# Filler episodes from https://skipthefiller.com ({}), CC BY 4.0",
        args[2]
    );
    println!(
        "# (https://creativecommons.org/licenses/by/4.0/). Changed: shortened, names as codes."
    );
    for show in &shows {
        let episodes = show["episodes"].as_array().expect("episodes");
        let last = episodes.iter().filter_map(|e| e["number"].as_u64()).max();
        println!(
            "{:016x} {} {} {}",
            code(show["title"].as_str().expect("title")),
            last.expect("an episode"),
            ranges(episodes, "Filler"),
            ranges(episodes, "Mixed")
        );
    }
    for line in read(1).lines() {
        let (name, other) = line.split_once('|').expect("name|other name");
        assert!(shows.iter().any(|s| s["title"] == name), "{name}");
        if code(name) != code(other) {
            println!("= {:016x} {:016x}", code(other), code(name));
        }
    }
}
