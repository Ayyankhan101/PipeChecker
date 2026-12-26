//! Pins the experimental scorer (`experimental/rattle/src/score.rs`) to the shipped secret detector.
//!
//! That file is plain Rust with no dependencies, so that Rattle can compile it as its Rust dialect on Linux. Here
//! cargo compiles the same file and compares it with `pipechecker::auditors::secret_model::score` on the golden cases
//! and on generated ones. With `RATTLE_FIXTURE_DIR` set, the last test also writes the weight file, the cases and
//! the shipped detector's scores, which `experimental/rattle/check.sh` compares the Rattle program against.

#[path = "../experimental/rattle/src/score.rs"]
mod score;

use pipechecker::auditors::secret_model;
use serde::Deserialize;

#[derive(Deserialize)]
struct Model {
    hidden: usize,
    w1: Vec<f32>,
    b1: Vec<f32>,
    w2: Vec<f32>,
    b2: f32,
}

#[derive(Deserialize)]
struct Tree {
    f: Vec<i32>,
    t: Vec<f32>,
    l: Vec<i32>,
    r: Vec<i32>,
    v: Vec<f32>,
}

#[derive(Deserialize)]
struct Forest {
    n_features: usize,
    trees: Vec<Tree>,
}

#[derive(Deserialize)]
struct Golden {
    key: String,
    value: String,
    #[serde(rename = "where")]
    where_: String,
    score: f32,
}

fn forest() -> Forest {
    serde_json::from_str(include_str!("../src/ml/secret_trees.json")).unwrap()
}

/// The weight file as `score::Weights::parse` reads it (the layout is in the experiment's readme).
fn weight_bytes_of(forest: &Forest) -> Vec<u8> {
    let m: Model = serde_json::from_str(include_str!("../src/ml/secret_model.json")).unwrap();
    let mut out = b"PCSW0001".to_vec();
    let u = |out: &mut Vec<u8>, n: usize| out.extend((n as u32).to_le_bytes());
    let fs = |out: &mut Vec<u8>, xs: &[f32]| xs.iter().for_each(|x| out.extend(x.to_le_bytes()));
    let is = |out: &mut Vec<u8>, xs: &[i32]| xs.iter().for_each(|x| out.extend(x.to_le_bytes()));
    u(&mut out, m.hidden);
    u(&mut out, forest.n_features);
    u(&mut out, forest.trees.len());
    fs(&mut out, &[m.b2]);
    fs(&mut out, &m.w1);
    fs(&mut out, &m.b1);
    fs(&mut out, &m.w2);
    for t in &forest.trees {
        u(&mut out, t.f.len());
        is(&mut out, &t.f);
        fs(&mut out, &t.t);
        is(&mut out, &t.l);
        is(&mut out, &t.r);
        fs(&mut out, &t.v);
    }
    out
}

fn weight_bytes() -> Vec<u8> {
    weight_bytes_of(&forest())
}

fn weights() -> score::Weights {
    score::Weights::parse(&weight_bytes()).expect("the exported weight file parses")
}

fn golden() -> Vec<Golden> {
    serde_json::from_str(include_str!("data/secret_golden.json")).unwrap()
}

/// A small fixed-seed generator, so the cases are the same on every machine.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn text(&mut self, alphabet: &str, len: usize) -> String {
        let chars: Vec<char> = alphabet.chars().collect();
        (0..len).map(|_| chars[self.below(chars.len())]).collect()
    }
}

const HEX: &str = "0123456789abcdef";
const B64: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const WORDS: &str = "abcdefghijklmnopqrstuvwxyz";
const MIXED: &str = "aZ09 _-./:@=${}\\\té漢🙂";

/// `(where, key, value)`: the 35 golden cases, then 600 generated ones. None comes from `ml/data/`.
fn cases() -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = golden()
        .into_iter()
        .map(|g| (g.where_, g.key, g.value))
        .collect();
    let wheres = ["env-job", "env-step", "env-workflow", "with"];
    let keys = [
        "API_TOKEN",
        "DB_PASSWORD",
        "clientSecret",
        "node-version",
        "S3Bucket2Name",
        "COMMIT_SHA",
        "path",
        "X",
        "",
        "__dunder__",
        "auth0ClientID",
        "clé_privée",
    ];
    let mut g = Lcg(20261226);
    for i in 0..600 {
        let len = g.below(60);
        let value = match i % 12 {
            0 => g.text(HEX, 32 + len),
            1 => g.text(B64, 16 + len),
            2 => format!("{} {}", g.text(WORDS, 3 + len % 8), g.text(WORDS, 4)),
            3 => format!(
                "https://{}.example.com/{}",
                g.text(WORDS, 6),
                g.text(HEX, 8)
            ),
            4 => format!(
                "postgres://{}:{}@db.internal:5432/{}",
                g.text(WORDS, 5),
                g.text(B64, 12),
                g.text(WORDS, 4)
            ),
            5 => format!("${{{{ secrets.{} }}}}", g.text(WORDS, 8).to_uppercase()),
            6 => format!(
                "{}-{}-{}-{}-{}",
                g.text(HEX, 8),
                g.text(HEX, 4),
                g.text(HEX, 4),
                g.text(HEX, 4),
                g.text(HEX, 12)
            ),
            7 => String::new(),
            8 => g.text(B64, 300),
            9 => g.text(MIXED, 1 + len * 2),
            10 => format!("ghp_{}", g.text(B64, 36)),
            _ => g.text("0123456789.", 1 + len % 12),
        };
        let key = keys[g.below(keys.len())].to_string();
        let where_ = wheres[g.below(wheres.len())].to_string();
        out.push((where_, key, value));
    }
    out
}

#[test]
fn scores_equal_the_shipped_detector() {
    let w = weights();
    let all = cases();
    assert!(all.len() >= 635);
    for (where_, key, value) in &all {
        let got = score::score(&w, key, value, where_);
        let want = secret_model::score(key, value, where_);
        assert!(
            (got - want).abs() < 1e-6,
            "key {key:?}, value of {} characters, where {where_:?}: experiment {got} vs shipped {want}",
            value.chars().count()
        );
    }
}

#[test]
fn scores_match_the_python_export() {
    let w = weights();
    let golden = golden();
    assert!(golden.len() >= 30);
    for g in &golden {
        let got = score::score(&w, &g.key, &g.value, &g.where_);
        assert!(
            (got - g.score).abs() < 2e-3,
            "key {:?}: experiment {} vs python {}",
            g.key,
            got,
            g.score
        );
    }
}

#[test]
fn long_and_empty_inputs_score() {
    let w = weights();
    let long = "aB3$".repeat(1250);
    for (key, value) in [
        ("API_TOKEN", ""),
        ("", "0123456789abcdef0123456789abcdef"),
        ("", ""),
        ("API_TOKEN", long.as_str()),
        ("mot_de_passe", "pässwörd-漢字-🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂"),
    ] {
        let got = score::score(&w, key, value, "env-job");
        assert!(got.is_finite() && (0.0..=1.0).contains(&got));
        assert!((got - secret_model::score(key, value, "env-job")).abs() < 1e-6);
    }
    // Only the first 128 characters count.
    let head: String = long.chars().take(128).collect();
    assert_eq!(
        score::score(&w, "API_TOKEN", &long, "with"),
        score::score(&w, "API_TOKEN", &head, "with")
    );
}

fn first_split(tree: &Tree) -> usize {
    tree.f.iter().position(|&f| f >= 0).unwrap()
}

#[test]
fn a_damaged_weight_file_is_refused() {
    let good = weight_bytes();
    assert!(score::Weights::parse(&good).is_ok());

    assert!(score::Weights::parse(&good[..good.len() - 1]).is_err());
    assert!(score::Weights::parse(&good[..8]).is_err());
    assert!(score::Weights::parse(&[]).is_err());

    let mut long = good.clone();
    long.push(0);
    assert!(score::Weights::parse(&long).is_err());

    let mut magic = good.clone();
    magic[0] = b'X';
    assert!(score::Weights::parse(&magic).is_err());

    // A child that points back at the root would make the walk endless.
    let mut cycle = forest();
    let at = first_split(&cycle.trees[0]);
    cycle.trees[0].r[at] = 0;
    assert!(score::Weights::parse(&weight_bytes_of(&cycle)).is_err());

    let mut outside = forest();
    let at = first_split(&outside.trees[3]);
    outside.trees[3].l[at] = 10_000;
    assert!(score::Weights::parse(&weight_bytes_of(&outside)).is_err());

    let mut feature = forest();
    let at = first_split(&feature.trees[1]);
    feature.trees[1].f[at] = 1806;
    assert!(score::Weights::parse(&weight_bytes_of(&feature)).is_err());

    let mut inputs = forest();
    inputs.n_features = 1805;
    assert!(score::Weights::parse(&weight_bytes_of(&inputs)).is_err());
}

#[test]
fn a_case_line_round_trips() {
    for (where_, key, value) in [
        ("with", "token", "plain"),
        ("env-job", "KEY", "tab\there, newline\nhere, return\rhere"),
        ("env-step", "back\\slash", "C:\\temp\\new"),
        ("env-workflow", "clé", "漢字 🙂"),
        ("", "", ""),
    ] {
        let line = [
            score::escape(where_),
            score::escape(key),
            score::escape(value),
        ]
        .join("\t");
        assert!(!line.contains('\n') && !line.contains('\r'));
        assert_eq!(line.matches('\t').count(), 2);
        assert_eq!(
            score::parse_case(&line),
            Ok((where_.to_string(), key.to_string(), value.to_string()))
        );
    }
    assert!(score::parse_case("with\tkey").is_err());
    assert!(score::parse_case("with\tkey\tvalue\textra").is_err());
    assert!(score::parse_case("with\tkey\tbad \\q escape").is_err());
    assert!(score::parse_case("with\tkey\tends with a backslash\\").is_err());
}

/// Not a check: with `RATTLE_FIXTURE_DIR` set, writes what the Rattle program is compared against.
#[test]
fn writes_the_fixture_when_asked() {
    let Ok(dir) = std::env::var("RATTLE_FIXTURE_DIR") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("weights.bin"), weight_bytes()).unwrap();
    let mut lines = String::new();
    let mut expected = String::new();
    for (where_, key, value) in cases() {
        lines.push_str(&format!(
            "{}\t{}\t{}\n",
            score::escape(&where_),
            score::escape(&key),
            score::escape(&value)
        ));
        expected.push_str(&format!(
            "{:.9}\n",
            secret_model::score(&key, &value, &where_)
        ));
    }
    std::fs::write(dir.join("cases.tsv"), lines).unwrap();
    std::fs::write(dir.join("expected.txt"), expected).unwrap();
}
