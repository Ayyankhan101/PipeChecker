//! Print one frame of `pipechecker hack` as text: `cargo run --example hack_snapshot -- demo:risky 9000`
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let source = args.get(1).map(String::as_str).unwrap_or("demo:risky");
    let t: f64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(9000.0);
    print!("{}", pipechecker::hack::snapshot(source, t, 104, 34));
}
