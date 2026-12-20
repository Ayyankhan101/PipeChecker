//! Emit structured classifier inputs as JSON lines for one path per stdin line.

use std::io::{self, BufRead};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let scores = std::env::args().nth(1).as_deref() == Some("--probabilities");
    for path in io::stdin().lock().lines() {
        let bytes = std::fs::read(path?)?;
        let signals = pipechecker::why::training_signals(&String::from_utf8_lossy(&bytes));
        if scores {
            println!("{}", serde_json::to_string(&signals.probabilities())?);
        } else {
            println!("{}", serde_json::to_string(&signals)?);
        }
    }
    Ok(())
}
