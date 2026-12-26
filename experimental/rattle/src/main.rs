//! `secret-score WEIGHTS < cases.tsv`: prints the learned secret score of PC006 for each case, one per line.
//!
//! Experimental (see the readme). A case line is `where<TAB>key<TAB>value`, with `\\`, `\t`, `\n` and `\r` escaped.
//! Exit code 2 on a weight file that cannot be read or is damaged, and on a bad case line.

mod score;

use std::io::Read;

fn fail(message: &str) -> ! {
    eprintln!("secret-score: {}", message);
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 2 {
        fail("usage: secret-score WEIGHTS < cases.tsv");
    }
    let bytes = match std::fs::read(args[1].as_str()) {
        Ok(bytes) => bytes,
        Err(_) => fail("cannot read the weight file"),
    };
    let weights = match score::Weights::parse(&bytes) {
        Ok(weights) => weights,
        Err(message) => fail(message),
    };
    let mut text = String::new();
    if std::io::stdin().read_to_string(&mut text).is_err() {
        fail("cannot read the cases from standard input (they must be UTF-8)");
    }
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        match score::parse_case(line) {
            Ok((where_, key, value)) => {
                println!("{:.6}", score::score(&weights, &key, &value, &where_));
            }
            Err(message) => {
                eprintln!("secret-score: line {}: {}", index + 1, message);
                std::process::exit(2);
            }
        }
    }
}
