use std::time::Duration;

use crate::config::Config;
use crate::diagnostics;
use crate::model::{
    Blocked, InUse, Package, PackageRef, Refusal, RowState, SourceKind, Status, UpdateTarget,
};
use crate::source::change::{self, Failure, Trouble};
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
                Err(failure) if failure.is_busy() => refused.push(index),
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
    let state = match failure.trouble {
        Some(Trouble::Scripts(scripts)) => {
            outcome.blocked.push(Blocked {
                target: target.clone(),
                scripts,
            });
            RowState::Failed
        }
        Some(Trouble::Refused(
            reason @ (Refusal::NotApplicable
            | Refusal::Cancelled
            | Refusal::InUse
            | Refusal::NeedsPassword),
        )) => {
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
        None | Some(Trouble::Refused(Refusal::Busy)) => {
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
    let group: Vec<UpdateTarget> = job.iter().map(|index| targets[*index].clone()).collect();
    let first = &group[0];
    match source::source_for(sources, &first.name, first.source) {
        Ok(source) => change::update(source, &group, one_prompt.contains(&first.source)),
        Err(details) => change::fail_group(&group, details),
    }
}

pub fn close_and_run(config: &Config, target: &UpdateTarget, announce: impl Fn(Step)) -> Outcome {
    match source::enabled(config) {
        Ok(sources) => update_closed(&sources, target, || {
            run(config, std::slice::from_ref(target), &[], &announce)
        }),
        Err(error) => fail_all(
            std::slice::from_ref(target),
            &format!(
                "{error}
"
            ),
        ),
    }
}

fn update_closed(
    sources: &[Box<dyn PackageSource>],
    target: &UpdateTarget,
    update: impl Fn() -> Outcome,
) -> Outcome {
    let mut outcome = None;
    let closed = source::source_for(sources, &target.name, target.source).and_then(|source| {
        source
            .with_programs_closed(&target.name, &mut || outcome = Some(update()))
            .map_err(|error| error.to_string())
    });
    outcome.unwrap_or_else(|| {
        let details = closed.err().unwrap_or_default();
        fail_all(
            std::slice::from_ref(target),
            &format!(
                "{details}
"
            ),
        )
    })
}

pub fn settle_in_use(in_use: &mut Vec<InUse>, outcome: &Outcome) {
    in_use.retain(|entry| {
        !outcome
            .updated
            .iter()
            .chain(outcome.in_use.iter().map(|fresh| &fresh.target))
            .any(|done| done.is(&entry.target.reference()))
    });
    in_use.extend(outcome.in_use.iter().cloned());
}

pub fn forget(approvals: &mut Vec<Blocked>, in_use: &mut Vec<InUse>, removed: &PackageRef) {
    approvals.retain(|entry| !entry.target.is(removed));
    in_use.retain(|entry| !entry.target.is(removed));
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
            .any(|done| done.is(&entry.target.reference()))
            && !outcome
                .blocked
                .iter()
                .any(|fresh| fresh.target.is(&entry.target.reference()))
    });
    approvals.extend(outcome.blocked.iter().cloned());
}

pub fn mark_updated(packages: &mut [Package], outcome: &Outcome) {
    for done in &outcome.updated {
        if let Some(package) = packages
            .iter_mut()
            .find(|package| done.is(&package.reference()))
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

#[cfg(test)]
mod tests;
