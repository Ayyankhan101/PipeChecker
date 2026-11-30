#!/usr/bin/env python3
"""Build a hosted, replay-only copy of the `pipechecker gui` page.

It starts the real release binary, runs every built-in sample through the real auditors via POST /api/audit, and bakes
those recorded reports into a copy of src/gui/index.html. The hosted copy cannot check new files (a browser page cannot
run the Rust binary); it is labelled "Replay" and says so.

Outputs (gitignored, in ml/dashboard/dist/):
  pipechecker-gui.html           standalone page
  pipechecker-gui-artifact.html  title + style + body only, for publishing as an Artifact

Run from the repository root after `cargo build --release`.
"""
import json
import re
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target" / "release" / "pipechecker"
PAGE = ROOT / "src" / "gui" / "index.html"
SAMPLES = ROOT / "src" / "gui" / "samples.json"
OUT = ROOT / "ml" / "dashboard" / "dist"
PORT = 7899
PLACEHOLDER = "<script>/*SAMPLES*/</script>"


def call(path, body=None):
    req = urllib.request.Request(
        f"http://127.0.0.1:{PORT}{path}",
        data=None if body is None else json.dumps(body).encode(),
        headers={"Content-Type": "application/json"} if body is not None else {},
    )
    with urllib.request.urlopen(req, timeout=10) as r:
        return json.load(r)


def main():
    if not BIN.exists():
        sys.exit("build the binary first: cargo build --release")
    samples = json.loads(SAMPLES.read_text())
    server = subprocess.Popen(
        [str(BIN), "gui", "--no-open", "--port", str(PORT), "--dir", str(ROOT)],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        for _ in range(50):
            try:
                call("/api/health")
                break
            except OSError:
                time.sleep(0.1)
        recorded = {s["id"]: call("/api/audit", {"name": s["id"] + ".yml", "content": s["yaml"]}) for s in samples}
        proof = call("/api/proof")
    finally:
        server.terminate()

    data = "<script>window.__SAMPLES__=%s;window.__RECORDED__=%s;window.__PROOF__=%s;</script>" % (
        json.dumps(samples).replace("<", "\\u003c"),
        json.dumps(recorded).replace("<", "\\u003c"),
        json.dumps(proof).replace("<", "\\u003c"),
    )
    html = PAGE.read_text()
    assert PLACEHOLDER in html, "placeholder missing in src/gui/index.html"
    full = html.replace(PLACEHOLDER, data)
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "pipechecker-gui.html").write_text(full)

    title = re.search(r"<title>.*?</title>", full, re.S).group(0)
    style = re.search(r"<style>.*?</style>", full, re.S).group(0)
    body = re.search(r"<body>(.*)</body>", full, re.S).group(1)
    (OUT / "pipechecker-gui-artifact.html").write_text(title + "\n" + style + "\n" + body)
    print(f"recorded {len(recorded)} real runs; wrote {OUT}/pipechecker-gui*.html")


if __name__ == "__main__":
    main()
