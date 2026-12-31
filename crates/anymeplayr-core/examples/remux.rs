//! `cargo run --release --example remux -- in.ts out.mp4`
fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        eprintln!("usage: remux in.ts out.mp4");
        return;
    };
    let started = std::time::Instant::now();
    let input = std::fs::File::open(from).expect("input");
    let output = std::fs::File::create(to).expect("output");
    let info = anymeplayr_core::remux::ts_to_mp4(input, output);
    println!("{info:?} in {:?}", started.elapsed());
}
