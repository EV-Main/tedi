//! A board opened as a profile of its home (`tedi web --home --profile`): what the home keeps of the profile (its reach,
//! states and library) is asked there; what GitHub holds is pulled here with the instance's own GitHub, running no rule.

use std::{
	collections::{BTreeMap, BTreeSet, HashMap},
	sync::{Arc, Mutex, RwLock},
};

use color_eyre::eyre::{Result, WrapErr as _, bail, eyre};
use tedi_adapters::home::Home;
use tedi_core::workflow::State;
use tedi_task_operations::{RepoInfo, local::States, workflow::Workflows};

use crate::api::{Account, Setup, Tick};

/// What the home says of the profile, as of its last tick.
pub(super) struct Held {
	/// Their GitHub login: whom `@me` names.
	pub(super) me: Option<String>,
	/// Their key there, as their library is kept.
	pub(super) viewer: String,
	pub(super) reach: BTreeSet<String>,
}

/// What the home said of the profile last; heard now if it hasn't been reached yet.
pub(super) async fn held(home: &Home) -> Result<Arc<Held>> {
	let known = HELD.read().expect("poisoned only by a panic").clone();
	match known {
		Some(held) => Ok(held),
		None => hear(home).await.wrap_err("the profile's reach is the home's to name"),
	}
}

/// What the home says of the profile now.
async fn hear(home: &Home) -> Result<Arc<Held>> {
	let (setup, account): (Setup, Account) = tokio::try_join!(home.get("setup"), home.get("account"))?;
	let viewer = setup.viewer.ok_or_else(|| eyre!("the home took this session as nobody's"))?;
	let reach = account.scopes.into_iter().flat_map(|s| s.repos).collect();
	let held = Arc::new(Held { me: setup.me, viewer, reach });
	*HELD.write().expect("poisoned only by a panic") = Some(held.clone());
	Ok(held)
}

/// The profile's reach, pulled anew with the instance's own GitHub; what that doesn't reach is told once.
pub(super) async fn pull(home: &Home) -> Result<()> {
	let reach = hear(home).await.wrap_err("nothing of the profile's is pulled until the home is read again")?.reach.clone();
	let owners: BTreeSet<&str> = reach.iter().map(|r| r.split_once('/').expect("listed as `owner/repo`").0).collect();
	let mut listed = Vec::new();
	for owner in owners {
		match tedi_task_operations::pull::heads(owner).await {
			Ok(heads) => listed.extend(heads.into_iter().filter(|h| reach.contains(&h.repo.to_string()))),
			Err(e) if e.is_transient() => bail!("listing {owner}: {e}"),
			Err(_) => {} // reaches none of it: told below
		}
	}
	let pulled: BTreeSet<String> = listed.iter().map(|h| h.repo.to_string()).collect();
	{
		let mut told = TOLD.lock().expect("poisoned only by a panic");
		for repo in reach.difference(&pulled).filter(|r| told.insert((*r).clone())) {
			tracing::warn!("{repo} is the profile's, and this instance's GitHub doesn't reach it: none of its cards are here");
		}
	}
	tedi_task_operations::pull::pull_listed(&listed, &Workflows::default(), jiff::Timestamp::now()).await
}

/// The home's states of what the profile reaches.
pub(super) async fn states(home: &Home) -> Result<HashMap<RepoInfo, States>> {
	let reach = held(home).await?.reach.clone();
	let held: BTreeMap<String, BTreeMap<String, BTreeMap<u64, State>>> = home.ask("states", &serde_json::json!({ "repos": reach })).await?;
	held.into_iter()
		.map(|(repo, held)| {
			let (owner, name) = repo.split_once('/').ok_or_else(|| eyre!("the home's states name {repo}, which is no `owner/repo`"))?;
			let repo = RepoInfo::new(owner, name);
			Ok((repo, States { repo, held }))
		})
		.collect()
}

/// The home's ticks, told here: its board changing is a pull of the profile, its library changing the library's tick.
pub(super) async fn follow(home: &Home) -> Result<()> {
	//LOOP follows the home for the life of the server
	loop {
		let followed = match held(home).await {
			Ok(held) => home
				.follow(async |tick: Tick| match tick {
					Tick::Board => super::announce(super::Pull::Profile),
					Tick::Library => super::told(super::Told::Library(BTreeSet::from([held.viewer.clone()]))),
				})
				.await
				.map_err(color_eyre::Report::from),
			Err(e) => Err(e),
		};
		match followed {
			Ok(()) => tracing::warn!("the home ended its ticks: following anew"),
			Err(e) => tracing::warn!("this board misses the home's changes until it follows them again: {e}"), // its board is read as it is reached again
		}
		tokio::time::sleep(std::time::Duration::from_secs(5)).await;
	}
}

static HELD: RwLock<Option<Arc<Held>>> = RwLock::new(None);
/// Repos of the reach told out of the instance's GitHub.
static TOLD: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
