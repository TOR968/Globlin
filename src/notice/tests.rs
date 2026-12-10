use super::*;
use crate::model::{SourceKind, Status};

fn behind(name: &str, current: &str, latest: &str, source: SourceKind) -> Package {
    Package {
        asks_admin: false,
        name: name.to_string(),
        current: current.to_string(),
        source,
        status: Status::Outdated {
            latest: latest.to_string(),
        },
    }
}

fn current(name: &str) -> Package {
    Package {
        asks_admin: false,
        name: name.to_string(),
        current: "1.0.0".to_string(),
        source: SourceKind::Npm,
        status: Status::Current,
    }
}

#[test]
fn only_versions_not_seen_before_are_fresh_so_a_failed_update_is_not_retried_every_check() {
    let packages = vec![
        behind("prettier", "3.9.6", "3.10.0", SourceKind::Npm),
        behind("eslint", "9.0.0", "9.1.0", SourceKind::Npm),
        current("typescript"),
    ];
    let already = vec!["npm:prettier@3.10.0".to_string()];

    let fresh = fresh(&packages, &already);

    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].name, "eslint");
    assert_eq!(fresh[0].to, "9.1.0");
}

#[test]
fn silent_updates_hide_every_toast_but_a_failure() {
    assert!(shows(false, false));
    assert!(shows(false, true));
    assert!(shows(true, true));
    assert!(!shows(true, false));
}

#[test]
fn an_unchanged_set_of_updates_is_not_announced_again() {
    let packages = vec![behind("prettier", "3.9.6", "3.10.0", SourceKind::Npm)];
    let already = vec!["npm:prettier@3.10.0".to_string()];

    assert_eq!(decide(&packages, &already), Decision::Nothing);
}

#[test]
fn a_first_sighting_is_announced() {
    let packages = vec![behind("prettier", "3.9.6", "3.10.0", SourceKind::Npm)];

    match decide(&packages, &[]) {
        Decision::Announce {
            title,
            body,
            stamps,
        } => {
            assert_eq!(title, "1 global update");
            assert_eq!(body, "prettier  3.9.6 → 3.10.0");
            assert_eq!(stamps, vec!["npm:prettier@3.10.0".to_string()]);
        }
        other => panic!("expected an announcement, got {other:?}"),
    }
}

#[test]
fn a_newer_target_version_counts_as_a_change_worth_announcing() {
    let packages = vec![behind("prettier", "3.9.6", "3.11.0", SourceKind::Npm)];
    let already = vec!["npm:prettier@3.10.0".to_string()];

    assert!(matches!(
        decide(&packages, &already),
        Decision::Announce { .. }
    ));
}

#[test]
fn everything_becoming_current_is_remembered_but_not_announced() {
    let packages = vec![current("prettier")];
    let already = vec!["npm:prettier@3.10.0".to_string()];

    assert_eq!(
        decide(&packages, &already),
        Decision::Remember { stamps: Vec::new() }
    );
}

#[test]
fn staying_fully_up_to_date_produces_nothing_at_all() {
    assert_eq!(decide(&[current("prettier")], &[]), Decision::Nothing);
}

#[test]
fn the_title_switches_to_plural_beyond_one_update() {
    let packages = vec![
        behind("a", "1.0.0", "2.0.0", SourceKind::Npm),
        behind("b", "1.0.0", "2.0.0", SourceKind::Npm),
    ];

    match decide(&packages, &[]) {
        Decision::Announce { title, .. } => assert_eq!(title, "2 global updates"),
        other => panic!("expected an announcement, got {other:?}"),
    }
}

#[test]
fn the_body_lists_one_package_per_line_with_both_versions() {
    let packages = vec![
        behind("prettier", "3.9.6", "3.10.0", SourceKind::Npm),
        behind("vercel", "58.4.4", "59.0.1", SourceKind::Npm),
    ];

    let body = body(&packages);
    let lines: Vec<&str> = body.lines().collect();

    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], "prettier  3.9.6 → 3.10.0");
    assert_eq!(lines[1], "vercel  58.4.4 → 59.0.1");
}

#[test]
fn a_bun_package_is_labelled_so_a_shared_name_is_unambiguous() {
    let packages = vec![behind("typescript", "5.9.3", "5.10.0", SourceKind::Bun)];

    assert_eq!(body(&packages), "typescript (bun)  5.9.3 → 5.10.0");
}

#[test]
fn current_and_ignored_packages_never_reach_the_notification() {
    let packages = vec![
        behind("prettier", "3.9.6", "3.10.0", SourceKind::Npm),
        current("typescript"),
        Package {
            asks_admin: false,
            status: Status::Ignored,
            ..current("npm")
        },
    ];

    assert_eq!(body(&packages), "prettier  3.9.6 → 3.10.0");
}

#[test]
fn the_first_failure_of_a_version_is_announced() {
    assert!(self_failure("0.2.0", None));
}

#[test]
fn a_repeated_failure_of_the_same_version_is_silent() {
    assert!(!self_failure("0.2.0", Some("0.2.0")));
}

#[test]
fn a_failure_of_a_newer_version_is_announced_again() {
    assert!(self_failure("0.3.0", Some("0.2.0")));
}
