use std::path::PathBuf;
use std::process::{Command, Output};

use serde::Deserialize;

use super::change::Trouble;
use super::{find_on_path, hidden_command, not_on_path, run_listing, PackageSource};
use crate::model::{Installed, Refusal, SourceKind};
use crate::Result;

const EXECUTABLE: &str = "brew";
const SUDO_WITHOUT_TERMINAL: [&str; 2] = [
    "sudo: a terminal is required",
    "sudo: a password is required",
];

pub struct Brew {
    command: PathBuf,
}

impl Brew {
    pub fn new() -> Result<Self> {
        let command = find_on_path(EXECUTABLE).ok_or_else(|| not_on_path("brew"))?;
        Ok(Self { command })
    }

    fn brew(&self) -> Command {
        hidden_command(&self.command)
    }

    fn brew_change(&self) -> Command {
        let mut command = self.brew();
        command.env("HOMEBREW_NO_AUTO_UPDATE", "1");
        command
    }
}

impl PackageSource for Brew {
    fn kind(&self) -> SourceKind {
        SourceKind::Brew
    }

    fn installed(&self) -> Result<Vec<Installed>> {
        run_listing(self.brew().arg("update-if-needed")).ok();
        let output = run_listing(self.brew().args(["info", "--json=v2", "--installed"]))?;
        if !output.status.success() {
            return Err(format!(
                "brew info failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into());
        }
        parse_info(&output.stdout)
    }

    fn update_command(&self, name: &str, _version: &str) -> Option<Command> {
        let mut command = self.brew_change();
        command.args(["upgrade", name]);
        Some(command)
    }

    fn uninstall_command(&self, name: &str) -> Option<Command> {
        let mut command = self.brew_change();
        command.args(["uninstall", name]);
        Some(command)
    }

    fn trouble(&self, output: &Output, _name: &str) -> Option<Trouble> {
        needs_password(&String::from_utf8_lossy(&output.stderr))
            .then_some(Trouble::Refused(Refusal::NeedsPassword))
    }
}

fn needs_password(stderr: &str) -> bool {
    SUDO_WITHOUT_TERMINAL
        .iter()
        .any(|message| stderr.contains(message))
}

#[derive(Deserialize)]
struct Info {
    #[serde(default)]
    formulae: Vec<Formula>,
    #[serde(default)]
    casks: Vec<Cask>,
}

#[derive(Deserialize)]
struct Formula {
    name: String,
    versions: FormulaVersions,
    #[serde(default)]
    revision: u32,
    #[serde(default)]
    installed: Vec<Keg>,
    #[serde(default)]
    outdated: bool,
}

#[derive(Deserialize)]
struct FormulaVersions {
    stable: Option<String>,
}

#[derive(Deserialize)]
struct Keg {
    version: String,
}

#[derive(Deserialize)]
struct Cask {
    token: String,
    version: String,
    installed: Option<String>,
    #[serde(default)]
    outdated: bool,
    #[serde(default)]
    artifacts: Vec<serde_json::Value>,
}

fn parse_info(stdout: &[u8]) -> Result<Vec<Installed>> {
    let info: Info = serde_json::from_slice(stdout)?;
    let formulae = info.formulae.into_iter().filter_map(formula);
    let casks = info.casks.into_iter().filter_map(cask);
    Ok(formulae.chain(casks).collect())
}

fn formula(formula: Formula) -> Option<Installed> {
    let version = formula.installed.last()?.version.clone();
    let available = if formula.outdated {
        formula
            .versions
            .stable
            .map(|stable| match formula.revision {
                0 => stable,
                revision => format!("{stable}_{revision}"),
            })
    } else {
        Some(version.clone())
    };
    Some(Installed::new(formula.name, version, SourceKind::Brew).with_available(available))
}

fn cask(cask: Cask) -> Option<Installed> {
    let version = cask.installed?;
    let available = if cask.outdated {
        cask.version
    } else {
        version.clone()
    };
    let asks_admin = runs_as_root(&cask.artifacts);
    Some(
        Installed::new(cask.token, version, SourceKind::Brew)
            .with_available(Some(available))
            .with_asks_admin(asks_admin),
    )
}

fn runs_as_root(artifacts: &[serde_json::Value]) -> bool {
    artifacts.iter().any(|artifact| {
        artifact.get("pkg").is_some()
            || artifact
                .get("uninstall")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|steps| steps.iter().any(|step| step.get("pkgutil").is_some()))
    })
}

#[cfg(test)]
mod tests;
