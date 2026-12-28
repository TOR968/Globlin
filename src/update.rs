use std::process::Command;
use std::time::Duration;

use crate::config::Config;
use crate::diagnostics;
use crate::model::{
    Blocked, BlockedScript, InUse, Installed, Package, Refusal, RemoveTarget, RowState, SourceKind,
    Status, UpdateTarget,
};
use crate::source::{self, PackageSource};

const BUSY_PAUSE: Duration = Duration::from_secs(30);

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub updated: Vec<UpdateTarget>,
    pub failed: Vec<String>,
    pub skipped: Vec<Skipped>,
    pub blocked: Vec<Blocked>,
    pub in_use: Vec<InUse>,
    pub retried: bool,
}

impl Outcome {
    pub fn changed_packages(&self) -> bool {
        !self.updated.is_empty() || !self.failed.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub name: String,
    pub reason: Refusal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Started { index: usize },
    Finished { index: usize, state: RowState },
}

struct Failure {
    details: String,
    blocked: Option<Vec<BlockedScript>>,
    refusal: Option<Refusal>,
    programs: Vec<String>,
}

impl From<String> for Failure {
    fn from(details: String) -> Self {
        Self {
            details,
            blocked: None,
            refusal: None,
            programs: Vec::new(),
        }
    }
}

pub fn run(
    config: &Config,
    targets: &[UpdateTarget],
    approvals: &[Blocked],
    announce: impl Fn(Step),
) -> Outcome {
    let sources = match source::enabled(config) {
        Ok(sources) => sources,
        Err(error) => {
            return fail_all(
                targets,
                &format!(
                    "no package source is available: {error}
"
                ),
            )
        }
    };
    if let Err(details) = approvals
        .iter()
        .try_for_each(|blocked| approve(&sources, blocked))
    {
        return fail_all(targets, &details);
    }

    let one_prompt = config.one_prompt_kinds();
    let outcome = drive(
        targets,
        jobs(targets, &one_prompt),
        |job| execute(&sources, targets, job, &one_prompt),
        &announce,
        BUSY_PAUSE,
    );
    Outcome {
        retried: !approvals.is_empty(),
        ..outcome
    }
}

fn drive(
    targets: &[UpdateTarget],
    jobs: Vec<Vec<usize>>,
    execute: impl Fn(&[usize]) -> Vec<Result<(), Failure>>,
    announce: &impl Fn(Step),
    busy_pause: Duration,
) -> Outcome {
    let mut outcome = Outcome::default();
    let mut report = String::new();
    let mut busy = Vec::new();

    for job in jobs {
        announce(Step::Started { index: job[0] });
        let mut refused = Vec::new();
        for (index, result) in job.iter().copied().zip(execute(&job)) {
            match result {
                Err(failure) if failure.refusal == Some(Refusal::Busy) => refused.push(index),
                result => record(&mut outcome, &mut report, targets, index, result, announce),
            }
        }
        if !refused.is_empty() {
            busy.push(refused);
        }
    }

    if !busy.is_empty() {
        std::thread::sleep(busy_pause);
    }
    for job in busy {
        announce(Step::Started { index: job[0] });
        for (index, result) in job.iter().copied().zip(execute(&job)) {
            record(&mut outcome, &mut report, targets, index, result, announce);
        }
    }

    outcome
}

fn record(
    outcome: &mut Outcome,
    report: &mut String,
    targets: &[UpdateTarget],
    index: usize,
    result: Result<(), Failure>,
    announce: &impl Fn(Step),
) {
    let target = &targets[index];
    let finished = |state| announce(Step::Finished { index, state });
    let Err(failure) = result else {
        outcome.updated.push(target.clone());
        return finished(RowState::Done);
    };
    report.push_str(&failure.details);
    diagnostics::record_failures(report);
    let state = match (failure.blocked, failure.refusal) {
        (Some(scripts), _) => {
            outcome.blocked.push(Blocked {
                target: target.clone(),
                scripts,
            });
            RowState::Failed
        }
        (
            None,
            Some(
                reason @ (Refusal::NotApplicable
                | Refusal::Cancelled
                | Refusal::InUse
                | Refusal::NeedsPassword),
            ),
        ) => {
            outcome.skipped.push(Skipped {
                name: target.name.clone(),
                reason,
            });
            if !failure.programs.is_empty() {
                outcome.in_use.push(InUse {
                    target: target.clone(),
                    programs: failure.programs,
                });
            }
            RowState::Skipped
        }
        (None, _) => {
            outcome.failed.push(target.name.clone());
            RowState::Failed
        }
    };
    finished(state);
}

fn execute(
    sources: &[Box<dyn PackageSource>],
    targets: &[UpdateTarget],
    job: &[usize],
    one_prompt: &[SourceKind],
) -> Vec<Result<(), Failure>> {
    let results = match job {
        [index] if !one_prompt.contains(&targets[*index].source) => {
            vec![apply(sources, &targets[*index])]
        }
        _ => {
            let group: Vec<UpdateTarget> =
                job.iter().map(|index| targets[*index].clone()).collect();
            apply_together(sources, &group)
        }
    };
    job.iter()
        .zip(results)
        .map(|(index, result)| result.map_err(|failure| in_use(sources, &targets[*index], failure)))
        .collect()
}

fn in_use(sources: &[Box<dyn PackageSource>], target: &UpdateTarget, failure: Failure) -> Failure {
    if failure.blocked.is_some() || !matches!(failure.refusal, None | Some(Refusal::InUse)) {
        return failure;
    }
    let programs = source::source_for(sources, &target.name, target.source)
        .map_or_default(|source| source.running(&target.name));
    if programs.is_empty() {
        return failure;
    }
    Failure {
        refusal: Some(Refusal::InUse),
        programs,
        ..failure
    }
}

pub fn close_and_run(config: &Config, target: &UpdateTarget, announce: impl Fn(Step)) -> Outcome {
    let closed = source::enabled(config)
        .map_err(|error| error.to_string())
        .and_then(|sources| {
            source::source_for(&sources, &target.name, target.source)?
                .close_running(&target.name)
                .map_err(|error| error.to_string())
        });
    match closed {
        Ok(start_again) => {
            let outcome = run(config, std::slice::from_ref(target), &[], announce);
            start(start_again, target);
            outcome
        }
        Err(details) => fail_all(std::slice::from_ref(target), &format!("{details}\n")),
    }
}

fn start(command: Option<Command>, target: &UpdateTarget) {
    if command.is_none() {
        return;
    }
    let report = match source::run_change(command, &target.name, target.source) {
        Ok(output) if output.status.success() => return,
        Ok(output) => diagnostics::command_report(
            &format!("{}: starting its programs again", target.name),
            &output,
        ),
        Err(details) => details,
    };
    diagnostics::record_note(&report);
}

pub fn settle_in_use(in_use: &mut Vec<InUse>, outcome: &Outcome) {
    in_use.retain(|entry| {
        !outcome
            .updated
            .iter()
            .chain(outcome.in_use.iter().map(|fresh| &fresh.target))
            .any(|done| done.is(&entry.target.name, entry.target.source))
    });
    in_use.extend(outcome.in_use.iter().cloned());
}

pub fn forget(approvals: &mut Vec<Blocked>, in_use: &mut Vec<InUse>, removed: &RemoveTarget) {
    approvals.retain(|entry| !entry.target.is(&removed.name, removed.source));
    in_use.retain(|entry| !entry.target.is(&removed.name, removed.source));
}

pub fn toast(outcome: &Outcome) -> Option<(&'static str, String)> {
    if !outcome.failed.is_empty() {
        return Some((
            "Globlin — update failed",
            format!("{} (see Open last log)", outcome.failed.join(", ")),
        ));
    }
    let lines: Vec<String> = outcome
        .updated
        .iter()
        .map(|target| format!("{}{}", target.name, target.source.suffix()))
        .chain(
            outcome
                .skipped
                .iter()
                .map(|skipped| format!("{} — {}", skipped.name, skipped.reason.reason())),
        )
        .collect();
    if lines.is_empty() {
        return None;
    }
    let title = if outcome.updated.is_empty() {
        "Globlin — nothing updated"
    } else {
        "Globlin — updated"
    };
    Some((
        title,
        lines.join(
            "
",
        ),
    ))
}

fn jobs(targets: &[UpdateTarget], one_prompt: &[SourceKind]) -> Vec<Vec<usize>> {
    let mut jobs: Vec<Vec<usize>> = Vec::new();
    let mut shared: Vec<(SourceKind, usize)> = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        if one_prompt.contains(&target.source) {
            if let Some((_, job)) = shared.iter().find(|(kind, _)| *kind == target.source) {
                jobs[*job].push(index);
                continue;
            }
            shared.push((target.source, jobs.len()));
        }
        jobs.push(vec![index]);
    }
    jobs
}

pub fn settle(approvals: &mut Vec<Blocked>, outcome: &Outcome) {
    approvals.retain(|entry| {
        !outcome
            .updated
            .iter()
            .any(|done| done.is(&entry.target.name, entry.target.source))
            && !outcome
                .blocked
                .iter()
                .any(|fresh| fresh.target.is(&entry.target.name, entry.target.source))
    });
    approvals.extend(outcome.blocked.iter().cloned());
}

pub fn mark_updated(packages: &mut [Package], outcome: &Outcome) {
    for done in &outcome.updated {
        if let Some(package) = packages
            .iter_mut()
            .find(|package| done.is(&package.name, package.source))
        {
            package.current.clone_from(&done.to);
            package.status = Status::Current;
        }
    }
}

pub fn auto_approvals(outcome: &Outcome, enabled: bool) -> Vec<Blocked> {
    if enabled && !outcome.retried {
        outcome.blocked.clone()
    } else {
        Vec::new()
    }
}

fn fail_all(targets: &[UpdateTarget], report: &str) -> Outcome {
    diagnostics::record_failures(report);
    Outcome {
        failed: targets.iter().map(|target| target.name.clone()).collect(),
        ..Outcome::default()
    }
}

fn approve(sources: &[Box<dyn PackageSource>], blocked: &Blocked) -> Result<(), String> {
    source::source_for(sources, &blocked.target.name, blocked.target.source)?
        .approve_scripts(&blocked.scripts)
        .map_err(|error| {
            format!(
                "{}: could not approve install scripts: {error}\n",
                blocked.target.name
            )
        })
}

fn apply(sources: &[Box<dyn PackageSource>], target: &UpdateTarget) -> Result<(), Failure> {
    let source = source::source_for(sources, &target.name, target.source)?;
    let output = source::run_change(
        source.update_to(&target.name, &target.to),
        &target.name,
        target.source,
    )?;

    if output.status.success() {
        return Ok(());
    }
    Err(Failure {
        blocked: source.blocked_scripts(&String::from_utf8_lossy(&output.stderr)),
        refusal: source.refusal(&output),
        ..Failure::from(describe_failure(target, &output))
    })
}

fn apply_together(
    sources: &[Box<dyn PackageSource>],
    group: &[UpdateTarget],
) -> Vec<Result<(), Failure>> {
    let first = &group[0];
    let names: Vec<&str> = group.iter().map(|target| target.name.as_str()).collect();
    let source = match source::source_for(sources, &first.name, first.source) {
        Ok(source) => source,
        Err(details) => return fail_group(group, details),
    };
    let Some(command) = source.update_together(&names) else {
        return group.iter().map(|target| apply(sources, target)).collect();
    };
    let output = match source::run_change(Some(command), &names.join(", "), first.source) {
        Ok(output) => output,
        Err(details) => return fail_group(group, details),
    };

    let installed = source.installed().ok();
    let refusals = group
        .iter()
        .map(|target| source.refusal_of(&output, &target.name))
        .collect();
    let details = diagnostics::command_report(
        &format!(
            "{} via {} under one prompt{}",
            names.join(", "),
            first.source.label(),
            if output.status.success() {
                " reported success, but the installed version did not change; it"
            } else {
                ""
            }
        ),
        &output,
    );
    group_results(
        changed_versions(group, installed.as_deref(), output.status.success()),
        &details,
        refusals,
    )
}

fn group_results(
    changed: Vec<bool>,
    details: &str,
    refusals: Vec<Option<Refusal>>,
) -> Vec<Result<(), Failure>> {
    let failed: Vec<usize> = (0..changed.len())
        .filter(|index| !changed[*index])
        .collect();
    let logged = failed
        .iter()
        .find(|index| refusals[**index] != Some(Refusal::Busy))
        .or(failed.first())
        .copied();
    changed
        .into_iter()
        .zip(refusals)
        .enumerate()
        .map(|(index, (changed, refusal))| {
            if changed {
                return Ok(());
            }
            let details = if logged == Some(index) {
                details.to_string()
            } else {
                String::new()
            };
            Err(Failure {
                refusal,
                ..Failure::from(details)
            })
        })
        .collect()
}

fn fail_group(group: &[UpdateTarget], details: String) -> Vec<Result<(), Failure>> {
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

fn describe_failure(target: &UpdateTarget, output: &std::process::Output) -> String {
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
