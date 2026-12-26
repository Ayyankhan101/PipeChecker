//! The learned secret score of PC006, in plain Rust with no dependencies.
//!
//! Experimental. Rattle (a research language, x86-64 Linux only) compiles this file as its Rust dialect; cargo
//! compiles the same file in `tests/rattle_experiment.rs`, which pins every score to the shipped detector
//! (`src/auditors/secret_model.rs` and `src/auditors/trees.rs`). The arithmetic follows those two files step by step
//! and in the same order, so the two builds can agree to the last bits. Keep it to simple constructs: Rattle's
//! library is incomplete.
//!
//! Not here: the exact rules of PC006, the user head, explanations.

#![allow(
    clippy::needless_range_loop,
    clippy::manual_range_contains,
    clippy::manual_is_ascii_check,
    clippy::manual_find,
    clippy::unnecessary_sort_by
)]

const V_BUCKETS: u64 = 1024;
const S_BUCKETS: u64 = 512;
const K_BUCKETS: u64 = 256;
const N_SPARSE: usize = 1792;
const N_DENSE: usize = 14;
const N_INPUTS: usize = N_SPARSE + N_DENSE;
const MAX_CHARS: usize = 128;

const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

/// One tree as flat arrays, node 0 the root. A leaf has `f < 0`; otherwise go left when `x[f] <= t`.
struct Tree {
    f: Vec<i32>,
    t: Vec<f32>,
    l: Vec<i32>,
    r: Vec<i32>,
    v: Vec<f32>,
}

/// The network (inputs -> `hidden` ReLU units -> one logit) and the forest.
pub struct Weights {
    hidden: usize,
    /// Row `i` holds the `hidden` weights of input `i`.
    w1: Vec<f32>,
    b1: Vec<f32>,
    w2: Vec<f32>,
    b2: f32,
    trees: Vec<Tree>,
}

fn read_u32(bytes: &[u8], at: &mut usize) -> Option<u32> {
    if bytes.len() < 4 || *at > bytes.len() - 4 {
        return None;
    }
    let i = *at;
    *at = i + 4;
    Some(
        (bytes[i] as u32)
            | ((bytes[i + 1] as u32) << 8)
            | ((bytes[i + 2] as u32) << 16)
            | ((bytes[i + 3] as u32) << 24),
    )
}

fn read_f32s(bytes: &[u8], at: &mut usize, count: usize) -> Option<Vec<f32>> {
    if count > (bytes.len() - *at) / 4 {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(f32::from_bits(read_u32(bytes, at)?));
    }
    Some(out)
}

fn read_i32s(bytes: &[u8], at: &mut usize, count: usize) -> Option<Vec<i32>> {
    if count > (bytes.len() - *at) / 4 {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(read_u32(bytes, at)? as i32);
    }
    Some(out)
}

/// Every index points inside the tree and every child comes after its parent, so a walk ends and never reads
/// outside the arrays. The same rule as `Tree::is_valid` in the shipped detector.
fn tree_is_valid(tree: &Tree) -> bool {
    let n = tree.f.len();
    if n == 0 {
        return false;
    }
    for i in 0..n {
        if tree.f[i] < 0 {
            continue;
        }
        if tree.f[i] as usize >= N_INPUTS {
            return false;
        }
        for child in [tree.l[i], tree.r[i]] {
            if child < 0 || child as usize <= i || child as usize >= n {
                return false;
            }
        }
    }
    true
}

fn parse_weights(bytes: &[u8]) -> Option<Weights> {
    let magic = b"PCSW0001";
    if bytes.len() < magic.len() {
        return None;
    }
    for i in 0..magic.len() {
        if bytes[i] != magic[i] {
            return None;
        }
    }
    let mut at = magic.len();
    let hidden = read_u32(bytes, &mut at)? as usize;
    let inputs = read_u32(bytes, &mut at)? as usize;
    let tree_count = read_u32(bytes, &mut at)? as usize;
    if hidden == 0 || hidden > 65536 || inputs != N_INPUTS {
        return None;
    }
    let b2 = f32::from_bits(read_u32(bytes, &mut at)?);
    let w1 = read_f32s(bytes, &mut at, N_INPUTS * hidden)?;
    let b1 = read_f32s(bytes, &mut at, hidden)?;
    let w2 = read_f32s(bytes, &mut at, hidden)?;
    let mut trees = Vec::new();
    for _ in 0..tree_count {
        let nodes = read_u32(bytes, &mut at)? as usize;
        let tree = Tree {
            f: read_i32s(bytes, &mut at, nodes)?,
            t: read_f32s(bytes, &mut at, nodes)?,
            l: read_i32s(bytes, &mut at, nodes)?,
            r: read_i32s(bytes, &mut at, nodes)?,
            v: read_f32s(bytes, &mut at, nodes)?,
        };
        if !tree_is_valid(&tree) {
            return None;
        }
        trees.push(tree);
    }
    if at != bytes.len() {
        return None;
    }
    Some(Weights {
        hidden,
        w1,
        b1,
        w2,
        b2,
        trees,
    })
}

impl Weights {
    /// Read a weight file (the layout is in the readme). Refuses a file that is cut short, has bytes left over, or
    /// holds a tree that could send a walk outside its arrays or around in a circle.
    pub fn parse(bytes: &[u8]) -> Result<Weights, &'static str> {
        match parse_weights(bytes) {
            Some(weights) => Ok(weights),
            None => Err("the weight file is damaged or is not a weight file"),
        }
    }
}

fn fnv_byte(h: u64, byte: u8) -> u64 {
    (h ^ (byte as u64)).wrapping_mul(FNV_PRIME)
}

fn fnv_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    for i in 0..bytes.len() {
        h = fnv_byte(h, bytes[i]);
    }
    h
}

/// Hash the UTF-8 bytes of one character.
fn fnv_char(h: u64, c: char) -> u64 {
    let u = c as u32;
    if u < 0x80 {
        fnv_byte(h, u as u8)
    } else if u < 0x800 {
        let h = fnv_byte(h, (0xC0 | (u >> 6)) as u8);
        fnv_byte(h, (0x80 | (u & 0x3F)) as u8)
    } else if u < 0x10000 {
        let h = fnv_byte(h, (0xE0 | (u >> 12)) as u8);
        let h = fnv_byte(h, (0x80 | ((u >> 6) & 0x3F)) as u8);
        fnv_byte(h, (0x80 | (u & 0x3F)) as u8)
    } else {
        let h = fnv_byte(h, (0xF0 | (u >> 18)) as u8);
        let h = fnv_byte(h, (0x80 | ((u >> 12) & 0x3F)) as u8);
        let h = fnv_byte(h, (0x80 | ((u >> 6) & 0x3F)) as u8);
        fnv_byte(h, (0x80 | (u & 0x3F)) as u8)
    }
}

fn is_upper(c: char) -> bool {
    c >= 'A' && c <= 'Z'
}

fn is_lower(c: char) -> bool {
    c >= 'a' && c <= 'z'
}

fn is_digit(c: char) -> bool {
    c >= '0' && c <= '9'
}

fn is_alphanumeric(c: char) -> bool {
    is_upper(c) || is_lower(c) || is_digit(c)
}

fn is_hex(c: char) -> bool {
    is_digit(c) || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')
}

fn lower_byte(byte: u8) -> u8 {
    if byte >= b'A' && byte <= b'Z' {
        byte + 32
    } else {
        byte
    }
}

/// The value with letters and digits replaced by their class: `A` upper, `a` lower, `0` digit; other ASCII stays,
/// anything else is `x`.
fn shape_of(value: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(value.len());
    for i in 0..value.len() {
        let c = value[i];
        out.push(if is_upper(c) {
            'A'
        } else if is_lower(c) {
            'a'
        } else if is_digit(c) {
            '0'
        } else if (c as u32) < 0x80 {
            c
        } else {
            'x'
        });
    }
    out
}

/// Count the hashed n-grams of `^chars$`, for n from `low` to `high`. A gram's token is `{prefix}{n}:{gram}`.
fn add_ngrams(
    chars: &[char],
    low: usize,
    high: usize,
    prefix: u8,
    offset: usize,
    buckets: u64,
    counts: &mut [f64],
) {
    let mut padded = Vec::with_capacity(chars.len() + 2);
    padded.push('^');
    for i in 0..chars.len() {
        padded.push(chars[i]);
    }
    padded.push('$');
    for n in low..high + 1 {
        if padded.len() < n {
            continue;
        }
        for start in 0..padded.len() - n + 1 {
            let mut h = fnv_byte(FNV_OFFSET, prefix);
            h = fnv_byte(h, b'0' + n as u8);
            h = fnv_byte(h, b':');
            for i in start..start + n {
                h = fnv_char(h, padded[i]);
            }
            counts[offset + (h % buckets) as usize] += 1.0;
        }
    }
}

fn key_hit(counts: &mut [f64], h: u64) {
    counts[(V_BUCKETS + S_BUCKETS) as usize + (h % K_BUCKETS) as usize] += 1.0;
}

/// The words of the key (split at anything that is not an ASCII letter or digit, and where a capital follows a
/// small letter or a digit), lowercased, each counted under the token `k:{word}`.
fn add_key_words(key: &str, counts: &mut [f64]) {
    let start = fnv_bytes(FNV_OFFSET, b"k:");
    let mut h = start;
    let mut open = false;
    let mut prev = '\0';
    for c in key.chars() {
        if !is_alphanumeric(c) {
            if open {
                key_hit(counts, h);
                open = false;
            }
        } else {
            if open && (is_lower(prev) || is_digit(prev)) && is_upper(c) {
                key_hit(counts, h);
                open = false;
            }
            if !open {
                h = start;
                open = true;
            }
            h = fnv_byte(h, lower_byte(c as u32 as u8));
        }
        prev = c;
    }
    if open {
        key_hit(counts, h);
    }
}

/// How often each hashed input piece fires: n-grams of the value, n-grams of its shape, the key's words, the whole
/// key and the kind of block.
fn sparse_counts(key: &str, chars: &[char], where_: &str) -> Vec<f64> {
    let mut counts = vec![0.0f64; N_SPARSE];
    add_ngrams(chars, 1, 3, b'v', 0, V_BUCKETS, &mut counts);
    let shape = shape_of(chars);
    add_ngrams(
        &shape,
        2,
        4,
        b's',
        V_BUCKETS as usize,
        S_BUCKETS,
        &mut counts,
    );
    add_key_words(key, &mut counts);

    let mut h = fnv_bytes(FNV_OFFSET, b"kf:");
    let key_bytes = key.as_bytes();
    for i in 0..key_bytes.len() {
        h = fnv_byte(h, lower_byte(key_bytes[i]));
    }
    key_hit(&mut counts, h);

    if where_ == "with" {
        key_hit(&mut counts, fnv_bytes(FNV_OFFSET, b"w:with"));
    } else {
        key_hit(&mut counts, fnv_bytes(FNV_OFFSET, b"w:env"));
    }
    counts
}

fn flag(on: bool) -> f32 {
    if on {
        1.0
    } else {
        0.0
    }
}

/// Where `://` starts in the value, if it is there.
fn scheme_at(value: &[char]) -> Option<usize> {
    if value.len() < 3 {
        return None;
    }
    for i in 0..value.len() - 2 {
        if value[i] == ':' && value[i + 1] == '/' && value[i + 2] == '/' {
            return Some(i);
        }
    }
    None
}

/// The 14 plain numbers: length, entropy, shares of character classes and a few yes/no questions.
fn dense_features(value: &[char]) -> [f32; N_DENSE] {
    let n = value.len();
    if n == 0 {
        return [0.0; N_DENSE];
    }
    let nf = n as f64;
    let mut up = 0usize;
    let mut lo = 0usize;
    let mut dg = 0usize;
    let mut all_hex = true;
    let mut all_b64 = true;
    let mut blank = false;
    let mut expression = false;
    for i in 0..n {
        let c = value[i];
        if is_upper(c) {
            up += 1;
        } else if is_lower(c) {
            lo += 1;
        } else if is_digit(c) {
            dg += 1;
        }
        if !is_hex(c) {
            all_hex = false;
        }
        if !(is_alphanumeric(c) || c == '+' || c == '/' || c == '=' || c == '_' || c == '-') {
            all_b64 = false;
        }
        if c == ' ' || c == '\t' || c == '\n' {
            blank = true;
        }
        if c == '$' && i + 2 < n && value[i + 1] == '{' && value[i + 2] == '{' {
            expression = true;
        }
    }
    let other = n - up - lo - dg;

    // Entropy over the characters, summed in ascending character order (as a sorted map would give them).
    let mut sorted = Vec::with_capacity(n);
    for i in 0..n {
        sorted.push(value[i]);
    }
    sorted.sort_by(|a, b| a.cmp(b));
    let mut distinct = 0usize;
    let mut sum = 0.0f64;
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j < n && sorted[j] == sorted[i] {
            j += 1;
        }
        let p = (j - i) as f64 / nf;
        sum += p * p.log2();
        distinct += 1;
        i = j;
    }
    let entropy = -sum;

    let scheme = scheme_at(value);
    let mut at_in_url = false;
    if let Some(start) = scheme {
        for i in start + 3..n {
            if value[i] == '@' {
                at_in_url = true;
            }
        }
    }

    [
        ((1.0 + nf).ln() / 5.0) as f32,
        (entropy / 6.0) as f32,
        (up as f64 / nf) as f32,
        (lo as f64 / nf) as f32,
        (dg as f64 / nf) as f32,
        (other as f64 / nf) as f32,
        flag(all_hex && n >= 16),
        flag(all_b64 && n >= 16),
        flag(expression),
        flag(scheme.is_some()),
        flag(blank),
        flag(at_in_url),
        (distinct as f64 / nf) as f32,
        flag(n >= 32),
    ]
}

/// Leaf value reached in one tree for the inputs `x`.
fn walk(tree: &Tree, x: &[f32]) -> f32 {
    let mut node = 0usize;
    while tree.f[node] >= 0 {
        let feature = tree.f[node] as usize;
        node = if x[feature] <= tree.t[node] {
            tree.l[node] as usize
        } else {
            tree.r[node] as usize
        };
    }
    tree.v[node]
}

fn sigmoid(z: f32) -> f32 {
    1.0 / (1.0 + (-z).exp())
}

/// Probability-like score in 0..1 that `value` (under `key`) is a credential: the average of the network's and the
/// forest's logits, through a sigmoid. `where_` is `"with"` for action inputs and anything else for `env:`.
pub fn score(w: &Weights, key: &str, value: &str, where_: &str) -> f32 {
    let mut chars: Vec<char> = Vec::new();
    for c in value.chars() {
        if chars.len() == MAX_CHARS {
            break;
        }
        chars.push(c);
    }
    let counts = sparse_counts(key, &chars, where_);
    let dense = dense_features(&chars);

    // The inputs as both models read them: log(1 + count) for the hashed pieces, then the dense numbers.
    let mut x: Vec<f32> = Vec::with_capacity(N_INPUTS);
    for i in 0..N_SPARSE {
        x.push(if counts[i] > 0.0 {
            counts[i].ln_1p() as f32
        } else {
            0.0
        });
    }
    for j in 0..N_DENSE {
        x.push(dense[j]);
    }

    let h = w.hidden;
    let mut hidden: Vec<f32> = Vec::with_capacity(h);
    for j in 0..h {
        hidden.push(w.b1[j]);
    }
    for i in 0..N_INPUTS {
        // A hashed piece that did not fire adds nothing; a dense number is always added, as in the shipped code.
        if i < N_SPARSE && counts[i] <= 0.0 {
            continue;
        }
        let row = i * h;
        for j in 0..h {
            hidden[j] += x[i] * w.w1[row + j];
        }
    }
    let mut z = 0.0f32;
    for j in 0..h {
        let active = if hidden[j] > 0.0 { hidden[j] } else { 0.0 };
        z += active * w.w2[j];
    }
    z += w.b2;

    let mut forest_z = 0.0f32;
    for t in 0..w.trees.len() {
        forest_z += walk(&w.trees[t], &x);
    }

    sigmoid((z + forest_z) / 2.0)
}

/// Escape a field of a case line: backslash, tab, newline and carriage return.
#[allow(dead_code)]
pub fn escape(field: &str) -> String {
    let mut out = String::new();
    for c in field.chars() {
        if c == '\\' {
            out.push_str("\\\\");
        } else if c == '\t' {
            out.push_str("\\t");
        } else if c == '\n' {
            out.push_str("\\n");
        } else if c == '\r' {
            out.push_str("\\r");
        } else {
            out.push(c);
        }
    }
    out
}

/// Split a case line `where<TAB>key<TAB>value` and undo the escapes. Returns `(where, key, value)`.
pub fn parse_case(line: &str) -> Result<(String, String, String), &'static str> {
    let mut fields: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for c in line.chars() {
        if escaped {
            if c == '\\' {
                current.push('\\');
            } else if c == 't' {
                current.push('\t');
            } else if c == 'n' {
                current.push('\n');
            } else if c == 'r' {
                current.push('\r');
            } else {
                return Err("unknown escape (only \\\\, \\t, \\n and \\r are known)");
            }
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '\t' {
            fields.push(current);
            current = String::new();
        } else {
            current.push(c);
        }
    }
    if escaped {
        return Err("the line ends inside an escape");
    }
    fields.push(current);
    if fields.len() != 3 {
        return Err("a case needs three fields: where, key, value");
    }
    let mut it = fields.into_iter();
    match (it.next(), it.next(), it.next()) {
        (Some(where_), Some(key), Some(value)) => Ok((where_, key, value)),
        _ => Err("a case needs three fields: where, key, value"),
    }
}
