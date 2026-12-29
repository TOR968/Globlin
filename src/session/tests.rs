use super::*;

fn npm(name: &str) -> PackageRef {
    PackageRef::new(name, SourceKind::Npm)
}

fn outdated(name: &str) -> Package {
    Package {
        name: name.to_string(),
        current: "1.0.0".to_string(),
        source: SourceKind::Npm,
        status: Status::Outdated {
            latest: "2.0.0".to_string(),
        },
        asks_admin: false,
    }
}

fn target(name: &str) -> UpdateTarget {
    outdated(name).update_target().unwrap()
}

fn blocked(name: &str) -> Blocked {
    Blocked {
        target: target(name),
        scripts: Vec::new(),
    }
}

fn session(names: &[&str]) -> Session {
    let mut session = Session::new(Config::default());
    session.packages = names.iter().map(|name| outdated(name)).collect();
    session
}

fn report(names: &[&str]) -> Report {
    Report {
        packages: Ok(names.iter().map(|name| outdated(name)).collect()),
        skipped: Vec::new(),
        refreshed: Vec::new(),
        release: None,
    }
}

fn release(version: &str) -> Release {
    Release {
        version: Version::parse(version).unwrap(),
        asset_url: String::new(),
        sums_url: String::new(),
        sums_signature_url: String::new(),
    }
}

fn updated(names: &[&str]) -> Outcome {
    Outcome {
        updated: names.iter().map(|name| target(name)).collect(),
        ..Outcome::default()
    }
}

fn started(effects: &[Effect]) -> Vec<&Work> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Start(work) => Some(work),
            _ => None,
        })
        .collect()
}

fn update_of(names: &[&str]) -> Work {
    Work::Update {
        targets: names.iter().map(|name| target(name)).collect(),
        approvals: Vec::new(),
        closing: false,
    }
}

fn notified(effects: &[Effect], wanted: &str) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::Notify { title, .. } if title == wanted))
}

#[test]
fn update_all_during_an_uninstall_does_not_bring_the_package_back() {
    let mut session = session(&["gone", "kept"]);
    session.remove(npm("gone"));
    session.update_all();

    let effects = session.on_removed(&npm("gone"), true);

    assert_eq!(started(&effects), [&update_of(&["kept"])]);
}

#[test]
fn an_uninstall_still_waiting_in_the_queue_keeps_its_package_out_of_later_updates() {
    let mut session = session(&["gone", "kept"]);
    session.check();
    session.remove(npm("gone"));
    session.update_all();

    let after_check = session.on_checked(report(&["gone", "kept"]));
    let after_removal = session.on_removed(&npm("gone"), true);

    assert_eq!(started(&after_check), [&Work::Remove(npm("gone"))]);
    assert_eq!(started(&after_removal), [&update_of(&["kept"])]);
}

#[test]
fn a_removed_package_is_gone_before_the_recheck_returns() {
    let mut session = session(&["gone", "kept"]);
    session.remove(npm("gone"));

    let effects = session.on_removed(&npm("gone"), true);
    session.update_all();
    let after_check = session.on_checked(report(&["kept"]));

    assert_eq!(started(&effects), [&Work::Check]);
    assert_eq!(started(&after_check), [&update_of(&["kept"])]);
}

#[test]
fn a_failed_uninstall_leaves_the_package_in_the_list() {
    let mut session = session(&["stays"]);
    session.remove(npm("stays"));

    let effects = session.on_removed(&npm("stays"), false);

    assert_eq!(session.packages, [outdated("stays")]);
    assert!(notified(&effects, "Globlin — uninstall failed"));
}

#[test]
fn an_approval_replaces_the_plain_update_already_queued_for_the_package() {
    let mut session = session(&["koffi", "vite"]);
    session.approvals = vec![blocked("koffi")];
    session.check();
    session.update_all();
    session.approve(&npm("koffi"));

    let first = session.on_checked(report(&["koffi", "vite"]));
    let second = session.on_updated(&updated(&["vite"]));

    assert_eq!(started(&first), [&update_of(&["vite"])]);
    assert_eq!(
        started(&second),
        [&Work::Update {
            targets: vec![target("koffi")],
            approvals: vec![blocked("koffi")],
            closing: false,
        }]
    );
}

#[test]
fn approving_something_that_is_not_waiting_starts_nothing() {
    let mut session = session(&["koffi"]);

    assert_eq!(started(&session.approve(&npm("koffi"))), [] as [&Work; 0]);
    assert_eq!(session.activity, None);
}

#[test]
fn a_finished_update_is_followed_by_one_check() {
    let mut session = session(&["vite"]);
    session.update_all();

    let effects = session.on_updated(&updated(&["vite"]));

    assert_eq!(started(&effects), [&Work::Check]);
    assert_eq!(session.packages[0].status, Status::Current);
}

#[test]
fn blocked_scripts_ask_for_approval_unless_they_are_approved_automatically() {
    let outcome = Outcome {
        blocked: vec![blocked("koffi")],
        ..Outcome::default()
    };
    let mut asking = session(&["koffi"]);
    asking.update_all();
    let mut automatic = session(&["koffi"]);
    automatic.config.auto_approve_scripts = true;
    automatic.update_all();

    let asked = asking.on_updated(&outcome);
    let approved = automatic.on_updated(&outcome);

    assert!(asked.contains(&Effect::AskApproval {
        names: vec!["koffi".to_string()]
    }));
    assert_eq!(asking.approvals, [blocked("koffi")]);
    assert!(matches!(
        started(&approved)[..],
        [Work::Update { approvals, .. }] if *approvals == [blocked("koffi")]
    ));
    assert_eq!(automatic.approvals, []);
}

#[test]
fn updating_on_start_waits_for_a_check_that_succeeded_and_happens_once() {
    let mut session = Session::new(Config {
        update_all_on_start: true,
        ..Config::default()
    });
    session.check();
    let failed = session.on_checked(Report {
        packages: Err("offline".into()),
        ..report(&[])
    });
    session.check();
    let first = session.on_checked(report(&["vite"]));
    session.on_updated(&updated(&["vite"]));
    let second = session.on_checked(report(&["vite"]));

    assert_eq!(started(&failed), [] as [&Work; 0]);
    assert_eq!(started(&first), [&update_of(&["vite"])]);
    assert_eq!(started(&second), [] as [&Work; 0]);
}

#[test]
fn silent_updates_start_without_a_notification() {
    let mut session = Session::new(Config {
        silent_updates: true,
        ..Config::default()
    });
    session.check();

    let effects = session.on_checked(report(&["vite"]));

    assert_eq!(started(&effects), [&update_of(&["vite"])]);
    assert!(!effects
        .iter()
        .any(|effect| matches!(effect, Effect::Notify { .. })));
}

#[test]
fn a_check_drops_rows_from_a_source_switched_off_while_it_ran() {
    let mut session = session(&["vite"]);
    session.check();
    session.toggle_source(SourceKind::Npm);

    session.on_checked(report(&["vite"]));

    assert_eq!(session.packages, []);
}

#[test]
fn a_release_that_failed_to_install_is_not_tried_again_by_itself() {
    let with_release = || Report {
        release: Some(release("99.0.0")),
        ..report(&[])
    };
    let mut session = Session::new(Config {
        auto_update: true,
        ..Config::default()
    });
    session.check();
    let first = session.on_checked(with_release());
    let failure = session.on_self_update_failed("no space");
    session.check();
    let second = session.on_checked(with_release());

    assert_eq!(started(&first), [&Work::SelfUpdate(release("99.0.0"))]);
    assert!(notified(&failure, "Globlin — self-update failed"));
    assert_eq!(started(&second), [] as [&Work; 0]);
}

#[test]
fn a_second_check_asked_for_during_a_check_is_dropped() {
    let mut session = session(&[]);
    session.check();

    assert_eq!(session.check(), []);
    assert_eq!(started(&session.on_checked(report(&[]))), [] as [&Work; 0]);
}

fn with_queued_removal(config: Config, name: &str) -> Session {
    let mut session = Session::new(config);
    session.packages = vec![outdated(name)];
    session.check();
    session.remove(npm(name));
    session
}

#[test]
fn updates_that_start_by_themselves_leave_out_a_package_waiting_to_be_uninstalled() {
    let silent = Config {
        silent_updates: true,
        ..Config::default()
    };
    let on_start = Config {
        update_all_on_start: true,
        ..Config::default()
    };
    for config in [silent, on_start] {
        let mut session = with_queued_removal(config, "gone");

        let effects = session.on_checked(report(&["gone", "kept"]));

        assert_eq!(started(&effects), [&update_of(&["kept"])]);
    }
}

#[test]
fn an_automatic_approval_for_a_package_waiting_to_be_uninstalled_lets_the_uninstall_run() {
    let mut session = session(&["koffi"]);
    session.config.auto_approve_scripts = true;
    session.update_all();
    session.remove(npm("koffi"));

    let effects = session.on_updated(&Outcome {
        blocked: vec![blocked("koffi")],
        ..Outcome::default()
    });

    assert_eq!(started(&effects), [&Work::Remove(npm("koffi"))]);
}

#[test]
fn an_approval_outlives_an_uninstall_that_failed_and_goes_with_one_that_worked() {
    for (ok, left) in [(false, vec![blocked("koffi")]), (true, Vec::new())] {
        let mut session = with_queued_removal(Config::default(), "koffi");
        session.approvals = vec![blocked("koffi")];
        session.approve(&npm("koffi"));

        let effects = session.on_checked(report(&["koffi"]));
        session.on_removed(&npm("koffi"), ok);

        assert_eq!(started(&effects), [&Work::Remove(npm("koffi"))]);
        assert_eq!(session.approvals, left);
    }
}

#[test]
fn a_release_waiting_for_a_restart_is_not_installed_again() {
    let mut session = session(&[]);
    session.available_release = Some(release("99.0.0"));
    session.update_self();
    session.on_awaiting_restart(Version::new(99, 0, 0));
    session.check();
    session.on_checked(Report {
        release: Some(release("99.0.0")),
        ..report(&[])
    });

    assert_eq!(session.available_release, None);
    assert_eq!(session.update_self(), []);
}

#[test]
fn ignoring_a_package_changes_its_row_at_once_and_only_unignoring_asks_for_a_check() {
    let mut session = session(&["vite"]);

    let ignored = session.toggle_ignore(&npm("vite"));
    assert_eq!(session.packages[0].status, Status::Ignored);
    let restored = session.toggle_ignore(&npm("vite"));
    assert_eq!(session.packages[0].status, Status::Unknown);

    assert!(!ignored.contains(&Effect::CheckOnceSettled));
    assert!(restored.contains(&Effect::CheckOnceSettled));
}

#[test]
fn switching_silent_updates_on_starts_what_is_already_waiting() {
    let mut session = session(&["vite"]);

    let on = session.toggle(Switch::SilentUpdates);

    assert_eq!(on[0], Effect::SaveSetting);
    assert_eq!(started(&on), [&update_of(&["vite"])]);
}

#[test]
fn the_same_unreadable_sources_are_reported_once() {
    let broken = || Report {
        skipped: vec!["brew: broken".to_string()],
        ..report(&[])
    };
    let mut session = session(&[]);
    session.check();
    let first = session.on_checked(broken());
    session.check();
    let second = session.on_checked(broken());

    let title = "Globlin — some packages could not be checked";
    assert!(notified(&first, title));
    assert!(!notified(&second, title));
    assert!(session.failed);
}
