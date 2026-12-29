use std::path::PathBuf;
use std::process::{Command, Output};

use super::change::Trouble;
use super::{
    find_on_path, hidden_command, listed, not_on_path, plain_name, quoted, run_listing,
    stdout_text, PackageSource,
};
use crate::diagnostics;
use crate::model::{Installed, Refusal, SourceKind};
use crate::Result;

const EXECUTABLE: &str = "winget";
const OWN_NAME: &str = "Globlin";
const UNKNOWN_VERSION: &str = "Unknown";
const REGISTRY_ONLY: &str = "ARP\\";

const SHELLS: [&str; 2] = ["powershell", "pwsh"];
const BROAD_DIRS: [&str; 9] = [
    "SystemDrive",
    "SystemRoot",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "ProgramData",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
];
const PROCESSES: &str = "Get-Process | Where-Object { $_.Path -and \
    $_.Path.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) }";
const SERVICES: &str = "Get-CimInstance Win32_Service | Where-Object { $_.State -eq 'Running' -and \
    $_.PathName -and $_.PathName.TrimStart([char]34).StartsWith($root, [StringComparison]::OrdinalIgnoreCase) }";
const SERVICE_SUFFIX: &str = " (service)";
const HOLDERS: &str = "Get-Process | Where-Object { -not ($_.Path -and \
    $_.Path.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) } | ForEach-Object { $holder = $_; \
    try { if ($holder.Modules | Where-Object { $_.FileName -and \
    $_.FileName.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) }) { $holder } } catch { } }";
const REGISTRY: &str = "reg";
const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALLER: &str = "UninstallString";
const REGISTRY_TEXT: &str = "REG_SZ";
const PROGRAM_END: &str = ".exe";
const STARTED_BY_USER: &str = "$all = @(Get-CimInstance Win32_Process); \
    $inside = @($all | Where-Object { $_.ExecutablePath -and \
    ($_.ExecutablePath.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) -or \
    $holders -contains $_.ProcessId) }); \
    $shell = @($all | Where-Object { $_.Name -eq 'explorer.exe' } | ForEach-Object { $_.ProcessId }); \
    $roots = @($inside | Where-Object { $inside.ProcessId -notcontains $_.ParentProcessId }); \
    $shown = @($roots | Where-Object { ($shell -contains $_.ParentProcessId) -or \
    ([long](Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue).MainWindowHandle -ne 0) } | \
    ForEach-Object { $_.ExecutablePath })";
const PACKAGED_APPS: &str = "$package = $null; $apps = @(); \
    if ($roots -and $root -like '*\\windowsapps\\*') { try { \
    $package = Get-AppxPackage | Where-Object { $_.InstallLocation -and \
    ($_.InstallLocation.TrimEnd('\\') + '\\') -eq $root } | Select-Object -First 1; \
    if ($package) { $apps = @((Get-AppxPackageManifest $package).Package.Applications.Application) } \
    } catch { $package = $null } }; \
    @($roots | ForEach-Object { $path = $_.ExecutablePath; \
    $arguments = [string]$_.CommandLine -replace '^\\s*(\\x22[^\\x22]*\\x22|\\S+)\\s*', ''; \
    $app = $apps | Where-Object { $path.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) -and \
    $_.Executable -eq $path.Substring($root.Length) } | Select-Object -First 1; \
    if ($app) { 'shell:AppsFolder\\' + $package.PackageFamilyName + '!' + $app.Id } \
    elseif ($shown -contains $path) { $path + [char]9 + $arguments } }) | Select-Object -Unique";
const UPGRADE_FLAGS: &str =
    "--exact --silent --disable-interactivity --accept-source-agreements --accept-package-agreements";
const DIAGNOSTICS: &str =
    "\\Packages\\Microsoft.DesktopAppInstaller_8wekyb3d8bbwe\\LocalState\\DiagOutputDir";

const MSI: &str = "Installer Category: msi";
const MACHINE_WIDE: &str = "Installed Scope: Machine";
const FOR_EVERYONE: [&str; 2] = ["--custom", "ALLUSERS=1"];

const CODES_FILE: &str = "winget-codes.txt";

const UPDATE_NOT_APPLICABLE: u32 = 0x8A15_002B;
const PORTABLE_INSTALL_FAILED: u32 = 0x8A15_0052;
const INSTALL_IN_PROGRESS: u32 = 0x8A15_0102;
const INSTALL_CANCELLED_BY_USER: u32 = 0x8A15_010C;
const OPERATION_CANCELLED: u32 = 0x8007_04C7;

const NAME: usize = 0;
const ID: usize = 1;
const VERSION: usize = 2;
const AVAILABLE: usize = 3;
const WITH_AVAILABLE: usize = 5;
const SEPARATOR_WIDTH: usize = 10;

pub struct Winget {
    command: PathBuf,
    shell: Option<PathBuf>,
}

impl Winget {
    pub fn new() -> Result<Self> {
        let command = find_on_path(EXECUTABLE).ok_or_else(|| not_on_path("winget"))?;
        let shell = SHELLS.into_iter().find_map(find_on_path);
        Ok(Self { command, shell })
    }

    fn machine_wide(&self) -> Vec<String> {
        run_listing(hidden_command(&self.command).args([
            "list",
            "--details",
            "--disable-interactivity",
            "--accept-source-agreements",
        ]))
        .map_or_default(|output| machine_wide_msis(&stdout_text(&output)))
    }

    fn upgrade(&self, id: &str, for_everyone: bool) -> Command {
        let mut command = self.change("upgrade", id);
        command.arg("--accept-package-agreements");
        if for_everyone {
            command.args(FOR_EVERYONE);
        }
        command
    }

    fn elevated_upgrade(
        &self,
        ids: &[&str],
        machine_wide: &[String],
        codes: &str,
    ) -> Option<Command> {
        if ids.is_empty() {
            return None;
        }
        let listed = |ids: &[&str]| {
            ids.iter()
                .map(|id| plain_name(id).map(|id| format!("'{id}'")))
                .collect::<Option<Vec<String>>>()
                .map(|ids| ids.join(", "))
        };
        let everyone: Vec<&str> = ids
            .iter()
            .copied()
            .filter(|id| machine_wide.iter().any(|wide| wide == id))
            .collect();
        let ids = listed(ids)?;
        let everyone = listed(&everyone)?;
        let scope = FOR_EVERYONE
            .map(|argument| format!("'{argument}'"))
            .join(", ");
        let codes = quoted(codes);
        let inner = format!(
            "$codes = @(); $null = New-Item -Force -ItemType File -Path {codes}; \
             $everyone = @({everyone}); \
             foreach ($id in {ids}) {{ $scope = @(); if ($everyone -contains $id) {{ $scope = {scope} }}; \
             & {} upgrade --id $id {UPGRADE_FLAGS} @scope; \
             Add-Content -LiteralPath {codes} -Value ($id + ' ' + $LASTEXITCODE); \
             if ($LASTEXITCODE) {{ $codes += $LASTEXITCODE }} }}; \
             $shared = @($codes | Select-Object -Unique); \
             if ($shared.Count -eq 1) {{ exit $shared[0] }}; exit [int]($codes.Count -gt 0)",
            quoted(&self.command.to_string_lossy()),
        );
        self.elevated(
            &inner,
            &format!("'winget exited with ' + $run.ExitCode + '; its own logs are in ' + $env:LOCALAPPDATA + '{DIAGNOSTICS}'"),
            &format!(
                "if (Test-Path -LiteralPath {codes}) {{ Get-Content -LiteralPath {codes}; \
                 Remove-Item -LiteralPath {codes} }}; "
            ),
        )
    }

    fn elevated(&self, inner: &str, failure: &str, after: &str) -> Option<Command> {
        let shell = self.shell.as_ref()?;
        self.in_shell(&format!(
            "$ErrorActionPreference = 'Stop'; \
             $run = Start-Process -FilePath {} -ArgumentList '-NoProfile', '-NonInteractive', '-Command', {} \
             -Verb RunAs -WindowStyle Hidden -Wait -PassThru; \
             if ($run.ExitCode) {{ [Console]::Error.WriteLine({failure}) }}; \
             {after}exit $run.ExitCode",
            quoted(&shell.to_string_lossy()),
            quoted(inner),
        ))
    }

    fn in_shell(&self, script: &str) -> Option<Command> {
        let mut command = hidden_command(self.shell.as_ref()?);
        command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        Some(command)
    }

    fn location(&self, id: &str) -> Option<String> {
        let output = run_listing(hidden_command(&self.command).args([
            "list",
            "--id",
            id,
            "--exact",
            "--details",
            "--disable-interactivity",
            "--accept-source-agreements",
        ]))
        .ok()?;
        let details = stdout_text(&output);
        let location = installed_location(&details).or_else(|| registered_folder(&details))?;
        narrow_location(&location, &broad_dirs())
    }

    fn started_by_user(&self, location: &str) -> Vec<String> {
        self.in_shell(&started_by_user_script(location))
            .and_then(|mut command| run_listing(&mut command).ok())
            .filter(|output| output.status.success())
            .map_or_default(|output| lines(&stdout_text(&output)))
    }

    fn start_again(&self, location: &str, programs: &[String]) -> Option<Command> {
        if programs.is_empty() {
            return None;
        }
        self.in_shell(&start_script(location, programs))
    }

    fn change(&self, verb: &str, id: &str) -> Command {
        let mut command = hidden_command(&self.command);
        command.args([
            verb,
            "--id",
            id,
            "--exact",
            "--silent",
            "--disable-interactivity",
            "--accept-source-agreements",
        ]);
        command
    }
}

impl PackageSource for Winget {
    fn kind(&self) -> SourceKind {
        SourceKind::Winget
    }

    fn installed(&self) -> Result<Vec<Installed>> {
        let output = run_listing(hidden_command(&self.command).args([
            "list",
            "--disable-interactivity",
            "--accept-source-agreements",
        ]))?;
        listed(parse_table(&stdout_text(&output)), "winget list", &output)
    }

    fn update_command(&self, name: &str, _version: &str) -> Option<Command> {
        let for_everyone = self.machine_wide().iter().any(|id| id == name);
        Some(self.upgrade(name, for_everyone))
    }

    fn update_together(&self, names: &[&str]) -> Option<Command> {
        if names.is_empty() {
            return None;
        }
        self.elevated_upgrade(
            names,
            &self.machine_wide(),
            &crate::platform::data_dir()
                .join(CODES_FILE)
                .to_string_lossy(),
        )
    }

    fn uninstall_command(&self, name: &str) -> Option<Command> {
        Some(self.change("uninstall", name))
    }

    fn trouble(&self, output: &Output, name: &str) -> Option<Trouble> {
        let code = reported_code(&stdout_text(output), name).or_else(|| output.status.code())?;
        refusal_for(code).map(Trouble::Refused)
    }

    fn running(&self, name: &str) -> Vec<String> {
        self.location(name)
            .and_then(|location| self.in_shell(&running_script(&location)))
            .and_then(|mut command| run_listing(&mut command).ok())
            .filter(|output| output.status.success())
            .map_or_default(|output| lines(&stdout_text(&output)))
    }

    fn with_programs_closed(&self, name: &str, change: &mut dyn FnMut()) -> Result<()> {
        let location = self
            .location(name)
            .ok_or_else(|| format!("{name}: could not find where winget installed it"))?;
        let started_by_user = self.started_by_user(&location);
        let script = close_script(&location);
        let services = self
            .running(name)
            .iter()
            .any(|program| program.ends_with(SERVICE_SUFFIX));
        let command = if services {
            self.elevated(
                &script,
                "'closing its programs failed with ' + $run.ExitCode",
                "",
            )
        } else {
            self.in_shell(&script)
        };
        let output = super::run_change(command, name, SourceKind::Winget)?;
        if !output.status.success() {
            return Err(format!(
                "{name}: could not close its programs: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into());
        }
        change();
        if let Some(command) = self.start_again(&location, &started_by_user) {
            note_failed_start(command, name);
        }
        Ok(())
    }
}

fn note_failed_start(command: Command, name: &str) {
    let report = match super::run_change(Some(command), name, SourceKind::Winget) {
        Ok(output) if output.status.success() => return,
        Ok(output) => {
            diagnostics::command_report(&format!("{name}: starting its programs again"), &output)
        }
        Err(details) => details,
    };
    diagnostics::record_note(&report);
}

fn running_script(location: &str) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'; $root = {}; \
         {PROCESSES} | ForEach-Object {{ $_.ProcessName }}; \
         {SERVICES} | ForEach-Object {{ $_.Name + '{SERVICE_SUFFIX}' }}; \
         {HOLDERS} | ForEach-Object {{ $_.ProcessName }}",
        quoted(location),
    )
}

fn started_by_user_script(location: &str) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'; $root = {}; \
         $holders = @({HOLDERS} | ForEach-Object {{ $_.Id }}); {STARTED_BY_USER}; {PACKAGED_APPS}",
        quoted(location),
    )
}

fn start_script(location: &str, programs: &[String]) -> String {
    let programs = programs
        .iter()
        .map(|program| quoted(program))
        .collect::<Vec<String>>()
        .join(", ");
    format!(
        "$root = {}; $failed = 0; foreach ($entry in @({programs})) {{ \
         $program, $arguments = $entry -split [char]9, 2; try {{ \
         $start = @{{ FilePath = $program; ErrorAction = 'Stop' }}; \
         if ($program -notlike 'shell:*') {{ if (-not (Test-Path -LiteralPath $program)) {{ \
         $moved = Get-ChildItem -LiteralPath $root -Filter (Split-Path -Leaf $program) -File -Recurse -Depth 2 \
         -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1; \
         if ($moved) {{ $start.FilePath = $moved.FullName }} }}; \
         $start.WorkingDirectory = Split-Path -LiteralPath $start.FilePath }}; \
         if ($arguments) {{ $start.ArgumentList = $arguments }}; Start-Process @start \
         }} catch {{ [Console]::Error.WriteLine($program + ': ' + $_); $failed = 1 }} }}; exit $failed",
        quoted(location),
    )
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

fn close_script(location: &str) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'; $root = {}; \
         {SERVICES} | ForEach-Object {{ Stop-Service -Name $_.Name -Force }}; \
         @({HOLDERS}) + @({PROCESSES}) | Stop-Process -Force",
        quoted(location),
    )
}

fn machine_wide_msis(details: &str) -> Vec<String> {
    let mut found = Vec::new();
    let (mut id, mut msi, mut machine) = (None, false, false);
    for line in details
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
    {
        if let Some(next) = listed_id(line) {
            (id, msi, machine) = (Some(next), false, false);
            continue;
        }
        let already = msi && machine;
        msi |= line == MSI;
        machine |= line == MACHINE_WIDE;
        if let (Some(id), true, false) = (id, msi && machine, already) {
            found.push(id.to_string());
        }
    }
    found
}

fn listed_id(line: &str) -> Option<&str> {
    let (count, entry) = line.strip_prefix('(')?.split_once(") ")?;
    let (index, total) = count.split_once('/')?;
    index.parse::<u32>().ok()?;
    total.parse::<u32>().ok()?;
    let (_, id) = entry.strip_suffix(']')?.rsplit_once(" [")?;
    Some(id)
}

fn installed_location(details: &str) -> Option<String> {
    details
        .lines()
        .find_map(|line| line.trim().strip_prefix("Installed Location:"))
        .map(str::trim)
        .filter(|location| !location.is_empty())
        .map(String::from)
}

fn registered_folder(details: &str) -> Option<String> {
    let query = uninstaller_query(details)?;
    let output = run_listing(hidden_command(REGISTRY.as_ref()).args(query)).ok()?;
    uninstaller_folder(&stdout_text(&output), &std::env::var("SystemRoot").ok()?)
}

fn uninstaller_query(details: &str) -> Option<[String; 5]> {
    let identifier = details
        .lines()
        .find_map(|line| line.trim().strip_prefix("Local Identifier:"))?;
    let mut parts = identifier
        .trim()
        .strip_prefix(REGISTRY_ONLY)?
        .splitn(3, '\\');
    let hive = match parts.next()? {
        "Machine" => "HKLM",
        "User" => "HKCU",
        _ => return None,
    };
    let view = match parts.next()? {
        "X86" => "/reg:32",
        "X64" => "/reg:64",
        _ => return None,
    };
    let key = parts.next().filter(|key| !key.is_empty())?;
    Some([
        "query".into(),
        format!("{hive}\\{UNINSTALL_KEY}\\{key}"),
        "/v".into(),
        UNINSTALLER.into(),
        view.into(),
    ])
}

fn uninstaller_folder(reply: &str, system: &str) -> Option<String> {
    let (_, command) = reply
        .lines()
        .find_map(|line| line.split_once(REGISTRY_TEXT))?;
    let command = command.trim();
    let program = if let Some(quoted) = command.strip_prefix('"') {
        quoted.split('"').next()?
    } else {
        let end = command
            .to_ascii_lowercase()
            .match_indices(PROGRAM_END)
            .map(|(at, _)| at + PROGRAM_END.len())
            .find(|end| {
                command[*end..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace)
            })?;
        &command[..end]
    };
    let folder = &program[..=program.rfind('\\')?];
    let in_windows = folder
        .to_ascii_lowercase()
        .starts_with(&system.to_ascii_lowercase());
    (!in_windows).then(|| folder.to_string())
}

fn narrow_location(location: &str, broad: &[String]) -> Option<String> {
    let folder = |path: &str| format!("{}\\", path.trim_end_matches('\\')).to_lowercase();
    let location = folder(location);
    let covers_a_shared_folder = broad.iter().any(|dir| folder(dir).starts_with(&location));
    (!covers_a_shared_folder).then_some(location)
}

fn broad_dirs() -> Vec<String> {
    let mut dirs: Vec<String> = BROAD_DIRS
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .collect();
    if let Ok(programs) = std::env::var("ProgramFiles") {
        dirs.push(format!("{programs}\\WindowsApps"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        dirs.push(format!("{local}\\Programs"));
        dirs.push(format!("{local}\\Microsoft\\WinGet\\Packages"));
    }
    dirs
}

fn reported_code(stdout: &str, id: &str) -> Option<i32> {
    stdout.lines().find_map(|line| {
        line.trim()
            .strip_prefix(id)?
            .strip_prefix(' ')?
            .parse()
            .ok()
    })
}

fn refusal_for(code: i32) -> Option<Refusal> {
    match code.cast_unsigned() {
        UPDATE_NOT_APPLICABLE => Some(Refusal::NotApplicable),
        INSTALL_CANCELLED_BY_USER | OPERATION_CANCELLED => Some(Refusal::Cancelled),
        INSTALL_IN_PROGRESS => Some(Refusal::Busy),
        PORTABLE_INSTALL_FAILED => Some(Refusal::InUse),
        _ => None,
    }
}

fn parse_table(stdout: &str) -> Vec<Installed> {
    let lines: Vec<&str> = stdout.trim_start_matches('\u{feff}').lines().collect();
    let Some(separator) = lines.iter().position(|line| is_separator(line)) else {
        return Vec::new();
    };
    let Some(starts) = separator.checked_sub(1).map(|index| columns(lines[index])) else {
        return Vec::new();
    };
    if starts.len() < 4 {
        return Vec::new();
    }
    lines[separator + 1..]
        .iter()
        .filter_map(|line| to_installed(&split_row(line, &starts), starts.len()))
        .collect()
}

fn is_separator(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= SEPARATOR_WIDTH && trimmed.chars().all(|glyph| glyph == '-')
}

fn columns(header: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut previous_blank = true;
    for (index, glyph) in header.chars().enumerate() {
        if glyph == ' ' {
            previous_blank = true;
        } else {
            if previous_blank {
                starts.push(index);
            }
            previous_blank = false;
        }
    }
    starts
}

fn split_row(line: &str, starts: &[usize]) -> Vec<String> {
    let glyphs: Vec<char> = line.chars().collect();
    starts
        .iter()
        .enumerate()
        .map(|(index, start)| {
            let end = starts.get(index + 1).copied().unwrap_or(glyphs.len());
            slice(&glyphs, *start, end)
        })
        .collect()
}

fn slice(glyphs: &[char], start: usize, end: usize) -> String {
    let start = start.min(glyphs.len());
    let end = end.min(glyphs.len());
    glyphs[start..end].iter().collect::<String>().trim().into()
}

fn to_installed(row: &[String], width: usize) -> Option<Installed> {
    let id = row.get(ID)?;
    let version = row.get(VERSION)?;
    let name = row.get(NAME)?;
    if id.is_empty() || version.is_empty() || name.is_empty() || name == OWN_NAME {
        return None;
    }
    if version == UNKNOWN_VERSION && id.starts_with(REGISTRY_ONLY) {
        return None;
    }
    let available = if width >= WITH_AVAILABLE {
        row.get(AVAILABLE).filter(|cell| !cell.is_empty()).cloned()
    } else {
        None
    };
    Some(
        Installed::new(id, version, SourceKind::Winget)
            .with_available(available)
            .with_external(version == UNKNOWN_VERSION),
    )
}

#[cfg(test)]
mod tests;
