use super::*;

#[test]
fn defaults_ignore_the_self_updating_packages() {
    let config = Config::default();
    assert!(config.is_ignored(&PackageRef::new("npm", SourceKind::Npm)));
    assert!(config.is_ignored(&PackageRef::new(
        "@anthropic-ai/claude-code",
        SourceKind::Npm
    )));
    assert!(!config.is_ignored(&PackageRef::new("prettier", SourceKind::Npm)));
}

#[test]
fn round_trips_through_json() {
    let config = Config {
        check_interval_hours: 12,
        last_notified: vec!["npm:prettier@3.10.0".to_string()],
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
            winget: false,
            choco: false,
            skills: false,
        },
        ..Default::default()
    };

    let body = serde_json::to_string(&config).unwrap();
    let restored: Config = serde_json::from_str(&body).unwrap();

    assert_eq!(restored.check_interval_hours, 12);
    assert_eq!(restored.last_notified, config.last_notified);
    assert!(!restored.sources.bun);
    assert!(restored.sources.npm);
}

#[test]
fn missing_fields_fall_back_to_defaults() {
    let restored: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(restored.check_interval_hours, 6);
    assert!(restored.sources.npm);
    assert!(restored.sources.bun);
}

#[test]
fn an_explicit_empty_ignore_list_is_respected() {
    let restored: Config = serde_json::from_str(r#"{"ignore":[]}"#).unwrap();
    assert!(!restored.is_ignored(&PackageRef::new("npm", SourceKind::Npm)));
}

#[test]
fn interval_never_collapses_to_zero() {
    let config = Config {
        check_interval_hours: 0,
        ..Default::default()
    };
    assert_eq!(config.interval(), Duration::from_hours(1));
}

#[test]
fn ignoring_the_same_package_twice_does_not_duplicate_the_entry() {
    let mut config = Config::default();
    config.set_ignored(&PackageRef::new("prettier", SourceKind::Npm), true);
    config.set_ignored(&PackageRef::new("prettier", SourceKind::Npm), true);

    assert_eq!(
        config
            .ignore
            .iter()
            .filter(|name| *name == "npm:prettier")
            .count(),
        1
    );
    assert!(config.is_ignored(&PackageRef::new("prettier", SourceKind::Npm)));
}

#[test]
fn un_ignoring_a_package_that_was_never_ignored_changes_nothing() {
    let mut config = Config::default();
    let before = config.ignore.clone();
    config.set_ignored(&PackageRef::new("prettier", SourceKind::Npm), false);

    assert_eq!(config.ignore, before);
}

#[test]
fn un_ignoring_removes_only_the_named_package() {
    let mut config = Config::default();
    config.set_ignored(&PackageRef::new("npm", SourceKind::Npm), false);

    assert!(!config.is_ignored(&PackageRef::new("npm", SourceKind::Npm)));
    assert!(config.is_ignored(&PackageRef::new(
        "@anthropic-ai/claude-code",
        SourceKind::Npm
    )));
}

#[test]
fn self_updating_is_off_until_it_is_asked_for() {
    let config = Config::default();
    assert!(!config.auto_update);
    assert_eq!(config.last_self_notice, None);
}

#[test]
fn an_older_config_file_without_the_new_fields_still_loads() {
    let raw = r#"{"check_interval_hours":3,"ignore":["npm"]}"#;
    let config: Config = serde_json::from_str(raw).unwrap();
    assert_eq!(config.check_interval_hours, 3);
    assert!(!config.auto_update);
    assert!(!config.monochrome_icon);
}

#[test]
fn saving_replaces_the_file_whole_and_leaves_no_staging_file_behind() {
    let dir = std::env::temp_dir().join("globlin-atomic-save");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("globlin.json");
    std::fs::write(
        &path,
        "{ \"old\": true, \"padding\": \"a much longer earlier body\" }",
    )
    .unwrap();

    replace_atomically(&path, "{}").unwrap();

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
    assert!(!dir.join("globlin.json.tmp").exists());
}

#[test]
fn only_the_sources_whose_one_prompt_switch_is_on_share_a_prompt() {
    let mut config = Config::default();
    assert_eq!(
        config.one_prompt_kinds(),
        [] as [crate::model::SourceKind; 0]
    );

    config.winget_one_prompt = true;
    assert_eq!(config.one_prompt_kinds(), vec![SourceKind::Winget]);

    config.choco_one_prompt = true;
    assert_eq!(
        config.one_prompt_kinds(),
        vec![SourceKind::Choco, SourceKind::Winget]
    );
}

#[test]
fn ignoring_a_package_in_one_source_leaves_the_same_name_in_another_source_alone() {
    let mut config = Config::default();
    config.set_ignored(&PackageRef::new("prettier", SourceKind::Npm), true);

    assert!(config.is_ignored(&PackageRef::new("prettier", SourceKind::Npm)));
    assert!(!config.is_ignored(&PackageRef::new("prettier", SourceKind::Pnpm)));
}

#[test]
fn a_bare_legacy_entry_ignores_the_name_in_every_source() {
    let config = Config {
        ignore: vec!["prettier".to_string()],
        ..Default::default()
    };

    assert!(config.is_ignored(&PackageRef::new("prettier", SourceKind::Npm)));
    assert!(config.is_ignored(&PackageRef::new("prettier", SourceKind::Pnpm)));
}

#[test]
fn un_ignoring_removes_both_the_bare_and_the_scoped_entry() {
    let mut config = Config {
        ignore: vec!["prettier".to_string(), "npm:prettier".to_string()],
        ..Default::default()
    };
    config.set_ignored(&PackageRef::new("prettier", SourceKind::Npm), false);

    assert_eq!(config.ignore, [] as [String; 0]);
}

#[test]
fn ignored_in_strips_the_source_prefix_and_keeps_bare_entries() {
    let config = Config {
        ignore: vec![
            "npm:prettier".to_string(),
            "pnpm:eslint".to_string(),
            "tsc".to_string(),
        ],
        ..Default::default()
    };

    assert_eq!(
        config.ignored_in(SourceKind::Npm),
        ["prettier", "pnpm:eslint", "tsc"]
    );
}

#[test]
fn a_config_file_that_cannot_be_replaced_is_an_error_not_a_save_somewhere_it_is_never_read() {
    let dir = std::env::temp_dir().join("globlin-shadowed-config");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(dir.join("globlin.json.tmp")).unwrap();
    let live = dir.join("globlin.json");
    let fallback = dir.join("fallback.json");
    std::fs::write(&live, "{}").unwrap();

    assert!(save_to(&[live, fallback.clone()], "{}").is_err());
    assert!(!fallback.exists());

    save_to(&[dir.join("missing/globlin.json"), fallback.clone()], "{}").unwrap();
    assert!(fallback.exists());
}

#[test]
fn every_switch_flips_its_own_setting_and_no_other() {
    for switch in SWITCHES {
        let before = Config::default();
        let mut after = Config::default();
        after.flip(switch);

        let changed: Vec<Switch> = SWITCHES
            .into_iter()
            .filter(|each| before.is_on(*each) != after.is_on(*each))
            .collect();

        assert_eq!(changed, [switch]);
        assert_eq!(Switch::from_id(switch.id()), Some(switch));
    }
}
