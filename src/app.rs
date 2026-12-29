use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use tao::window::WindowId;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

use crate::config::Config;
use crate::icon::{self, IconState, BUSY_FRAMES};
use crate::model::{self, Activity};
use crate::session::{Effect, Session, Work};
use crate::tray::{Action, SelfUpdate, Tray, View};
use crate::window::Window;
use crate::{
    check, diagnostics, install, platform, progress, remove, selfupdate, update, window, Message,
    Result,
};

const FRAME_INTERVAL: Duration = Duration::from_millis(120);
const SETTLE_DELAY: Duration = Duration::from_secs(2);
const PATREON_URL: &str = "https://www.patreon.com/cw/TOR968/membership";
const REPO_URL: &str = env!("CARGO_PKG_REPOSITORY");

pub enum Control {
    Continue,
    Exit,
}

pub struct App {
    session: Session,
    tray: Tray,
    window: Option<Window>,
    autostart: bool,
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
        let app = Self {
            session: Session::new(config),
            tray,
            window: None,
            autostart: platform::autostart_enabled(),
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
        match self.session.activity {
            Some(_) => Instant::now() + FRAME_INTERVAL,
            None => self.next_check,
        }
    }

    pub fn on_wake(&mut self, target: &EventLoopWindowTarget<Message>) {
        if self.session.activity.is_some() {
            self.advance_animation();
        } else {
            let effects = self.session.check();
            self.perform(effects, target);
        }
    }

    pub fn handle(&mut self, message: Message, target: &EventLoopWindowTarget<Message>) -> Control {
        let effects = match message {
            Message::Menu(event) => return self.on_action(Action::from_id(&event.id), target),
            Message::Ipc(body) => return self.on_action(Action::from_key(&body), target),
            Message::Tray(event) => {
                self.on_tray(&event, target);
                Vec::new()
            }
            Message::ShowWindow => {
                self.open_window(target);
                Vec::new()
            }
            Message::Checking(step) => {
                self.session.on_checking(step);
                Vec::new()
            }
            Message::Checked(report) => self.session.on_checked(report),
            Message::Step(step) => {
                self.step_started = Instant::now();
                self.session.on_step(&step)
            }
            Message::Updated(outcome) => self.session.on_updated(&outcome),
            Message::Removed { target, ok } => self.session.on_removed(&target, ok),
            Message::Replaced(Ok(version)) => {
                let window_open = self.window.as_ref().is_some_and(Window::visible);
                if selfupdate::relaunch(window_open).is_ok() {
                    return Control::Exit;
                }
                self.session.on_awaiting_restart(version)
            }
            Message::Replaced(Err(error)) => self.session.on_self_update_failed(&error.to_string()),
        };
        self.perform(effects, target);
        Control::Continue
    }

    fn perform(&mut self, effects: Vec<Effect>, target: &EventLoopWindowTarget<Message>) {
        for effect in effects {
            match effect {
                Effect::Start(work) => self.start(work),
                Effect::Render => self.render(),
                Effect::Notify { title, body } => {
                    platform::notify(&title, &body).ok();
                }
                Effect::SaveSetting => {
                    if let Err(error) = self.session.config.save() {
                        platform::notify(
                            "Globlin",
                            &format!("Could not save the setting: {error}"),
                        )
                        .ok();
                    }
                }
                Effect::SaveRecord => {
                    self.session.config.save().ok();
                }
                Effect::CheckOnceSettled => self.next_check = Instant::now() + SETTLE_DELAY,
                Effect::AskApproval { names } => self.ask_approval(&names, target),
                Effect::LogNote(note) => diagnostics::record_note(&note),
                Effect::LogSelfUpdateFailure(report) => {
                    diagnostics::record_self_update_failure(&report);
                }
            }
        }
    }

    fn start(&mut self, work: Work) {
        if work == Work::Check {
            self.next_check = Instant::now() + self.session.config.interval();
        }
        self.frame = 0;
        self.step_started = Instant::now();
        self.render();

        let config = self.session.config.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let finished = run(&config, work, |message| {
                proxy.send_event(message).ok();
            });
            proxy.send_event(finished).ok();
        });
    }

    fn ask_approval(&mut self, names: &[String], target: &EventLoopWindowTarget<Message>) {
        self.open_window(target);
        if self.window.is_none() {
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
            let changed = self.session.config.window_size != Some(size)
                || self.session.config.window_position != position;
            self.session.config.window_size = Some(size);
            self.session.config.window_position = position;
            if changed {
                self.session.config.save().ok();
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
        let effects = match action {
            Action::Quit => {
                self.hide_window(target);
                return Control::Exit;
            }
            Action::CloseWindow => {
                self.hide_window(target);
                Vec::new()
            }
            Action::OpenWindow => {
                self.open_window(target);
                Vec::new()
            }
            Action::WindowReady => {
                self.render_window();
                Vec::new()
            }
            Action::ToggleAutostart => {
                self.toggle_autostart();
                Vec::new()
            }
            Action::OpenLog => {
                open_log();
                Vec::new()
            }
            Action::OpenPatreon => {
                open_url(PATREON_URL);
                Vec::new()
            }
            Action::OpenRepo => {
                open_url(REPO_URL);
                Vec::new()
            }
            Action::OpenSelfLog => {
                open_self_log();
                Vec::new()
            }
            Action::CheckNow => self.session.check(),
            Action::UpdateAll => self.session.update_all(),
            Action::UpdateMany { refs } => self.session.update(&refs),
            Action::Update(package) => self.session.update(&[package]),
            Action::CloseAndUpdate(package) => self.session.close_and_update(&package),
            Action::Remove(package) => self.session.remove(package),
            Action::Approve(package) => self.session.approve(&package),
            Action::Dismiss(package) => self.session.dismiss(&package),
            Action::UpdateSelf => self.session.update_self(),
            Action::ToggleSource { kind } => self.session.toggle_source(kind),
            Action::ToggleIgnore(package) => self.session.toggle_ignore(&package),
            Action::Toggle(switch) => self.session.toggle(switch),
        };
        self.perform(effects, target);
        Control::Continue
    }

    fn open_window(&mut self, target: &EventLoopWindowTarget<Message>) {
        if self.window.is_none() {
            match Window::new(
                target,
                self.proxy.clone(),
                self.session.config.window_size,
                self.session.config.window_position,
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

    fn advance_animation(&mut self) {
        self.frame = (self.frame + 1) % (BUSY_FRAMES * 4);
        let level = self.water_level();
        let view = view_of(&self.session, self.autostart, self.frame, self.elapsed());
        self.tray.animate(&view, level).ok();
        if let Some(window) = self.window.as_ref().filter(|window| window.visible()) {
            window.tick(&window::tick(&view, &self.session.config));
        }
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
        let view = view_of(&self.session, self.autostart, self.frame, self.elapsed());
        self.tray
            .render(&view, state, level, self.session.config.monochrome_icon)
            .ok();
        if let Some(window) = self.window.as_ref().filter(|window| window.visible()) {
            window.render(&window::snapshot(&view, &self.session.config));
        }
    }

    fn render_window(&self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let view = view_of(&self.session, self.autostart, self.frame, self.elapsed());
        window.render(&window::snapshot(&view, &self.session.config));
    }

    fn icon_state(&self) -> IconState {
        icon::state_for(
            self.session.activity.is_some(),
            self.session.failed,
            model::outdated(&self.session.packages).len(),
        )
    }

    fn water_level(&self) -> f32 {
        match &self.session.activity {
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

fn run(config: &Config, work: Work, report: impl Fn(Message)) -> Message {
    match work {
        Work::Check => Message::Checked(check::run(config, |step| report(Message::Checking(step)))),
        Work::Update {
            targets,
            approvals,
            closing,
        } => {
            let announce = |step| report(Message::Step(step));
            Message::Updated(if closing {
                update::close_and_run(config, &targets[0], announce)
            } else {
                update::run(config, &targets, &approvals, announce)
            })
        }
        Work::Remove(target) => {
            let ok = remove::run(config, &target);
            Message::Removed { target, ok }
        }
        Work::SelfUpdate(release) => Message::Replaced(selfupdate::apply(&release)),
    }
}

fn view_of(session: &Session, autostart: bool, frame: u32, elapsed: Duration) -> View<'_> {
    View {
        packages: &session.packages,
        activity: session.activity.as_ref(),
        queue: &session.queue,
        approvals: &session.approvals,
        in_use: &session.in_use,
        self_update: install::managed_by().map_or_else(
            || SelfUpdate::Own {
                release: session.available_release.as_ref(),
                auto_update: session.config.auto_update,
                log: diagnostics::self_update_log_path().is_file(),
            },
            SelfUpdate::Managed,
        ),
        pending_restart: session.pending_restart.as_ref(),
        autostart,
        frame,
        elapsed,
    }
}
