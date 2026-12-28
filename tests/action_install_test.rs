//! The GitHub Action's install script (`.github/actions/pipecheck/install.sh`), run against a fake
//! release on this machine: a folder read through `file://` URLs, and for the HTTP cases a tiny server on a
//! loopback port. Nothing here reaches the internet. A fake `cargo` is always first on `PATH`, so
//! `cargo install` can never really run.
#![cfg(unix)]

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/.github/actions/pipecheck/install.sh"
);

/// What the fake release asset holds, and its SHA-256 (made with `shasum -a 256`).
const BODY: &str = "#!/bin/sh\necho pipechecker 9.9.9\n";
const BODY_SHA256: &str = "a6e333d895399ad19b5230740e6d9aacbb1c3e973461656465f84f9941e61409";

const ASSET: &str = "pipechecker-linux-x64";

const ACTION_YML: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/.github/actions/pipecheck/action.yml"
);
const CI_YML: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/.github/workflows/ci.yml");
const MACOS_YML: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/.github/workflows/macos.yml");

/// A `curl` that logs its arguments to `$CURL_LOG`, then fails (`FAKE_ALL_EXIT`), or fails only for the
/// list (`FAKE_SUMS_EXIT`), or calls the real one (`$REAL_CURL`).
const FAKE_CURL: &str = r#"#!/bin/sh
echo "$@" >> "$CURL_LOG"
case "$*" in
  *SHA256SUMS*) [ -z "${FAKE_SUMS_EXIT:-}" ] || exit "$FAKE_SUMS_EXIT" ;;
esac
[ -z "${FAKE_ALL_EXIT:-}" ] || exit "$FAKE_ALL_EXIT"
exec "$REAL_CURL" "$@"
"#;

/// A throwaway folder with a fake release tree and the files the Action's step would see.
struct Fixture {
    root: PathBuf,
}

/// What a run of the script left behind.
struct Run {
    ok: bool,
    /// stdout and stderr together
    text: String,
    /// stdout alone
    stdout: String,
}

impl Fixture {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "pipechecker-install-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("runner-temp")).unwrap();
        fs::create_dir_all(root.join("fakebin")).unwrap();
        let cargo = root.join("fakebin/cargo");
        fs::write(&cargo, "#!/bin/sh\necho \"$@\" >> \"$CARGO_LOG\"\n").unwrap();
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
        Fixture { root }
    }

    /// `<root>/releases/download/<tag>`
    fn tag_dir(&self, tag: &str) -> PathBuf {
        self.root.join("releases/download").join(tag)
    }

    /// `<root>/releases/latest/download`
    fn latest_dir(&self) -> PathBuf {
        self.root.join("releases/latest/download")
    }

    /// Where the script puts the binary.
    fn bin_dir(&self) -> PathBuf {
        self.root.join("runner-temp/pipechecker-bin")
    }

    fn github_path(&self) -> String {
        fs::read_to_string(self.root.join("github-path")).unwrap_or_default()
    }

    fn github_output(&self) -> String {
        fs::read_to_string(self.root.join("github-output")).unwrap_or_default()
    }

    /// Every `cargo` call the script made, one line each.
    fn cargo_calls(&self) -> String {
        fs::read_to_string(self.root.join("cargo-log")).unwrap_or_default()
    }

    /// Put a fake `curl` first on `PATH` (see `FAKE_CURL`).
    fn fake_curl(&self) {
        let curl = self.root.join("fakebin/curl");
        fs::write(&curl, FAKE_CURL).unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The arguments of every `curl` call the script made, one line each (needs `fake_curl`).
    fn curl_calls(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("curl-log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    /// Everything in the folder the binary is installed into (empty if it was never made).
    fn installed_files(&self) -> Vec<String> {
        match fs::read_dir(self.bin_dir()) {
            Ok(entries) => entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Run the script as the Action's step would, Linux x64 unless `env` says otherwise.
    fn run(&self, env: &[(&str, &str)]) -> Run {
        let env: Vec<(&str, &OsStr)> = env.iter().map(|(k, v)| (*k, OsStr::new(*v))).collect();
        self.run_os(&env)
    }

    /// `run` for values that are not valid UTF-8.
    fn run_os(&self, env: &[(&str, &OsStr)]) -> Run {
        let path = format!(
            "{}:{}",
            self.root.join("fakebin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut cmd = Command::new("bash");
        cmd.arg(SCRIPT)
            .env("PATH", path)
            .env("OS_NAME", "Linux")
            .env("ARCH_NAME", "X64")
            .env("RUNNER_TEMP", self.root.join("runner-temp"))
            .env("GITHUB_PATH", self.root.join("github-path"))
            .env("GITHUB_OUTPUT", self.root.join("github-output"))
            .env("CARGO_LOG", self.root.join("cargo-log"))
            .env("CURL_LOG", self.root.join("curl-log"))
            .env("REAL_CURL", find_tool("curl"))
            .env("no_proxy", "127.0.0.1")
            .env("NO_PROXY", "127.0.0.1")
            .env(
                "PIPECHECKER_RELEASE_BASE",
                format!("file://{}/releases", self.root.display()),
            )
            .env_remove("IN_VERSION")
            .env_remove("ACTION_REF");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().expect("bash did not start");
        Run {
            ok: out.status.success(),
            text: format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Put `name` with the fake body into `dir`.
fn put_asset(dir: &Path, name: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(name), BODY).unwrap();
}

/// Write `dir/SHA256SUMS` from the given lines.
fn put_sums(dir: &Path, lines: &[String]) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("SHA256SUMS"), lines.join("\n") + "\n").unwrap();
}

#[test]
fn a_matching_checksum_installs_and_says_verified() {
    let fx = Fixture::new();
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    put_sums(&dir, &[format!("{BODY_SHA256}  {ASSET}")]);

    let run = fx.run(&[("IN_VERSION", "v9.9.9")]);

    assert!(run.ok, "{}", run.text);
    assert!(
        run.text
            .contains("installed pipechecker-linux-x64 (v9.9.9, verified)"),
        "{}",
        run.text
    );
    assert!(
        fx.github_path()
            .lines()
            .any(|l| l == fx.bin_dir().to_str().unwrap()),
        "GITHUB_PATH: {}",
        fx.github_path()
    );
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=true\n");
    assert!(
        run.text.contains("pipecheck: checked with "),
        "the log names the tool that checked: {}",
        run.text
    );
    let installed = fx.bin_dir().join("pipechecker");
    assert_eq!(fs::read_to_string(&installed).unwrap(), BODY);
    assert_ne!(
        fs::metadata(&installed).unwrap().permissions().mode() & 0o111,
        0,
        "the binary must be executable"
    );
    assert_eq!(
        fx.installed_files(),
        ["pipechecker"],
        "no scratch files left"
    );
}

/// Where `name` is on the current `PATH`.
fn find_tool(name: &str) -> PathBuf {
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} is not on PATH"))
}

/// A folder with only the tools the script needs (no hash tool), to use as the whole `PATH`.
fn minimal_path(fx: &Fixture) -> PathBuf {
    let tools = fx.root.join("tools");
    fs::create_dir_all(&tools).unwrap();
    for name in ["bash", "curl", "tr", "mkdir", "rm", "mv", "chmod"] {
        std::os::unix::fs::symlink(find_tool(name), tools.join(name)).unwrap();
    }
    tools
}

/// Put an executable `name` with the given script text into `dir`.
fn put_tool(dir: &Path, name: &str, script: &str) {
    let tool = dir.join(name);
    fs::write(&tool, script).unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn shasum_is_used_when_sha256sum_is_missing() {
    let fx = Fixture::new();
    // A PATH with no sha256sum (macOS runners may not have it).
    let tools = minimal_path(&fx);
    // A stand-in that only answers to `shasum -a 256` and prints a hash the real file does not have: if
    // the install passes, this tool was the one asked.
    let sentinel = "5".repeat(64);
    put_tool(
        &tools,
        "shasum",
        &format!("#!/bin/sh\n[ \"$1 $2\" = \"-a 256\" ] || exit 1\necho \"{sentinel}  -\"\n"),
    );
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    put_sums(&dir, &[format!("{sentinel}  {ASSET}")]);

    let run = fx.run(&[("PATH", tools.to_str().unwrap()), ("IN_VERSION", "v9.9.9")]);

    assert!(run.ok, "{}", run.text);
    assert!(run.text.contains(", verified)"), "{}", run.text);
    assert!(
        run.text.contains("pipecheck: checked with shasum"),
        "{}",
        run.text
    );
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=true\n");
}

#[test]
fn sha256sum_is_preferred_when_both_tools_exist() {
    let fx = Fixture::new();
    let tools = minimal_path(&fx);
    // Two stand-ins that print different hashes; only the one in the list can pass.
    let (first, second) = ("5".repeat(64), "6".repeat(64));
    put_tool(
        &tools,
        "sha256sum",
        &format!("#!/bin/sh\necho \"{first}  -\"\n"),
    );
    put_tool(
        &tools,
        "shasum",
        &format!("#!/bin/sh\necho \"{second}  -\"\n"),
    );
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    put_sums(&dir, &[format!("{first}  {ASSET}")]);

    let run = fx.run(&[("PATH", tools.to_str().unwrap()), ("IN_VERSION", "v9.9.9")]);

    assert!(run.ok, "{}", run.text);
    assert!(
        run.text.contains("pipecheck: checked with sha256sum"),
        "{}",
        run.text
    );
}

#[test]
fn a_missing_hash_tool_stops_the_install() {
    let fx = Fixture::new();
    let tools = minimal_path(&fx);
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    put_sums(&dir, &[format!("{BODY_SHA256}  {ASSET}")]);

    let run = fx.run(&[("PATH", tools.to_str().unwrap()), ("IN_VERSION", "v9.9.9")]);

    assert!(!run.ok, "{}", run.text);
    assert!(
        run.text.contains("neither sha256sum nor shasum was found"),
        "{}",
        run.text
    );
    assert!(
        fx.installed_files().is_empty(),
        "{:?}",
        fx.installed_files()
    );
}

#[test]
fn a_binary_mode_line_with_a_star_is_accepted() {
    let fx = Fixture::new();
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    put_sums(&dir, &[format!("{BODY_SHA256} *{ASSET}")]);

    let run = fx.run(&[("IN_VERSION", "v9.9.9")]);

    assert!(run.ok, "{}", run.text);
    assert!(run.text.contains(", verified)"), "{}", run.text);
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=true\n");
}

#[test]
fn a_wrong_checksum_fails_and_leaves_no_binary() {
    let fx = Fixture::new();
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    put_sums(&dir, &[format!("{}  {ASSET}", "0".repeat(64))]);

    let run = fx.run(&[("IN_VERSION", "v9.9.9")]);

    assert!(!run.ok, "{}", run.text);
    assert!(
        run.text
            .contains("checksum mismatch for pipechecker-linux-x64"),
        "{}",
        run.text
    );
    assert!(!fx.bin_dir().join("pipechecker").exists());
    assert!(
        fx.installed_files().is_empty(),
        "{:?}",
        fx.installed_files()
    );
    assert!(
        fx.github_path().is_empty(),
        "the folder must not reach PATH"
    );
    assert!(fx.github_output().is_empty(), "{}", fx.github_output());
    assert!(
        fx.cargo_calls().is_empty(),
        "a bad checksum must never fall back to building from source: {}",
        fx.cargo_calls()
    );
}

#[test]
fn a_failed_install_does_not_leave_an_earlier_binary_behind() {
    let fx = Fixture::new();
    put_asset(&fx.tag_dir("v9.9.9"), ASSET);
    let first = fx.run(&[("IN_VERSION", "v9.9.9")]);
    assert!(first.ok, "{}", first.text);
    assert_eq!(fx.installed_files(), ["pipechecker"]);

    // A second use of the Action in the same job, on a release whose list does not match.
    let dir = fx.tag_dir("v9.9.8");
    put_asset(&dir, ASSET);
    put_sums(&dir, &[format!("{}  {ASSET}", "0".repeat(64))]);
    let second = fx.run(&[("IN_VERSION", "v9.9.8")]);

    assert!(!second.ok, "{}", second.text);
    assert!(
        fx.installed_files().is_empty(),
        "{:?}",
        fx.installed_files()
    );
}

#[test]
fn an_asset_missing_from_the_list_fails() {
    let fx = Fixture::new();
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    put_sums(&dir, &[format!("{BODY_SHA256}  pipechecker-darwin-arm64")]);

    let run = fx.run(&[("IN_VERSION", "v9.9.9")]);

    assert!(!run.ok, "{}", run.text);
    assert!(
        run.text
            .contains("pipechecker-linux-x64 is not listed in SHA256SUMS"),
        "{}",
        run.text
    );
    assert!(
        fx.installed_files().is_empty(),
        "{:?}",
        fx.installed_files()
    );
    assert!(fx.cargo_calls().is_empty(), "{}", fx.cargo_calls());
    assert!(fx.github_output().is_empty(), "{}", fx.github_output());
}

#[test]
fn a_name_that_only_starts_like_the_asset_does_not_match() {
    let fx = Fixture::new();
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    // The longer name carries the right hash and comes first; the asset itself is not listed.
    put_sums(&dir, &[format!("{BODY_SHA256}  {ASSET}-musl")]);

    let run = fx.run(&[("IN_VERSION", "v9.9.9")]);

    assert!(!run.ok, "{}", run.text);
    assert!(
        run.text.contains("is not listed in SHA256SUMS"),
        "{}",
        run.text
    );
}

#[test]
fn the_asset_is_found_among_other_lines() {
    let fx = Fixture::new();
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    put_sums(
        &dir,
        &[
            format!("{}  {ASSET}-musl", "1".repeat(64)),
            format!("{}  pipechecker-darwin-x64", "2".repeat(64)),
            format!("{BODY_SHA256}  {ASSET}"),
        ],
    );

    let run = fx.run(&[("IN_VERSION", "v9.9.9")]);

    assert!(run.ok, "{}", run.text);
    assert!(run.text.contains(", verified)"), "{}", run.text);
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=true\n");
}

#[test]
fn a_release_without_sums_installs_and_says_not_verified() {
    let fx = Fixture::new();
    put_asset(&fx.tag_dir("v9.9.9"), ASSET);

    let run = fx.run(&[("IN_VERSION", "v9.9.9")]);

    assert!(run.ok, "{}", run.text);
    assert!(
        run.text.contains("this release has no SHA256SUMS"),
        "{}",
        run.text
    );
    assert!(run.text.contains("not verified"), "{}", run.text);
    assert_eq!(
        fs::read_to_string(fx.bin_dir().join("pipechecker")).unwrap(),
        BODY
    );
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=false\n");
    assert_eq!(
        fx.installed_files(),
        ["pipechecker"],
        "no scratch files left"
    );
}

#[test]
fn the_version_input_wins_over_the_ref_and_accepts_no_v() {
    let fx = Fixture::new();
    put_asset(&fx.tag_dir("v9.9.9"), ASSET);

    let run = fx.run(&[("IN_VERSION", "9.9.9"), ("ACTION_REF", "v1.0.0")]);

    assert!(run.ok, "{}", run.text);
    assert!(run.text.contains("(v9.9.9, "), "{}", run.text);
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=false\n");
    assert!(!run.text.contains("not pinned"), "{}", run.text);
}

#[test]
fn a_tag_ref_is_used_when_no_version_is_given() {
    let fx = Fixture::new();
    put_asset(&fx.tag_dir("v9.9.9"), ASSET);

    let run = fx.run(&[("ACTION_REF", "v9.9.9")]);

    assert!(run.ok, "{}", run.text);
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=false\n");
    assert!(!run.text.contains("not pinned"), "{}", run.text);
}

#[test]
fn an_empty_version_input_counts_as_not_given() {
    let fx = Fixture::new();
    put_asset(&fx.tag_dir("v9.9.9"), ASSET);

    let run = fx.run(&[("IN_VERSION", ""), ("ACTION_REF", "v9.9.9")]);

    assert!(run.ok, "{}", run.text);
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=false\n");
}

#[test]
fn a_branch_or_commit_ref_means_latest() {
    for reference in [
        "main",
        "d915a31d3cb64096b97269d1c7dd6373c82e7d31",
        "v0.7",
        "",
    ] {
        let fx = Fixture::new();
        put_asset(&fx.latest_dir(), ASSET);

        let run = fx.run(&[("ACTION_REF", reference)]);

        assert!(run.ok, "ref '{reference}': {}", run.text);
        assert!(
            run.text.contains("not pinned to a release tag"),
            "ref '{reference}': {}",
            run.text
        );
        assert_eq!(
            fx.github_output(),
            "version=latest\nverified=false\n",
            "ref '{reference}'"
        );
        assert_eq!(
            fs::read_to_string(fx.bin_dir().join("pipechecker")).unwrap(),
            BODY
        );
    }
}

#[test]
fn the_log_says_which_ref_the_action_is_used_at_before_anything_else() {
    // a tag, a branch, a branch with a slash, a commit: the line shows the ref as given
    for (reference, release_dir) in [
        ("v9.9.9", "v9.9.9"),
        ("main", "latest"),
        ("release/v1", "latest"),
        ("d915a31d3cb64096b97269d1c7dd6373c82e7d31", "latest"),
    ] {
        let fx = Fixture::new();
        let dir = if release_dir == "latest" {
            fx.latest_dir()
        } else {
            fx.tag_dir(release_dir)
        };
        put_asset(&dir, ASSET);

        let run = fx.run(&[("ACTION_REF", reference)]);

        assert!(run.ok, "ref '{reference}': {}", run.text);
        assert_eq!(
            run.stdout.lines().next(),
            Some(format!("pipecheck: Action ref '{reference}'").as_str()),
            "ref '{reference}': {}",
            run.text
        );
        assert_eq!(
            run.text.matches("Action ref").count(),
            1,
            "ref '{reference}': {}",
            run.text
        );
    }
}

#[test]
fn the_log_says_when_the_action_ref_is_not_set() {
    for env in [&[][..], &[("ACTION_REF", "")][..]] {
        let fx = Fixture::new();
        put_asset(&fx.latest_dir(), ASSET);

        let run = fx.run(env);

        assert!(run.ok, "{}", run.text);
        assert_eq!(
            run.stdout.lines().next(),
            Some("pipecheck: Action ref not set"),
            "{}",
            run.text
        );
        assert!(!run.text.contains("Action ref '"), "{}", run.text);
    }
}

#[test]
fn a_ref_with_control_characters_cannot_start_a_workflow_command() {
    for (reference, shown) in [
        ("v1\n::error::x", "v1::error::x"),
        ("v1\r::warning::x", "v1::warning::x"),
        ("a\n::set-output name=x::y\n", "a::set-output name=x::y"),
        ("b\u{1b}[31mred\u{7}", "b[31mred"),
        ("c\td", "cd"),
    ] {
        let fx = Fixture::new();
        put_asset(&fx.latest_dir(), ASSET);

        let run = fx.run(&[("ACTION_REF", reference)]);

        assert!(run.ok, "ref {reference:?}: {}", run.text);
        assert_eq!(
            run.stdout.lines().next(),
            Some(format!("pipecheck: Action ref '{shown}'").as_str()),
            "ref {reference:?}: {}",
            run.text
        );
        for line in run.text.lines() {
            assert!(
                !line.starts_with("::"),
                "ref {reference:?}: a line that starts a workflow command: {line:?}"
            );
        }
        for line in run.stdout.lines() {
            assert!(
                line.starts_with("pipecheck: "),
                "ref {reference:?}: a line that does not start with the script's own prefix: {line:?}"
            );
        }
        assert!(
            !run.text.contains(['\r', '\u{1b}', '\u{7}']),
            "ref {reference:?}: {:?}",
            run.text
        );
    }
}

/// Printing the ref must never stop the install: BSD `tr` (macOS) exits 1 on a byte that is not valid UTF-8 in a UTF-8
/// locale. A runner without that locale takes the same path through the script, so the test needs no skip: it accepts the
/// ref line with the invalid byte filtered out, or the line for a ref that is not set, and requires the install to finish.
#[test]
fn a_ref_that_is_not_valid_utf8_does_not_stop_the_install() {
    for locale in ["en_US.UTF-8", "C.UTF-8", "C"] {
        let fx = Fixture::new();
        put_asset(&fx.latest_dir(), ASSET);

        let run = fx.run_os(&[
            ("LC_ALL", OsStr::new(locale)),
            ("ACTION_REF", OsStr::from_bytes(b"v1\xff")),
        ]);

        assert!(run.ok, "locale {locale}: {}", run.text);
        let first = run.stdout.lines().next();
        assert!(
            first == Some("pipecheck: Action ref 'v1'")
                || first == Some("pipecheck: Action ref not set"),
            "locale {locale}: {}",
            run.text
        );
        assert!(
            run.stdout
                .contains("pipecheck: installed pipechecker-linux-x64 (latest, not verified)"),
            "locale {locale}: {}",
            run.text
        );
        assert_eq!(fx.github_output(), "version=latest\nverified=false\n");
    }
}

/// In POSIX mode bash's `echo` can read `\n` in its argument as a line break (`xpg_echo`), which would put the rest of a
/// ref such as `v1\n::error::x` at the start of its own line. `POSIXLY_CORRECT` turns it on in bash 3.2 (macOS), `BASHOPTS`
/// in bash 4.1 and later; the line must be written with `printf`.
#[test]
fn a_backslash_n_in_the_ref_is_not_a_line_break_in_posix_mode() {
    let fx = Fixture::new();
    put_asset(&fx.latest_dir(), ASSET);

    let run = fx.run(&[
        ("POSIXLY_CORRECT", "1"),
        ("BASHOPTS", "xpg_echo"),
        ("ACTION_REF", "v1\\n::error::x"),
    ]);

    assert!(run.ok, "{}", run.text);
    assert_eq!(
        run.stdout.lines().next(),
        Some("pipecheck: Action ref 'v1\\n::error::x'"),
        "{}",
        run.text
    );
    for line in run.text.lines() {
        assert!(
            !line.starts_with("::"),
            "a line that starts a workflow command: {line:?}"
        );
    }
}

#[test]
fn the_ref_line_is_the_only_new_line_in_the_log() {
    // the whole stdout of a run on a branch, for a release with no list: the ref line, then the lines the script
    // printed before it learned to say the ref
    let fx = Fixture::new();
    put_asset(&fx.latest_dir(), ASSET);

    let run = fx.run(&[("ACTION_REF", "main")]);

    assert!(run.ok, "{}", run.text);
    assert_eq!(
        run.stdout,
        "pipecheck: Action ref 'main'\n\
         pipecheck: not pinned to a release tag, installing the latest release\n\
         pipecheck: this release has no SHA256SUMS (releases before 0.7.5), the download was not verified\n\
         pipecheck: installed pipechecker-linux-x64 (latest, not verified)\n"
    );
    // and a bad version still stops with its own message, after the ref line
    let fx = Fixture::new();
    let run = fx.run(&[("IN_VERSION", "banana"), ("ACTION_REF", "v9.9.9")]);
    assert!(!run.ok, "{}", run.text);
    assert_eq!(run.stdout, "pipecheck: Action ref 'v9.9.9'\n");
    assert!(
        run.text
            .ends_with("pipecheck: version must look like v0.7.5, got 'banana'\n"),
        "{}",
        run.text
    );
}

#[test]
fn latest_is_checked_against_the_latest_list() {
    let fx = Fixture::new();
    put_asset(&fx.latest_dir(), ASSET);
    put_sums(&fx.latest_dir(), &[format!("{}  {ASSET}", "0".repeat(64))]);

    let run = fx.run(&[("ACTION_REF", "main")]);

    assert!(!run.ok, "{}", run.text);
    assert!(run.text.contains("checksum mismatch"), "{}", run.text);
}

#[test]
fn a_bad_version_stops_with_a_clear_message() {
    for bad in [
        "banana",
        "v1.2",
        "1.2.3.4",
        "v1.2.3-rc1",
        " v1.2.3",
        "latest",
    ] {
        let fx = Fixture::new();
        put_asset(&fx.tag_dir("v9.9.9"), ASSET);

        let run = fx.run(&[("IN_VERSION", bad)]);

        assert!(!run.ok, "version '{bad}': {}", run.text);
        assert!(
            run.text
                .contains(&format!("version must look like v0.7.5, got '{bad}'")),
            "version '{bad}': {}",
            run.text
        );
        assert!(fx.installed_files().is_empty(), "version '{bad}'");
        assert!(fx.cargo_calls().is_empty(), "version '{bad}'");
    }
}

#[test]
fn every_platform_gets_its_own_asset_and_file_name() {
    let cases = [
        ("Linux", "X64", "pipechecker-linux-x64", "pipechecker"),
        ("Linux", "ARM64", "pipechecker-linux-arm64", "pipechecker"),
        ("macOS", "ARM64", "pipechecker-darwin-arm64", "pipechecker"),
        ("macOS", "X64", "pipechecker-darwin-x64", "pipechecker"),
        ("Windows", "X64", "pipechecker-x64.exe", "pipechecker.exe"),
        (
            "Windows",
            "ARM64",
            "pipechecker-arm64.exe",
            "pipechecker.exe",
        ),
    ];
    for (os, arch, asset, installed) in cases {
        let fx = Fixture::new();
        let dir = fx.tag_dir("v9.9.9");
        put_asset(&dir, asset);
        put_sums(&dir, &[format!("{BODY_SHA256}  {asset}")]);

        let run = fx.run(&[
            ("OS_NAME", os),
            ("ARCH_NAME", arch),
            ("IN_VERSION", "v9.9.9"),
        ]);

        assert!(run.ok, "{os}-{arch}: {}", run.text);
        assert!(
            run.text
                .contains(&format!("installed {asset} (v9.9.9, verified)")),
            "{os}-{arch}: {}",
            run.text
        );
        assert_eq!(fx.installed_files(), [installed], "{os}-{arch}");
        assert_eq!(
            fx.github_output(),
            "version=v9.9.9\nverified=true\n",
            "{os}-{arch}"
        );
    }
}

#[test]
fn no_asset_for_the_platform_falls_back_to_cargo_install_with_the_version() {
    let fx = Fixture::new();
    // The release has other assets, but none for this platform.
    put_asset(&fx.tag_dir("v9.9.9"), ASSET);

    let run = fx.run(&[
        ("OS_NAME", "FreeBSD"),
        ("ARCH_NAME", "X64"),
        ("IN_VERSION", "v9.9.9"),
    ]);

    assert!(run.ok, "{}", run.text);
    assert_eq!(
        fx.cargo_calls(),
        "install pipechecker --locked --version 9.9.9\n"
    );
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=false\n");
    assert!(
        fx.installed_files().is_empty(),
        "{:?}",
        fx.installed_files()
    );
}

#[test]
fn a_failed_download_falls_back_to_cargo_install() {
    let fx = Fixture::new();
    // The release folder has no file for this platform, so the download fails.
    fs::create_dir_all(fx.latest_dir()).unwrap();

    let run = fx.run(&[("ACTION_REF", "main")]);

    assert!(run.ok, "{}", run.text);
    assert_eq!(fx.cargo_calls(), "install pipechecker --locked\n");
    assert_eq!(fx.github_output(), "version=latest\nverified=false\n");
    assert!(
        fx.installed_files().is_empty(),
        "{:?}",
        fx.installed_files()
    );
}

// ---- SHA256SUMS that cannot be fetched -------------------------------------------------------------------
//
// "The release has no list" (it is not there: HTTP 404, or a missing file) installs with a notice. Every other
// failure stops the install: nothing is installed and nothing is built from source.

/// Assert that the install stopped because the list could not be fetched, and left nothing behind.
fn assert_stopped_for_the_list(fx: &Fixture, run: &Run, reason: &str) {
    assert!(!run.ok, "{}", run.text);
    assert!(
        run.text.contains(&format!(
            "could not download SHA256SUMS ({reason}), not installing an unverified binary"
        )),
        "{}",
        run.text
    );
    assert!(!fx.bin_dir().join("pipechecker").exists());
    assert!(
        fx.installed_files().is_empty(),
        "{:?}",
        fx.installed_files()
    );
    assert!(
        fx.github_path().is_empty(),
        "the folder must not reach PATH"
    );
    assert!(fx.github_output().is_empty(), "{}", fx.github_output());
    assert!(
        fx.cargo_calls().is_empty(),
        "must not fall back to building from source: {}",
        fx.cargo_calls()
    );
}

#[test]
fn a_sums_file_that_cannot_be_read_stops_the_install() {
    let fx = Fixture::new();
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    // Something is at the address, but it is not a list. (curl reports a directory as an empty reply. A file
    // with mode 000 is reported like a missing file, curl exit 37, so that case cannot be told apart.)
    fs::create_dir_all(dir.join("SHA256SUMS")).unwrap();

    let run = fx.run(&[("IN_VERSION", "v9.9.9")]);

    assert_stopped_for_the_list(&fx, &run, "empty reply");
}

/// What the fake server answers for `SHA256SUMS`. The release file itself is always served.
enum Sums {
    Status(u16),
    Body(&'static str),
    /// promises 500 bytes and sends 3
    Truncated,
}

/// A tiny HTTP server on an ephemeral local port (bound before the script starts, so there is no race).
struct Server {
    port: u16,
    hits: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn reply(code: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {code} Reply\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn answer(mut stream: TcpStream, sums: &Sums, hits: &Mutex<Vec<String>>) {
    // a client that connects and says nothing must not hold the test (or the server's drop) forever
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut request = Vec::new();
    let mut chunk = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&chunk[..n]),
        }
    }
    let request = String::from_utf8_lossy(&request).into_owned();
    let path = request.split_whitespace().nth(1).unwrap_or("").to_string();
    hits.lock().unwrap().push(path.clone());
    let text = if path.ends_with(&format!("/{ASSET}")) {
        reply(200, BODY)
    } else if path.ends_with("/SHA256SUMS") {
        match sums {
            Sums::Status(code) => reply(*code, "no\n"),
            Sums::Body(text) => reply(200, text),
            Sums::Truncated => {
                "HTTP/1.1 200 Reply\r\nContent-Length: 500\r\nConnection: close\r\n\r\nabc"
                    .to_string()
            }
        }
    } else {
        reply(404, "")
    };
    let _ = stream.write_all(text.as_bytes());
}

impl Server {
    fn start(sums: Sums) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (hits, stop) = (hits.clone(), stop.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        answer(stream, &sums, &hits);
                    }
                }
            })
        };
        Server {
            port,
            hits,
            stop,
            thread: Some(thread),
        }
    }

    /// The value for `PIPECHECKER_RELEASE_BASE`.
    fn base(&self) -> String {
        format!("http://127.0.0.1:{}/releases", self.port)
    }

    /// How many requests ended in `name`.
    fn requests_for(&self, name: &str) -> usize {
        let hits = self.hits.lock().unwrap();
        hits.iter().filter(|p| p.ends_with(name)).count()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // wake the accept loop so it sees the flag
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn an_http_404_for_the_sums_means_the_release_has_none() {
    let fx = Fixture::new();
    let server = Server::start(Sums::Status(404));

    let run = fx.run(&[
        ("PIPECHECKER_RELEASE_BASE", &server.base()),
        ("IN_VERSION", "v9.9.9"),
    ]);

    assert!(run.ok, "{}", run.text);
    assert!(
        run.text.contains("this release has no SHA256SUMS"),
        "{}",
        run.text
    );
    assert!(run.text.contains("not verified"), "{}", run.text);
    assert_eq!(fx.installed_files(), ["pipechecker"]);
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=false\n");
    assert_eq!(server.requests_for("SHA256SUMS"), 1, "a 404 is not retried");
}

#[test]
fn an_http_500_for_the_sums_stops_the_install_after_the_retries() {
    let fx = Fixture::new();
    let server = Server::start(Sums::Status(500));

    let run = fx.run(&[
        ("PIPECHECKER_RELEASE_BASE", &server.base()),
        ("IN_VERSION", "v9.9.9"),
    ]);

    assert_stopped_for_the_list(&fx, &run, "HTTP 500");
    assert_eq!(
        server.requests_for("SHA256SUMS"),
        3,
        "one try and two retries"
    );
}

#[test]
fn an_http_403_for_the_sums_stops_the_install() {
    let fx = Fixture::new();
    let server = Server::start(Sums::Status(403));

    let run = fx.run(&[
        ("PIPECHECKER_RELEASE_BASE", &server.base()),
        ("IN_VERSION", "v9.9.9"),
    ]);

    assert_stopped_for_the_list(&fx, &run, "HTTP 403");
    assert_eq!(server.requests_for("SHA256SUMS"), 1, "a 403 is not retried");
}

#[test]
fn an_empty_sums_reply_stops_the_install() {
    let fx = Fixture::new();
    let server = Server::start(Sums::Body(""));

    let run = fx.run(&[
        ("PIPECHECKER_RELEASE_BASE", &server.base()),
        ("IN_VERSION", "v9.9.9"),
    ]);

    assert_stopped_for_the_list(&fx, &run, "empty reply");
}

#[test]
fn a_truncated_sums_reply_stops_the_install() {
    let fx = Fixture::new();
    let server = Server::start(Sums::Truncated);

    let run = fx.run(&[
        ("PIPECHECKER_RELEASE_BASE", &server.base()),
        ("IN_VERSION", "v9.9.9"),
    ]);

    assert_stopped_for_the_list(&fx, &run, "curl exit 18");
}

#[test]
fn a_sums_list_over_http_is_checked() {
    let fx = Fixture::new();
    let listed: &'static str = Box::leak(format!("{BODY_SHA256}  {ASSET}\n").into_boxed_str());
    let server = Server::start(Sums::Body(listed));

    let run = fx.run(&[
        ("PIPECHECKER_RELEASE_BASE", &server.base()),
        ("IN_VERSION", "v9.9.9"),
    ]);

    assert!(run.ok, "{}", run.text);
    assert!(run.text.contains(", verified)"), "{}", run.text);
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=true\n");
    assert_eq!(fx.installed_files(), ["pipechecker"]);
}

// ---- how curl is called, and what the Action's files say --------------------------------------------------

#[test]
fn every_curl_call_ignores_curlrc_and_is_bounded() {
    let fx = Fixture::new();
    fx.fake_curl();
    let dir = fx.tag_dir("v9.9.9");
    put_asset(&dir, ASSET);
    put_sums(&dir, &[format!("{BODY_SHA256}  {ASSET}")]);

    let run = fx.run(&[("IN_VERSION", "v9.9.9")]);

    assert!(run.ok, "{}", run.text);
    let calls = fx.curl_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    for call in &calls {
        assert!(call.starts_with("-q "), "-q must come first: {call}");
        assert!(call.contains("--connect-timeout 15"), "{call}");
        assert!(call.contains("--retry 2"), "{call}");
    }
    assert!(calls[0].contains("--max-time 300"), "{}", calls[0]);
    assert!(calls[0].ends_with(&format!("/{ASSET}")), "{}", calls[0]);
    assert!(calls[1].contains("--max-time 60"), "{}", calls[1]);
    assert!(calls[1].ends_with("/SHA256SUMS"), "{}", calls[1]);
}

#[test]
fn a_curlrc_with_fail_does_not_change_the_release_has_no_list_path() {
    let fx = Fixture::new();
    let home = fx.root.join("home");
    fs::create_dir_all(&home).unwrap();
    // with --fail curl would turn the 404 for the list into an error
    fs::write(home.join(".curlrc"), "--fail\n").unwrap();
    let server = Server::start(Sums::Status(404));

    let run = fx.run(&[
        ("PIPECHECKER_RELEASE_BASE", &server.base()),
        ("HOME", home.to_str().unwrap()),
        ("CURL_HOME", home.to_str().unwrap()),
        ("IN_VERSION", "v9.9.9"),
    ]);

    assert!(run.ok, "{}", run.text);
    assert!(run.text.contains("not verified"), "{}", run.text);
    assert_eq!(fx.github_output(), "version=v9.9.9\nverified=false\n");
}

#[test]
fn curl_exit_37_only_means_missing_for_a_file_base() {
    let fx = Fixture::new();
    fx.fake_curl();
    let server = Server::start(Sums::Status(404));

    // Over HTTP, exit 37 is not "the release has no list": it is any other failure.
    let run = fx.run(&[
        ("PIPECHECKER_RELEASE_BASE", &server.base()),
        ("FAKE_SUMS_EXIT", "37"),
        ("IN_VERSION", "v9.9.9"),
    ]);

    assert_stopped_for_the_list(&fx, &run, "curl exit 37");
}

#[test]
fn an_empty_release_base_means_the_real_release_url() {
    for (reference, want) in [
        (
            "",
            "https://github.com/Ayyankhan101/PipeChecker/releases/latest/download/pipechecker-linux-x64",
        ),
        (
            "v9.9.9",
            "https://github.com/Ayyankhan101/PipeChecker/releases/download/v9.9.9/pipechecker-linux-x64",
        ),
    ] {
        let fx = Fixture::new();
        fx.fake_curl();

        // The fake curl fails every call, so nothing leaves this machine; the script falls back to the fake cargo.
        let run = fx.run(&[
            ("PIPECHECKER_RELEASE_BASE", ""),
            ("ACTION_REF", reference),
            ("FAKE_ALL_EXIT", "1"),
        ]);

        assert!(run.ok, "ref '{reference}': {}", run.text);
        let calls = fx.curl_calls();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(calls[0].ends_with(want), "ref '{reference}': {}", calls[0]);
    }
}

#[test]
fn action_yml_clears_the_release_base_and_passes_values_through_env() {
    let doc: serde_yaml::Value =
        serde_yaml::from_str(&fs::read_to_string(ACTION_YML).unwrap()).unwrap();
    let steps = doc["runs"]["steps"].as_sequence().unwrap();
    let install = steps
        .iter()
        .find(|step| step["id"].as_str() == Some("install"))
        .expect("the install step has id: install");

    // A job-level `env:` or GITHUB_ENV must not be able to point the download somewhere else.
    assert_eq!(
        install["env"]["PIPECHECKER_RELEASE_BASE"].as_str(),
        Some(""),
        "the install step must set PIPECHECKER_RELEASE_BASE to an empty string"
    );
    for name in ["ACTION_REF", "ACTION_PATH", "IN_VERSION"] {
        assert!(
            install["env"][name].as_str().unwrap().starts_with("${{"),
            "{name} comes from a context, through env:"
        );
    }
    let run = install["run"].as_str().unwrap();
    assert!(!run.contains("${{"), "no expression inside the script text");
    // Both results of the install are outputs of the Action.
    for output in ["version", "verified"] {
        assert_eq!(
            doc["outputs"][output]["value"].as_str(),
            Some(format!("${{{{ steps.install.outputs.{output} }}}}").as_str()),
            "output {output}"
        );
    }
}

#[test]
fn the_macos_action_job_runs_the_same_steps_as_the_ci_one() {
    let ci: serde_yaml::Value = serde_yaml::from_str(&fs::read_to_string(CI_YML).unwrap()).unwrap();
    let macos: serde_yaml::Value =
        serde_yaml::from_str(&fs::read_to_string(MACOS_YML).unwrap()).unwrap();

    // macOS runners queue, so that system is tested in macos.yml, not on every push.
    let systems: Vec<&str> = ci["jobs"]["action"]["strategy"]["matrix"]["os"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|os| os.as_str().unwrap())
        .collect();
    assert_eq!(systems, ["ubuntu-latest", "windows-latest"]);
    assert_eq!(
        macos["jobs"]["action"]["runs-on"].as_str(),
        Some("macos-15")
    );
    assert_eq!(
        macos["jobs"]["action"]["name"].as_str(),
        Some("macOS Action")
    );
    assert!(macos["jobs"]["action"]["timeout-minutes"].is_number());
    // two missing `steps:` would compare equal (null == null), so both must really be lists with steps in them
    for (file, workflow) in [(CI_YML, &ci), (MACOS_YML, &macos)] {
        assert!(
            workflow["jobs"]["action"]["steps"]
                .as_sequence()
                .is_some_and(|steps| !steps.is_empty()),
            "{file}: the `action` job has no steps"
        );
    }
    assert_eq!(
        ci["jobs"]["action"]["steps"], macos["jobs"]["action"]["steps"],
        "the two copies of the steps must stay the same"
    );
}

#[test]
fn a_silent_connection_does_not_hang_the_test_server() {
    let server = Server::start(Sums::Status(404));
    let _silent = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        drop(server);
        let _ = done.send(());
    });
    assert!(
        finished.recv_timeout(Duration::from_secs(30)).is_ok(),
        "the server did not stop while a client was connected and silent"
    );
}
