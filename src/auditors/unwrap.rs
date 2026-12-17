//! What is inside a wrapped or encoded value, for PC006.
//!
//! A leaked secret is often not written plainly: it sits in a connection string, a URL, a JSON snippet or quotes, or
//! it is base64, hex or percent encoded. The secret check judges the value as written and, if that raises nothing,
//! each thing found inside it under the same key. This is plain decoding, not learning: it beat retraining the models
//! on an attacker's disguises (`ml/secrets/harden.py`, `ml/results/attack_defend.json`).

/// Layers of wrapping that are undone.
const MAX_DEPTH: usize = 3;
/// Longer values are judged as written only.
const MAX_LEN: usize = 4096;
/// Most inner values looked at for one value.
const MAX_FOUND: usize = 32;

/// Everything found by undoing up to [`MAX_DEPTH`] layers of `value`, outermost first, without `value` itself.
pub fn inner_values(value: &str) -> Vec<String> {
    let mut found = vec![value.to_string()];
    let mut start = 0;
    for _ in 0..MAX_DEPTH {
        let end = found.len();
        for i in start..end {
            for inner in one_layer(&found[i]) {
                if !inner.is_empty() && found.len() <= MAX_FOUND && !found.contains(&inner) {
                    found.push(inner);
                }
            }
        }
        start = end;
    }
    found.remove(0);
    found
}

/// What one layer of wrapping holds.
fn one_layer(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    if v.len() > MAX_LEN {
        return out;
    }
    if v.len() > 1 && (v.starts_with('"') || v.starts_with('\'')) && v.ends_with(&v[..1]) {
        out.push(v[1..v.len() - 1].to_string());
    }
    if let Some(rest) = ["Bearer ", "Basic ", "token=", "token "]
        .iter()
        .find_map(|p| v.strip_prefix(p))
    {
        out.push(rest.to_string());
    }
    if v.contains('%') {
        out.push(percent_decode(v));
    }
    if let Some((_, rest)) = v.split_once("://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if let Some((user, _host)) = authority.rsplit_once('@') {
            if let Some((_, password)) = user.split_once(':') {
                out.push(password.to_string());
            }
        }
        if let Some((_, query)) = rest.split_once('?') {
            let query = query.split('#').next().unwrap_or("");
            out.extend(
                query
                    .split('&')
                    .filter_map(|pair| pair.split_once('='))
                    .map(|(_, value)| percent_decode(&value.replace('+', " "))),
            );
        }
    }
    if v.starts_with('{') {
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(v) {
            out.extend(map.values().filter_map(|x| x.as_str()).map(str::to_string));
        }
    }
    if v.contains(';') {
        for (name, value) in v.split(';').filter_map(|part| part.split_once('=')) {
            let name = name.to_ascii_lowercase();
            if ["pass", "pwd", "secret", "key", "token"]
                .iter()
                .any(|w| name.contains(w))
            {
                out.push(value.to_string());
            }
        }
    }
    out.extend(
        [
            hex_decode(v),
            base64_decode(v, b'+', b'/'),
            base64_decode(v, b'-', b'_'),
        ]
        .into_iter()
        .flatten()
        .filter_map(printable),
    );
    out
}

/// Decoded bytes count only if they are readable text of 8 characters or more.
fn printable(bytes: Vec<u8>) -> Option<String> {
    (bytes.len() >= 8 && bytes.iter().all(|b| (b' '..=b'~').contains(b)))
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

fn hex_digit(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

fn percent_decode(v: &str) -> String {
    let bytes = v.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%' && i + 2 < bytes.len())
            .then(|| Some(hex_digit(bytes[i + 1])? * 16 + hex_digit(bytes[i + 2])?))
            .flatten();
        match escaped {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Lower-case hex of at least 16 digits.
fn hex_decode(v: &str) -> Option<Vec<u8>> {
    let lower = v
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if v.len() < 16 || v.len() & 1 == 1 || !lower {
        return None;
    }
    v.as_bytes()
        .chunks(2)
        .map(|p| Some(hex_digit(p[0])? * 16 + hex_digit(p[1])?))
        .collect()
}

/// Base64 with `c62` and `c63` as the last two characters of the alphabet, padded or not, at least 12 long.
fn base64_decode(v: &str, c62: u8, c63: u8) -> Option<Vec<u8>> {
    let body = v.trim_end_matches('=');
    if body.len() < 12 || v.len() - body.len() > 2 || body.len() % 4 == 1 {
        return None;
    }
    let (mut bits, mut have) = (0_u32, 0);
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    for b in body.bytes() {
        let six = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            _ if b == c62 => 62,
            _ if b == c63 => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(six);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "Xk93jD02mZq81LpW7vRt5Qa";
    const BASE64: &str = "WGs5M2pEMDJtWnE4MUxwVzd2UnQ1UWE=";

    fn finds(value: &str) -> bool {
        inner_values(value).iter().any(|v| v == TOKEN)
    }

    #[test]
    fn every_disguise_is_undone() {
        let hex: String = TOKEN.bytes().map(|b| format!("{b:02x}")).collect();
        let percent: String = TOKEN.bytes().map(|b| format!("%{b:02X}")).collect();
        for wrapped in [
            BASE64.to_string(),
            BASE64.trim_end_matches('=').to_string(),
            hex,
            percent,
            format!("\"{TOKEN}\""),
            format!("'{TOKEN}'"),
            format!("Bearer {TOKEN}"),
            format!("token={TOKEN}"),
            format!("https://api.example.com/v1/items?access_token={TOKEN}"),
            format!("https://deploy:{TOKEN}@git.example.com/app.git"),
            format!("Server=db.example.com;User=app;Password={TOKEN};"),
            format!("{{\"token\": \"{TOKEN}\"}}"),
        ] {
            assert!(finds(&wrapped), "{wrapped}");
        }
    }

    #[test]
    fn three_layers_are_undone_and_no_more() {
        assert!(finds(&format!("{{\"token\": \"Bearer {BASE64}\"}}")));
        assert!(!finds(&format!(
            "\"{{\\\"token\\\": \\\"Bearer {BASE64}\\\"}}\""
        )));
    }

    #[test]
    fn plain_and_odd_values_hold_nothing_and_do_not_panic() {
        for value in [
            "",
            "\"",
            "'",
            "%",
            "%zz",
            "production",
            "://",
            "{",
            ";=",
            "né€né€né€né€",
            "a@b://c",
            "0123456789abcdef",
            "====",
        ] {
            assert!(!finds(value), "{value}");
        }
        assert!(inner_values("production").is_empty());
        assert!(inner_values(&"a;key=".repeat(2000)).len() <= 33);
    }
}
