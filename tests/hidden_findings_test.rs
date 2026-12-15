//! `audit_file_with_suppressed` must give the command line's findings unchanged, plus exactly what the file's own
//! `# pipechecker: ignore` comments silenced.

use pipechecker::{audit_file, audit_file_with_suppressed, AuditOptions};

fn key(i: &pipechecker::Issue) -> (Option<&'static str>, Option<String>, String) {
    (
        i.rule_code,
        i.location.as_ref().and_then(|l| l.job.clone()),
        i.message.clone(),
    )
}

fn options() -> AuditOptions {
    AuditOptions {
        check_docker_images: true,
        strict_mode: false,
        rules: None,
    }
}

#[test]
fn the_active_findings_are_the_command_lines_and_the_silenced_ones_are_what_the_comments_hide() {
    let dir = std::env::temp_dir().join(format!("pc_hidden_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plain = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v3\n      - run: echo hi\n";
    let commented = plain.replace(
        "  build:\n",
        "  # pipechecker: ignore PC011, PC014\n  build:\n",
    );
    let (a, b) = (dir.join("plain.yml"), dir.join("commented.yml"));
    std::fs::write(&a, plain).unwrap();
    std::fs::write(&b, &commented).unwrap();
    let (a, b) = (
        a.to_string_lossy().into_owned(),
        b.to_string_lossy().into_owned(),
    );

    // for a file with no comments nothing is silenced, and the active findings are the command line's
    let (result, silenced) = audit_file_with_suppressed(&a, options()).unwrap();
    assert!(silenced.is_empty());
    let cli: Vec<_> = audit_file(&a, options())
        .unwrap()
        .issues
        .iter()
        .map(key)
        .collect();
    assert_eq!(result.issues.iter().map(key).collect::<Vec<_>>(), cli);

    // with comments: active == the command line's output for that file, active + silenced == the file without them
    let (result, silenced) = audit_file_with_suppressed(&b, options()).unwrap();
    let cli: Vec<_> = audit_file(&b, options())
        .unwrap()
        .issues
        .iter()
        .map(key)
        .collect();
    assert_eq!(result.issues.iter().map(key).collect::<Vec<_>>(), cli);
    assert!(!silenced.is_empty(), "the comments hide something");
    let mut together: Vec<_> = result.issues.iter().chain(&silenced).map(key).collect();
    let mut without: Vec<_> = audit_file(&a, options())
        .unwrap()
        .issues
        .iter()
        .map(key)
        .collect();
    together.sort();
    without.sort();
    assert_eq!(together, without);
    let _ = std::fs::remove_dir_all(&dir);
}
