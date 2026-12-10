use std::cmp::Reverse;

use serde::Serialize;

use crate::config::Config;
use crate::model::{
    Activity, Batch, Blocked, Catalog, CheckStep, InUse, Package, RowState, SourceKind, Status,
    UpdateTarget, KINDS,
};
use crate::queue::Pending;
use crate::tray::{self, SelfUpdate, View};

mod shell;

pub use shell::{show_in_dock, Window};

pub const TITLE: &str = "Globlin";
pub const WIDTH: f64 = 960.0;
pub const HEIGHT: f64 = 640.0;

const UI: &str = include_str!("window/ui.html");
const OWN_PAGE_BLANK: &str = "about:blank";
const OWN_PAGE_DATA: &str = "data:text/html";

const SILENT_NOTE: &str =
    "Updates new versions as soon as a check finds them, with no notification unless one fails.";
const SILENT_ELEVATION_NOTE: &str =
    " Windows still asks before an installer that needs an administrator.";

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Wording {
    pub autostart_note: String,
    pub monochrome_label: String,
    pub silent_note: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct Snapshot {
    pub wording: Wording,
    pub headline: String,
    pub title: String,
    pub busy: bool,
    pub checking: bool,
    pub check: Vec<CheckRow>,
    pub version: &'static str,
    pub autostart: bool,
    pub auto_update: bool,
    pub auto_approve: bool,
    pub update_on_start: bool,
    pub silent_updates: bool,
    pub choco_one_prompt: Option<bool>,
    pub winget_one_prompt: Option<bool>,
    pub monochrome_icon: bool,
    pub self_update: Option<String>,
    pub managed_by: Option<&'static str>,
    pub sources: Vec<SourceRow>,
    pub packages: Vec<Row>,
    pub batch: Vec<BatchRow>,
    pub approvals: Vec<ApprovalRow>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    pub name: String,
    pub source: &'static str,
    pub current: String,
    pub latest: Option<String>,
    pub status: &'static str,
    pub elevation: Option<Elevation>,
    pub in_use: Option<InUseTag>,
    pub pending: Option<&'static str>,
    pub update_id: String,
    pub ignore_id: String,
    pub remove_id: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct InUseTag {
    pub programs: String,
    pub close_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Elevation {
    pub label: &'static str,
    pub detail: &'static str,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct SourceRow {
    pub label: &'static str,
    pub id: String,
    pub enabled: bool,
    pub elevation: Option<Elevation>,
    pub total: usize,
    pub outdated: usize,
    pub section: &'static str,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct CheckRow {
    pub label: &'static str,
    pub state: &'static str,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct BatchRow {
    pub key: String,
    pub name: String,
    pub source: &'static str,
    pub from: String,
    pub to: String,
    pub state: &'static str,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ApprovalRow {
    pub name: String,
    pub source: &'static str,
    pub from: String,
    pub to: String,
    pub scripts: Vec<ScriptRow>,
    pub approve_id: String,
    pub dismiss_id: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ScriptRow {
    pub package: String,
    pub scripts: String,
}

pub fn snapshot(view: &View, config: &Config) -> Snapshot {
    snapshot_on(view, config, std::env::consts::OS)
}

fn snapshot_on(view: &View, config: &Config, os: &str) -> Snapshot {
    let (self_update, auto_update, managed_by) = match view.self_update {
        SelfUpdate::Managed(manager) => (None, false, Some(manager.label())),
        SelfUpdate::Own {
            release,
            auto_update,
            ..
        } => (
            release.map(|release| release.version.to_string()),
            auto_update,
            None,
        ),
    };
    let sources = source_rows(view.packages, config, os);
    Snapshot {
        wording: wording(os),
        headline: tray::headline(view),
        title: title(view),
        busy: view.activity.is_some(),
        checking: matches!(view.activity, Some(Activity::Checking { .. })),
        check: check_rows(view.activity, config, os),
        version: env!("CARGO_PKG_VERSION"),
        autostart: view.autostart,
        auto_update,
        auto_approve: config.auto_approve_scripts,
        update_on_start: config.update_all_on_start,
        silent_updates: config.silent_updates,
        choco_one_prompt: SourceKind::Choco
            .available_on(os)
            .then_some(config.choco_one_prompt),
        winget_one_prompt: SourceKind::Winget
            .available_on(os)
            .then_some(config.winget_one_prompt),
        monochrome_icon: config.monochrome_icon,
        self_update,
        managed_by,
        packages: package_rows(view, &sources, config),
        sources,
        batch: batch_rows(view),
        approvals: view.approvals.iter().map(approval_row).collect(),
    }
}

fn package_rows(view: &View, sources: &[SourceRow], config: &Config) -> Vec<Row> {
    let mut ordered: Vec<&Package> = view.packages.iter().collect();
    ordered.sort_by_key(|package| {
        (
            sources
                .iter()
                .position(|source| source.label == package.source.label()),
            status_rank(&package.status),
        )
    });
    ordered
        .into_iter()
        .map(|package| row(package, config, view))
        .collect()
}

fn status_rank(status: &Status) -> u8 {
    match status {
        Status::Outdated { .. } => 0,
        Status::Unknown => 1,
        Status::Current => 2,
        Status::Ignored => 3,
    }
}

fn row(package: &Package, config: &Config, view: &View) -> Row {
    Row {
        key: tray::key_of(package),
        name: package.name.clone(),
        source: package.source.label(),
        current: package.current.clone(),
        latest: package.latest().map(ToString::to_string),
        status: package.status.label(),
        elevation: package
            .asks_admin
            .then_some(TOUCH_ID)
            .or_else(|| elevation(package.source, config)),
        in_use: view
            .in_use
            .iter()
            .find(|entry| entry.target.is(&package.name, package.source))
            .map(in_use_tag),
        pending: view
            .queue
            .pending(&package.name, package.source, view.activity)
            .map(Pending::label),
        update_id: tray::update_id(package),
        ignore_id: tray::ignore_id(package),
        remove_id: tray::remove_id(package),
    }
}

fn in_use_tag(entry: &InUse) -> InUseTag {
    let mut counted: Vec<(&str, usize)> = Vec::new();
    for program in &entry.programs {
        match counted.iter_mut().find(|(name, _)| name == program) {
            Some((_, count)) => *count += 1,
            None => counted.push((program, 1)),
        }
    }
    let programs = counted
        .into_iter()
        .map(|(name, count)| match count {
            1 => name.to_string(),
            count => format!("{name} ×{count}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    InUseTag {
        programs,
        close_id: tray::close_update_id(&entry.target),
    }
}

fn wording(os: &str) -> Wording {
    let tray = if os == "macos" { "menu bar" } else { "tray" };
    let elevation = if os == "windows" {
        SILENT_ELEVATION_NOTE
    } else {
        ""
    };
    Wording {
        autostart_note: format!(
            "Starts in the {tray} when you sign in, without opening this window."
        ),
        monochrome_label: format!("Monochrome {tray} icon"),
        silent_note: format!("{SILENT_NOTE}{elevation}"),
    }
}

fn source_rows(packages: &[Package], config: &Config, os: &str) -> Vec<SourceRow> {
    let mut rows: Vec<SourceRow> = KINDS
        .into_iter()
        .filter(|kind| kind.available_on(os))
        .map(|kind| source_row(kind, packages, config))
        .collect();
    rows.sort_by_key(|row| {
        (
            !row.enabled,
            row.total == 0,
            Reverse(row.outdated),
            Reverse(row.total),
        )
    });
    rows
}

fn source_row(kind: SourceKind, packages: &[Package], config: &Config) -> SourceRow {
    let mine: Vec<&Package> = packages
        .iter()
        .filter(|package| package.source == kind)
        .collect();
    let enabled = config.source_enabled(kind);
    SourceRow {
        label: kind.label(),
        id: tray::source_id(kind),
        enabled,
        elevation: elevation(kind, config),
        total: mine.len(),
        outdated: mine
            .iter()
            .filter(|package| matches!(package.status, Status::Outdated { .. }))
            .count(),
        section: section(enabled, &mine),
    }
}

fn section(enabled: bool, mine: &[&Package]) -> &'static str {
    let any = |wanted: fn(&Status) -> bool| mine.iter().any(|package| wanted(&package.status));
    if !enabled {
        "off"
    } else if mine.is_empty() {
        "empty"
    } else if any(|status| matches!(status, Status::Outdated { .. })) {
        "updates"
    } else if any(|status| *status == Status::Unknown) {
        "attention"
    } else if any(|status| *status == Status::Current) {
        "current"
    } else {
        "ignored"
    }
}

fn title(view: &View) -> String {
    let checking = matches!(view.activity, Some(Activity::Checking { .. }));
    if view.packages.is_empty() && checking {
        return "Looking for packages".to_string();
    }
    let verdict = tray::verdict(view.packages);
    let mut letters = verdict.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn check_rows(activity: Option<&Activity>, config: &Config, os: &str) -> Vec<CheckRow> {
    let Some(Activity::Checking { step }) = activity else {
        return Vec::new();
    };
    KINDS
        .into_iter()
        .filter(|kind| kind.available_on(os) && config.source_enabled(*kind))
        .map(|kind| CheckRow {
            label: kind.label(),
            state: check_state(kind, *step),
        })
        .collect()
}

fn check_state(kind: SourceKind, step: CheckStep) -> &'static str {
    let order = |kind| KINDS.iter().position(|each| *each == kind);
    match step {
        CheckStep::Listing(current) if current == kind => "listing",
        CheckStep::Listing(current) if order(kind) < order(current) => "listed",
        CheckStep::Starting | CheckStep::Listing(_) => "waiting",
        CheckStep::Asking => match kind.catalog() {
            Catalog::SelfReported | Catalog::SelfResolved => "listed",
            _ => "asking",
        },
    }
}

const TOUCH_ID: Elevation = Elevation {
    label: "Touch ID",
    detail: "Homebrew runs this installer package as administrator, so macOS asks for your fingerprint or password. Turn on Touch ID for sudo first (see the README), or the update cannot ask and is skipped.",
};

fn elevation(kind: SourceKind, config: &Config) -> Option<Elevation> {
    match kind {
        SourceKind::Winget if config.winget_one_prompt => Some(Elevation {
            label: "asks for admin",
            detail: "Windows asks once for all the winget updates in a batch, and each one then runs as administrator. An uninstall still runs as you.",
        }),
        SourceKind::Winget => Some(Elevation {
            label: "may ask for admin",
            detail: "winget runs as you. A package installed for you alone updates without asking; one installed for the whole machine shows its own Windows administrator prompt.",
        }),
        SourceKind::Choco if config.choco_one_prompt => Some(Elevation {
            label: "asks for admin",
            detail: "Chocolatey needs an administrator for every change. Windows asks once for all the choco updates in a batch, and once for each uninstall.",
        }),
        SourceKind::Choco => Some(Elevation {
            label: "asks for admin",
            detail: "Chocolatey needs an administrator for every change, so Windows asks once for each choco update or uninstall.",
        }),
        _ => None,
    }
}

fn batch_rows(view: &View) -> Vec<BatchRow> {
    let Some(Activity::Updating { batch }) = view.activity else {
        return Vec::new();
    };
    let running = batch
        .targets
        .iter()
        .enumerate()
        .map(|(position, target)| batch_row(target, state_label(batch, position)));
    let waiting = view
        .queue
        .queued_updates()
        .map(|target| batch_row(target, "queued"));
    running.chain(waiting).collect()
}

fn batch_row(target: &UpdateTarget, state: &'static str) -> BatchRow {
    BatchRow {
        key: tray::target_key(target),
        name: target.name.clone(),
        source: target.source.label(),
        from: target.from.clone(),
        to: target.to.clone(),
        state,
    }
}

fn approval_row(blocked: &Blocked) -> ApprovalRow {
    ApprovalRow {
        name: blocked.target.name.clone(),
        source: blocked.target.source.label(),
        from: blocked.target.from.clone(),
        to: blocked.target.to.clone(),
        scripts: blocked
            .scripts
            .iter()
            .map(|script| ScriptRow {
                package: script.package(),
                scripts: script.scripts.clone(),
            })
            .collect(),
        approve_id: tray::approve_id(&blocked.target),
        dismiss_id: tray::dismiss_id(&blocked.target),
    }
}

fn state_label(batch: &Batch, position: usize) -> &'static str {
    match batch.state_of(position) {
        RowState::Done => "done",
        RowState::Failed => "failed",
        RowState::Skipped => "skipped",
        RowState::Active => "active",
        RowState::Queued => "queued",
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Tick {
    pub headline: String,
    pub busy: bool,
    pub checking: bool,
    pub check: Vec<CheckRow>,
    pub batch: Vec<BatchRow>,
}

pub fn tick(view: &View, config: &Config) -> Tick {
    tick_on(view, config, std::env::consts::OS)
}

fn tick_on(view: &View, config: &Config, os: &str) -> Tick {
    Tick {
        headline: tray::headline(view),
        busy: view.activity.is_some(),
        checking: matches!(view.activity, Some(Activity::Checking { .. })),
        check: check_rows(view.activity, config, os),
        batch: batch_rows(view),
    }
}

pub fn payload(snapshot: &Snapshot) -> String {
    serde_json::to_string(snapshot).unwrap_or_else(|_| "null".to_string())
}

pub fn is_own_page(uri: &str) -> bool {
    uri == OWN_PAGE_BLANK || uri.starts_with(OWN_PAGE_DATA)
}

pub fn script(snapshot: &Snapshot) -> String {
    format!("window.globlin.render({})", payload(snapshot))
}

pub fn tick_script(tick: &Tick) -> String {
    let body = serde_json::to_string(tick).unwrap_or_else(|_| "null".to_string());
    format!("window.globlin.tick({body})")
}

pub type Screen = ((i32, i32), (u32, u32));

pub fn on_a_screen(point: (i32, i32), screens: &[Screen]) -> bool {
    screens.iter().any(|&((left, top), (width, height))| {
        let (x, y) = (i64::from(point.0), i64::from(point.1));
        let (left, top) = (i64::from(left), i64::from(top));
        x >= left && y >= top && x < left + i64::from(width) && y < top + i64::from(height)
    })
}

#[cfg(test)]
mod tests;
