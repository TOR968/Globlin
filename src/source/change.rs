use std::process::{Command, Output};

use super::{run_change, PackageSource};
use crate::diagnostics;
use crate::model::{BlockedScript, Installed, Refusal, SourceKind, UpdateTarget};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    Scripts(Vec<BlockedScript>),
    Refused(Refusal),
}

#[derive(Debug)]
pub struct Failure {
    pub details: String,
    pub trouble: Option<Trouble>,
    pub programs: Vec<String>,
}

impl Failure {
    pub fn is_busy(&self) -> bool {
        self.trouble == Some(Trouble::Refused(Refusal::Busy))
    }
}

impl From<String> for Failure {
    fn from(details: String) -> Self {
        Self {
            details,
            trouble: None,
            programs: Vec::new(),
        }
    }
}

pub fn update(
    source: &dyn PackageSource,
    group: &[UpdateTarget],
    one_prompt: bool,
) -> Vec<Result<(), Failure>> {
    let together = if one_prompt {
        apply_together(source, group)
    } else {
        None
    };
    together
        .unwrap_or_else(|| group.iter().map(|target| apply(source, target)).collect())
        .into_iter()
        .zip(group)
        .map(|(result, target)| result.map_err(|failure| in_use(source, target, failure)))
        .collect()
}

pub fn remove(command: Option<Command>, name: &str, kind: SourceKind) -> Result<(), String> {
    let output = run_change(command, name, kind)?;
    if output.status.success() {
        return Ok(());
    }
    Err(diagnostics::command_report(
        &format!("removing {name} via {}", kind.label()),
        &output,
    ))
}

fn in_use(source: &dyn PackageSource, target: &UpdateTarget, failure: Failure) -> Failure {
    if !matches!(
        failure.trouble,
        None | Some(Trouble::Refused(Refusal::InUse))
    ) {
        return failure;
    }
    let programs = source.running(&target.name);
    if programs.is_empty() {
        return failure;
    }
    Failure {
        trouble: Some(Trouble::Refused(Refusal::InUse)),
        programs,
        ..failure
    }
}

fn apply(source: &dyn PackageSource, target: &UpdateTarget) -> Result<(), Failure> {
    let output = run_change(
        source.update_command(&target.name, &target.to),
        &target.name,
        target.source,
    )?;
    if output.status.success() {
        return Ok(());
    }
    Err(Failure {
        trouble: source.trouble(&output, &target.name),
        ..Failure::from(describe_failure(target, &output))
    })
}

fn apply_together(
    source: &dyn PackageSource,
    group: &[UpdateTarget],
) -> Option<Vec<Result<(), Failure>>> {
    let kind = source.kind();
    let names: Vec<&str> = group.iter().map(|target| target.name.as_str()).collect();
    let command = source.update_together(&names)?;
    let output = match run_change(Some(command), &names.join(", "), kind) {
        Ok(output) => output,
        Err(details) => return Some(fail_group(group, details)),
    };

    let installed = source.installed().ok();
    let troubles = group
        .iter()
        .map(|target| source.trouble(&output, &target.name))
        .collect();
    let details = diagnostics::command_report(
        &format!(
            "{} via {} under one prompt{}",
            names.join(", "),
            kind.label(),
            if output.status.success() {
                " reported success, but the installed version did not change; it"
            } else {
                ""
            }
        ),
        &output,
    );
    Some(group_results(
        changed_versions(group, installed.as_deref(), output.status.success()),
        &details,
        troubles,
    ))
}

fn group_results(
    changed: Vec<bool>,
    details: &str,
    troubles: Vec<Option<Trouble>>,
) -> Vec<Result<(), Failure>> {
    let failed: Vec<usize> = (0..changed.len())
        .filter(|index| !changed[*index])
        .collect();
    let logged = failed
        .iter()
        .find(|index| troubles[**index] != Some(Trouble::Refused(Refusal::Busy)))
        .or(failed.first())
        .copied();
    changed
        .into_iter()
        .zip(troubles)
        .enumerate()
        .map(|(index, (changed, trouble))| {
            if changed {
                return Ok(());
            }
            let details = if logged == Some(index) {
                details.to_string()
            } else {
                String::new()
            };
            Err(Failure {
                trouble,
                ..Failure::from(details)
            })
        })
        .collect()
}

pub fn fail_group(group: &[UpdateTarget], details: String) -> Vec<Result<(), Failure>> {
    let mut details = Some(details);
    group
        .iter()
        .map(|_| Err(Failure::from(details.take().unwrap_or_default())))
        .collect()
}

fn changed_versions(
    group: &[UpdateTarget],
    installed: Option<&[Installed]>,
    succeeded: bool,
) -> Vec<bool> {
    group
        .iter()
        .map(|target| match installed {
            Some(listing) => {
                let versions: Vec<&str> = listing
                    .iter()
                    .filter(|item| item.name == target.name)
                    .map(|item| item.version.as_str())
                    .collect();
                !versions.is_empty() && !versions.contains(&target.from.as_str())
            }
            None => succeeded,
        })
        .collect()
}

fn describe_failure(target: &UpdateTarget, output: &Output) -> String {
    diagnostics::command_report(
        &format!(
            "{} {} → {} via {}",
            target.name,
            target.from,
            target.to,
            target.source.label()
        ),
        output,
    )
}

#[cfg(test)]
mod tests;
