use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use semver::Version;
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use tao::window::WindowId;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

use crate::check::{self, Report};
use crate::config::Config;
use crate::icon::{self, IconState, BUSY_FRAMES};
use crate::install;
use crate::model::{
    self, Activity, Batch, Blocked, CheckStep, InUse, Package, PackageRef, RemoveTarget,
    SourceKind, Status, UpdateTarget,
};
use crate::queue::{Job, Next, Queue};
use crate::remove;
use crate::selfupdate::{self, Release};
use crate::tray::{Action, SelfUpdate, Tray, View};
use crate::update::{self, Outcome, Step};
use crate::window::Window;
use crate::{diagnostics, notice, platform, progress, window, Message, Result};

const FRAME_INTERVAL: Duration = Duration::from_millis(120);
const SETTLE_DELAY: Duration = Duration::from_secs(2);
const PATREON_URL: &str = "https://www.patreon.com/cw/TOR968/membership";
const REPO_URL: &str = env!("CARGO_PKG_REPOSITORY");

macro_rules! view {
    ($app:expr) => {
        view_of(
            &$app.packages,
            $app.activity.as_ref(),
            &$app.queue,
            &$app.approvals,
            &$app.in_use,
            $app.available_release.as_ref(),
            $app.pending_restart.as_ref(),
            $app.config.auto_update,
            $app.autostart,
            $app.frame,
            $app.elapsed(),
        )
    };
}

pub enum Control {
    Continue,
    Exit,
}

pub struct App {
    config: Config,
    tray: Tray,
    packages: Vec<Package>,
    available_release: Option<Release>,
    blocked_self: Option<Version>,
    pending_restart: Option<Version>,
    activity: Option<Activity>,
    queue: Queue,
    approvals: Vec<Blocked>,
    in_use: Vec<InUse>,
    window: Option<Window>,
    failed: bool,
    autostart: bool,
    skipped: Vec<String>,
    update_on_start: bool,
    frame: u32,
    next_check: Instant,
    step_started: Instant,
    proxy: EventLoopProxy<Message>,
}

impl App {
    pub fn new(proxy: EventLoopProxy<Message>) -> Result<Self> {
        let (config, warning) = Config::load();
        let next_check = Instant::now() + config.interval();
        let tray = Tray::new(config.monochrome_icon)?;
        let update_on_start = config.update_all_on_start;
        let app = Self {
            config,
            tray,
            packages: Vec::new(),
            available_release: None,
            blocked_self: None,
            pending_restart: None,
            activity: None,
            queue: Queue::new(),
            approvals: Vec::new(),
            in_use: Vec::new(),
            window: None,
            failed: false,
            autostart: platform::autostart_enabled(),
            skipped: Vec::new(),
            update_on_start,
            frame: 0,
            next_check,
            step_started: Instant::now(),
            proxy,
        };
        if let Some(warning) = warning {
            platform::notify("Globlin", &warning).ok();
        }
        Ok(app)
    }

    pub fn next_wake(&self) -> Instant {
        match self.activity {
            Some(_) => Instant::now() + FRAME_INTERVAL,
            None => self.next_check,
        }
    }

    pub fn on_wake(&mut self) {
        match self.activity {
            Some(_) => self.advance_animation(),
            None => self.start_check(),
        }
    }

    pub fn handle(&mut self, message: Message, target: &EventLoopWindowTarget<Message>) -> Control {
        match message {
            Message::Menu(event) => return self.on_action(Action::from_id(&event.id), target),
            Message::Ipc(body) => return self.on_action(Action::from_key(&body), target),
            Message::Tray(event) => self.on_tray(&event, target),
            Message::ShowWindow => self.open_window(target),
            Message::Checking(step) => {
                if let Some(Activity::Checking { step: current }) = self.activity.as_mut() {
                    *current = step;
                }
            }
            Message::Checked(report) => self.on_checked(report),
            Message::Step(step) => self.on_step(&step),
            Message::Updated(outcome) => self.on_updated(&outcome, target),
            Message::Removed { target, ok } => self.on_removed(&target, ok),
            Message::Replaced(result) => return self.on_replaced(result),
        }
        Control::Continue
    }

    pub fn close_window(&mut self, id: WindowId, target: &EventLoopWindowTarget<Message>) {
        if self.window.as_ref().is_some_and(|window| window.id() == id) {
            self.hide_window(target);
        }
    }

    fn hide_window(&mut self, target: &EventLoopWindowTarget<Message>) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let size = window.size();
        let position = window.position();
        window.hide();
        window::show_in_dock(target, false);
        if size.0 > 0 && size.1 > 0 {
            let changed =
                self.config.window_size != Some(size) || self.config.window_position != position;
            self.config.window_size = Some(size);
            self.config.window_position = position;
            if changed {
                self.config.save().ok();
            }
        }
    }

    fn on_tray(&mut self, event: &TrayIconEvent, target: &EventLoopWindowTarget<Message>) {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            self.open_window(target);
        }
    }

    fn on_action(
        &mut self,
        action: Option<Action>,
        target: &EventLoopWindowTarget<Message>,
    ) -> Control {
        let Some(action) = action else {
            return Control::Continue;
        };
        match action {
            Action::Quit => {
                self.hide_window(target);
                return Control::Exit;
            }
            Action::CloseWindow => self.hide_window(target),
            Action::CheckNow => self.start_check(),
            Action::OpenWindow => self.open_window(target),
            Action::WindowReady => self.render_window(),
            Action::ToggleSource { kind } => self.toggle_source(kind),
            Action::UpdateMany { refs } => {
                let targets = self.targets_for(&refs);
                self.start_update(targets, Vec::new(), false);
            }
            Action::UpdateAll => {
                let targets = self.every_outdated_target();
                self.start_update(targets, Vec::new(), false);
            }
            Action::Update { name, source } => {
                if let Some(target) = self.find(&name, source).and_then(Package::update_target) {
                    self.start_update(vec![target], Vec::new(), false);
                }
            }
            Action::CloseAndUpdate { name, source } => {
                if let Some(target) = self.find(&name, source).and_then(Package::update_target) {
                    self.start_update(vec![target], Vec::new(), true);
                }
            }
            Action::ToggleIgnore { name, source } => self.toggle_ignore(&name, source),
            Action::Remove { name, source } => {
                if self.find(&name, source).is_some() {
                    self.start_remove(RemoveTarget { name, source });
                }
            }
            Action::Approve { name, source } => self.start_approved(&name, source),
            Action::Dismiss { name, source } => {
                self.approvals
                    .retain(|entry| !entry.target.is(&name, source));
                self.render();
            }
            Action::ToggleAutostart => self.toggle_autostart(),
            Action::UpdateSelf => {
                self.config.last_self_notice = None;
                self.start_self_update();
            }
            Action::ToggleAutoUpdate => self.flip(|config| &mut config.auto_update),
            Action::ToggleAutoApprove => self.flip(|config| &mut config.auto_approve_scripts),
            Action::ToggleUpdateOnStart => self.flip(|config| &mut config.update_all_on_start),
            Action::ToggleSilentUpdates => self.toggle_silent_updates(),
            Action::ToggleChocoOnePrompt => self.flip(|config| &mut config.choco_one_prompt),
            Action::ToggleWingetOnePrompt => self.flip(|config| &mut config.winget_one_prompt),
            Action::ToggleMonochromeIcon => self.flip(|config| &mut config.monochrome_icon),
            Action::OpenLog => open_log(),
            Action::OpenPatreon => open_url(PATREON_URL),
            Action::OpenRepo => open_url(REPO_URL),
            Action::OpenSelfLog => open_self_log(),
        }
        Control::Continue
    }

    fn every_outdated_target(&self) -> Vec<UpdateTarget> {
        model::updatable(&self.packages)
            .iter()
            .filter_map(|package| package.update_target())
            .collect()
    }

    fn targets_for(&self, refs: &[PackageRef]) -> Vec<UpdateTarget> {
        refs.iter()
            .filter_map(|reference| self.find(&reference.name, reference.source))
            .filter_map(Package::update_target)
            .collect()
    }

    fn find(&self, name: &str, source: SourceKind) -> Option<&Package> {
        self.packages
            .iter()
            .find(|package| package.name == name && package.source == source)
    }

    fn open_window(&mut self, target: &EventLoopWindowTarget<Message>) {
        if self.window.is_none() {
            match Window::new(
                target,
                self.proxy.clone(),
                self.config.window_size,
                self.config.window_position,
            ) {
                Ok(window) => self.window = Some(window),
                Err(error) => {
                    platform::notify("Globlin", &format!("Could not open the window: {error}"))
                        .ok();
                    return;
                }
            }
        }
        if let Some(window) = self.window.as_ref() {
            window::show_in_dock(target, true);
            window.show();
        }
        self.render_window();
    }

    fn toggle_source(&mut self, kind: SourceKind) {
        let enabled = !self.config.source_enabled(kind);
        self.config.set_source_enabled(kind, enabled);
        if let Err(error) = self.config.save() {
            platform::notify("Globlin", &format!("Could not save the setting: {error}")).ok();
        }
        self.packages.retain(|package| package.source != kind);
        self.render();
        self.check_once_settled();
    }

    fn toggle_ignore(&mut self, name: &str, source: SourceKind) {
        let ignoring = !self.config.is_ignored(name, source);
        self.config.set_ignored(name, source, ignoring);
        if let Err(error) = self.config.save() {
            platform::notify("Globlin", &format!("Could not save the setting: {error}")).ok();
        }
        for package in &mut self.packages {
            if package.name == name {
                if self.config.is_ignored(name, package.source) {
                    package.status = Status::Ignored;
                } else if package.status == Status::Ignored {
                    package.status = Status::Unknown;
                }
            }
        }
        self.render();
        if !ignoring {
            self.check_once_settled();
        }
    }

    fn check_once_settled(&mut self) {
        self.next_check = Instant::now() + SETTLE_DELAY;
    }

    fn run_next(&mut self) {
        while self.activity.is_none() {
            match self.queue.next() {
                Some(Next::Job(Job::Update {
                    targets,
                    approvals,
                    closing,
                })) => self.start_update(targets, approvals, closing),
                Some(Next::Job(Job::Remove(target))) => self.start_remove(target),
                Some(Next::SelfUpdate) => self.start_self_update(),
                Some(Next::Check) => self.start_check(),
                None => break,
            }
        }
        if self.activity.is_none() {
            self.render();
        }
    }

    fn start_check(&mut self) {
        match self.activity {
            Some(Activity::Checking { .. }) => return,
            Some(_) => {
                self.queue.push_check();
                return;
            }
            None => {}
        }
        self.next_check = Instant::now() + self.config.interval();
        self.begin(Activity::Checking {
            step: CheckStep::Starting,
        });

        let config = self.config.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let announce = |step| {
                proxy.send_event(Message::Checking(step)).ok();
            };
            let report = check::run(&config, announce);
            proxy.send_event(Message::Checked(report)).ok();
        });
    }

    fn start_update(&mut self, targets: Vec<UpdateTarget>, approvals: Vec<Blocked>, closing: bool) {
        if targets.is_empty() {
            return;
        }
        if self.activity.is_some() {
            self.queue
                .push_update(targets, approvals, closing, self.activity.as_ref());
            self.render();
            return;
        }
        let targets = model::in_update_order(targets);
        self.begin(Activity::Updating {
            batch: Batch::new(targets.clone()),
        });

        let config = self.config.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let announce = |step| {
                proxy.send_event(Message::Step(step)).ok();
            };
            let outcome = if closing {
                update::close_and_run(&config, &targets[0], announce)
            } else {
                update::run(&config, &targets, &approvals, announce)
            };
            proxy.send_event(Message::Updated(outcome)).ok();
        });
    }

    fn start_approved(&mut self, name: &str, source: SourceKind) {
        let chosen = self
            .approvals
            .iter()
            .filter(|entry| entry.target.is(name, source))
            .cloned()
            .collect();
        self.start_approvals(chosen);
    }

    fn start_approvals(&mut self, chosen: Vec<Blocked>) {
        if chosen.is_empty() {
            return;
        }
        self.approvals.retain(|entry| !chosen.contains(entry));
        let targets = chosen.iter().map(|entry| entry.target.clone()).collect();
        self.start_update(targets, chosen, false);
    }

    fn start_remove(&mut self, target: RemoveTarget) {
        if self.activity.is_some() {
            self.queue.push_remove(target, self.activity.as_ref());
            self.render();
            return;
        }
        self.begin(Activity::Removing {
            target: target.clone(),
        });

        let config = self.config.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let ok = remove::run(&config, &target);
            proxy.send_event(Message::Removed { target, ok }).ok();
        });
    }

    fn start_self_update(&mut self) {
        if self.pending_restart.is_some() {
            return;
        }
        let Some(release) = self.available_release.clone() else {
            return;
        };
        if self.activity.is_some() {
            self.queue.push_self_update();
            return;
        }
        self.begin(Activity::SelfUpdate);

        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            proxy
                .send_event(Message::Replaced(selfupdate::apply(&release)))
                .ok();
        });
    }

    fn flip(&mut self, setting: fn(&mut Config) -> &mut bool) {
        let value = setting(&mut self.config);
        *value = !*value;
        self.save_setting();
    }

    fn toggle_silent_updates(&mut self) {
        self.flip(|config| &mut config.silent_updates);
        if self.config.silent_updates {
            let targets = self.every_outdated_target();
            self.start_update(targets, Vec::new(), false);
        }
    }

    fn save_setting(&mut self) {
        if let Err(error) = self.config.save() {
            platform::notify("Globlin", &format!("Could not save the setting: {error}")).ok();
        }
        self.render();
    }

    fn on_replaced(&mut self, result: Result<Version>) -> Control {
        self.activity = None;
        match result {
            Ok(version) => {
                self.available_release = None;
                let window_open = self.window.as_ref().is_some_and(Window::visible);
                if selfupdate::relaunch(window_open).is_ok() {
                    return Control::Exit;
                }
                self.pending_restart = Some(version);
                platform::notify(
                    "Globlin",
                    "The new build is installed; restart the app to run it.",
                )
                .ok();
            }
            Err(error) => self.report_self_failure(&error.to_string()),
        }
        self.run_next();
        Control::Continue
    }

    fn report_self_failure(&mut self, error: &str) {
        let Some(release) = self.available_release.as_ref() else {
            return;
        };
        let version = release.version.clone();
        self.blocked_self = Some(version.clone());
        let version = version.to_string();
        diagnostics::record_self_update_failure(&format!(
            "self-update failed: {version}: {error}\n"
        ));
        if !notice::self_failure(&version, self.config.last_self_notice.as_deref()) {
            return;
        }
        platform::notify(
            "Globlin — self-update failed",
            &format!("{version}: {error}"),
        )
        .ok();
        self.config.last_self_notice = Some(version);
        self.config.save().ok();
    }

    fn begin(&mut self, activity: Activity) {
        self.activity = Some(activity);
        self.frame = 0;
        self.step_started = Instant::now();
        self.render();
    }

    fn advance_animation(&mut self) {
        self.frame = (self.frame + 1) % (BUSY_FRAMES * 4);
        let level = self.water_level();
        let view = view!(self);
        self.tray.animate(&view, level).ok();
        if let Some(window) = self.window.as_ref().filter(|window| window.visible()) {
            window.tick(&window::tick(&view, &self.config));
        }
    }

    fn on_step(&mut self, step: &Step) {
        if let Some(Activity::Updating { batch }) = self.activity.as_mut() {
            match step {
                Step::Started { index, .. } => batch.start(*index),
                Step::Finished { index, state } => batch.finish(*index, *state),
            }
        }
        self.step_started = Instant::now();
        self.render();
    }

    fn on_checked(&mut self, report: Report) {
        self.activity = None;
        self.available_release = report.release.filter(|release| {
            selfupdate::supersedes(&release.version, self.pending_restart.as_ref())
        });
        if !report.refreshed.is_empty() {
            platform::notify(
                "Globlin — skills updated",
                &report.refreshed.join(
                    "
",
                ),
            )
            .ok();
        }
        match report.packages {
            Ok(mut packages) => {
                packages.retain(|package| self.config.source_enabled(package.source));
                if check::ignore_unversioned(&mut packages, &mut self.config) {
                    self.config.save().ok();
                }
                self.packages = packages;
                self.failed = !report.skipped.is_empty();
                self.announce_new_updates();
                self.announce_skipped(report.skipped);
            }
            Err(error) => {
                self.failed = true;
                platform::notify("Globlin — check failed", &error.to_string()).ok();
            }
        }
        if self.wants_auto_update() {
            self.start_self_update();
        }
        if self.update_on_start && self.activity.is_none() && !self.failed {
            self.update_on_start = false;
            let targets = self.every_outdated_target();
            self.start_update(targets, Vec::new(), false);
        }
        self.run_next();
    }

    fn announce_skipped(&mut self, skipped: Vec<String>) {
        if skipped == self.skipped {
            return;
        }
        if !skipped.is_empty() {
            let body = skipped.join("\n");
            diagnostics::record_note(&format!("could not list every source:\n{body}\n\n"));
            platform::notify("Globlin — some packages could not be checked", &body).ok();
        }
        self.skipped = skipped;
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

    fn announce_new_updates(&mut self) {
        let silent = self.config.silent_updates;
        let fresh = notice::fresh(&self.packages, &self.config.last_notified);
        let stamps = match notice::decide(&self.packages, &self.config.last_notified) {
            notice::Decision::Nothing => return,
            notice::Decision::Remember { stamps } => stamps,
            notice::Decision::Announce {
                title,
                body,
                stamps,
            } => {
                if !silent {
                    platform::notify(&title, &body).ok();
                }
                stamps
            }
        };
        self.config.last_notified = stamps;
        self.config.save().ok();
        if silent {
            self.start_update(fresh, Vec::new(), false);
        }
    }

    fn on_updated(&mut self, outcome: &Outcome, target: &EventLoopWindowTarget<Message>) {
        self.activity = None;
        update::settle(&mut self.approvals, outcome);
        update::settle_in_use(&mut self.in_use, outcome);
        update::mark_updated(&mut self.packages, outcome);
        if outcome.changed_packages() {
            self.queue.push_check();
        }
        let approved = update::auto_approvals(outcome, self.config.auto_approve_scripts);
        if let Some((title, body)) = update::toast(outcome)
            .filter(|_| notice::shows(self.config.silent_updates, !outcome.failed.is_empty()))
        {
            platform::notify(title, &body).ok();
        }
        if !approved.is_empty() {
            self.start_approvals(approved);
            return;
        }
        if !outcome.blocked.is_empty() {
            self.open_window(target);
            if self.window.is_none() {
                let names: Vec<&str> = outcome
                    .blocked
                    .iter()
                    .map(|blocked| blocked.target.name.as_str())
                    .collect();
                platform::notify(
                    "Globlin — approval needed",
                    &format!(
                        "{} need install-script approval (see Open last log)",
                        names.join(", ")
                    ),
                )
                .ok();
            }
        }
        self.run_next();
    }

    fn on_removed(&mut self, target: &RemoveTarget, ok: bool) {
        self.activity = None;
        let name = format!("{}{}", target.name, target.source.suffix());
        if ok {
            update::forget(&mut self.approvals, &mut self.in_use, target);
            platform::notify("Globlin — removed", &name).ok();
        } else {
            platform::notify(
                "Globlin — uninstall failed",
                &format!("{name} (see Open last log)"),
            )
            .ok();
        }
        self.queue.push_check();
        self.run_next();
    }

    fn toggle_autostart(&mut self) {
        let desired = !self.autostart;
        if let Err(error) = platform::set_autostart(desired) {
            platform::notify(
                "Globlin",
                &format!("Could not change the startup setting: {error}"),
            )
            .ok();
        }
        self.autostart = platform::autostart_enabled();
        self.render();
    }

    fn render(&mut self) {
        let state = self.icon_state();
        let level = self.water_level();
        let view = view!(self);
        self.tray
            .render(&view, state, level, self.config.monochrome_icon)
            .ok();
        if let Some(window) = self.window.as_ref().filter(|window| window.visible()) {
            window.render(&window::snapshot(&view, &self.config));
        }
    }

    fn render_window(&self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let view = view!(self);
        window.render(&window::snapshot(&view, &self.config));
    }

    fn icon_state(&self) -> IconState {
        icon::state_for(
            self.activity.is_some(),
            self.failed,
            model::outdated(&self.packages).len(),
        )
    }

    fn water_level(&self) -> f32 {
        match &self.activity {
            Some(Activity::Updating { batch }) => {
                progress::level(batch.done(), batch.total(), self.elapsed())
            }
            Some(Activity::Checking { .. } | Activity::SelfUpdate | Activity::Removing { .. }) => {
                progress::creep(self.elapsed())
            }
            None => 0.0,
        }
    }

    fn elapsed(&self) -> Duration {
        self.step_started.elapsed()
    }
}

fn open_url(url: &str) {
    if let Err(error) = platform::open_in_shell(OsStr::new(url)) {
        platform::notify("Globlin", &format!("Could not open {url}: {error}")).ok();
    }
}

fn open_log() {
    open_diagnostic(
        &diagnostics::log_path(),
        "No failures have been logged yet.",
    );
}

fn open_self_log() {
    open_diagnostic(
        &diagnostics::self_update_log_path(),
        "No self-update failures have been logged yet.",
    );
}

fn open_diagnostic(path: &Path, empty: &str) {
    if !path.is_file() {
        std::fs::write(path, format!("{empty}\n")).ok();
    }
    if let Err(error) = platform::open_in_shell(path.as_os_str()) {
        platform::notify(
            "Globlin",
            &format!("Could not open {}: {error}", path.display()),
        )
        .ok();
    }
}

#[allow(clippy::too_many_arguments)]
fn view_of<'a>(
    packages: &'a [Package],
    activity: Option<&'a Activity>,
    queue: &'a Queue,
    approvals: &'a [Blocked],
    in_use: &'a [InUse],
    release: Option<&'a Release>,
    pending_restart: Option<&'a Version>,
    auto_update: bool,
    autostart: bool,
    frame: u32,
    elapsed: Duration,
) -> View<'a> {
    View {
        packages,
        activity,
        queue,
        approvals,
        in_use,
        self_update: install::managed_by().map_or_else(
            || SelfUpdate::Own {
                release,
                auto_update,
                log: diagnostics::self_update_log_path().is_file(),
            },
            SelfUpdate::Managed,
        ),
        pending_restart,
        autostart,
        frame,
        elapsed,
    }
}
