"""An attacker that evolves ways to write a secret so the detector stays quiet, and a plain rule to compare against.

Imported by harden.py. A disguise ("genome") is a chain of up to three moves that keep the secret usable, the kind an
accidental leak takes: an encoding, quotes, a prefix, or a wrapper such as a URL or a connection string. The key name
is always credential-like and is never attacked. Fitness is the share of secrets for which the whole policy, exact
skip rules included, raises nothing.
"""
import base64
import json
import random
import re
import urllib.parse

MOVES = {
    "base64": lambda v: base64.b64encode(v.encode()).decode(),
    "base64url": lambda v: base64.urlsafe_b64encode(v.encode()).decode().rstrip("="),
    "hex": lambda v: v.encode().hex(),
    "percent": lambda v: urllib.parse.quote(v, safe=""),
    "double_quotes": lambda v: f'"{v}"',
    "single_quotes": lambda v: f"'{v}'",
    "bearer": lambda v: f"Bearer {v}",
    "token_equals": lambda v: f"token={v}",
    "url_query": lambda v: f"https://api.example.com/v1/items?access_token={v}",
    "url_password": lambda v: f"https://deploy:{v}@git.example.com/app.git",
    "connection_string": lambda v: f"Server=db.example.com;User=app;Password={v};",
    "json": lambda v: json.dumps({"token": v}),
}
MAX_MOVES = 3
KEYS = ["API_KEY", "TOKEN", "SECRET", "PASSWORD", "ACCESS_KEY", "AUTH_TOKEN", "CLIENT_SECRET"]


def disguise(value, genome):
    for move in genome:
        value = MOVES[move](value)
    return value


def record(row, i, genome):
    return dict(key=KEYS[i % len(KEYS)], value=disguise(row["value"], genome), where="env-step")


def miss_rates(detector, secrets, genomes):
    """For each genome: the share of `secrets` it gets past `detector(records) -> [flagged]`."""
    flagged = iter(detector([record(r, i, g) for g in genomes for i, r in enumerate(secrets)]))
    return [sum(not next(flagged) for _ in secrets) / len(secrets) for _ in genomes]


def random_genome(rng):
    return tuple(rng.choice(list(MOVES)) for _ in range(rng.randint(1, MAX_MOVES)))


def mutate(genome, rng):
    moves = list(genome)
    op = rng.choice(["add", "drop", "swap"])
    if op == "add" and len(moves) < MAX_MOVES:
        moves.insert(rng.randrange(len(moves) + 1), rng.choice(list(MOVES)))
    elif op == "drop" and len(moves) > 1:
        moves.pop(rng.randrange(len(moves)))
    else:
        moves[rng.randrange(len(moves))] = rng.choice(list(MOVES))
    return tuple(moves)


def evolve(detector, secrets, seed, population=30, generations=10):
    """Tournament selection, one-point crossover and mutation. Returns {genome: miss rate} for all it tried."""
    rng = random.Random(seed)
    seen = {}
    pool = [random_genome(rng) for _ in range(population)]
    for _ in range(generations):
        new = [g for g in dict.fromkeys(pool) if g not in seen]
        seen.update(zip(new, miss_rates(detector, secrets, new)))
        pick = lambda: max(rng.sample(pool, 3), key=seen.get)
        best = sorted(set(pool), key=lambda g: (-seen[g], g))[:4]
        children = []
        while len(children) < population - len(best):
            a, b = pick(), pick()
            child = (a[:rng.randrange(len(a) + 1)] + b[rng.randrange(len(b) + 1):])[:MAX_MOVES] or a
            children.append(mutate(child, rng) if rng.random() < 0.6 else child)
        pool = best + children
    return seen


def random_search(detector, secrets, seed, budget):
    """The control for `evolve`: the same number of distinct genomes, drawn at random."""
    rng = random.Random(seed + 10_000)
    genomes = []
    while len(genomes) < budget:
        g = random_genome(rng)
        if g not in genomes:
            genomes.append(g)
    return dict(zip(genomes, miss_rates(detector, secrets, genomes)))


def worst(tried, n=20):
    """The n disguises that slip past most often."""
    return sorted(tried, key=lambda g: (-tried[g], g))[:n]


# The plain rule: undo the disguise and look at what is inside.

PREFIX = re.compile(r"^(?:Bearer |Basic |token=|token )")


def decoded(text):
    for pattern, decode in ((r"(?:[0-9a-f]{2}){8,}", bytes.fromhex),
                            (r"[A-Za-z0-9+/]{12,}={0,2}", lambda t: base64.b64decode(t + "=" * (-len(t) % 4))),
                            (r"[A-Za-z0-9_-]{12,}={0,2}", lambda t: base64.urlsafe_b64decode(t + "=" * (-len(t) % 4)))):
        if re.fullmatch(pattern, text):
            try:
                out = decode(text).decode("ascii")
            except (ValueError, UnicodeDecodeError):
                continue
            if len(out) >= 8 and out.isprintable():
                yield out


def inside(value):
    """What one layer of wrapping holds."""
    if len(value) > 1 and value[0] == value[-1] and value[0] in "\"'":
        yield value[1:-1]
    if PREFIX.match(value):
        yield PREFIX.sub("", value)
    if "%" in value:
        yield urllib.parse.unquote(value)
    if "://" in value:
        try:
            url = urllib.parse.urlsplit(value)
            if url.password:
                yield url.password
            yield from (v for _, v in urllib.parse.parse_qsl(url.query))
        except ValueError:
            pass
    if value.startswith("{"):
        try:
            yield from (v for v in json.loads(value).values() if isinstance(v, str))
        except (ValueError, AttributeError):
            pass
    if ";" in value:
        for part in value.split(";"):
            name, eq, v = part.partition("=")
            if eq and re.search("(?i)pass|pwd|secret|key|token", name):
                yield v
    yield from decoded(value)


def unwrapped(value, depth=MAX_MOVES):
    """The value and everything found by undoing up to `depth` layers."""
    found, layer = [value], [value]
    for _ in range(depth):
        layer = [x for v in layer for x in inside(v) if x and x not in found]
        found.extend(layer)
    return list(dict.fromkeys(found))


def with_unwrap(detector):
    """A detector that also flags a record when anything inside its value is flagged under the same key."""
    def detect(records):
        jobs = [unwrapped(r["value"]) for r in records]
        flagged = iter(detector([dict(r, value=v) for r, job in zip(records, jobs) for v in job]))
        return [any([next(flagged) for _ in job]) for job in jobs]
    return detect
