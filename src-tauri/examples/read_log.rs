//! Prints the logs someone sent with Send log:
//! `cargo run -p anymeplayr --example read_log`, then paste their log code.
//! It's read from standard input, so it stays out of the shell's history.

use anymeplayr_lib::helplog::{LogCode, fetch};

fn main() -> Result<(), String> {
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let logs = fetch(&LogCode::parse(&line).ok_or("That is not a log code.")?)?;
    if logs.is_empty() {
        println!("No logs. They are deleted after about 12 hours.");
    }
    for log in logs {
        println!("======== log ========\n{log}");
    }
    Ok(())
}
