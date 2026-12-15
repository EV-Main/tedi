//! A repo GitHub names otherwise by now — renamed, transferred, or its owner renamed — is followed once a read shows it:
//! its store moves under the name GitHub holds, and every reference follows, as `!mv` has them.

use std::collections::BTreeSet;

use color_eyre::eyre::{Result, bail};
use tedi_core::Moved;

use crate::{
	Issue, IssueIndex, IssueLink, IssueSelector, RepoInfo,
	local::{Consensus, FsReader, Local, LocalFs, Renamed, conflict_detect::pending_conflict, consensus::load_consensus_issue},
	mv::repoint,
	open_interactions::SyncMode,
	sink::Sink,
	sprints::load_local_issue,
};

/// Follow every repo noticed renamed since last asked.
pub async fn renames(mode: SyncMode) -> Result<()> {
	for (from, to) in crate::remote::take_renamed() {
		if crate::github::client::get()?.name_by_now(from).await? != Some(to) {
			continue; // one issue was transferred, not its repo
		}
		follow(from, to).await?;
		repoint(&Moved::Repo { from, to }, &[], mode).await?;
		eprintln!("{from} is {to} on GitHub by now: followed");
	}
	Ok(())
}

async fn follow(from: RepoInfo, to: RepoInfo) -> Result<()> {
	let store = crate::local::lock_store().await?;
	let stored = |repo: RepoInfo| -> Result<Vec<IssueIndex>> {
		let prefix = Local::project_dir(repo);
		Local::issue_file_relpaths()?
			.into_iter()
			.map(|rel| Local::issues_dir().join(rel))
			.filter(|path| path.starts_with(&prefix))
			.map(|path| Local::extract_index_from_path(&path))
			.collect()
	};
	let mut tops = BTreeSet::new();
	for index in stored(from)? {
		if let Some(conflict) = pending_conflict(index)? {
			bail!("{from} is {to} on GitHub by now, and {} is unresolved: resolve it, and the store follows", conflict.display());
		}
		match index.index()[0] {
			IssueSelector::GitId(n) => tops.insert(n),
			_ => bail!("{from} is {to} on GitHub by now, and {} is not on GitHub yet: sync it, and the store follows", index),
		};
	}

	let mut moved = Vec::new();
	for n in tops {
		let link = IssueLink::in_project(from, n);
		let old = load_local_issue(&link).await?;
		if load_consensus_issue(IssueIndex::with_index(from, vec![IssueSelector::GitId(n)])).await?.as_ref() != Some(&old) {
			bail!("{from} is {to} on GitHub by now, and {link} holds an edit not synced: sync it, and the store follows");
		}
		let new = match Local::find_by_number(to, n, FsReader) {
			Some(_) => load_local_issue(&IssueLink::in_project(to, n)).await?, // read under GitHub's name since: the newer
			None => {
				let mut new = old.clone();
				new.follow(from, to);
				new
			}
		};
		moved.push((new, old));
	}
	for (new, old) in &mut moved {
		<Issue as Sink<LocalFs>>::sink(new, Some(old)).await?;
	}
	<Renamed as Sink<LocalFs>>::sink(&mut Renamed { from, to }, None).await?;
	if let Some((new, _)) = moved.first_mut() {
		<Issue as Sink<Consensus>>::sink(new, None).await?;
	}
	drop(store);
	Ok(())
}
