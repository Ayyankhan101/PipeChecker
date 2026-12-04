//! `tests/data/site_golden.json` pins the live page's JavaScript scorer (`site/model.js`) to the Rust scorer.
//! If this fails, the weights or the features changed: regenerate the file with
//! `cargo run --example dump_site_golden > tests/data/site_golden.json`, and the JS test will then check the port
//! against the new numbers.

use pipechecker::auditors::secret_model;

#[test]
fn site_golden_matches_the_rust_scorer() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("data/site_golden.json")).expect("valid JSON");
    assert!(cases.len() >= 10, "golden file is missing cases");
    for c in &cases {
        let key = c["key"].as_str().unwrap();
        let value = c["value"].as_str().unwrap();
        let place = c["where"].as_str().unwrap();
        let want = c["score"].as_f64().unwrap() as f32;
        let got = secret_model::score(key, value, place);
        assert!(
            (got - want).abs() < 1e-5,
            "{key:?} {value:?}: Rust says {got}, golden says {want}; regenerate tests/data/site_golden.json"
        );
    }
}
