use super::*;

const TABLE: &str = "Name                 Id                     Version      Available    Source
---------------------------------------------------------------------------
Git                  Git.Git                2.44.0       2.47.1       winget
Microsoft Edge       Microsoft.Edge         120.0.1                   winget
Node.js              OpenJS.NodeJS          22.11.0      24.1.0       winget
";

const WITHOUT_AVAILABLE: &str = "Name             Id               Version      Source
------------------------------------------------------
Git              Git.Git          2.44.0       winget
";

#[test]
fn the_id_is_the_key_not_the_display_name() {
    let installed = parse_table(TABLE);
    let names: Vec<&str> = installed.iter().map(|item| item.name.as_str()).collect();

    assert_eq!(names, vec!["Git.Git", "Microsoft.Edge", "OpenJS.NodeJS"]);
}

fn arguments(command: &Command) -> Vec<String> {
    command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

const CODES: &str = r"C:\data\winget-codes.txt";

fn winget() -> Winget {
    Winget {
        command: PathBuf::from("winget"),
        shell: None,
    }
}

fn elevating_winget() -> Winget {
    Winget {
        command: PathBuf::from(r"C:\Users\me\AppData\Local\Microsoft\WindowsApps\winget.exe"),
        shell: Some(PathBuf::from("powershell")),
    }
}

fn script(command: &Command) -> String {
    let arguments = arguments(command);
    assert_eq!(
        arguments[..3],
        ["-NoProfile", "-NonInteractive", "-Command"]
    );
    arguments[3].clone()
}

#[test]
fn the_upgrade_names_the_exact_id_and_never_waits_for_an_answer() {
    assert_eq!(
        arguments(&winget().upgrade("Git.Git", false)),
        vec![
            "upgrade",
            "--id",
            "Git.Git",
            "--exact",
            "--silent",
            "--disable-interactivity",
            "--accept-source-agreements",
            "--accept-package-agreements",
        ]
    );
}

#[test]
fn the_uninstall_names_the_exact_id_even_for_an_entry_winget_only_found_in_the_registry() {
    assert_eq!(
        arguments(
            &winget()
                .uninstall_command(r"ARP\Machine\X64\{ABC}")
                .unwrap()
        ),
        vec![
            "uninstall",
            "--id",
            r"ARP\Machine\X64\{ABC}",
            "--exact",
            "--silent",
            "--disable-interactivity",
            "--accept-source-agreements",
        ]
    );
}

#[test]
fn globlin_itself_is_left_out_so_it_can_never_uninstall_or_overwrite_itself() {
    let table = "Name        Id                                                    Version  Source
---------------------------------------------------------------------------------------
Globlin     ARP\\User\\X64\\{380BD341-81C1-4AC3-AA2E-BC70BE5CC8F7}_is1   0.4.9
Git         Git.Git                                               2.44.0   winget
";
    let names: Vec<String> = parse_table(table)
        .into_iter()
        .map(|item| item.name)
        .collect();

    assert_eq!(names, vec!["Git.Git"]);
}

#[test]
fn the_available_column_becomes_the_reported_upgrade() {
    let installed = parse_table(TABLE);

    assert_eq!(installed[0].version, "2.44.0");
    assert_eq!(installed[0].available.as_deref(), Some("2.47.1"));
    assert_eq!(installed[0].source, SourceKind::Winget);
}

#[test]
fn a_blank_available_cell_means_the_package_is_not_behind() {
    let installed = parse_table(TABLE);

    assert_eq!(installed[1].name, "Microsoft.Edge");
    assert_eq!(installed[1].available, None);
}

#[test]
fn a_table_without_an_available_column_reports_no_upgrades() {
    let installed = parse_table(WITHOUT_AVAILABLE);

    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].name, "Git.Git");
    assert_eq!(installed[0].available, None);
}

#[test]
fn versions_that_are_not_semver_survive_the_parse() {
    let table = "Name    Id           Version        Available      Source
------------------------------------------------------------
Thing   Some.Thing   1.2.3.4        2024.01.15     winget
";
    let installed = parse_table(table);

    assert_eq!(installed[0].version, "1.2.3.4");
    assert_eq!(installed[0].available.as_deref(), Some("2024.01.15"));
}

#[test]
fn progress_noise_before_the_header_is_ignored() {
    let noisy = format!("  -\n  \\\n  |\n{TABLE}");

    assert_eq!(parse_table(&noisy).len(), 3);
}

#[test]
fn output_without_a_table_is_empty_not_a_panic() {
    assert_eq!(
        parse_table("No installed package found matching input criteria."),
        [] as [crate::model::Installed; 0]
    );
    assert_eq!(parse_table(""), [] as [crate::model::Installed; 0]);
}

#[test]
fn a_byte_order_mark_does_not_hide_the_first_column() {
    let installed = parse_table(&format!("\u{feff}{TABLE}"));

    assert_eq!(installed[0].name, "Git.Git");
}

#[test]
#[ignore = "runs the real winget: cargo test -- --ignored --exact source::winget::tests::the_real_winget_listing_still_has_the_shape_the_parser_expects"]
fn the_real_winget_listing_still_has_the_shape_the_parser_expects() {
    let installed = Winget::new().unwrap().installed().unwrap();

    assert!(!installed.is_empty(), "winget listed nothing at all");
    assert!(installed
        .iter()
        .all(|item| !item.name.is_empty() && !item.version.is_empty()));
    assert!(installed
        .iter()
        .all(|item| item.source == SourceKind::Winget));
}

#[test]
fn an_installed_version_winget_cannot_determine_reads_unknown_and_is_never_offered() {
    let table = "Name       Id                 Version Available   Source
--------------------------------------------------------
Battle.net Blizzard.BattleNet Unknown 1.19.3.3219 winget
Git        Git.Git            2.44.0  2.47.1      winget
";
    let installed = parse_table(table);

    assert!(installed[0].external, "{:?}", installed[0]);
    assert!(!installed[1].external, "{:?}", installed[1]);
}

#[test]
fn a_registry_only_entry_without_a_version_is_left_out_because_nothing_can_ever_check_it() {
    let table = "Name        Id                                  Version Available   Source
--------------------------------------------------------------------------------
Dota 2      ARP\\Machine\\X64\\Steam App 570        Unknown
Battle.net  Blizzard.BattleNet                  Unknown 1.19.3.3219 winget
Tftpd64     ARP\\Machine\\X86\\Tftpd64              4.64
";
    let names: Vec<String> = parse_table(table)
        .into_iter()
        .map(|item| item.name)
        .collect();

    assert_eq!(
        names,
        vec!["Blizzard.BattleNet", r"ARP\Machine\X86\Tftpd64"]
    );
}

#[test]
fn the_install_folder_is_read_from_the_details_listing() {
    let details = r"Found Git [Git.Git]
Version: 2.56.0.2
Installed Scope: Machine
Installed Location: C:\Program Files\Git\
";

    assert_eq!(
        installed_location(details).as_deref(),
        Some(r"C:\Program Files\Git\")
    );
    assert_eq!(installed_location("Version: 1.0\n"), None);
    assert_eq!(installed_location("Installed Location: \n"), None);
}

#[test]
fn a_package_folder_is_matched_as_a_whole_folder_not_a_name_prefix() {
    assert_eq!(
        narrow_location(r"C:\Program Files\Git", &[]).as_deref(),
        Some(r"c:\program files\git\")
    );
}

#[test]
fn a_shared_folder_or_any_folder_above_one_is_never_used_to_find_programs() {
    let broad = [
        "C:",
        r"C:\Program Files",
        r"C:\Users\me\AppData\Local\Programs",
    ]
    .map(String::from);

    for location in [
        r"C:\",
        r"C:\Program Files\",
        r"C:\Users\",
        r"C:\Users\me\AppData\Local\Programs",
    ] {
        assert_eq!(narrow_location(location, &broad), None, "{location}");
    }
    assert!(narrow_location(r"C:\Users\me\AppData\Local\Programs\Obsidian\", &broad).is_some());
}

#[test]
fn a_package_winget_gives_no_folder_for_is_found_through_its_uninstaller() {
    let details = r"OBS Studio [XPFFH613W8V6LV]
Version: 32.2.2
Local Identifier: ARP\Machine\X86\OBS Studio
Installed Scope: Machine
";
    let reply = r#"
HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\OBS Studio
    UninstallString    REG_SZ    "C:\Program Files\obs-studio\uninstall.exe"
"#;

    assert_eq!(
        uninstaller_query(details).unwrap(),
        [
            "query",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\OBS Studio",
            "/v",
            "UninstallString",
            "/reg:32",
        ]
    );
    assert_eq!(
        uninstaller_query("Local Identifier: MSIX\\OpenAI.Codex_1\n"),
        None
    );
    assert_eq!(
        uninstaller_folder(reply, r"C:\WINDOWS").as_deref(),
        Some(r"C:\Program Files\obs-studio\")
    );
    assert_eq!(
        uninstaller_folder(
            r"  UninstallString  REG_SZ  C:\Tools\Foo\unins000.exe /SILENT",
            r"C:\WINDOWS"
        )
        .as_deref(),
        Some(r"C:\Tools\Foo\")
    );
}

#[test]
fn an_uninstaller_inside_windows_or_without_a_folder_names_no_package_folder() {
    for command in [
        r"MsiExec.exe /X{1D8E6291-B0D5-35EC-8441-6616F567A0F7}",
        r"C:\Windows\System32\msiexec.exe /X{1D8E6291}",
        r#""C:\windows\SysWOW64\rundll32.exe" foo.dll,Uninstall"#,
    ] {
        let reply = format!("    UninstallString    REG_SZ    {command}");
        assert_eq!(uninstaller_folder(&reply, r"C:\WINDOWS"), None, "{command}");
    }
    assert_eq!(
        uninstaller_folder(
            "ERROR: The system was unable to find the key",
            r"C:\WINDOWS"
        ),
        None
    );
}

#[test]
fn another_program_with_the_package_files_loaded_is_listed_closed_and_started_again() {
    let root = r"c:\program files\obs-studio\";

    for script in [
        running_script(root),
        close_script(root),
        started_by_user_script(root),
    ] {
        assert!(script.contains("$holder.Modules"), "{script}");
    }
    assert!(started_by_user_script(root).contains("$holders -contains $_.ProcessId"));
}

#[test]
fn a_running_service_from_the_package_folder_is_listed_and_marked_as_a_service() {
    let script = running_script(r"c:\program files\windowsapps\openai.codex_1_x64__x\");

    assert!(script.contains("Win32_Service"), "{script}");
    assert!(script.contains(SERVICE_SUFFIX), "{script}");
    assert!(script.contains(r"$root = 'c:\program files\windowsapps\openai.codex_1_x64__x\'"));
}

#[test]
fn closing_stops_the_services_before_the_programs_they_may_restart() {
    let script = close_script(r"c:\program files\git\");

    let services = script.find("Stop-Service").unwrap();
    let programs = script.find("Stop-Process").unwrap();
    assert!(services < programs, "{script}");
}

#[test]
fn the_close_script_survives_being_elevated_because_it_carries_no_double_quote() {
    assert!(!close_script(r"c:\program files\git\").contains('"'));
    assert!(!running_script(r"c:\program files\git\").contains('"'));
}

#[test]
fn only_programs_the_user_started_are_remembered_not_their_helpers_or_a_hosted_terminal() {
    let script = started_by_user_script(r"c:\program files\git\");

    assert!(
        script.contains("$inside.ProcessId -notcontains $_.ParentProcessId"),
        "{script}"
    );
    assert!(
        script.contains("$shell -contains $_.ParentProcessId"),
        "{script}"
    );
    assert!(script.contains("MainWindowHandle -ne 0"), "{script}");
    assert!(
        script.contains(r"$root = 'c:\program files\git\'"),
        "{script}"
    );
}

#[test]
fn a_program_is_remembered_with_the_arguments_it_was_started_with_but_not_its_own_path() {
    let script = started_by_user_script(r"c:\program files\obsidian\");

    assert!(
        script.contains(r"[string]$_.CommandLine -replace '^\s*(\x22[^\x22]*\x22|\S+)\s*', ''"),
        "{script}"
    );
    assert!(script.contains("$path + [char]9 + $arguments"), "{script}");
}

#[test]
fn a_packaged_app_is_started_again_through_its_app_id_because_its_folder_moves_with_the_version() {
    let script = started_by_user_script(r"c:\program files\windowsapps\openai.chatgpt_1_x64__x\");

    assert!(script.contains("Get-AppxPackageManifest"), "{script}");
    assert!(
        script.contains(r"'shell:AppsFolder\' + $package.PackageFamilyName + '!' + $app.Id"),
        "{script}"
    );
}

#[test]
fn every_program_is_started_again_even_when_one_of_them_fails() {
    let script = start_script(
        r"c:\program files\obsidian\",
        &[
            "C:\\Program Files\\Obsidian\\Obsidian.exe\t--hidden".to_string(),
            r"shell:AppsFolder\OpenAI.ChatGPT_x!App".to_string(),
            r"C:\it's\odd.exe".to_string(),
        ],
    );

    assert!(
        script.contains(
            "foreach ($entry in @('C:\\Program Files\\Obsidian\\Obsidian.exe\t--hidden', 'shell:AppsFolder\\OpenAI.ChatGPT_x!App', 'C:\\it''s\\odd.exe'))"
        ),
        "{script}"
    );
    assert!(
        script.contains("$program, $arguments = $entry -split [char]9, 2;"),
        "{script}"
    );
    assert!(script.contains("catch {"), "{script}");
    assert!(script.ends_with("exit $failed"), "{script}");
}

#[test]
fn a_program_whose_folder_moved_with_the_version_is_looked_up_by_name_under_the_package_folder() {
    let script = start_script(
        r"c:\users\me\appdata\local\discord\",
        &[r"C:\Users\me\AppData\Local\Discord\app-1.0.9\Discord.exe".to_string()],
    );

    assert!(
        script.contains(r"$root = 'c:\users\me\appdata\local\discord\';"),
        "{script}"
    );
    assert!(
        script.contains("Get-ChildItem -LiteralPath $root -Filter (Split-Path -Leaf $program)"),
        "{script}"
    );
    assert!(
        script.contains("if ($program -notlike 'shell:*')"),
        "{script}"
    );
}

#[test]
fn nothing_to_start_again_builds_no_command() {
    let location = r"c:\program files\obsidian\";

    assert!(elevating_winget().start_again(location, &[]).is_none());
    assert!(elevating_winget()
        .start_again(
            location,
            &[r"C:\Program Files\Obsidian\Obsidian.exe".to_string()]
        )
        .is_some());
}

#[test]
fn winget_exit_codes_that_are_not_a_broken_update_are_told_apart() {
    let code = |raw: u32| raw.cast_signed();

    assert_eq!(refusal_for(code(0x8A15_002B)), Some(Refusal::NotApplicable));
    assert_eq!(refusal_for(code(0x8A15_010C)), Some(Refusal::Cancelled));
    assert_eq!(refusal_for(code(0x8007_04C7)), Some(Refusal::Cancelled));
    assert_eq!(refusal_for(code(0x8A15_0102)), Some(Refusal::Busy));
    assert_eq!(refusal_for(code(0x8A15_0052)), Some(Refusal::InUse));
    assert_eq!(refusal_for(code(0x8A15_0003)), None);
    assert_eq!(refusal_for(1), None);
}

#[test]
fn one_prompt_upgrades_every_id_in_a_single_elevated_shell() {
    let script = script(
        &elevating_winget()
            .elevated_upgrade(&["GitHub.cli", "Obsidian.Obsidian"], &[], CODES)
            .unwrap(),
    );

    assert!(
        script.starts_with("$ErrorActionPreference = 'Stop';"),
        "{script}"
    );
    assert_eq!(script.matches("-Verb RunAs").count(), 1, "{script}");
    assert!(
        script.contains("foreach ($id in ''GitHub.cli'', ''Obsidian.Obsidian'')"),
        "{script}"
    );
    assert!(
        script.contains(
            r"& ''C:\Users\me\AppData\Local\Microsoft\WindowsApps\winget.exe'' upgrade --id $id --exact --silent"
        ),
        "{script}"
    );
}

#[test]
fn a_shared_run_hands_each_ids_exit_code_back_through_a_file_the_unelevated_shell_prints() {
    let winget = elevating_winget();
    let script = script(&winget.elevated_upgrade(&["Git.Git"], &[], CODES).unwrap());

    assert!(
        script.contains(
            r"Add-Content -LiteralPath ''C:\data\winget-codes.txt'' -Value ($id + '' '' + $LASTEXITCODE)"
        ),
        "{script}"
    );
    assert!(
        script.contains(
            r"if (Test-Path -LiteralPath 'C:\data\winget-codes.txt') { Get-Content -LiteralPath 'C:\data\winget-codes.txt'; Remove-Item -LiteralPath 'C:\data\winget-codes.txt' }; exit $run.ExitCode"
        ),
        "{script}"
    );
}

#[test]
fn each_id_in_a_shared_run_reads_its_own_exit_code_not_a_longer_id_sharing_its_prefix() {
    let stdout = "Git.GitLFS -1978335189\r\nGit.Git 0\r\nClickUp -1978335189\r\n";

    assert_eq!(reported_code(stdout, "Git.Git"), Some(0));
    assert_eq!(reported_code(stdout, "ClickUp"), Some(-1_978_335_189));
    assert_eq!(reported_code(stdout, "Logitech.GHUB"), None);
}

#[test]
fn a_shared_run_ends_with_a_refusal_code_only_when_every_failure_gave_that_same_code() {
    let script = script(
        &elevating_winget()
            .elevated_upgrade(&["Git.Git"], &[], CODES)
            .unwrap(),
    );

    assert!(
        script.contains("$shared = @($codes | Select-Object -Unique);"),
        "{script}"
    );
    assert!(
        script.contains(
            "if ($shared.Count -eq 1) { exit $shared[0] }; exit [int]($codes.Count -gt 0)"
        ),
        "{script}"
    );
}

#[test]
fn an_elevated_run_never_carries_a_double_quote_the_inner_shell_would_strip() {
    let script = script(
        &elevating_winget()
            .elevated_upgrade(&["Git.Git"], &[], CODES)
            .unwrap(),
    );

    assert!(!script.contains('"'), "{script}");
}

#[test]
fn an_id_with_a_plus_sign_is_upgraded_with_the_rest_of_the_batch() {
    let script = script(
        &elevating_winget()
            .elevated_upgrade(
                &[
                    "Microsoft.VCRedist.2013.x64",
                    "Microsoft.VCRedist.2015+.x64",
                ],
                &[],
                CODES,
            )
            .unwrap(),
    );

    assert!(
        script.contains(
            "foreach ($id in ''Microsoft.VCRedist.2013.x64'', ''Microsoft.VCRedist.2015+.x64'')"
        ),
        "{script}"
    );
}

#[test]
fn an_id_that_could_break_out_of_the_elevated_script_builds_no_command() {
    let winget = elevating_winget();

    assert!(winget
        .elevated_upgrade(&["Git.Git", "x'; Remove-Item C:\\; '"], &[], CODES)
        .is_none());
    assert!(winget
        .elevated_upgrade(&[r"ARP\Machine\X64\{GUID}"], &[], CODES)
        .is_none());
    assert!(winget.elevated_upgrade(&[], &[], CODES).is_none());
}

#[test]
fn without_powershell_there_is_no_shared_elevated_run() {
    assert!(winget()
        .elevated_upgrade(&["Git.Git"], &[], CODES)
        .is_none());
}

const DETAILS: &str = r"(1/4) WordCraft [ArtCraft.WordCraft]
Version: 0.18.1
Publisher: Learning Machines LLC [US]
Local Identifier: ARP\Machine\X64\{35218007-C526-4F81-AFED-5C5473D70655}
Installer Category: msi
Installed Scope: Machine
Available Upgrades:
  winget [0.19.1]
(2/4) 7-Zip 26.06 (x64) [7zip.7zip]
Version: 26.06
Installer Category: exe
Installed Scope: Machine
(3/4) Node.js [OpenJS.NodeJS]
Installer Category: msi
Installed Scope: User
(4/4) Affinity [Canva.Affinity]
Installer Category: msix
";

#[test]
fn only_an_msi_installed_for_every_user_is_upgraded_for_every_user() {
    assert_eq!(machine_wide_msis(DETAILS), vec!["ArtCraft.WordCraft"]);
    assert_eq!(
        arguments(&winget().upgrade("ArtCraft.WordCraft", true))[8..],
        ["--custom", "ALLUSERS=1"]
    );
}

#[test]
fn a_shared_run_keeps_a_machine_wide_msi_machine_wide_and_leaves_the_others_alone() {
    let script = script(
        &elevating_winget()
            .elevated_upgrade(
                &["Git.Git", "ArtCraft.WordCraft"],
                &["ArtCraft.WordCraft".into(), "Not.InThisBatch".into()],
                CODES,
            )
            .unwrap(),
    );

    assert!(
        script.contains("$everyone = @(''ArtCraft.WordCraft'');"),
        "{script}"
    );
    assert!(
        script.contains("if ($everyone -contains $id) { $scope = ''--custom'', ''ALLUSERS=1'' };"),
        "{script}"
    );
    assert!(
        script.contains("--accept-package-agreements @scope;"),
        "{script}"
    );
    assert!(!script.contains('"'), "{script}");
}

#[test]
fn a_folder_named_like_a_program_does_not_end_the_uninstaller_path() {
    assert_eq!(
        uninstaller_folder(
            r"  UninstallString  REG_SZ  C:\Tools\app.exe.dir\uninstall.exe /S",
            r"C:\WINDOWS"
        )
        .as_deref(),
        Some(r"C:\Tools\app.exe.dir\")
    );
}

#[test]
fn a_byte_order_mark_does_not_hide_the_first_machine_wide_msi() {
    assert_eq!(
        machine_wide_msis(&format!("\u{feff}{DETAILS}")),
        vec!["ArtCraft.WordCraft"]
    );
}
