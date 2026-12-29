use crate::config::Config;
use crate::diagnostics;
use crate::model::PackageRef;
use crate::source::{self, PackageSource};

pub fn run(config: &Config, target: &PackageRef) -> bool {
    match apply(config, target) {
        Ok(()) => true,
        Err(report) => {
            diagnostics::record_failures(&report);
            false
        }
    }
}

fn apply(config: &Config, target: &PackageRef) -> std::result::Result<(), String> {
    let sources = source::enabled(config)
        .map_err(|error| format!("{}: no package source is available: {error}\n", target.name))?;
    remove_from(&sources, target)
}

fn remove_from(
    sources: &[Box<dyn PackageSource>],
    target: &PackageRef,
) -> std::result::Result<(), String> {
    source::source_for(sources, &target.name, target.source)?.remove(&target.name)
}

#[cfg(test)]
mod tests;
