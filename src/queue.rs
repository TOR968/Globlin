use std::collections::VecDeque;

use crate::model::{Activity, Blocked, PackageRef, RowState, UpdateTarget};

pub static IDLE: Queue = Queue::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Update {
        targets: Vec<UpdateTarget>,
        approvals: Vec<Blocked>,
        closing: bool,
    },
    Remove(PackageRef),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Job(Job),
    SelfUpdate,
    Check,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pending {
    Update,
    Remove,
}

impl Pending {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Remove => "uninstall",
        }
    }
}

#[derive(Debug, Default)]
pub struct Queue {
    jobs: VecDeque<Job>,
    self_update: bool,
    check: bool,
}

impl Queue {
    pub const fn new() -> Self {
        Self {
            jobs: VecDeque::new(),
            self_update: false,
            check: false,
        }
    }

    pub fn push_update(
        &mut self,
        targets: Vec<UpdateTarget>,
        approvals: Vec<Blocked>,
        closing: bool,
        activity: Option<&Activity>,
    ) {
        let targets: Vec<UpdateTarget> = targets
            .into_iter()
            .filter(|target| {
                let package = target.reference();
                let approved = approvals.iter().any(|entry| entry.target.is(&package));
                approved || !self.updates(&package, activity)
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        self.withdraw(&approvals);
        self.jobs.push_back(Job::Update {
            targets,
            approvals,
            closing,
        });
    }

    fn withdraw(&mut self, approved: &[Blocked]) {
        let replaced = |target: &UpdateTarget| {
            let package = target.reference();
            approved.iter().any(|entry| entry.target.is(&package))
        };
        self.jobs.retain_mut(|job| match job {
            Job::Update {
                targets, approvals, ..
            } => {
                targets.retain(|target| !replaced(target));
                approvals.retain(|entry| !replaced(&entry.target));
                !targets.is_empty()
            }
            Job::Remove(_) => true,
        });
    }

    pub fn push_remove(&mut self, target: PackageRef, activity: Option<&Activity>) {
        if self.removes(&target, activity) {
            return;
        }
        self.jobs.push_back(Job::Remove(target));
    }

    pub fn push_self_update(&mut self) {
        self.self_update = true;
    }

    pub fn push_check(&mut self) {
        self.check = true;
    }

    pub fn next(&mut self) -> Option<Next> {
        if let Some(job) = self.jobs.pop_front() {
            return Some(Next::Job(job));
        }
        if std::mem::take(&mut self.self_update) {
            return Some(Next::SelfUpdate);
        }
        std::mem::take(&mut self.check).then_some(Next::Check)
    }

    pub fn queued_updates(&self) -> impl Iterator<Item = &UpdateTarget> {
        self.jobs.iter().flat_map(|job| match job {
            Job::Update { targets, .. } => targets.as_slice(),
            Job::Remove(_) => &[],
        })
    }

    pub fn pending(&self, package: &PackageRef, activity: Option<&Activity>) -> Option<Pending> {
        if self.removes(package, activity) {
            Some(Pending::Remove)
        } else if self.updates(package, activity) {
            Some(Pending::Update)
        } else {
            None
        }
    }

    fn updates(&self, package: &PackageRef, activity: Option<&Activity>) -> bool {
        let running = match activity {
            Some(Activity::Updating { batch }) => {
                batch.targets.iter().enumerate().any(|(position, target)| {
                    target.is(package)
                        && matches!(
                            batch.state_of(position),
                            RowState::Active | RowState::Queued
                        )
                })
            }
            _ => false,
        };
        running || self.queued_updates().any(|target| target.is(package))
    }

    pub fn removes(&self, package: &PackageRef, activity: Option<&Activity>) -> bool {
        let running = matches!(
            activity,
            Some(Activity::Removing { target }) if target == package
        );
        running
            || self
                .jobs
                .iter()
                .any(|job| matches!(job, Job::Remove(target) if target == package))
    }
}

#[cfg(test)]
mod tests;
