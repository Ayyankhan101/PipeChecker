"""Feature extraction for the secret detector. The Rust port in src/auditors/secret_model.rs must match this
byte for byte: ASCII-only case folding and character classes, FNV-1a hashing of UTF-8 token text,
and the same numeric features. tests/data/secret_golden.json pins both together.

A (key, value, where) triple becomes
  * hashed character 1-3-grams of the value            (V_BUCKETS)
  * hashed 2-4-grams of the value's "shape"            (S_BUCKETS)  A=upper a=lower 0=digit, punctuation kept
  * hashed key words, the lower-cased key, and context (K_BUCKETS)
  * N_DENSE numbers (length, entropy, character-class shares, ...)
"""
import math

V_BUCKETS, S_BUCKETS, K_BUCKETS, N_DENSE = 1024, 512, 256, 14
N_SPARSE = V_BUCKETS + S_BUCKETS + K_BUCKETS
N_INPUT = N_SPARSE + N_DENSE
MAX_CHARS = 128


def fnv1a(text: str) -> int:
    h = 0xCBF29CE484222325
    for b in text.encode("utf-8"):
        h ^= b
        h = (h * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def ascii_lower(s: str) -> str:
    return "".join(chr(ord(c) + 32) if "A" <= c <= "Z" else c for c in s)


def shape_of(value: str) -> str:
    out = []
    for c in value:
        if "A" <= c <= "Z":
            out.append("A")
        elif "a" <= c <= "z":
            out.append("a")
        elif "0" <= c <= "9":
            out.append("0")
        elif ord(c) < 128:
            out.append(c)
        else:
            out.append("x")
    return "".join(out)


def key_tokens(key: str):
    """Words of a key: split on non-alphanumerics and at lower->Upper camelCase boundaries, ASCII-lowercased."""
    words, cur, prev = [], [], ""
    for c in key:
        alnum = ("a" <= c <= "z") or ("A" <= c <= "Z") or ("0" <= c <= "9")
        if not alnum:
            if cur:
                words.append("".join(cur)); cur = []
        else:
            if cur and ("a" <= prev <= "z" or "0" <= prev <= "9") and "A" <= c <= "Z":
                words.append("".join(cur)); cur = []
            cur.append(c)
        prev = c
    if cur:
        words.append("".join(cur))
    return [ascii_lower(w) for w in words]


def ngrams(text: str, lo: int, hi: int):
    padded = "^" + text + "$"
    for n in range(lo, hi + 1):
        for i in range(len(padded) - n + 1):
            yield n, padded[i:i + n]


def dense_features(value: str):
    n = len(value)
    if n == 0:
        return [0.0] * N_DENSE
    up = sum("A" <= c <= "Z" for c in value)
    lo = sum("a" <= c <= "z" for c in value)
    dg = sum("0" <= c <= "9" for c in value)
    other = n - up - lo - dg
    counts = {}
    for c in value:
        counts[c] = counts.get(c, 0) + 1
    entropy = -sum((k / n) * math.log2(k / n) for k in counts.values())
    hexchars = all(("0" <= c <= "9") or ("a" <= c <= "f") or ("A" <= c <= "F") for c in value)
    b64 = all(("a" <= c <= "z") or ("A" <= c <= "Z") or ("0" <= c <= "9") or c in "+/=_-" for c in value)
    has_scheme = "://" in value
    at_in_url = has_scheme and "@" in value.split("://", 1)[1]
    return [
        math.log(1 + n) / 5.0,
        entropy / 6.0,
        up / n, lo / n, dg / n, other / n,
        1.0 if (hexchars and n >= 16) else 0.0,
        1.0 if (b64 and n >= 16) else 0.0,
        1.0 if "${{" in value else 0.0,
        1.0 if has_scheme else 0.0,
        1.0 if any(c in " \t\n" for c in value) else 0.0,
        1.0 if at_in_url else 0.0,
        len(counts) / n,
        1.0 if n >= 32 else 0.0,
    ]


def featurize(key: str, value: str, where: str):
    """Returns (list of (index, weight) sparse entries, dense list). Indices are into the N_SPARSE vector."""
    value = value[:MAX_CHARS]
    counts = {}

    def add(idx, w=1.0):
        counts[idx] = counts.get(idx, 0.0) + w

    for n, g in ngrams(value, 1, 3):
        add(fnv1a(f"v{n}:{g}") % V_BUCKETS)
    for n, g in ngrams(shape_of(value), 2, 4):
        add(V_BUCKETS + fnv1a(f"s{n}:{g}") % S_BUCKETS)
    base = V_BUCKETS + S_BUCKETS
    for w in key_tokens(key):
        add(base + fnv1a(f"k:{w}") % K_BUCKETS)
    add(base + fnv1a(f"kf:{ascii_lower(key)}") % K_BUCKETS)
    add(base + fnv1a(f"w:{'with' if where == 'with' else 'env'}") % K_BUCKETS)
    sparse = [(i, math.log1p(c)) for i, c in sorted(counts.items())]
    return sparse, dense_features(value)
