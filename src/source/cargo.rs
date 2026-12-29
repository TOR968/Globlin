use std::path::PathBuf;
use std::process::Command;

use super::{
    find_on_path, hidden_command, listed, not_on_path, run_listing, stdout_text, PackageSource,
};
use crate::model::{Installed, SourceKind};
use crate::Result;

const EXECUTABLE: &str = "cargo";

pub struct Cargo {
    command: PathBuf,
}

impl Cargo {
    pub fn new() -> Result<Self> {
        let command = find_on_path(EXECUTABLE).ok_or_else(|| not_on_path("cargo"))?;
        Ok(Self { command })
    }
}

impl PackageSource for Cargo {
    fn kind(&self) -> SourceKind {
        SourceKind::Cargo
    }

    fn installed(&self) -> Result<Vec<Installed>> {
        let output = run_listing(hidden_command(&self.command).args(["install", "--list"]))?;
        listed(
            parse_listing(&stdout_text(&output)),
            "cargo install --list",
            &output,
        )
    }

    fn update_command(&self, name: &str, _version: &str) -> Option<Command> {
        let mut command = hidden_command(&self.command);
        command.args(["install", name]);
        Some(command)
    }

    fn uninstall_command(&self, name: &str) -> Option<Command> {
        let mut command = hidden_command(&self.command);
        command.args(["uninstall", name]);
        Some(command)
    }
}

fn parse_listing(stdout: &str) -> Vec<Installed> {
    stdout.lines().filter_map(to_installed).collect()
}

fn to_installed(line: &str) -> Option<Installed> {
    if line.starts_with(char::is_whitespace) {
        return None;
    }
    let (name, version) = line.strip_suffix(':')?.split_once(" v")?;
    semver::Version::parse(version).ok()?;
    Some(Installed::new(name, version, SourceKind::Cargo))
}

#[cfg(test)]
mod tests;
