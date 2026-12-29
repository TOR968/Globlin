#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceKind {
    Npm,
    Bun,
    Pnpm,
    Yarn,
    Pipx,
    Uv,
    Scoop,
    Cargo,
    Go,
    Dotnet,
    PsGallery,
    Gem,
    Brew,
    Winget,
    Choco,
    Skills,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Catalog {
    Npm,
    PyPi,
    NuGet,
    PsGallery,
    Crates,
    SelfResolved,
    SelfReported,
}

pub const KINDS: [SourceKind; 16] = [
    SourceKind::Npm,
    SourceKind::Bun,
    SourceKind::Pnpm,
    SourceKind::Yarn,
    SourceKind::Pipx,
    SourceKind::Uv,
    SourceKind::Scoop,
    SourceKind::Cargo,
    SourceKind::Go,
    SourceKind::Dotnet,
    SourceKind::PsGallery,
    SourceKind::Gem,
    SourceKind::Brew,
    SourceKind::Winget,
    SourceKind::Choco,
    SourceKind::Skills,
];

impl SourceKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Bun => "bun",
            Self::Pnpm => "pnpm",
            Self::Yarn => "yarn",
            Self::Pipx => "pipx",
            Self::Uv => "uv",
            Self::Scoop => "scoop",
            Self::Cargo => "cargo",
            Self::Go => "go",
            Self::Dotnet => "dotnet",
            Self::PsGallery => "psgallery",
            Self::Gem => "gem",
            Self::Brew => "brew",
            Self::Winget => "winget",
            Self::Choco => "choco",
            Self::Skills => "skills",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        KINDS.into_iter().find(|kind| kind.label() == label)
    }

    pub const fn catalog(self) -> Catalog {
        match self {
            Self::Npm | Self::Bun | Self::Pnpm | Self::Yarn => Catalog::Npm,
            Self::Pipx => Catalog::PyPi,
            Self::Dotnet => Catalog::NuGet,
            Self::PsGallery => Catalog::PsGallery,
            Self::Uv | Self::Scoop | Self::Go | Self::Gem | Self::Brew | Self::Choco => {
                Catalog::SelfResolved
            }
            Self::Cargo => Catalog::Crates,
            Self::Winget | Self::Skills => Catalog::SelfReported,
        }
    }

    pub const fn installs_runtimes(self) -> bool {
        matches!(self, Self::Brew | Self::Scoop)
    }

    pub const fn windows_only(self) -> bool {
        matches!(self, Self::Scoop | Self::Winget | Self::Choco)
    }

    pub fn available_on(self, os: &str) -> bool {
        match self {
            Self::Brew => os != "windows",
            kind if kind.windows_only() => os == "windows",
            _ => true,
        }
    }

    pub fn available(self) -> bool {
        self.available_on(std::env::consts::OS)
    }

    pub fn suffix(self) -> String {
        match self {
            Self::Npm => String::new(),
            kind => format!(" ({})", kind.label()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub version: String,
    pub source: SourceKind,
    pub available: Option<String>,
    pub external: bool,
    pub previous: Option<String>,
    pub asks_admin: bool,
}

impl Installed {
    pub fn new(name: impl Into<String>, version: impl Into<String>, source: SourceKind) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            source,
            available: None,
            external: false,
            previous: None,
            asks_admin: false,
        }
    }

    pub fn reference(&self) -> PackageRef {
        PackageRef::new(self.name.as_str(), self.source)
    }

    #[must_use]
    pub fn with_available(mut self, available: Option<String>) -> Self {
        self.available = available;
        self
    }

    #[must_use]
    pub fn with_previous(mut self, previous: Option<String>) -> Self {
        self.previous = previous;
        self
    }

    #[must_use]
    pub const fn with_asks_admin(mut self, asks_admin: bool) -> Self {
        self.asks_admin = asks_admin;
        self
    }

    #[must_use]
    pub const fn with_external(mut self, external: bool) -> Self {
        self.external = external;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Current,
    Outdated { latest: String },
    Unknown,
    Ignored,
}

impl Status {
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Outdated { .. } => "outdated",
            Self::Unknown => "unknown",
            Self::Ignored => "ignored",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub current: String,
    pub source: SourceKind,
    pub status: Status,
    pub asks_admin: bool,
}

impl Package {
    pub fn reference(&self) -> PackageRef {
        PackageRef::new(self.name.as_str(), self.source)
    }

    pub fn latest(&self) -> Option<&str> {
        match &self.status {
            Status::Outdated { latest } => Some(latest),
            _ => None,
        }
    }

    pub fn stamp(&self) -> Option<String> {
        self.latest()
            .map(|latest| format!("{}@{latest}", self.reference().key()))
    }

    pub fn update_target(&self) -> Option<UpdateTarget> {
        Some(UpdateTarget {
            name: self.name.clone(),
            source: self.source,
            from: self.current.clone(),
            to: self.latest()?.to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateTarget {
    pub name: String,
    pub source: SourceKind,
    pub from: String,
    pub to: String,
}

impl UpdateTarget {
    pub fn reference(&self) -> PackageRef {
        PackageRef::new(self.name.as_str(), self.source)
    }

    pub fn is(&self, package: &PackageRef) -> bool {
        self.name == package.name && self.source == package.source
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedScript {
    pub name: String,
    pub version: String,
    pub scripts: String,
}

impl BlockedScript {
    pub fn package(&self) -> String {
        if self.version.is_empty() {
            self.name.clone()
        } else {
            format!("{}@{}", self.name, self.version)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub target: UpdateTarget,
    pub scripts: Vec<BlockedScript>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InUse {
    pub target: UpdateTarget,
    pub programs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageRef {
    pub name: String,
    pub source: SourceKind,
}

impl PackageRef {
    pub fn new(name: impl Into<String>, source: SourceKind) -> Self {
        Self {
            name: name.into(),
            source,
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let (label, name) = key.split_once(':')?;
        if name.is_empty() {
            return None;
        }
        Some(Self::new(name, SourceKind::from_label(label)?))
    }

    pub fn key(&self) -> String {
        format!("{}:{}", self.source.label(), self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotApplicable,
    Cancelled,
    Busy,
    InUse,
    NeedsPassword,
}

impl Refusal {
    pub const fn reason(self) -> &'static str {
        match self {
            Self::NotApplicable => "no update applies to this system",
            Self::Cancelled => "the administrator prompt was cancelled",
            Self::Busy => "another installation was in progress",
            Self::InUse => "its program is running; close it and update again",
            Self::NeedsPassword => "it needs an administrator password; turn on Touch ID for sudo",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Done,
    Failed,
    Skipped,
    Active,
    Queued,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub targets: Vec<UpdateTarget>,
    pub index: usize,
    pub results: Vec<Option<RowState>>,
}

impl Batch {
    pub fn new(targets: Vec<UpdateTarget>) -> Self {
        let results = vec![None; targets.len()];
        Self {
            targets,
            index: 0,
            results,
        }
    }

    pub fn current(&self) -> Option<&UpdateTarget> {
        self.targets.get(self.index)
    }

    pub fn total(&self) -> usize {
        self.targets.len()
    }

    pub fn done(&self) -> usize {
        self.results
            .iter()
            .filter(|result| result.is_some())
            .count()
    }

    pub fn state_of(&self, position: usize) -> RowState {
        match self.results.get(position) {
            Some(Some(state)) => *state,
            _ if position == self.index => RowState::Active,
            _ => RowState::Queued,
        }
    }

    pub fn start(&mut self, position: usize) {
        self.index = position;
    }

    pub fn finish(&mut self, position: usize, state: RowState) {
        if let Some(slot) = self.results.get_mut(position) {
            *slot = Some(state);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStep {
    Starting,
    Listing(SourceKind),
    Asking,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activity {
    Checking { step: CheckStep },
    Updating { batch: Batch },
    Removing { target: PackageRef },
    SelfUpdate,
}

pub fn outdated(packages: &[Package]) -> Vec<&Package> {
    packages
        .iter()
        .filter(|package| package.latest().is_some())
        .collect()
}

pub fn unchecked(packages: &[Package]) -> Vec<&Package> {
    packages
        .iter()
        .filter(|package| package.status == Status::Unknown)
        .collect()
}

pub fn in_update_order(mut targets: Vec<UpdateTarget>) -> Vec<UpdateTarget> {
    targets.sort_by_key(|target| target.source.installs_runtimes());
    targets
}

pub fn updatable(packages: &[Package]) -> Vec<&Package> {
    packages
        .iter()
        .filter(|package| package.update_target().is_some())
        .collect()
}

pub fn stamps(packages: &[Package]) -> Vec<String> {
    let mut stamps: Vec<String> = packages.iter().filter_map(Package::stamp).collect();
    stamps.sort();
    stamps
}

#[cfg(test)]
mod tests;
