# Terminal UI: `pipechecker hack`

An animated scan you can watch. It runs the real auditors and replays the result:

1. a beam sweeps the source and marks findings as it passes them,
2. the job graph builds (dependency loops are drawn in red with a `⟲`),
3. the check tiles flip one by one from `[ ]` to `[✓]`, `[!] n HIT`, or `[-] n/a`,
4. the **neural core** shows the secret detector's 64 neurons firing for each value (red votes "secret", green votes "harmless"), with the score bar and its two thresholds,
5. an event log types out each step with a timestamp.

```bash
pipechecker hack                # workflows in this folder, then built-in demos
pipechecker hack ci.yml         # one file, then the demos
```

`pipechecker --tui` still works as a hidden alias of `hack`; the old plain file browser was retired.

## Keys

| Key | Action |
|---|---|
| `space` | pause / resume |
| `←` `→` / `tab` | previous / next file |
| `r` | replay the scan |
| `s` | skip to the finished screen |
| `+` `-` | speed (0.25x to 8x) |
| `[` `]` | choose which value the neural core shows |
| `↑` `↓` | scroll the source after the scan |
| `q` / `esc` | quit |

## Requirements

A terminal of at least 100x34 with 24-bit colour (Terminal.app, iTerm2, Windows Terminal, most Linux terminals). A smaller window shows "terminal too small".

To print any frame as text (for docs or bug reports): `cargo run --example hack_snapshot -- demo:risky 9000`.
