use super::*;
use crate::model::PackageRef;

fn installed(name: &str, version: &str) -> Installed {
    Installed::new(name, version, SourceKind::Npm)
}

fn available(pairs: &[(&str, &str)]) -> Latest {
    Latest {
        npm: pairs
            .iter()
            .map(|(name, version)| (name.to_string(), Version::parse(version).unwrap()))
            .collect(),
        ..Latest::default()
    }
}

fn on_pypi(pairs: &[(&str, &str)]) -> Latest {
    Latest {
        pypi: pairs
            .iter()
            .map(|(name, version)| (name.to_string(), (*version).to_string()))
            .collect(),
        ..Latest::default()
    }
}

fn from_pipx(name: &str, version: &str) -> Installed {
    Installed::new(name, version, SourceKind::Pipx)
}

#[test]
fn a_newer_registry_version_marks_the_package_outdated() {
    let package = classify(
        installed("@salesforce/cli", "2.145.6"),
        &Config::default(),
        &available(&[("@salesforce/cli", "2.146.3")]),
    );
    assert_eq!(
        package.status,
        Status::Outdated {
            latest: "2.146.3".to_string()
        }
    );
}

#[test]
fn versions_compare_numerically_not_as_strings() {
    let package = classify(
        installed("prettier", "2.9.0"),
        &Config::default(),
        &available(&[("prettier", "2.10.0")]),
    );
    assert_eq!(
        package.status,
        Status::Outdated {
            latest: "2.10.0".to_string()
        }
    );
}

#[test]
fn an_installed_prerelease_ahead_of_latest_is_not_outdated() {
    let package = classify(
        installed("@salesforce/cli", "2.147.7-rc.0"),
        &Config::default(),
        &available(&[("@salesforce/cli", "2.146.3")]),
    );
    assert_eq!(package.status, Status::Current);
}

#[test]
fn an_equal_version_is_current() {
    let package = classify(
        installed("prettier", "3.9.6"),
        &Config::default(),
        &available(&[("prettier", "3.9.6")]),
    );
    assert_eq!(package.status, Status::Current);
}

#[test]
fn a_package_missing_from_the_registry_reply_is_unknown_not_current() {
    let package = classify(
        installed("prettier", "3.9.6"),
        &Config::default(),
        &available(&[]),
    );
    assert_eq!(package.status, Status::Unknown);
}

#[test]
fn ignored_packages_are_never_flagged_even_when_behind() {
    let package = classify(
        installed("npm", "12.0.2"),
        &Config::default(),
        &available(&[("npm", "99.0.0")]),
    );
    assert_eq!(package.status, Status::Ignored);
}

#[test]
fn ignored_packages_are_not_looked_up() {
    let items = vec![installed("npm", "12.0.2"), installed("prettier", "3.9.6")];
    assert_eq!(
        lookup_names(&items, &Config::default(), Catalog::Npm),
        vec!["prettier".to_string()]
    );
}

#[test]
fn the_same_name_from_two_sources_is_looked_up_once() {
    let items = vec![
        installed("typescript", "7.0.2"),
        Installed::new("typescript", "5.9.3", SourceKind::Bun),
    ];
    assert_eq!(
        lookup_names(&items, &Config::default(), Catalog::Npm),
        vec!["typescript".to_string()]
    );
}

#[test]
fn a_failed_release_lookup_leaves_the_report_without_one() {
    assert_eq!(look_up_release(Err("no network".into())), None);
}

#[test]
fn a_successful_release_lookup_is_carried_in_the_report() {
    let release = crate::selfupdate::Release {
        version: Version::parse("0.2.0").unwrap(),
        asset_url: "https://example.test/exe".to_string(),
        sums_url: "https://example.test/sha".to_string(),
        sums_signature_url: "https://example.test/sig".to_string(),
    };
    assert_eq!(look_up_release(Ok(Some(release.clone()))), Some(release));
}

#[test]
fn a_failed_package_check_still_carries_the_release() {
    let release = crate::selfupdate::Release {
        version: Version::parse("0.2.0").unwrap(),
        asset_url: "https://example.test/exe".to_string(),
        sums_url: "https://example.test/sha".to_string(),
        sums_signature_url: "https://example.test/sig".to_string(),
    };
    let report = Report {
        packages: Err("npm is not installed".into()),
        skipped: Vec::new(),
        refreshed: Vec::new(),
        release: Some(release.clone()),
    };
    assert!(report.packages.is_err());
    assert_eq!(report.release, Some(release));
}

#[test]
fn a_self_reporting_source_is_never_looked_up_in_the_npm_registry() {
    let items = vec![
        installed("prettier", "3.9.6"),
        Installed::new("Git.Git", "2.44.0", SourceKind::Winget),
    ];

    assert_eq!(
        lookup_names(&items, &Config::default(), Catalog::Npm),
        vec!["prettier".to_string()]
    );
}

#[test]
fn a_self_reported_upgrade_is_the_outdated_version() {
    let package = classify(
        Installed::new("Git.Git", "2.44.0", SourceKind::Winget)
            .with_available(Some("2.47.1".to_string())),
        &Config::default(),
        &Latest::default(),
    );

    assert_eq!(
        package.status,
        Status::Outdated {
            latest: "2.47.1".to_string()
        }
    );
}

#[test]
fn a_self_reporting_source_without_an_upgrade_is_current_not_unknown() {
    let package = classify(
        Installed::new("Git.Git", "2.44.0", SourceKind::Winget),
        &Config::default(),
        &Latest::default(),
    );

    assert_eq!(package.status, Status::Current);
}

#[test]
fn a_version_the_registry_answered_for_but_npm_reported_oddly_is_unknown() {
    let package = classify(
        Installed::new("prettier", "not-a-version", SourceKind::Npm),
        &Config::default(),
        &available(&[("prettier", "3.9.6")]),
    );

    assert_eq!(package.status, Status::Unknown);
}

#[test]
fn a_pipx_tool_behind_the_feed_is_outdated() {
    let package = classify(
        from_pipx("black", "24.9.0"),
        &Config::default(),
        &on_pypi(&[("black", "24.10.0")]),
    );

    assert_eq!(
        package.status,
        Status::Outdated {
            latest: "24.10.0".to_string()
        }
    );
}

#[test]
fn a_pipx_tool_at_the_newest_release_is_current() {
    let package = classify(
        from_pipx("black", "24.10.0"),
        &Config::default(),
        &on_pypi(&[("black", "24.10.0")]),
    );

    assert_eq!(package.status, Status::Current);
}

#[test]
fn a_pipx_tool_the_feed_did_not_answer_for_is_unknown_not_current() {
    let package = classify(
        from_pipx("black", "24.9.0"),
        &Config::default(),
        &on_pypi(&[]),
    );

    assert_eq!(package.status, Status::Unknown);
}

#[test]
fn a_pipx_tool_on_a_prerelease_is_unknown_rather_than_wrongly_outdated() {
    let package = classify(
        from_pipx("black", "25.1.0rc1"),
        &Config::default(),
        &on_pypi(&[("black", "24.10.0")]),
    );

    assert_eq!(package.status, Status::Unknown);
}

#[test]
fn pipx_tools_are_looked_up_on_pypi_and_never_in_the_npm_registry() {
    let items = vec![installed("prettier", "3.9.6"), from_pipx("black", "24.9.0")];

    assert_eq!(
        lookup_names(&items, &Config::default(), Catalog::Npm),
        vec!["prettier".to_string()]
    );
    assert_eq!(
        lookup_names(&items, &Config::default(), Catalog::PyPi),
        vec!["black".to_string()]
    );
}

#[test]
fn an_app_whose_local_index_is_ahead_is_outdated() {
    let package = classify(
        Installed::new("bun", "1.3.3", SourceKind::Scoop).with_available(Some("1.4.2".to_string())),
        &Config::default(),
        &Latest::default(),
    );

    assert_eq!(
        package.status,
        Status::Outdated {
            latest: "1.4.2".to_string()
        }
    );
}

#[test]
fn an_app_matching_its_local_index_is_current() {
    let package = classify(
        Installed::new("bun", "1.4.2", SourceKind::Scoop).with_available(Some("1.4.2".to_string())),
        &Config::default(),
        &Latest::default(),
    );

    assert_eq!(package.status, Status::Current);
}

#[test]
fn an_app_with_no_local_index_entry_is_unknown_not_current() {
    let package = classify(
        Installed::new("bun", "1.4.2", SourceKind::Scoop),
        &Config::default(),
        &Latest::default(),
    );

    assert_eq!(package.status, Status::Unknown);
}

struct Listed {
    kind: SourceKind,
    reply: std::result::Result<Vec<&'static str>, &'static str>,
}

impl PackageSource for Listed {
    fn kind(&self) -> SourceKind {
        self.kind
    }

    fn installed(&self) -> Result<Vec<Installed>> {
        match &self.reply {
            Ok(names) => Ok(names
                .iter()
                .map(|name| Installed::new(*name, "1.0.0", self.kind))
                .collect()),
            Err(error) => Err((*error).into()),
        }
    }

    fn update_command(&self, _name: &str, _version: &str) -> Option<std::process::Command> {
        None
    }

    fn uninstall_command(&self, _name: &str) -> Option<std::process::Command> {
        None
    }
}

fn listed(
    kind: SourceKind,
    reply: std::result::Result<Vec<&'static str>, &'static str>,
) -> Box<dyn PackageSource> {
    Box::new(Listed { kind, reply })
}

#[test]
fn a_source_that_cannot_be_listed_does_not_hide_the_others() {
    let sources = vec![
        listed(
            SourceKind::Npm,
            Err("EOF while parsing a value at line 1 column 0"),
        ),
        listed(SourceKind::Cargo, Ok(vec!["ripgrep"])),
        listed(SourceKind::Go, Ok(vec!["gopls"])),
    ];

    let listing = collect(&sources, &|_| {}).unwrap();
    let names: Vec<&str> = listing
        .installed
        .iter()
        .map(|item| item.name.as_str())
        .collect();

    assert_eq!(names, ["gopls", "ripgrep"]);
    assert_eq!(
        listing.skipped,
        ["npm: EOF while parsing a value at line 1 column 0"]
    );
}

#[test]
fn the_check_fails_only_when_no_source_could_be_listed() {
    let sources = vec![
        listed(
            SourceKind::Npm,
            Err("EOF while parsing a value at line 1 column 0"),
        ),
        listed(SourceKind::Pnpm, Err("pnpm crashed")),
    ];

    let error = collect(&sources, &|_| {}).err().unwrap().to_string();

    assert!(error.contains("npm: EOF while parsing"), "{error}");
    assert!(error.contains("pnpm: pnpm crashed"), "{error}");
}

#[test]
fn sources_that_list_nothing_without_failing_are_an_empty_success() {
    let sources = vec![
        listed(SourceKind::Npm, Ok(Vec::new())),
        listed(SourceKind::Cargo, Ok(Vec::new())),
    ];

    let listing = collect(&sources, &|_| {}).unwrap();

    assert_eq!(listing.installed, [] as [crate::model::Installed; 0]);
    assert_eq!(listing.skipped, [] as [String; 0]);
}

#[test]
fn an_install_ahead_of_its_resolved_version_is_current_not_a_downgrade() {
    let package = classify(
        Installed::new(
            "golang.org/x/tools/gopls",
            "1.2.1-0.20240101000000-abcdef123456",
            SourceKind::Go,
        )
        .with_available(Some("1.2.0".to_string())),
        &Config::default(),
        &Latest::default(),
    );

    assert_eq!(package.status, Status::Current);
}

#[test]
fn a_resolved_version_that_cannot_be_compared_still_reads_outdated() {
    let package = classify(
        Installed::new("ffmpeg", "7.1_1", SourceKind::Brew)
            .with_available(Some("7.1_2".to_string())),
        &Config::default(),
        &Latest::default(),
    );

    assert_eq!(
        package.status,
        Status::Outdated {
            latest: "7.1_2".to_string()
        }
    );
}

#[test]
fn an_unreachable_registry_is_skipped_instead_of_failing_the_check() {
    let mut skipped = Vec::new();

    let found: HashMap<String, String> = reachable(
        Err("registry.npmjs.org could not be reached".into()),
        &mut skipped,
    );

    assert!(found.is_empty());
    assert_eq!(skipped, ["registry.npmjs.org could not be reached"]);
}

#[test]
fn a_package_installed_from_outside_its_registry_is_never_looked_up_or_offered() {
    let linked = installed("internal-tool", "1.0.0").with_external(true);
    let mut latest = Latest::default();
    latest.npm.insert(
        "internal-tool".to_string(),
        Version::parse("99.0.0").unwrap(),
    );

    assert_eq!(
        lookup_names(
            std::slice::from_ref(&linked),
            &Config::default(),
            Catalog::Npm
        ),
        [] as [String; 0]
    );
    assert_eq!(
        classify(linked, &Config::default(), &latest).status,
        Status::Unknown
    );
}

#[test]
fn a_skill_marked_external_reads_unknown_and_an_offered_hash_reads_outdated() {
    let unchecked =
        Installed::new("n8n-loops-official", "1111111", SourceKind::Skills).with_external(true);
    let changed = Installed::new("n8n-agents-official", "cf295b0", SourceKind::Skills)
        .with_available(Some("9d1e4a2".to_string()));
    let latest = Latest::default();

    assert_eq!(
        classify(unchecked, &Config::default(), &latest).status,
        Status::Unknown
    );
    assert_eq!(
        classify(changed, &Config::default(), &latest).status,
        Status::Outdated {
            latest: "9d1e4a2".to_string()
        }
    );
}

fn winget_package(name: &str, status: Status) -> Package {
    Package {
        asks_admin: false,
        name: name.to_string(),
        current: "Unknown".to_string(),
        source: SourceKind::Winget,
        status,
    }
}

#[test]
fn a_winget_package_with_no_version_to_compare_is_ignored_on_its_own() {
    let mut config = Config::default();
    let mut packages = vec![
        winget_package("Vendor.Tool", Status::Unknown),
        winget_package("Other.Tool", Status::Current),
    ];

    assert!(ignore_unversioned(&mut packages, &mut config));

    assert_eq!(packages[0].status, Status::Ignored);
    assert_eq!(packages[1].status, Status::Current);
    assert!(config.is_ignored(&PackageRef::new("Vendor.Tool", SourceKind::Winget)));
    assert!(!config.is_ignored(&PackageRef::new("Other.Tool", SourceKind::Winget)));
}

#[test]
fn an_unknown_package_from_another_source_is_never_ignored_on_its_own() {
    let mut config = Config::default();
    let mut packages = vec![Package {
        asks_admin: false,
        source: SourceKind::Npm,
        ..winget_package("left-pad", Status::Unknown)
    }];

    assert!(!ignore_unversioned(&mut packages, &mut config));

    assert_eq!(packages[0].status, Status::Unknown);
    assert!(!config.is_ignored(&PackageRef::new("left-pad", SourceKind::Npm)));
}

#[test]
fn a_winget_package_the_user_unignored_stays_unignored() {
    let mut config = Config::default();
    let mut packages = vec![winget_package("Vendor.Tool", Status::Unknown)];
    ignore_unversioned(&mut packages, &mut config);
    config.set_ignored(&PackageRef::new("Vendor.Tool", SourceKind::Winget), false);
    let mut rechecked = vec![winget_package("Vendor.Tool", Status::Unknown)];

    assert!(!ignore_unversioned(&mut rechecked, &mut config));

    assert_eq!(rechecked[0].status, Status::Unknown);
    assert!(!config.is_ignored(&PackageRef::new("Vendor.Tool", SourceKind::Winget)));
}

#[test]
fn a_package_that_changed_during_the_listing_is_reported_from_and_to() {
    let items = vec![
        Installed::new("pdf", "e4f5g6h", SourceKind::Skills)
            .with_previous(Some("a1b2c3d".to_string())),
        Installed::new("docx", "0c9d8e7", SourceKind::Skills),
    ];

    assert_eq!(refreshed(&items), ["pdf a1b2c3d → e4f5g6h"]);
}

#[test]
fn each_source_is_announced_before_it_is_listed() {
    let sources = vec![
        listed(SourceKind::Npm, Err("npm crashed")),
        listed(SourceKind::Skills, Ok(vec!["pdf"])),
    ];
    let announced = std::cell::RefCell::new(Vec::new());

    collect(&sources, &|source| announced.borrow_mut().push(source)).unwrap();

    assert_eq!(
        announced.into_inner(),
        [
            CheckStep::Listing(SourceKind::Npm),
            CheckStep::Listing(SourceKind::Skills)
        ]
    );
}
