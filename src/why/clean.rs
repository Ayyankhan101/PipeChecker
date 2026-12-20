//! Strips the noise CI services add to a log. `ml/why/clean.py` does the same steps in the same order, and
//! `tests/data/why_clean_golden.json` pins the two together.

use regex::Regex;

/// One entry per input line, so line numbers stay those of the file.
pub fn clean(raw: &str) -> Vec<String> {
    let re = |p: &str| Regex::new(p).expect("built-in pattern");
    let ansi = re(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)");
    // `gh run view --log-failed` prints the escape byte as the two characters `^[`.
    let caret = re(r"\^\[\[[0-9;?]*[A-Za-z]");
    let travis = re(r"travis_(?:fold|time):[^ \t]+");
    let gh = re(r"^[^\t]*\t[^\t]*\t(\x{feff}?[0-9]{4}-[0-9]{2}-[0-9]{2}T)");
    let stamp =
        re(r"^\x{feff}?(?:[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?Z ?)?");
    let group = re(r"##\[(?:end)?group\]");

    let mut lines: Vec<&str> = raw.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
        .into_iter()
        .map(|line| {
            // A progress bar redraws itself with carriage returns: the last drawing is what was on screen.
            let line = line.trim_end_matches('\r');
            let line = line.rsplit('\r').next().unwrap_or(line);
            let line = ansi.replace_all(line, "");
            let line = caret.replace_all(&line, "");
            let line: String = line
                .chars()
                .filter(|c| *c == '\t' || !c.is_control())
                .collect();
            let line = travis.replace_all(&line, "");
            let line = gh.replace(&line, "$1");
            let line = stamp.replace(&line, "");
            group.replace_all(&line, "").into_owned()
        })
        .collect()
}
