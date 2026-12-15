# Terminal UIs: `pipechecker tui` and `pipechecker hack`

## `pipechecker tui`: browse and act on findings

Three panes: the workflow files, the findings of the selected file (errors first), and the source around the selected finding with the finding's explanation. It runs the same audit as `pipechecker FILE`, including your `.pipechecker.yml` rule levels and the comments in the file, so it shows the same findings as the command line.

```bash
pipechecker tui                    # workflows in this folder
pipechecker tui .github/workflows  # a folder
pipechecker tui ci.yml             # one file
pipechecker tui --baseline .pipechecker-baseline.json
```

It needs an interactive terminal (at least 30x8; three columns from 100 wide). Without one it prints an error and exits with status 2.

### Keys

Press `?` in the browser for this list.

| Key | Action |
|---|---|
| `↑` `↓` `j` `k` | move; `PageUp` `PageDown` `g` `G` jump |
| `enter` `l` `→` / `h` `←` / `tab` | findings pane / files pane / switch |
| `1` `2` `3` `0` | only errors / warnings / info / all |
| `/` | search the findings (`enter` keeps the search, `esc` clears it) |
| `f` | preview a fix of the file |
| `s` | preview the comment that silences the selected finding |
| `b` | preview recording the selected finding in the baseline file |
| `v` | on a hardcoded-secret finding (PC006): give your verdict |
| `e` | open the file at the finding in `$VISUAL` or `$EDITOR` |
| `r` | scan again |
| `?` | the key list |
| `q` `esc` | quit (in a preview: cancel) |

### What can change something on disk

Nothing is written when you press `f`, `s`, `b` or `v`. Each opens a preview of what would happen. Only `y` goes ahead (for `v`, `y` or `h`), and `n`, `esc` or `q` cancel. `enter` never writes.

- **`f` fix.** Shows the lines `pipechecker --fix` would change as a diff (pins known actions to a version, replaces `:latest` images) and what it leaves alone, such as an action it does not know. `y` writes exactly what `pipechecker --fix` writes.
- **`s` suppress.** Adds `# pipechecker: ignore PCnnn` on a new line above the finding's job, which silences that rule for every finding in the job. A finding that belongs to no job gets `# pipechecker: ignore-file PCnnn` as the first line, which silences the rule for the whole file. The preview says which. See the README section on ignoring findings.
- **`f` and `s` backups.** Before writing, the old file is copied to `.pipechecker-backups/` (under the folder you started in, or next to the file if it is elsewhere). If the file changed after the preview, or the backup cannot be made, nothing is written.
- **`b` baseline.** Adds the finding to the baseline file (`.pipechecker-baseline.json` unless you passed `--baseline`), creating it if needed and keeping what is already in it. The workflow file is not touched. The browser then hides what the baseline records and shows `[baseline hides N]` in the header. The plain command line only hides baselined findings when you pass `--baseline FILE`, so without that flag it still reports them.
- **`v` verdict.** Shows the first characters of the value, its name and the detector's score, and asks whether it is a real secret (`y`) or harmless (`h`). The verdict is saved to `~/.pipechecker/feedback.jsonl` (private to you) as the model's input features, never as the value, and `pipechecker train-feedback` can use it. If two flagged values in one job share a name, the browser cannot tell them apart and points you to the dashboard (`pipechecker gui`).

### Editors

`e` uses `$VISUAL`, else `$EDITOR` (flags are allowed, for example `code -w`). It opens the file at the finding's line with `+LINE FILE` (vi, vim, nvim, nano, emacs and most others), `--goto FILE:LINE` (VS Code and its forks) or `FILE:LINE` (Sublime Text, Zed, Helix). The browser steps aside while the editor runs and rescans when it exits. On Windows only programs `Command` can start directly work (a `.cmd` shim such as `code.cmd` needs its full name), and `+LINE` is not understood by Notepad.

### Auto-reload

The browser checks the listed files once a second and rescans when one changed, keeping the cursor on the same finding. New files, and edits to `.pipechecker.yml` or the baseline, need `r`.

---

## `pipechecker hack`: watch a scan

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

### Keys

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

### Requirements

A terminal of at least 100x34 with 24-bit colour (Terminal.app, iTerm2, Windows Terminal, most Linux terminals). A smaller window shows "terminal too small".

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
