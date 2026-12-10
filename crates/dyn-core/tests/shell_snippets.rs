//! The shell integration snippets (`assets/shell/`) against a fake
//! `22nd-notify`: reports, `$?` and `$_` survive, an existing DEBUG trap
//! keeps running. Runs `assets/shell/test-snippets.sh` where bash exists.

#[cfg(unix)]
#[test]
fn shell_snippets_report_and_keep_the_users_state() {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/shell/test-snippets.sh");
    let Ok(out) = std::process::Command::new("bash").arg(&script).output() else {
        eprintln!("bash not found: skipped");
        return;
    };
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}
