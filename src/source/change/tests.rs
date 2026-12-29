use super::*;

fn target(name: &str) -> UpdateTarget {
    sourced(name, SourceKind::Npm)
}

fn sourced(name: &str, source: SourceKind) -> UpdateTarget {
    UpdateTarget {
        name: name.to_string(),
        source,
        from: "1.0.0".to_string(),
        to: "2.0.0".to_string(),
    }
}

#[test]
fn a_failure_report_names_both_versions_and_the_source() {
    let output = std::process::Output {
        status: std::process::ExitStatus::default(),
        stdout: Vec::new(),
        stderr: Vec::new(),
    };
    let report = describe_failure(&target("prettier"), &output);

    assert!(
        report.contains("prettier 1.0.0 → 2.0.0 via npm"),
        "{report}"
    );
    assert!(report.contains("--- stdout ---"), "{report}");
    assert!(report.contains("--- stderr ---"), "{report}");
}

#[test]
fn after_a_shared_run_a_package_counts_as_updated_only_if_its_version_moved() {
    let group = vec![
        sourced("git", SourceKind::Choco),
        sourced("nodejs", SourceKind::Choco),
        sourced("7zip", SourceKind::Choco),
    ];
    let listing = vec![
        Installed::new("git", "2.0.0", SourceKind::Choco),
        Installed::new("nodejs", "1.0.0", SourceKind::Choco),
    ];

    assert_eq!(
        changed_versions(&group, Some(&listing), false),
        vec![true, false, false]
    );
}

#[test]
fn a_second_install_under_the_same_id_does_not_count_as_the_version_moving() {
    let group = vec![sourced("XPFMMJNL4WBKMP", SourceKind::Winget)];
    let listing = vec![
        Installed::new("XPFMMJNL4WBKMP", "3.5.262.0", SourceKind::Winget),
        Installed::new("XPFMMJNL4WBKMP", "1.0.0", SourceKind::Winget),
    ];

    assert_eq!(changed_versions(&group, Some(&listing), false), vec![false]);
}

#[test]
fn when_the_listing_cannot_be_read_the_exit_code_decides_for_the_whole_group() {
    let group = vec![
        sourced("git", SourceKind::Choco),
        sourced("nodejs", SourceKind::Choco),
    ];

    assert_eq!(changed_versions(&group, None, true), vec![true, true]);
    assert_eq!(changed_versions(&group, None, false), vec![false, false]);
}

#[test]
fn a_group_that_could_not_run_logs_its_reason_once_and_fails_every_member() {
    let group = vec![
        sourced("git", SourceKind::Choco),
        sourced("nodejs", SourceKind::Choco),
    ];

    let results = fail_group(&group, "choco: no shell\n".to_string());
    let details: Vec<String> = results
        .into_iter()
        .map(|result| result.err().unwrap().details)
        .collect();

    assert_eq!(
        details,
        vec!["choco: no shell\n".to_string(), String::new()]
    );
}

#[test]
fn in_a_shared_run_every_unchanged_member_carries_its_own_refusal() {
    let results = group_results(
        vec![false, true, false, false],
        "winget: not applicable\n",
        vec![
            Some(Trouble::Refused(Refusal::NotApplicable)),
            None,
            Some(Trouble::Refused(Refusal::NotApplicable)),
            None,
        ],
    );

    let refusals: Vec<Option<Option<Trouble>>> = results
        .iter()
        .map(|result| result.as_ref().err().map(|failure| failure.trouble.clone()))
        .collect();
    assert_eq!(
        refusals,
        vec![
            Some(Some(Trouble::Refused(Refusal::NotApplicable))),
            None,
            Some(Some(Trouble::Refused(Refusal::NotApplicable))),
            Some(None)
        ]
    );
    assert_eq!(
        results[0].as_ref().err().unwrap().details,
        "winget: not applicable\n"
    );
    assert_eq!(results[2].as_ref().err().unwrap().details, "");
}

#[test]
fn a_shared_runs_log_goes_to_a_failure_that_is_recorded_now_not_to_one_waiting_for_its_retry() {
    let details = |refusals: Vec<Option<Trouble>>| -> Vec<String> {
        group_results(vec![false; refusals.len()], "log\n", refusals)
            .into_iter()
            .map(|result| result.unwrap_err().details)
            .collect()
    };

    assert_eq!(
        details(vec![Some(Trouble::Refused(Refusal::Busy)), None]),
        ["", "log\n"]
    );
    assert_eq!(
        details(vec![
            Some(Trouble::Refused(Refusal::Busy)),
            Some(Trouble::Refused(Refusal::Busy))
        ]),
        ["log\n", ""]
    );
}
