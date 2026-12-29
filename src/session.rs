use semver::Version;

use crate::check::{self, Report};
use crate::config::{Config, Switch};
use crate::model::{
    self, Activity, Batch, Blocked, CheckStep, InUse, Package, PackageRef, SourceKind, Status,
    UpdateTarget,
};
use crate::notice;
use crate::queue::{Job, Next, Queue};
use crate::selfupdate::{self, Release};
use crate::update::{self, Outcome, Step};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    Check,
    Update {
        targets: Vec<UpdateTarget>,
        approvals: Vec<Blocked>,
        closing: bool,
    },
    Remove(PackageRef),
    SelfUpdate(Release),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Start(Work),
    Render,
    Notify { title: String, body: String },
    SaveSetting,
    SaveRecord,
    CheckOnceSettled,
    AskApproval { names: Vec<String> },
    LogNote(String),
    LogSelfUpdateFailure(String),
}

pub struct Session {
    pub config: Config,
    pub packages: Vec<Package>,
    pub activity: Option<Activity>,
    pub queue: Queue,
    pub approvals: Vec<Blocked>,
    pub in_use: Vec<InUse>,
    pub available_release: Option<Release>,
    pub pending_restart: Option<Version>,
    pub failed: bool,
    blocked_self: Option<Version>,
    skipped: Vec<String>,
    update_on_start: bool,
}

impl Session {
    pub fn new(config: Config) -> Self {
        let update_on_start = config.update_all_on_start;
        Self {
            config,
            packages: Vec::new(),
            activity: None,
            queue: Queue::new(),
            approvals: Vec::new(),
            in_use: Vec::new(),
            available_release: None,
            pending_restart: None,
            failed: false,
            blocked_self: None,
            skipped: Vec::new(),
            update_on_start,
        }
    }

    pub fn check(&mut self) -> Vec<Effect> {
        match self.activity {
            Some(Activity::Checking { .. }) => Vec::new(),
            Some(_) => {
                self.queue.push_check();
                Vec::new()
            }
            None => {
                self.activity = Some(Activity::Checking {
                    step: CheckStep::Starting,
                });
                vec![Effect::Start(Work::Check)]
            }
        }
    }

    pub fn update(&mut self, packages: &[PackageRef]) -> Vec<Effect> {
        let targets = self.targets_for(packages);
        self.start_update(targets, Vec::new(), false)
    }

    pub fn update_all(&mut self) -> Vec<Effect> {
        let targets = self.every_outdated_target();
        self.start_update(targets, Vec::new(), false)
    }

    pub fn close_and_update(&mut self, package: &PackageRef) -> Vec<Effect> {
        let targets = self.targets_for(std::slice::from_ref(package));
        self.start_update(targets, Vec::new(), true)
    }

    pub fn remove(&mut self, package: PackageRef) -> Vec<Effect> {
        if self.find(&package).is_none() {
            return Vec::new();
        }
        self.start_remove(package)
    }

    pub fn approve(&mut self, package: &PackageRef) -> Vec<Effect> {
        let chosen = self
            .approvals
            .iter()
            .filter(|entry| entry.target.is(package))
            .cloned()
            .collect();
        self.start_approvals(chosen)
    }

    pub fn dismiss(&mut self, package: &PackageRef) -> Vec<Effect> {
        self.approvals.retain(|entry| !entry.target.is(package));
        vec![Effect::Render]
    }

    pub fn update_self(&mut self) -> Vec<Effect> {
        self.config.last_self_notice = None;
        self.start_self_update()
    }

    pub fn toggle_source(&mut self, kind: SourceKind) -> Vec<Effect> {
        let enabled = !self.config.source_enabled(kind);
        self.config.set_source_enabled(kind, enabled);
        self.packages.retain(|package| package.source != kind);
        vec![
            Effect::SaveSetting,
            Effect::Render,
            Effect::CheckOnceSettled,
        ]
    }

    pub fn toggle_ignore(&mut self, package: &PackageRef) -> Vec<Effect> {
        let ignoring = !self.config.is_ignored(package);
        self.config.set_ignored(package, ignoring);
        for namesake in self
            .packages
            .iter_mut()
            .filter(|each| each.name == package.name)
        {
            if self.config.is_ignored(&namesake.reference()) {
                namesake.status = Status::Ignored;
            } else if namesake.status == Status::Ignored {
                namesake.status = Status::Unknown;
            }
        }
        let mut effects = vec![Effect::SaveSetting, Effect::Render];
        if !ignoring {
            effects.push(Effect::CheckOnceSettled);
        }
        effects
    }

    pub fn toggle(&mut self, switch: Switch) -> Vec<Effect> {
        self.config.flip(switch);
        let mut effects = vec![Effect::SaveSetting, Effect::Render];
        if switch == Switch::SilentUpdates && self.config.silent_updates {
            effects.extend(self.update_all());
        }
        effects
    }

    pub fn on_checking(&mut self, step: CheckStep) {
        if let Some(Activity::Checking { step: current }) = self.activity.as_mut() {
            *current = step;
        }
    }

    pub fn on_step(&mut self, step: &Step) -> Vec<Effect> {
        if let Some(Activity::Updating { batch }) = self.activity.as_mut() {
            match step {
                Step::Started { index } => batch.start(*index),
                Step::Finished { index, state } => batch.finish(*index, *state),
            }
        }
        vec![Effect::Render]
    }

    pub fn on_checked(&mut self, report: Report) -> Vec<Effect> {
        self.activity = None;
        self.available_release = report.release.filter(|release| {
            selfupdate::supersedes(&release.version, self.pending_restart.as_ref())
        });
        let mut effects = Vec::new();
        if !report.refreshed.is_empty() {
            effects.push(notify(
                "Globlin — skills updated",
                report.refreshed.join("\n"),
            ));
        }
        match report.packages {
            Ok(mut packages) => {
                packages.retain(|package| self.config.source_enabled(package.source));
                if check::ignore_unversioned(&mut packages, &mut self.config) {
                    effects.push(Effect::SaveRecord);
                }
                self.packages = packages;
                self.failed = !report.skipped.is_empty();
                effects.extend(self.announce_new_updates());
                effects.extend(self.announce_skipped(report.skipped));
            }
            Err(error) => {
                self.failed = true;
                effects.push(notify("Globlin — check failed", error.to_string()));
            }
        }
        if self.wants_auto_update() {
            effects.extend(self.start_self_update());
        }
        if self.update_on_start && self.activity.is_none() && !self.failed {
            self.update_on_start = false;
            effects.extend(self.update_all());
        }
        effects.extend(self.run_next());
        effects
    }

    pub fn on_updated(&mut self, outcome: &Outcome) -> Vec<Effect> {
        self.activity = None;
        update::settle(&mut self.approvals, outcome);
        update::settle_in_use(&mut self.in_use, outcome);
        update::mark_updated(&mut self.packages, outcome);
        if outcome.changed_packages() {
            self.queue.push_check();
        }
        let mut effects = Vec::new();
        if let Some((title, body)) = update::toast(outcome)
            .filter(|_| notice::shows(self.config.silent_updates, !outcome.failed.is_empty()))
        {
            effects.push(notify(title, body));
        }
        let approved = update::auto_approvals(outcome, self.config.auto_approve_scripts);
        if !approved.is_empty() {
            effects.extend(self.start_approvals(approved));
        } else if !outcome.blocked.is_empty() {
            effects.push(Effect::AskApproval {
                names: outcome
                    .blocked
                    .iter()
                    .map(|blocked| blocked.target.name.clone())
                    .collect(),
            });
        }
        effects.extend(self.run_next());
        effects
    }

    pub fn on_removed(&mut self, package: &PackageRef, ok: bool) -> Vec<Effect> {
        self.activity = None;
        let name = format!("{}{}", package.name, package.source.suffix());
        let mut effects = Vec::new();
        if ok {
            update::forget(&mut self.approvals, &mut self.in_use, package);
            self.packages.retain(|each| each.reference() != *package);
            effects.push(notify("Globlin — removed", name));
        } else {
            effects.push(notify(
                "Globlin — uninstall failed",
                format!("{name} (see Open last log)"),
            ));
        }
        self.queue.push_check();
        effects.extend(self.run_next());
        effects
    }

    pub fn on_awaiting_restart(&mut self, version: Version) -> Vec<Effect> {
        self.activity = None;
        self.available_release = None;
        self.pending_restart = Some(version);
        let mut effects = vec![notify(
            "Globlin",
            "The new build is installed; restart the app to run it.",
        )];
        effects.extend(self.run_next());
        effects
    }

    pub fn on_self_update_failed(&mut self, error: &str) -> Vec<Effect> {
        self.activity = None;
        let mut effects = self.report_self_failure(error);
        effects.extend(self.run_next());
        effects
    }

    fn report_self_failure(&mut self, error: &str) -> Vec<Effect> {
        let Some(release) = self.available_release.as_ref() else {
            return Vec::new();
        };
        let version = release.version.to_string();
        self.blocked_self = Some(release.version.clone());
        let mut effects = vec![Effect::LogSelfUpdateFailure(format!(
            "self-update failed: {version}: {error}\n"
        ))];
        if notice::self_failure(&version, self.config.last_self_notice.as_deref()) {
            effects.push(notify(
                "Globlin — self-update failed",
                format!("{version}: {error}"),
            ));
            self.config.last_self_notice = Some(version);
            effects.push(Effect::SaveRecord);
        }
        effects
    }

    fn announce_new_updates(&mut self) -> Vec<Effect> {
        let silent = self.config.silent_updates;
        let fresh = notice::fresh(&self.packages, &self.config.last_notified);
        let mut effects = Vec::new();
        let stamps = match notice::decide(&self.packages, &self.config.last_notified) {
            notice::Decision::Nothing => return effects,
            notice::Decision::Remember { stamps } => stamps,
            notice::Decision::Announce {
                title,
                body,
                stamps,
            } => {
                if !silent {
                    effects.push(notify(title, body));
                }
                stamps
            }
        };
        self.config.last_notified = stamps;
        effects.push(Effect::SaveRecord);
        if silent {
            effects.extend(self.start_update(fresh, Vec::new(), false));
        }
        effects
    }

    fn announce_skipped(&mut self, skipped: Vec<String>) -> Vec<Effect> {
        if skipped == self.skipped {
            return Vec::new();
        }
        let body = skipped.join("\n");
        self.skipped = skipped;
        if body.is_empty() {
            return Vec::new();
        }
        vec![
            Effect::LogNote(format!("could not list every source:\n{body}\n\n")),
            notify("Globlin — some packages could not be checked", body),
        ]
    }

    fn wants_auto_update(&self) -> bool {
        self.available_release.as_ref().is_some_and(|release| {
            selfupdate::should_auto_apply(
                &release.version,
                self.config.auto_update,
                self.blocked_self.as_ref(),
            )
        })
    }

    fn run_next(&mut self) -> Vec<Effect> {
        while self.activity.is_none() {
            let effects = match self.queue.next() {
                Some(Next::Job(Job::Update {
                    targets,
                    approvals,
                    closing,
                })) => self.start_update(targets, approvals, closing),
                Some(Next::Job(Job::Remove(package))) => self.start_remove(package),
                Some(Next::SelfUpdate) => self.start_self_update(),
                Some(Next::Check) => self.check(),
                None => return vec![Effect::Render],
            };
            if self.activity.is_some() {
                return effects;
            }
        }
        Vec::new()
    }

    fn start_update(
        &mut self,
        targets: Vec<UpdateTarget>,
        approvals: Vec<Blocked>,
        closing: bool,
    ) -> Vec<Effect> {
        if targets.is_empty() {
            return Vec::new();
        }
        let leaving = |target: &UpdateTarget| {
            self.queue
                .removes(&target.reference(), self.activity.as_ref())
        };
        let targets: Vec<UpdateTarget> = targets
            .into_iter()
            .filter(|target| !leaving(target))
            .collect();
        let (withheld, approvals): (Vec<Blocked>, Vec<Blocked>) = approvals
            .into_iter()
            .partition(|entry| leaving(&entry.target));
        self.approvals.extend(withheld);
        if targets.is_empty() {
            return vec![Effect::Render];
        }
        if self.activity.is_some() {
            self.queue
                .push_update(targets, approvals, closing, self.activity.as_ref());
            return vec![Effect::Render];
        }
        let targets = model::in_update_order(targets);
        self.activity = Some(Activity::Updating {
            batch: Batch::new(targets.clone()),
        });
        vec![Effect::Start(Work::Update {
            targets,
            approvals,
            closing,
        })]
    }

    fn start_approvals(&mut self, chosen: Vec<Blocked>) -> Vec<Effect> {
        self.approvals.retain(|entry| !chosen.contains(entry));
        let targets = chosen.iter().map(|entry| entry.target.clone()).collect();
        self.start_update(targets, chosen, false)
    }

    fn start_remove(&mut self, package: PackageRef) -> Vec<Effect> {
        if self.activity.is_some() {
            self.queue.push_remove(package, self.activity.as_ref());
            return vec![Effect::Render];
        }
        self.activity = Some(Activity::Removing {
            target: package.clone(),
        });
        vec![Effect::Start(Work::Remove(package))]
    }

    fn start_self_update(&mut self) -> Vec<Effect> {
        if self.pending_restart.is_some() {
            return Vec::new();
        }
        let Some(release) = self.available_release.clone() else {
            return Vec::new();
        };
        if self.activity.is_some() {
            self.queue.push_self_update();
            return Vec::new();
        }
        self.activity = Some(Activity::SelfUpdate);
        vec![Effect::Start(Work::SelfUpdate(release))]
    }

    fn every_outdated_target(&self) -> Vec<UpdateTarget> {
        self.packages
            .iter()
            .filter_map(Package::update_target)
            .collect()
    }

    fn targets_for(&self, packages: &[PackageRef]) -> Vec<UpdateTarget> {
        packages
            .iter()
            .filter_map(|package| self.find(package)?.update_target())
            .collect()
    }

    fn find(&self, package: &PackageRef) -> Option<&Package> {
        self.packages
            .iter()
            .find(|each| each.name == package.name && each.source == package.source)
    }
}

fn notify(title: impl Into<String>, body: impl Into<String>) -> Effect {
    Effect::Notify {
        title: title.into(),
        body: body.into(),
    }
}

#[cfg(test)]
mod tests;
