//! Accounts: each viewer signs in with GitHub, and the App's user token they grant is kept for them (`ev_lib`'s accounts).
//! What it reaches through the App's installations is all they see, and they act as it there.

use std::{
	collections::{BTreeMap, BTreeSet},
	path::PathBuf,
};

use color_eyre::eyre::{Result, WrapErr as _, bail, eyre};
use dioxus::server::http::HeaderMap;
use ev_lib::{
	accounts::{Connection, ConnectionState, Provider, SignedIn},
	accounts_server::{self as acc, Brokered, Custody, GitHub, Proven, Refusal, store::Sqlite},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use tedi_task_operations::{
	RepoInfo,
	github::{
		self, RepoHead,
		client::{self, Actor},
	},
	reach::Reach,
};
use tokio::sync::Mutex;

use super::{Viewer, settings};
use crate::api::{self, Outcome, Stored};

/// Who signs in: whoever GitHub proves, by their GitHub id, the grant they bring kept.
pub struct Directory {
	pub(super) custody: Custody<GitHub, Sqlite>,
	/// Where a GitHub is connected anew.
	pub(super) connect: String,
	/// Where the App is installed on an org, so what is there is reached: none for a mock, which is no App.
	pub(super) install: Option<String>,
}

impl acc::Directory for Directory {
	/// The GitHub user's id: a login can be renamed, this can't.
	type Payload = String;

	async fn admit(&self, proven: Proven) -> Result<Result<String, Refusal>, acc::Error> {
		let Proven::GitHub { identity, grant } = proven else { return Ok(Err(Refusal("provider"))) }; // GitHub alone is offered
		self.custody.keep(&identity.subject, &identity, &grant).await?;
		let first = read(&identity.subject).map_err(|e| acc::Error::Corrupt(format!("{e:#}")))?.is_none();
		if first {
			super::announce(super::Pull::Account(identity.subject.clone())); // its reach is pulled once here; after, as everyone's is
		}
		Ok(Ok(identity.subject))
	}

	async fn view(&self, key: &String) -> Result<SignedIn, acc::Error> {
		let held = self
			.custody
			.held(key)
			.await?
			.ok_or_else(|| acc::Error::Corrupt(format!("{key} is signed in and keeps no grant")))?;
		let login = held.login.clone().ok_or_else(|| acc::Error::Corrupt(format!("{key}'s grant names no login")))?;
		let state = held.state_at(Timestamp::now().as_second());
		Ok(SignedIn {
			name: held.name,
			handle: format!("@{login}"),
			manage: None,
			connections: vec![Connection {
				provider: Provider::GitHub,
				login: Some(login),
				state,
				manage: self.install.clone(),
				connect: (state != ConnectionState::Active).then(|| self.connect.clone()),
			}],
		})
	}
}

pub async fn account(headers: &HeaderMap) -> Result<api::Account> {
	if let Viewer::Profile(home) = &settings().viewer {
		return Ok(home.get("account").await?);
	}
	let (view, account) = match signed(headers).await? {
		Some(Signed { subject, actor }) if subject != actor => (
			ev_lib::accounts::AccountView::SignedIn(acc::Directory::view(signing()?.directory(), &subject).await?),
			read(&subject)?.expect("named by `people`"),
		),
		Some(Signed { subject, .. }) => (signing()?.view(headers).await?, read(&subject)?.unwrap_or_default()), // not pulled yet: it reaches nothing of its own
		None => (signing()?.view(headers).await?, Account::default()),
	};
	Ok(api::Account {
		view,
		scopes: account
			.scopes
			.iter()
			.map(|(scope, s)| Stored {
				scope: scope.clone(),
				repos: s.listed.clone(),
				outcome: s.outcome.clone(),
			})
			.collect(),
	})
}

/// Who a request is: whose board it is (`subject`: their reach and library) and who signed in (`actor`, whose grant acts on
/// GitHub). The same, unless `Tedi-Profile` names another (`github:<login>`) whom `act_as` lets the actor act as.
pub(super) struct Signed {
	pub(super) subject: String,
	actor: String,
}

pub(super) async fn signed(headers: &HeaderMap) -> Result<Option<Signed>> {
	let profile = match headers.get("tedi-profile") {
		Some(p) => Some(p.to_str().map_err(|_| eyre!("a profile is `github:<login>`"))?),
		None => None,
	};
	let Some(actor) = signing()?.signed(headers).await? else {
		if let Some(profile) = profile {
			bail!("sign in to act as {profile}");
		}
		return Ok(None);
	};
	let Some(profile) = profile else { return Ok(Some(Signed { subject: actor.clone(), actor })) };
	let login = profile.strip_prefix("github:").ok_or_else(|| eyre!("a profile is `github:<login>`, not {profile}"))?;
	let people = people()?;
	let named: Vec<&String> = people.iter().filter(|(_, l)| l.eq_ignore_ascii_case(login)).map(|(key, _)| key).collect();
	let subject = match named.as_slice() {
		[one] => (*one).clone(),
		[] => bail!("nobody here signed in as {login}"),
		_ => bail!(
			"{} accounts here last signed in as {login}, one renamed since: which is {login} is unknown until each is pulled",
			named.len()
		),
	};
	if subject == actor {
		return Ok(Some(Signed { subject, actor }));
	}
	let Viewer::GitHub { act_as, .. } = &settings().viewer else {
		unreachable!("signed in on a gated instance alone")
	};
	if !act_as.iter().any(|id| id.to_string() == actor) {
		let may: Vec<String> = act_as
			.iter()
			.map(|id| people.get(&id.to_string()).map_or_else(|| id.to_string(), |l| format!("{l} ({id})")))
			.collect();
		match may.is_empty() {
			true => bail!("you may not act as {login}: nobody here may act as another"),
			false => bail!("you may not act as {login}: `act_as` lets {} alone", may.join(", ")),
		}
	}
	let route = dioxus_fullstack::FullstackContext::current().map(|c| c.parts_mut().uri.path().to_owned());
	tracing::info!(actor, subject, ?route, "acting as another");
	Ok(Some(Signed { subject, actor }))
}

/// A viewer's GitHub, as their grant lets one act.
pub(super) struct Connected {
	login: String,
	token: String,
}

/// `None`: they keep no usable grant. `fresh`: past the token held, as after GitHub refused it.
async fn connected(key: &str, fresh: bool) -> Result<Option<Connected>> {
	match signing()?.directory().custody.token(&key.to_owned(), fresh).await? {
		Brokered::Token { access_token, held, .. } => Ok(Some(Connected {
			login: held.login.ok_or_else(|| eyre!("{key}'s grant names no login"))?,
			token: access_token,
		})),
		Brokered::NotConnected | Brokered::Linked | Brokered::Broken(_) => Ok(None),
	}
}

/// A request's viewer: whose board it is, acted on as whoever signed in.
pub(super) struct Caller {
	pub(super) reach: Reach,
	/// `None`: the instance itself.
	actor: Option<Actor>,
	/// Those the actor's own grant acts on, lowercased.
	owners: BTreeSet<String>,
	/// The subject's GitHub login: whom `@me` names.
	pub(super) me: Option<String>,
}
impl Caller {
	pub(super) async fn of(headers: &HeaderMap) -> Result<Self> {
		match &settings().viewer {
			Viewer::Operator { .. } =>
				return Ok(Self {
					reach: Reach::All,
					actor: None,
					owners: BTreeSet::new(),
					me: client::login(),
				}),
			Viewer::Profile(home) => {
				let held = super::profile::held(home).await?;
				return Ok(Self {
					reach: Reach::Of(held.reach.clone()),
					actor: None,
					owners: BTreeSet::new(),
					me: held.me.clone(),
				});
			}
			Viewer::GitHub { .. } => {}
		}
		let nobody = || -> Result<Self> {
			Ok(Self {
				reach: Reach::Of(BTreeSet::new()),
				actor: Some(Actor::try_new(None, &BTreeMap::new())?),
				owners: BTreeSet::new(),
				me: None,
			})
		};
		let Some(Signed { subject, actor }) = signed(headers).await? else { return nobody() };
		let Some(connected) = connected(&actor, false).await? else {
			return nobody(); // what an earlier grant listed is no longer theirs
		};
		let own = read(&actor)?.unwrap_or_default(); // not pulled yet: it reaches nothing of its own
		let (reach, me) = match subject == actor {
			true => (own.reach(), Some(connected.login.clone())),
			false => {
				let theirs = read(&subject)?.expect("named by `people`");
				(theirs.reach(), theirs.login)
			}
		};
		Ok(Self {
			reach,
			actor: Some(own.actor(&connected)?),
			owners: own.scopes.keys().cloned().collect(),
			me,
		})
	}

	/// Refused unless what they make in `repo` is made with their own grant: the instance's would make it for anyone.
	pub(super) fn creates_on(&self, repo: RepoInfo) -> Result<()> {
		let owner = repo.owner().expect("a GitHub repo parses with its owner");
		match self.actor.is_none() || self.owners.contains(&owner.to_lowercase()) {
			true => Ok(()),
			false => bail!("your GitHub connection doesn't reach {owner}: sign in, or install the App there"),
		}
	}

	/// `f`, done as them.
	pub(super) async fn act<F: Future>(&self, f: F) -> F::Output {
		match &self.actor {
			Some(actor) => github::client::acting(actor.clone(), f).await,
			None => f.await,
		}
	}
}

/// What tedi keeps of a viewer: what their grant reached when last pulled. Its token is the accounts' store's.
#[derive(Default, Deserialize, Serialize)]
pub(super) struct Account {
	/// Whom their connection signed as when last pulled.
	pub(super) login: Option<String>,
	/// By owner the connection's token reached through the App's installations, lowercased.
	scopes: BTreeMap<String, Scoped>,
}
impl Account {
	fn reach(&self) -> Reach {
		Reach::Of(self.scopes.values().flat_map(|s| s.listed.iter().cloned()).collect())
	}

	/// As `connected` on every owner it reached, as the instance elsewhere.
	fn actor(&self, connected: &Connected) -> Result<Actor> {
		let keys = self.scopes.keys().map(|owner| (owner.clone(), connected.token.clone())).collect();
		Ok(Actor::try_new(Some(connected.login.clone()), &keys)?)
	}
}

#[derive(Default, Deserialize, Serialize)]
struct Scoped {
	/// What the connection listed of it on its last pull.
	listed: BTreeSet<String>,
	outcome: Option<Outcome>,
}

/// The owners `key`'s grant reaches, each pulled as them; of those, only the one holding `only` when that is given.
pub(super) async fn pull(key: &str, only: Option<&str>) -> Result<()> {
	let installations = async |connected: &Option<Connected>| match connected {
		Some(c) => Ok(Some(github::client::get()?.installations_of(&c.token).await)),
		None => Result::<_>::Ok(None),
	};
	let mut held = connected(key, false).await?;
	let mut owners = installations(&held).await?;
	if let Some(Err(e)) = &owners
		&& e.is_unauthorized()
	{
		held = connected(key, true).await?; // GitHub refused the token held: a refresh finds out why
		owners = installations(&held).await?;
	}
	let connected = held;
	let scopes: Vec<String> = {
		let _held = ACCOUNTS.lock().await;
		let mut account = read(key)?.unwrap_or_default(); // dropped meanwhile: kept anew, as its connection says
		match &owners {
			Some(Ok(owners)) => {
				let owners: BTreeSet<String> = owners.iter().map(|o| o.to_lowercase()).collect();
				account.scopes.retain(|owner, _| owners.contains(owner));
				for owner in owners {
					account.scopes.entry(owner).or_default();
				}
			}
			Some(Err(e)) if e.is_transient() => {}         // GitHub didn't say: what it last listed stands
			Some(Err(_)) | None => account.scopes.clear(), // reached by that connection alone
		}
		account.login = connected.as_ref().map(|c| c.login.clone());
		write(key, &account)?;
		account.scopes.keys().filter(|owner| only.is_none_or(|repo| names(owner, repo))).cloned().collect()
	};
	let Some(connected) = connected else { return Ok(()) };
	let actor = read(key)?.expect("written above").actor(&connected)?;
	for scope in scopes {
		let listed = github::client::acting(actor.clone(), tedi_task_operations::pull::heads(&scope)).await;
		let pulled = match &listed {
			Ok(repos) => {
				let own: Vec<RepoHead> = repos.iter().filter(|r| only.is_none_or(|o| o.eq_ignore_ascii_case(&r.repo.to_string()))).cloned().collect();
				github::client::acting(actor.clone(), tedi_task_operations::pull::pull_listed(&own, &settings().workflows, Timestamp::now())).await
			}
			Err(e) => Err(eyre!("{e}")),
		};
		let _held = ACCOUNTS.lock().await;
		let mut account = read(key)?.expect("never dropped");
		let Some(scoped) = account.scopes.get_mut(&scope) else { continue }; // its installation went meanwhile
		match listed {
			Ok(repos) => scoped.listed = repos.iter().map(|r| r.repo.to_string()).collect(),
			Err(e) if e.is_transient() => {} // GitHub didn't say: what it last listed stands
			Err(_) => scoped.listed.clear(),
		}
		scoped.outcome = Some(Outcome {
			at: Timestamp::now(),
			error: pulled.err().map(|e| format!("{e:#}")),
		});
		write(key, &account)?;
	}
	Ok(())
}

/// The accounts reaching an owner `repo` is under.
pub(super) fn naming(repo: &str) -> Result<Vec<String>> {
	let mut out = Vec::new();
	for key in keys()? {
		if read(&key)?.expect("listed").scopes.keys().any(|owner| names(owner, repo)) {
			out.push(key);
		}
	}
	Ok(out)
}

/// Each account's login, by viewer, as their connection last signed.
pub(super) fn people() -> Result<BTreeMap<String, String>> {
	let mut out = BTreeMap::new();
	for key in keys()? {
		if let Some(login) = read(&key)?.expect("listed").login {
			out.insert(key, login);
		}
	}
	Ok(out)
}

pub(super) fn keys() -> Result<Vec<String>> {
	let entries = match std::fs::read_dir(dir()) {
		Ok(entries) => entries,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()), // nobody connected yet
		Err(e) => return Err(e.into()),
	};
	let mut out = Vec::new();
	for entry in entries {
		let path = entry?.path();
		if path.extension().is_some_and(|e| e == "json")
			&& let Some(key) = path.file_stem().and_then(|s| s.to_str())
		{
			out.push(key.to_string());
		}
	}
	Ok(out)
}

/// Held across each account's read-modify-write.
static ACCOUNTS: Mutex<()> = Mutex::const_new(());

pub(super) fn signing() -> Result<&'static super::Signing> {
	match &settings().viewer {
		Viewer::GitHub { .. } => Ok(super::SIGNING.get().expect("set by `serve` before the router exists")),
		Viewer::Operator { .. } => bail!("this instance is ungated: it acts as its operator, who reaches all of it"),
		Viewer::Profile(_) => bail!("this instance shows a profile of its home, whose accounts are the home's"),
	}
}

//#[codestyle::skip(swappable-args)]
fn names(owner: &str, repo: &str) -> bool {
	repo.split_once('/').map_or(repo, |(o, _)| o).eq_ignore_ascii_case(owner)
}

fn dir() -> PathBuf {
	tedi_task_operations::paths::data_dir("web/accounts")
}

/// None: never seen connected.
pub(super) fn read(key: &str) -> Result<Option<Account>> {
	let file = dir().join(format!("{key}.json"));
	match std::fs::read_to_string(&file) {
		Ok(json) => Ok(Some(serde_json::from_str(&json).wrap_err_with(|| format!("{} doesn't read as an account", file.display()))?)),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
		Err(e) => Err(e.into()),
	}
}

pub(super) fn write(key: &str, account: &Account) -> Result<()> {
	let file = dir().join(format!("{key}.json"));
	std::fs::create_dir_all(dir())?;
	let fresh = file.with_extension("json.new");
	std::fs::write(&fresh, serde_json::to_string_pretty(account)?)?;
	std::fs::rename(&fresh, &file)?; // whole or not at all
	Ok(())
}
