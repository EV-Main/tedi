//! A project GitHub names otherwise by now: what its issues' own sinks leave behind goes with them.
//!
//! r[local.sink-only-mutation]

use std::path::Path;

use super::{Local, LocalFs, States};
use crate::{RepoInfo, sink::Sink};

/// `from`, its issues already sunk under `to`.
pub struct Renamed {
	pub from: RepoInfo,
	pub to: RepoInfo,
}

impl Sink<LocalFs> for Renamed {
	type Error = std::io::Error;

	async fn sink(&mut self, old: Option<&Self>) -> Result<bool, std::io::Error> {
		assert!(old.is_none(), "a repo is renamed once");
		assert!(super::store_lock::store_locked(), "a rename moves the store under `lock_store`");
		let (from, old_to) = (Local::load_states(self.from)?, Local::load_states(self.to)?);
		let mut to = old_to.clone();
		for (workflow, issues) in from.held {
			let held = to.held.entry(workflow).or_default();
			for (n, state) in issues {
				held.entry(n).or_insert(state); // held under both: the one under GitHub's name is the newer
			}
		}
		let states = <States as Sink<LocalFs>>::sink(&mut to, Some(&old_to)).await?;
		let project = carry(&Local::project_dir(self.from), &Local::project_dir(self.to))?;
		let milestones = carry(&Local::milestone_project_dir(self.from), &Local::milestone_project_dir(self.to))?;
		Ok(states | project | milestones)
	}
}

/// What of `from` `to` lacks moves there, the rest goes: `to` holds the newer.
fn carry(from: &Path, to: &Path) -> std::io::Result<bool> {
	let entries = match std::fs::read_dir(from) {
		Ok(entries) => entries,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
		Err(e) => return Err(e),
	};
	std::fs::create_dir_all(to)?;
	for entry in entries {
		let entry = entry?;
		let target = to.join(entry.file_name());
		if !target.exists() {
			std::fs::rename(entry.path(), target)?;
		}
	}
	std::fs::remove_dir_all(from)?;
	let owner = from.parent().expect("a project dir sits in its owner's");
	if std::fs::read_dir(owner)?.next().is_none() {
		std::fs::remove_dir(owner)?;
	}
	Ok(true)
}
