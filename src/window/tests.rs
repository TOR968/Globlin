use std::time::Duration;

use super::*;
use crate::config::Sources;
use crate::model::{Batch, Blocked, BlockedScript, InUse, PackageRef, UpdateTarget};
use crate::queue::{self, Queue};

fn package(name: &str, source: SourceKind, status: Status) -> Package {
    Package {
        asks_admin: false,
        name: name.to_string(),
        current: "1.2.3".to_string(),
        source,
        status,
    }
}

fn outdated(name: &str, source: SourceKind, latest: &str) -> Package {
    package(
        name,
        source,
        Status::Outdated {
            latest: latest.to_string(),
        },
    )
}

fn view<'a>(packages: &'a [Package], activity: Option<&'a Activity>) -> View<'a> {
    View {
        packages,
        activity,
        queue: &queue::IDLE,
        approvals: &[],
        in_use: &[],
        autostart: true,
        self_update: SelfUpdate::Own {
            release: None,
            auto_update: false,
            log: false,
        },
        pending_restart: None,
        frame: 0,
        elapsed: Duration::ZERO,
    }
}

fn config() -> Config {
    Config {
        sources: Sources {
            npm: true,
            bun: false,
            pnpm: false,
            yarn: false,
            pipx: false,
            uv: false,
            scoop: false,
            cargo: false,
            go: false,
            dotnet: false,
            psgallery: false,
            gem: false,
            brew: false,
            winget: true,
            choco: false,
            skills: false,
        },
        ignore: Vec::new(),
        ..Default::default()
    }
}

#[test]
fn every_package_reaches_the_window_with_the_ids_that_act_on_it() {
    let packages = vec![outdated("prettier", SourceKind::Npm, "2.0.0")];
    let snapshot = snapshot(&view(&packages, None), &config());
    let row = &snapshot.packages[0];

    assert_eq!(row.key, "npm:prettier");
    assert_eq!(row.update_id, "update:npm:prettier");
    assert_eq!(row.ignore_id, "ignore:npm:prettier");
    assert_eq!(row.remove_id, "remove:npm:prettier");
    assert_eq!(row.current, "1.2.3");
    assert_eq!(row.latest.as_deref(), Some("2.0.0"));
    assert_eq!(row.status, "outdated");
}

#[test]
fn each_status_reaches_the_window_under_its_own_name() {
    let packages = vec![
        outdated("a", SourceKind::Npm, "2.0.0"),
        package("b", SourceKind::Npm, Status::Current),
        package("c", SourceKind::Npm, Status::Unknown),
        package("d", SourceKind::Npm, Status::Ignored),
    ];
    let snapshot = snapshot(&view(&packages, None), &config());
    let statuses: Vec<&str> = snapshot.packages.iter().map(|row| row.status).collect();

    assert_eq!(statuses, vec!["outdated", "unknown", "current", "ignored"]);
}

#[test]
fn a_package_that_is_not_checked_is_never_reported_as_current() {
    let packages = vec![package("c", SourceKind::Npm, Status::Unknown)];
    let snapshot = snapshot(&view(&packages, None), &config());

    assert_eq!(snapshot.packages[0].status, "unknown");
    assert_eq!(snapshot.packages[0].latest, None);
}

fn snapshot(view: &View, config: &Config) -> Snapshot {
    snapshot_on(view, config, "windows")
}

#[test]
fn every_source_the_platform_can_have_gets_a_sidebar_row_even_when_it_is_switched_off() {
    let snapshot = snapshot(&view(&[], None), &config());
    let mut labels: Vec<&str> = snapshot.sources.iter().map(|row| row.label).collect();
    let mut expected: Vec<&str> = KINDS
        .iter()
        .filter(|kind| kind.available_on("windows"))
        .map(|kind| kind.label())
        .collect();
    labels.sort_unstable();
    expected.sort_unstable();

    assert_eq!(labels, expected);
}

#[test]
fn the_sidebar_lists_busy_sources_first_and_switched_off_ones_last() {
    let mut config = config();
    config.sources.pnpm = true;
    config.sources.scoop = true;
    let packages = vec![
        package("typescript", SourceKind::Npm, Status::Current),
        package("eslint", SourceKind::Npm, Status::Current),
        outdated("Git.Git", SourceKind::Winget, "2.47.1"),
        package("7zip", SourceKind::Scoop, Status::Current),
    ];
    let snapshot = snapshot(&view(&packages, None), &config);
    let labels: Vec<&str> = snapshot.sources.iter().map(|row| row.label).collect();

    assert_eq!(&labels[..5], ["winget", "npm", "scoop", "pnpm", "bun"]);
    assert_eq!(labels.last(), Some(&"skills"));
}

#[test]
fn packages_follow_the_sidebar_order_with_updates_then_unchecked_then_current_then_ignored() {
    let packages = vec![
        package("eslint", SourceKind::Npm, Status::Current),
        outdated("prettier", SourceKind::Npm, "2.0.0"),
        package("typescript", SourceKind::Npm, Status::Unknown),
        package("npm", SourceKind::Npm, Status::Ignored),
        outdated("Git.Git", SourceKind::Winget, "2.47.1"),
        outdated("Node.js", SourceKind::Winget, "22.0.0"),
    ];
    let snapshot = snapshot(&view(&packages, None), &config());
    let keys: Vec<&str> = snapshot
        .packages
        .iter()
        .map(|row| row.key.as_str())
        .collect();

    assert_eq!(
        keys,
        vec![
            "winget:Git.Git",
            "winget:Node.js",
            "npm:prettier",
            "npm:typescript",
            "npm:eslint",
            "npm:npm"
        ]
    );
}

#[test]
fn a_sidebar_row_carries_the_toggle_that_switches_its_source() {
    let snapshot = snapshot(&view(&[], None), &config());
    let winget = snapshot
        .sources
        .iter()
        .find(|row| row.label == "winget")
        .unwrap();

    assert_eq!(winget.id, "source:winget");
    assert!(winget.enabled);
}

#[test]
fn a_source_that_is_off_in_the_config_says_so() {
    let snapshot = snapshot(&view(&[], None), &config());
    let choco = snapshot
        .sources
        .iter()
        .find(|row| row.label == "choco")
        .unwrap();

    assert!(!choco.enabled);
    assert_eq!(choco.total, 0);
}

#[test]
fn the_sidebar_counts_are_per_source_not_global() {
    let packages = vec![
        outdated("prettier", SourceKind::Npm, "2.0.0"),
        package("typescript", SourceKind::Npm, Status::Current),
        outdated("Git.Git", SourceKind::Winget, "2.47.1"),
    ];
    let snapshot = snapshot(&view(&packages, None), &config());
    let npm = snapshot
        .sources
        .iter()
        .find(|row| row.label == "npm")
        .unwrap();
    let winget = snapshot
        .sources
        .iter()
        .find(|row| row.label == "winget")
        .unwrap();

    assert_eq!((npm.total, npm.outdated), (2, 1));
    assert_eq!((winget.total, winget.outdated), (1, 1));
}

#[test]
fn an_idle_window_carries_no_batch_rows() {
    let snapshot = snapshot(&view(&[], None), &config());

    assert_eq!(snapshot.batch, [] as [crate::window::BatchRow; 0]);
    assert!(!snapshot.busy);
    assert!(!snapshot.checking);
}

#[test]
fn a_running_batch_reaches_the_window_with_one_row_per_target_and_its_state() {
    let mut batch = Batch::new(vec![
        UpdateTarget {
            name: "alpha".to_string(),
            source: SourceKind::Npm,
            from: "1.0.0".to_string(),
            to: "2.0.0".to_string(),
        },
        UpdateTarget {
            name: "beta".to_string(),
            source: SourceKind::Npm,
            from: "1.0.0".to_string(),
            to: "2.0.0".to_string(),
        },
    ]);
    batch.finish(0, RowState::Failed);
    batch.start(1);
    let activity = Activity::Updating { batch };
    let snapshot = snapshot(&view(&[], Some(&activity)), &config());

    assert!(snapshot.busy);
    assert!(!snapshot.checking);
    assert_eq!(snapshot.batch.len(), 2);
    assert_eq!(snapshot.batch[0].state, "failed");
    assert_eq!(snapshot.batch[1].state, "active");
    assert_eq!(snapshot.batch[0].name, "alpha");
}

#[test]
fn a_skipped_batch_row_reaches_the_page_as_skipped() {
    let mut batch = Batch::new(vec![UpdateTarget {
        name: "Docker.DockerDesktop".to_string(),
        source: SourceKind::Winget,
        from: "4.93.0".to_string(),
        to: "4.95.0".to_string(),
    }]);
    batch.finish(0, RowState::Skipped);
    let activity = Activity::Updating { batch };
    let snapshot = snapshot(&view(&[], Some(&activity)), &config());

    assert_eq!(snapshot.batch[0].state, "skipped");
}

#[test]
fn a_batch_row_carries_its_target_apart_so_the_window_can_group_it_by_source() {
    let batch = Batch::new(vec![UpdateTarget {
        name: "docx".to_string(),
        source: SourceKind::Bun,
        from: "9.9.0".to_string(),
        to: "9.10.0".to_string(),
    }]);
    let activity = Activity::Updating { batch };
    let snapshot = snapshot(&view(&[], Some(&activity)), &config());

    assert_eq!(
        snapshot.batch,
        vec![BatchRow {
            key: "bun:docx".to_string(),
            name: "docx".to_string(),
            source: "bun",
            from: "9.9.0".to_string(),
            to: "9.10.0".to_string(),
            state: "active",
        }]
    );
}

fn npm_target(name: &str) -> UpdateTarget {
    UpdateTarget {
        name: name.to_string(),
        source: SourceKind::Npm,
        from: "1.2.3".to_string(),
        to: "2.0.0".to_string(),
    }
}

#[test]
fn updates_queued_behind_a_running_batch_follow_it_as_queued_rows() {
    let activity = Activity::Updating {
        batch: Batch::new(vec![npm_target("alpha")]),
    };
    let mut waiting = Queue::new();
    waiting.push_update(vec![npm_target("beta")], Vec::new(), false, Some(&activity));
    let view = View {
        queue: &waiting,
        ..view(&[], Some(&activity))
    };

    let snapshot = snapshot(&view, &config());

    let rows: Vec<(&str, &str)> = snapshot
        .batch
        .iter()
        .map(|row| (row.key.as_str(), row.state))
        .collect();
    assert_eq!(rows, [("npm:alpha", "active"), ("npm:beta", "queued")]);
}

#[test]
fn a_package_waiting_in_the_queue_reaches_the_page_marked_pending() {
    let packages = [
        outdated("alpha", SourceKind::Npm, "2.0.0"),
        package("beta", SourceKind::Npm, Status::Current),
        package("gamma", SourceKind::Npm, Status::Current),
    ];
    let activity = Activity::Checking {
        step: CheckStep::Starting,
    };
    let mut waiting = Queue::new();
    waiting.push_update(
        vec![npm_target("alpha")],
        Vec::new(),
        false,
        Some(&activity),
    );
    waiting.push_remove(
        PackageRef {
            name: "beta".to_string(),
            source: SourceKind::Npm,
        },
        Some(&activity),
    );
    let view = View {
        queue: &waiting,
        ..view(&packages, Some(&activity))
    };

    let snapshot = snapshot(&view, &config());

    let pending = |name: &str| {
        snapshot
            .packages
            .iter()
            .find(|row| row.name == name)
            .and_then(|row| row.pending)
    };
    assert_eq!(pending("alpha"), Some("update"));
    assert_eq!(pending("beta"), Some("uninstall"));
    assert_eq!(pending("gamma"), None);
    assert_eq!(snapshot.batch, [] as [crate::window::BatchRow; 0]);
}

#[test]
fn the_tick_carries_only_what_the_animation_changes() {
    let activity = Activity::Checking {
        step: CheckStep::Starting,
    };
    let update = tick_on(&view(&[], Some(&activity)), &config(), "windows");

    assert!(update.busy);
    assert!(update.checking);
    assert_eq!(update.batch, [] as [crate::window::BatchRow; 0]);
    assert_eq!(update.headline, "Checking for updates");
    assert_eq!(
        update.check,
        checking(&[("npm", "waiting"), ("winget", "waiting")])
    );
}

fn checking(rows: &[(&'static str, &'static str)]) -> Vec<CheckRow> {
    rows.iter()
        .map(|&(label, state)| CheckRow { label, state })
        .collect()
}

fn board(step: CheckStep, config: &Config) -> Vec<CheckRow> {
    let activity = Activity::Checking { step };
    snapshot(&view(&[], Some(&activity)), config).check
}

fn many_sources() -> Config {
    let mut config = config();
    config.sources.bun = true;
    config.sources.scoop = true;
    config.sources.cargo = true;
    config
}

#[test]
fn an_idle_window_carries_no_check_progress() {
    let packages = vec![outdated("prettier", SourceKind::Npm, "2.0.0")];

    assert_eq!(
        snapshot(&view(&packages, None), &config()).check,
        [] as [crate::window::CheckRow; 0]
    );
}

#[test]
fn a_check_that_has_not_listed_anything_yet_shows_every_enabled_source_waiting() {
    assert_eq!(
        board(CheckStep::Starting, &many_sources()),
        checking(&[
            ("npm", "waiting"),
            ("bun", "waiting"),
            ("scoop", "waiting"),
            ("cargo", "waiting"),
            ("winget", "waiting"),
        ])
    );
}

#[test]
fn sources_before_the_one_being_listed_are_listed_and_the_ones_after_it_wait() {
    assert_eq!(
        board(CheckStep::Listing(SourceKind::Scoop), &many_sources()),
        checking(&[
            ("npm", "listed"),
            ("bun", "listed"),
            ("scoop", "listing"),
            ("cargo", "waiting"),
            ("winget", "waiting"),
        ])
    );
}

#[test]
fn while_the_registries_answer_only_sources_with_a_remote_catalog_are_still_asking() {
    assert_eq!(
        board(CheckStep::Asking, &many_sources()),
        checking(&[
            ("npm", "asking"),
            ("bun", "asking"),
            ("scoop", "listed"),
            ("cargo", "asking"),
            ("winget", "listed"),
        ])
    );
}

#[test]
fn check_progress_skips_sources_that_are_off_or_missing_on_the_platform() {
    let mut config = many_sources();
    config.sources.bun = false;
    config.sources.brew = true;
    let labels: Vec<&str> = board(CheckStep::Starting, &config)
        .iter()
        .map(|row| row.label)
        .collect();

    assert_eq!(labels, ["npm", "scoop", "cargo", "winget"]);
}

#[test]
fn the_tick_carries_the_same_check_progress_as_the_snapshot() {
    let activity = Activity::Checking {
        step: CheckStep::Listing(SourceKind::Winget),
    };
    let packages = vec![package("eslint", SourceKind::Npm, Status::Current)];
    let view = view(&packages, Some(&activity));

    assert_eq!(
        tick_on(&view, &config(), "windows").check,
        snapshot(&view, &config()).check
    );
}

#[test]
fn the_first_check_is_titled_as_a_search_not_as_nothing_found() {
    let activity = Activity::Checking {
        step: CheckStep::Listing(SourceKind::Npm),
    };

    assert_eq!(
        snapshot(&view(&[], Some(&activity)), &config()).title,
        "Looking for packages"
    );
    assert_eq!(snapshot(&view(&[], None), &config()).title, "Nothing found");
}

#[test]
fn a_re_check_keeps_the_last_result_as_the_title_while_the_headline_shows_the_activity() {
    let activity = Activity::Checking {
        step: CheckStep::Listing(SourceKind::Winget),
    };
    let packages = vec![
        outdated("prettier", SourceKind::Npm, "2.0.0"),
        outdated("Git.Git", SourceKind::Winget, "2.47.1"),
    ];
    let snapshot = snapshot(&view(&packages, Some(&activity)), &config());

    assert_eq!(snapshot.title, "2 updates available");
    assert_eq!(snapshot.headline, "Checking winget");
}

fn section_of(snapshot: &Snapshot, label: &str) -> &'static str {
    snapshot
        .sources
        .iter()
        .find(|row| row.label == label)
        .unwrap()
        .section
}

#[test]
fn a_source_sits_in_the_section_of_its_most_urgent_package() {
    let mut config = many_sources();
    config.sources.go = true;
    let packages = vec![
        package("eslint", SourceKind::Npm, Status::Current),
        outdated("prettier", SourceKind::Npm, "2.0.0"),
        package("typescript", SourceKind::Bun, Status::Current),
        package("ripgrep", SourceKind::Cargo, Status::Unknown),
        package("bat", SourceKind::Cargo, Status::Current),
        package("7zip", SourceKind::Scoop, Status::Current),
        package("gopls", SourceKind::Go, Status::Ignored),
    ];
    let snapshot = snapshot(&view(&packages, None), &config);

    assert_eq!(section_of(&snapshot, "npm"), "updates");
    assert_eq!(section_of(&snapshot, "cargo"), "attention");
    assert_eq!(section_of(&snapshot, "bun"), "current");
    assert_eq!(section_of(&snapshot, "scoop"), "current");
    assert_eq!(section_of(&snapshot, "go"), "ignored");
}

#[test]
fn an_enabled_source_without_packages_is_empty_and_a_switched_off_one_is_off() {
    let snapshot = snapshot(&view(&[], None), &config());

    assert_eq!(section_of(&snapshot, "npm"), "empty");
    assert_eq!(section_of(&snapshot, "bun"), "off");
}

#[test]
fn a_winget_managed_install_tells_the_window_not_to_offer_self_updates() {
    let managed = View {
        packages: &[],
        activity: None,
        queue: &queue::IDLE,
        approvals: &[],
        in_use: &[],
        autostart: false,
        self_update: SelfUpdate::Managed(crate::install::Manager::Winget),
        pending_restart: None,
        frame: 0,
        elapsed: Duration::ZERO,
    };
    let config = Config {
        auto_update: true,
        ..config()
    };
    let snapshot = snapshot(&managed, &config);

    assert_eq!(snapshot.managed_by, Some("winget"));
    assert_eq!(snapshot.self_update, None);
    assert!(!snapshot.switches["auto-update"]);
}

#[test]
fn the_render_script_calls_into_the_page_with_a_json_payload() {
    let snapshot = snapshot(&view(&[], None), &config());
    let call = script(&snapshot);

    assert!(call.starts_with("window.globlin.render({"), "{call}");
    assert!(call.ends_with(')'), "{call}");
    assert!(call.contains("\"headline\""), "{call}");
}

#[test]
fn a_package_name_carrying_quotes_cannot_break_out_of_the_script() {
    let packages = vec![package(
        "evil\");alert(\"",
        SourceKind::Npm,
        Status::Current,
    )];
    let snapshot = snapshot(&view(&packages, None), &config());
    let call = script(&snapshot);

    assert!(
        !call.contains("evil\");"),
        "the quote must stay escaped: {call}"
    );
    assert!(call.contains("evil\\\");alert(\\\""), "{call}");
}

#[test]
fn the_page_is_shipped_inside_the_binary() {
    assert!(
        UI.contains("window.globlin"),
        "the UI must define the bridge"
    );
    assert!(
        UI.contains("window-ready"),
        "the UI must announce when it can be rendered into"
    );
}

#[test]
#[cfg(windows)]
#[ignore = "needs a real WebView2 runtime: cargo test -- --ignored --exact window::tests::the_window_shell_starts_against_a_real_webview"]
fn the_window_shell_starts_against_a_real_webview() {
    use tao::event_loop::EventLoopBuilder;
    use tao::platform::windows::EventLoopBuilderExtWindows;

    let event_loop = EventLoopBuilder::<crate::Message>::with_user_event()
        .with_any_thread(true)
        .build();
    let window = Window::new(&event_loop, event_loop.create_proxy(), None, None).unwrap();

    assert!(!window.visible());
    window.render(&snapshot(&view(&[], None), &config()));
    window.show();
    assert!(window.visible());
}

#[test]
fn a_blocked_update_reaches_the_window_with_its_scripts_and_ids() {
    let approvals = vec![Blocked {
        target: UpdateTarget {
            name: "@deepseek-ai/dsh".to_string(),
            source: SourceKind::Npm,
            from: "0.1.5-rc.3".to_string(),
            to: "0.1.7-rc.2".to_string(),
        },
        scripts: vec![BlockedScript {
            name: "koffi".to_string(),
            version: "3.3.2".to_string(),
            scripts: "install: node ./cnoke.cjs".to_string(),
        }],
    }];
    let view = View {
        approvals: &approvals,
        ..view(&[], None)
    };

    let snapshot = snapshot(&view, &config());
    let row = &snapshot.approvals[0];

    assert_eq!(row.name, "@deepseek-ai/dsh");
    assert_eq!(row.source, "npm");
    assert_eq!(row.from, "0.1.5-rc.3");
    assert_eq!(row.to, "0.1.7-rc.2");
    assert_eq!(row.approve_id, "approve:npm:@deepseek-ai/dsh");
    assert_eq!(row.dismiss_id, "dismiss:npm:@deepseek-ai/dsh");
    assert_eq!(
        row.scripts,
        vec![ScriptRow {
            package: "koffi@3.3.2".to_string(),
            scripts: "install: node ./cnoke.cjs".to_string(),
        }]
    );
}

#[test]
fn an_in_use_package_carries_its_counted_programs_and_the_id_that_closes_them() {
    let packages = vec![outdated("Git.Git", SourceKind::Winget, "2.56.0.3")];
    let in_use = vec![InUse {
        target: packages[0].update_target().unwrap(),
        programs: ["bash", "tail", "bash"].map(String::from).to_vec(),
    }];
    let view = View {
        in_use: &in_use,
        ..view(&packages, None)
    };

    let snapshot = snapshot(&view, &config());

    assert_eq!(
        snapshot.packages[0].in_use,
        Some(InUseTag {
            programs: "bash ×2, tail".to_string(),
            close_id: "close-update:winget:Git.Git".to_string(),
        })
    );
}

#[test]
fn a_package_nothing_reported_in_use_offers_no_close() {
    let packages = vec![outdated("Git.Git", SourceKind::Winget, "2.56.0.3")];

    let snapshot = snapshot(&view(&packages, None), &config());

    assert_eq!(snapshot.packages[0].in_use, None);
}

#[test]
fn a_window_with_nothing_blocked_has_no_approvals() {
    let snapshot = snapshot(&view(&[], None), &config());

    assert_eq!(snapshot.approvals, [] as [crate::window::ApprovalRow; 0]);
}

#[test]
fn a_package_that_asks_for_an_administrator_is_tagged_touch_id_before_it_updates() {
    let packages = vec![
        Package {
            asks_admin: true,
            ..outdated("microsoft-openjdk@21", SourceKind::Brew, "21.0.13.1-1")
        },
        outdated("wget", SourceKind::Brew, "1.25.0"),
    ];

    let snapshot = snapshot(&view(&packages, None), &config());

    assert_eq!(
        snapshot.packages[0]
            .elevation
            .map(|elevation| elevation.label),
        Some("Touch ID")
    );
    assert_eq!(snapshot.packages[1].elevation, None);
}

#[test]
fn the_monochrome_icon_setting_reaches_the_window_from_the_config() {
    let mut config = config();
    assert!(!snapshot(&view(&[], None), &config).switches["monochrome-icon"]);

    config.monochrome_icon = true;

    assert!(snapshot(&view(&[], None), &config).switches["monochrome-icon"]);
}

#[test]
fn the_auto_approve_setting_reaches_the_window_from_the_config() {
    let mut config = config();
    assert!(!snapshot(&view(&[], None), &config).switches["auto-approve"]);

    config.auto_approve_scripts = true;

    assert!(snapshot(&view(&[], None), &config).switches["auto-approve"]);
}

#[test]
fn the_silent_updates_setting_reaches_the_window_from_the_config() {
    let mut config = config();
    assert!(!snapshot(&view(&[], None), &config).switches["silent-updates"]);

    config.silent_updates = true;

    assert!(snapshot(&view(&[], None), &config).switches["silent-updates"]);
}

#[test]
fn the_update_on_start_setting_reaches_the_window_from_the_config() {
    let mut config = config();
    assert!(!snapshot(&view(&[], None), &config).switches["update-on-start"]);

    config.update_all_on_start = true;

    assert!(snapshot(&view(&[], None), &config).switches["update-on-start"]);
}

#[test]
fn only_the_page_globlin_loaded_itself_counts_as_its_own() {
    assert!(is_own_page("about:blank"));
    assert!(is_own_page("data:text/html;charset=utf-8;base64,PGh0bWw+"));
    for foreign in [
        "file:///C:/Users/me/Downloads/evil.html",
        "https://example.com/",
        "about:blank#x",
        "data:image/svg+xml,<svg/>",
        "javascript:alert(1)",
    ] {
        assert!(!is_own_page(foreign), "{foreign}");
    }
}

#[test]
fn a_mac_sidebar_never_offers_scoop_winget_or_choco() {
    let snapshot = snapshot_on(&view(&[], None), &config(), "macos");
    let labels: Vec<&str> = snapshot.sources.iter().map(|row| row.label).collect();

    for windows_only in ["scoop", "winget", "choco"] {
        assert!(!labels.contains(&windows_only), "{labels:?}");
    }
    assert!(labels.contains(&"brew"), "{labels:?}");
}

#[test]
fn a_windows_sidebar_never_offers_homebrew() {
    let snapshot = snapshot(&view(&[], None), &config());

    assert!(!snapshot.sources.iter().any(|row| row.label == "brew"));
}

const SCREENSHOT_PACKAGES: [(&str, SourceKind, &str, &str, bool, bool); 22] = [
    (
        "@salesforce/cli",
        SourceKind::Npm,
        "2.153.5",
        "2.154.0",
        true,
        true,
    ),
    ("prettier", SourceKind::Npm, "3.9.10", "3.10.1", true, true),
    ("typescript", SourceKind::Npm, "5.9.2", "5.9.3", false, true),
    ("eslint", SourceKind::Npm, "9.36.0", "9.37.0", false, true),
    ("vercel", SourceKind::Npm, "48.1.0", "48.2.4", false, true),
    (
        "npm-check-updates",
        SourceKind::Npm,
        "19.0.0",
        "19.0.0",
        false,
        false,
    ),
    ("serve", SourceKind::Npm, "14.2.5", "14.2.5", false, false),
    ("nodemon", SourceKind::Npm, "3.1.10", "3.1.10", false, false),
    ("tsx", SourceKind::Npm, "4.20.6", "4.20.6", false, false),
    ("pm2", SourceKind::Npm, "6.0.13", "6.0.13", false, false),
    (
        "http-server",
        SourceKind::Npm,
        "14.1.1",
        "14.1.1",
        false,
        false,
    ),
    ("yo", SourceKind::Npm, "5.1.0", "5.1.0", false, false),
    ("docx", SourceKind::Bun, "9.9.0", "9.10.0", true, true),
    (
        "@biomejs/biome",
        SourceKind::Bun,
        "2.2.4",
        "2.2.5",
        false,
        true,
    ),
    (
        "wrangler",
        SourceKind::Bun,
        "4.42.0",
        "4.42.0",
        false,
        false,
    ),
    (
        "esbuild",
        SourceKind::Bun,
        "0.25.10",
        "0.25.10",
        false,
        false,
    ),
    (
        "golang.org/x/tools/gopls",
        SourceKind::Go,
        "0.19.1",
        "0.20.0",
        false,
        true,
    ),
    (
        "honnef.co/go/tools/cmd/staticcheck",
        SourceKind::Go,
        "0.6.0",
        "0.6.1",
        false,
        true,
    ),
    (
        "github.com/golangci/golangci-lint/v2/cmd/golangci-lint",
        SourceKind::Go,
        "2.4.0",
        "2.5.0",
        false,
        true,
    ),
    (
        "github.com/go-delve/delve/cmd/dlv",
        SourceKind::Go,
        "1.25.2",
        "1.25.2",
        false,
        false,
    ),
    ("7zip", SourceKind::Scoop, "24.09", "25.01", false, true),
    ("git", SourceKind::Scoop, "2.50.1", "2.51.0", false, true),
];

fn screenshot_packages(running: bool) -> Vec<Package> {
    let mut packages: Vec<Package> = SCREENSHOT_PACKAGES
        .iter()
        .map(|&(name, source, older, newer, idle, batch)| {
            let outdated = if running { batch } else { idle };
            Package {
                asks_admin: false,
                name: name.to_string(),
                current: if outdated { older } else { newer }.to_string(),
                source,
                status: if outdated {
                    Status::Outdated {
                        latest: newer.to_string(),
                    }
                } else {
                    Status::Current
                },
            }
        })
        .collect();
    packages.insert(
        12,
        Package {
            asks_admin: false,
            name: "npm".to_string(),
            current: "11.6.2".to_string(),
            source: SourceKind::Npm,
            status: Status::Ignored,
        },
    );
    packages
}

fn screenshot_config() -> Config {
    let mut config = config();
    config.sources.bun = true;
    config.sources.go = true;
    config.sources.scoop = true;
    config.sources.pnpm = true;
    config.sources.winget = false;
    config
}

fn screenshot_activity(packages: &[Package]) -> Activity {
    let mut batch = Batch::new(packages.iter().filter_map(Package::update_target).collect());
    for position in 0..5 {
        batch.finish(position, RowState::Done);
    }
    batch.finish(5, RowState::Failed);
    batch.start(6);
    Activity::Updating { batch }
}

fn screenshot_page(snapshot: &Snapshot, hash: Option<&str>) -> String {
    let stub = "<script>window.ipc = { postMessage() {} };</script></head>";
    let navigate = hash.map_or_else(String::new, |hash| {
        format!("history.replaceState(null, \"\", \"{hash}\");")
    });
    let call = format!("<script>{navigate}{}</script></body>", script(snapshot));
    UI.replacen("</head>", stub, 1)
        .replacen("</body>", &call, 1)
}

#[test]
fn a_screenshot_page_stubs_the_bridge_before_the_page_script_runs() {
    let page = screenshot_page(&snapshot(&view(&[], None), &config()), Some("#settings"));
    let stub = page.find("window.ipc = {").unwrap();
    let bridge = page.find("window.globlin = {").unwrap();
    let render = page.rfind("window.globlin.render(").unwrap();

    assert!(stub < bridge && bridge < render);
    assert!(page.contains("history.replaceState(null, \"\", \"#settings\");"));
}

#[test]
fn the_screenshot_batch_has_every_state_the_window_draws() {
    let running = screenshot_packages(true);
    let activity = screenshot_activity(&running);
    let busy = snapshot(&view(&running, Some(&activity)), &screenshot_config());
    let states: Vec<&str> = busy.batch.iter().map(|row| row.state).collect();

    assert_eq!(busy.packages.len(), 23);
    assert_eq!(states.len(), 12);
    for expected in ["done", "failed", "active", "queued"] {
        assert!(states.contains(&expected), "{states:?}");
    }
}

#[test]
#[ignore = "writes the window screenshot pages into $env:GLOBLIN_SCREENSHOT_DIR: cargo test -- --ignored --exact window::tests::dump_window_screenshots"]
fn dump_window_screenshots() {
    let directory = std::env::var_os("GLOBLIN_SCREENSHOT_DIR").map_or_else(
        || std::env::temp_dir().join("globlin-screenshots"),
        std::path::PathBuf::from,
    );
    std::fs::create_dir_all(&directory).unwrap();
    let config = screenshot_config();

    let idle = screenshot_packages(false);
    let updates = snapshot(&view(&idle, None), &config);
    std::fs::write(
        directory.join("updates.html"),
        screenshot_page(&updates, None),
    )
    .unwrap();

    let running = screenshot_packages(true);
    let activity = screenshot_activity(&running);
    let busy = snapshot(&view(&running, Some(&activity)), &config);
    std::fs::write(directory.join("batch.html"), screenshot_page(&busy, None)).unwrap();

    let release = crate::selfupdate::Release {
        version: semver::Version::new(0, 4, 0),
        asset_url: String::new(),
        sums_url: String::new(),
        sums_signature_url: String::new(),
    };
    let settings_view = View {
        self_update: SelfUpdate::Own {
            release: Some(&release),
            auto_update: true,
            log: false,
        },
        ..view(&idle, None)
    };
    let config = Config {
        auto_update: true,
        ..config
    };
    let settings = snapshot(&settings_view, &config);
    std::fs::write(
        directory.join("settings.html"),
        screenshot_page(&settings, Some("#settings")),
    )
    .unwrap();

    println!("window screenshot pages written to {}", directory.display());
}

#[test]
fn the_choco_one_prompt_switch_carries_the_setting_on_windows() {
    let mut config = config();
    config.choco_one_prompt = true;

    assert_eq!(
        snapshot(&view(&[], None), &config)
            .switches
            .get("choco-one-prompt"),
        Some(&true)
    );
}

#[test]
fn the_settings_call_it_the_menu_bar_on_a_mac_and_the_tray_everywhere_else() {
    let mac = snapshot_on(&view(&[], None), &config(), "macos").wording;
    let linux = snapshot_on(&view(&[], None), &config(), "linux").wording;

    assert_eq!(mac.monochrome_label, "Monochrome menu bar icon");
    assert!(mac.autostart_note.starts_with("Starts in the menu bar "));
    assert_eq!(linux.monochrome_label, "Monochrome tray icon");
    assert!(linux.autostart_note.starts_with("Starts in the tray "));
}

#[test]
fn only_windows_is_told_that_silent_updates_still_ask_for_an_administrator() {
    let wording = |os| snapshot_on(&view(&[], None), &config(), os).wording;

    assert!(wording("windows")
        .silent_note
        .contains("Windows still asks"));
    assert!(!wording("macos").silent_note.contains("Windows"));
    assert!(!wording("linux").silent_note.contains("Windows"));
}

#[test]
fn a_platform_without_choco_has_no_choco_one_prompt_switch() {
    let snapshot = snapshot_on(&view(&[], None), &config(), "linux");

    assert_eq!(snapshot.switches.get("choco-one-prompt"), None);
}

#[test]
fn the_winget_one_prompt_switch_carries_the_setting_on_windows_only() {
    let mut config = config();
    config.winget_one_prompt = true;

    assert_eq!(
        snapshot(&view(&[], None), &config)
            .switches
            .get("winget-one-prompt"),
        Some(&true)
    );
    assert_eq!(
        snapshot_on(&view(&[], None), &config, "linux")
            .switches
            .get("winget-one-prompt"),
        None
    );
}

#[test]
fn a_winget_row_says_one_prompt_covers_the_batch_when_that_setting_is_on() {
    let mut config = config();
    config.winget_one_prompt = true;
    let packages = vec![outdated("Git.Git", SourceKind::Winget, "2.47.1")];
    let snapshot = snapshot(&view(&packages, None), &config);

    let elevation = snapshot.packages[0].elevation.unwrap();
    assert_eq!(elevation.label, "asks for admin");
    assert!(
        elevation
            .detail
            .contains("once for all the winget updates in a batch"),
        "{}",
        elevation.detail
    );
}

#[test]
fn a_winget_row_warns_that_it_may_ask_for_an_administrator() {
    let packages = vec![outdated("Git.Git", SourceKind::Winget, "2.47.1")];
    let snapshot = snapshot(&view(&packages, None), &config());

    let elevation = snapshot.packages[0].elevation.unwrap();
    assert_eq!(elevation.label, "may ask for admin");
    assert!(
        elevation.detail.contains("whole machine"),
        "{}",
        elevation.detail
    );
}

#[test]
fn a_choco_row_says_windows_asks_once_per_package_by_default() {
    let packages = vec![outdated("git", SourceKind::Choco, "2.47.1")];
    let snapshot = snapshot(&view(&packages, None), &config());

    let elevation = snapshot.packages[0].elevation.unwrap();
    assert_eq!(elevation.label, "asks for admin");
    assert!(
        elevation.detail.contains("once for each choco update"),
        "{}",
        elevation.detail
    );
}

#[test]
fn a_choco_row_says_one_prompt_covers_the_batch_when_that_setting_is_on() {
    let mut config = config();
    config.choco_one_prompt = true;
    let packages = vec![outdated("git", SourceKind::Choco, "2.47.1")];
    let snapshot = snapshot(&view(&packages, None), &config);

    let elevation = snapshot.packages[0].elevation.unwrap();
    assert!(
        elevation
            .detail
            .contains("once for all the choco updates in a batch"),
        "{}",
        elevation.detail
    );
}

#[test]
fn a_source_that_never_needs_an_administrator_carries_no_warning() {
    let packages = vec![outdated("prettier", SourceKind::Npm, "3.0.0")];
    let snapshot = snapshot(&view(&packages, None), &config());

    assert_eq!(snapshot.packages[0].elevation, None);
    let npm = snapshot
        .sources
        .iter()
        .find(|row| row.label == "npm")
        .unwrap();
    assert_eq!(npm.elevation, None);
}

#[test]
fn the_settings_rows_for_winget_and_choco_carry_the_same_warning_as_their_packages() {
    let snapshot = snapshot(&view(&[], None), &config());
    let labels: Vec<(&str, &str)> = snapshot
        .sources
        .iter()
        .filter_map(|row| row.elevation.map(|elevation| (row.label, elevation.label)))
        .collect();

    assert_eq!(
        labels,
        vec![("winget", "may ask for admin"), ("choco", "asks for admin")]
    );
}

const PRIMARY: Screen = ((0, 0), (1920, 1080));
const LEFT_OF_PRIMARY: Screen = ((-1280, 0), (1280, 1024));

#[test]
fn a_saved_position_inside_a_connected_screen_is_kept() {
    assert!(on_a_screen((200, 150), &[PRIMARY]));
}

#[test]
fn a_position_left_over_from_a_disconnected_monitor_is_rejected() {
    assert!(!on_a_screen((2500, 100), &[PRIMARY]));
}

#[test]
fn the_windows_minimised_position_is_rejected() {
    assert!(!on_a_screen((-32000, -32000), &[PRIMARY, LEFT_OF_PRIMARY]));
}

#[test]
fn a_screen_with_a_negative_origin_accepts_points_inside_it() {
    assert!(on_a_screen((-1000, 200), &[PRIMARY, LEFT_OF_PRIMARY]));
    assert!(!on_a_screen((-1000, 200), &[PRIMARY]));
}

#[test]
fn no_connected_screens_accepts_no_position() {
    assert!(!on_a_screen((0, 0), &[]));
}

#[test]
fn check_now_is_switched_off_only_while_a_check_runs() {
    let checking = Activity::Checking {
        step: CheckStep::Starting,
    };
    let during = snapshot(&view(&[], Some(&checking)), &config());

    assert!(during.checking);
    assert!(during.busy);
}

#[test]
fn the_page_has_exactly_one_control_for_every_switch() {
    for switch in SWITCHES {
        let control = format!("data-switch=\"{}\"", switch.id());
        assert_eq!(UI.matches(&control).count(), 1, "{control}");
    }
    assert_eq!(UI.matches("data-switch=\"").count(), SWITCHES.len());
}
