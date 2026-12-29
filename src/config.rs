use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::install;
use crate::model::{PackageRef, SourceKind};
use crate::platform;
use crate::Result;

const FILE_NAME: &str = "globlin.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct Config {
    pub check_interval_hours: u64,
    pub sources: Sources,
    pub ignore: Vec<String>,
    pub auto_ignored: Vec<String>,
    pub last_notified: Vec<String>,
    pub npm_cmd: Option<PathBuf>,
    pub auto_update: bool,
    pub auto_approve_scripts: bool,
    pub update_all_on_start: bool,
    pub silent_updates: bool,
    pub choco_one_prompt: bool,
    pub winget_one_prompt: bool,
    pub monochrome_icon: bool,
    pub last_self_notice: Option<String>,
    pub window_size: Option<(u32, u32)>,
    pub window_position: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct Sources {
    pub npm: bool,
    pub bun: bool,
    pub pnpm: bool,
    pub yarn: bool,
    pub pipx: bool,
    pub uv: bool,
    pub scoop: bool,
    pub cargo: bool,
    pub go: bool,
    pub dotnet: bool,
    pub psgallery: bool,
    pub gem: bool,
    pub brew: bool,
    pub winget: bool,
    pub choco: bool,
    pub skills: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    AutoUpdate,
    AutoApprove,
    UpdateOnStart,
    SilentUpdates,
    ChocoOnePrompt,
    WingetOnePrompt,
    MonochromeIcon,
}

pub const SWITCHES: [Switch; 7] = [
    Switch::AutoUpdate,
    Switch::AutoApprove,
    Switch::UpdateOnStart,
    Switch::SilentUpdates,
    Switch::ChocoOnePrompt,
    Switch::WingetOnePrompt,
    Switch::MonochromeIcon,
];

impl Switch {
    pub const fn id(self) -> &'static str {
        match self {
            Self::AutoUpdate => "auto-update",
            Self::AutoApprove => "auto-approve",
            Self::UpdateOnStart => "update-on-start",
            Self::SilentUpdates => "silent-updates",
            Self::ChocoOnePrompt => "choco-one-prompt",
            Self::WingetOnePrompt => "winget-one-prompt",
            Self::MonochromeIcon => "monochrome-icon",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        SWITCHES.into_iter().find(|switch| switch.id() == id)
    }

    pub fn available_on(self, os: &str) -> bool {
        match self {
            Self::ChocoOnePrompt => SourceKind::Choco.available_on(os),
            Self::WingetOnePrompt => SourceKind::Winget.available_on(os),
            _ => true,
        }
    }

    const fn slot(self, config: &mut Config) -> &mut bool {
        match self {
            Self::AutoUpdate => &mut config.auto_update,
            Self::AutoApprove => &mut config.auto_approve_scripts,
            Self::UpdateOnStart => &mut config.update_all_on_start,
            Self::SilentUpdates => &mut config.silent_updates,
            Self::ChocoOnePrompt => &mut config.choco_one_prompt,
            Self::WingetOnePrompt => &mut config.winget_one_prompt,
            Self::MonochromeIcon => &mut config.monochrome_icon,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            check_interval_hours: 6,
            sources: Sources::default(),
            ignore: vec!["npm".to_string(), "@anthropic-ai/claude-code".to_string()],
            auto_ignored: Vec::new(),
            last_notified: Vec::new(),
            npm_cmd: None,
            auto_update: false,
            auto_approve_scripts: false,
            update_all_on_start: false,
            silent_updates: false,
            choco_one_prompt: false,
            winget_one_prompt: false,
            monochrome_icon: false,
            last_self_notice: None,
            window_size: None,
            window_position: None,
        }
    }
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            npm: true,
            bun: true,
            pnpm: true,
            yarn: true,
            pipx: true,
            uv: true,
            scoop: true,
            cargo: true,
            go: true,
            dotnet: true,
            psgallery: false,
            gem: true,
            brew: true,
            winget: false,
            choco: false,
            skills: true,
        }
    }
}

impl Config {
    pub fn load() -> (Self, Option<String>) {
        let Some(path) = read_path() else {
            return (Self::default(), None);
        };
        let raw = match fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(error) => {
                return (
                    Self::default(),
                    Some(format!("Could not read {}: {error}", path.display())),
                )
            }
        };
        match serde_json::from_str(&raw) {
            Ok(config) => (config, None),
            Err(error) => (Self::default(), Some(quarantine(&path, &error.to_string()))),
        }
    }

    pub fn save(&self) -> Result<()> {
        let body = serde_json::to_string_pretty(self)?;
        save_to(&candidate_paths(), &body)
    }

    pub fn interval(&self) -> Duration {
        Duration::from_secs(self.check_interval_hours.max(1) * 3600)
    }

    pub const fn is_on(&self, switch: Switch) -> bool {
        match switch {
            Switch::AutoUpdate => self.auto_update,
            Switch::AutoApprove => self.auto_approve_scripts,
            Switch::UpdateOnStart => self.update_all_on_start,
            Switch::SilentUpdates => self.silent_updates,
            Switch::ChocoOnePrompt => self.choco_one_prompt,
            Switch::WingetOnePrompt => self.winget_one_prompt,
            Switch::MonochromeIcon => self.monochrome_icon,
        }
    }

    pub const fn flip(&mut self, switch: Switch) {
        let slot = switch.slot(self);
        *slot = !*slot;
    }

    pub fn is_ignored(&self, package: &PackageRef) -> bool {
        let key = package.key();
        self.ignore
            .iter()
            .any(|ignored| *ignored == package.name || *ignored == key)
    }

    pub fn one_prompt_kinds(&self) -> Vec<SourceKind> {
        [
            (SourceKind::Choco, self.choco_one_prompt),
            (SourceKind::Winget, self.winget_one_prompt),
        ]
        .into_iter()
        .filter_map(|(kind, on)| on.then_some(kind))
        .collect()
    }

    pub fn source_enabled(&self, kind: SourceKind) -> bool {
        match kind {
            SourceKind::Npm => self.sources.npm,
            SourceKind::Bun => self.sources.bun,
            SourceKind::Pnpm => self.sources.pnpm,
            SourceKind::Yarn => self.sources.yarn,
            SourceKind::Pipx => self.sources.pipx,
            SourceKind::Uv => self.sources.uv,
            SourceKind::Scoop => self.sources.scoop,
            SourceKind::Cargo => self.sources.cargo,
            SourceKind::Go => self.sources.go,
            SourceKind::Dotnet => self.sources.dotnet,
            SourceKind::PsGallery => self.sources.psgallery,
            SourceKind::Gem => self.sources.gem,
            SourceKind::Brew => self.sources.brew,
            SourceKind::Winget => self.sources.winget,
            SourceKind::Choco => self.sources.choco,
            SourceKind::Skills => self.sources.skills,
        }
    }

    pub fn set_source_enabled(&mut self, kind: SourceKind, enabled: bool) {
        let slot = match kind {
            SourceKind::Npm => &mut self.sources.npm,
            SourceKind::Bun => &mut self.sources.bun,
            SourceKind::Pnpm => &mut self.sources.pnpm,
            SourceKind::Yarn => &mut self.sources.yarn,
            SourceKind::Pipx => &mut self.sources.pipx,
            SourceKind::Uv => &mut self.sources.uv,
            SourceKind::Scoop => &mut self.sources.scoop,
            SourceKind::Cargo => &mut self.sources.cargo,
            SourceKind::Go => &mut self.sources.go,
            SourceKind::Dotnet => &mut self.sources.dotnet,
            SourceKind::PsGallery => &mut self.sources.psgallery,
            SourceKind::Gem => &mut self.sources.gem,
            SourceKind::Brew => &mut self.sources.brew,
            SourceKind::Winget => &mut self.sources.winget,
            SourceKind::Choco => &mut self.sources.choco,
            SourceKind::Skills => &mut self.sources.skills,
        };
        *slot = enabled;
    }

    pub fn set_ignored(&mut self, package: &PackageRef, ignored: bool) {
        let key = package.key();
        if ignored {
            if !self.is_ignored(package) {
                self.ignore.push(key);
            }
        } else {
            self.ignore
                .retain(|entry| *entry != package.name && *entry != key);
        }
    }

    pub fn ignored_in(&self, source: SourceKind) -> Vec<String> {
        let prefix = PackageRef::new("", source).key();
        self.ignore
            .iter()
            .map(|entry| entry.strip_prefix(&prefix).unwrap_or(entry).to_string())
            .collect()
    }
}

fn read_path() -> Option<PathBuf> {
    candidate_paths().into_iter().find(|path| path.is_file())
}

fn candidate_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(path) = exe_dir()
        .map(|dir| dir.join(FILE_NAME))
        .filter(|path| !platform::downloaded(path))
    {
        paths.push(path);
    }
    paths.push(platform::data_dir().join(FILE_NAME));
    paths
}

fn exe_dir() -> Option<PathBuf> {
    if cfg!(not(windows)) || install::managed_by().is_some() || install::setup_managed() {
        return None;
    }
    std::env::current_exe().ok()?.parent().map(PathBuf::from)
}

fn quarantine(path: &PathBuf, error: &str) -> String {
    let backup = path.with_extension("json.invalid");
    match fs::rename(path, &backup) {
        Ok(()) => format!(
            "{} was not valid JSON ({error}); it was moved to {} and defaults are in use",
            path.display(),
            backup.display()
        ),
        Err(_) => format!(
            "{} was not valid JSON ({error}); defaults are in use",
            path.display()
        ),
    }
}

fn save_to(paths: &[PathBuf], body: &str) -> Result<()> {
    let mut last_error = None;
    for path in paths {
        match replace_atomically(path, body) {
            Ok(()) => return Ok(()),
            Err(error) if path.is_file() => return Err(error.into()),
            Err(error) => last_error = Some(error),
        }
    }
    Err(match last_error {
        Some(error) => Box::new(error) as crate::Error,
        None => "no writable location for the config file".into(),
    })
}

fn replace_atomically(path: &Path, body: &str) -> std::io::Result<()> {
    let staged = path.with_extension("json.tmp");
    fs::write(&staged, body)?;
    fs::rename(&staged, path).inspect_err(|_| {
        fs::remove_file(&staged).ok();
    })
}

#[cfg(test)]
mod tests;
