use super::*;

#[test]
fn the_login_path_comes_first_and_nothing_is_listed_twice() {
    assert_eq!(
        merge_paths(
            "/opt/homebrew/bin:/usr/bin:/Users/me/.cargo/bin",
            "/usr/bin:/bin:/usr/sbin"
        ),
        "/opt/homebrew/bin:/usr/bin:/Users/me/.cargo/bin:/bin:/usr/sbin"
    );
}

#[test]
fn empty_path_entries_are_dropped() {
    assert_eq!(merge_paths("/a::/b:", ":/c"), "/a:/b:/c");
}

#[test]
fn the_path_is_read_between_the_markers_despite_shell_noise() {
    let output = format!(
        "Last login: today\nwelcome to zsh\n\n{PATH_MARKER}/opt/homebrew/bin:/usr/bin{PATH_MARKER}\n"
    );

    assert_eq!(
        extract_path(&output).as_deref(),
        Some("/opt/homebrew/bin:/usr/bin")
    );
}

#[test]
fn output_without_both_markers_yields_no_path() {
    assert_eq!(extract_path("/usr/bin:/bin"), None);
    assert_eq!(extract_path(&format!("{PATH_MARKER}/usr/bin")), None);
    assert_eq!(extract_path(&format!("{PATH_MARKER}{PATH_MARKER}")), None);
}

#[test]
fn a_login_shell_that_prints_more_than_a_pipe_holds_still_reports_its_path() {
    use std::os::unix::fs::PermissionsExt;

    let shell = std::env::temp_dir().join("globlin-noisy-shell");
    std::fs::write(
        &shell,
        "#!/bin/sh\nhead -c 300000 /dev/zero | tr '\\0' x\nPATH=/noisy/bin\neval \"$4\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(path_from(shell.as_os_str()).as_deref(), Some("/noisy/bin"));
}
