//! `tedi web`: this store, served as the board.

use std::{net::SocketAddr, path::PathBuf};

use color_eyre::eyre::{Result, bail};
use tedi_task_operations::open_interactions::SyncMode;

use crate::config::{LiveSettings, States};

#[derive(clap::Args)]
pub struct WebArgs {
	#[arg(long)]
	addr: SocketAddr,
	/// The client bundle (`dx bundle -p tedi_web` output). Without it only the API is served, as `dx serve` wants.
	#[arg(long)]
	public: Option<PathBuf>,
	/// Pull this often (`10m`) what this board pulls, catching what no webhook announced: every viewer's connection, or
	/// ungated the config's `watch`.
	#[arg(long)]
	pull_every: Option<jiff::Span>,
	/// Where this board is served, with the path it is under (`https://evinvest.ltd/team/tasks`): each viewer signs in with
	/// GitHub there, sees what the grant they give its App reaches and keeps their own library. Without it the board is
	/// ungated, the instance's GitHub user's.
	#[arg(long, requires = "seal_key")]
	origin: Option<String>,
	/// A file of 32 random bytes, base64 (`head -c32 /dev/urandom | base64`), sealing each viewer's GitHub tokens at rest.
	/// Lost or changed, everyone signs in anew.
	#[arg(long, requires = "origin")]
	seal_key: Option<PathBuf>,
}

pub async fn web_command(settings: &LiveSettings, args: WebArgs, mode: SyncMode, mock: bool) -> Result<()> {
	let config = settings.config()?;
	let States::Here(board) = config.states()? else {
		bail!("`tedi web` reads the config's `board` (`workflows`, `views`, `scopes`)");
	};
	let pull_every = match args.pull_every {
		Some(every) => Some(every.to_duration(jiff::SpanRelativeTo::days_are_24_hours())?.unsigned_abs()),
		None => None,
	};
	let viewer = match (args.origin, args.seal_key) {
		(Some(_), _) if config.watch.is_some() => bail!("a board people sign in to shows each what their own GitHub reaches: it pulls no `watch`"),
		(Some(origin), Some(seal)) => tedi_web::Viewer::GitHub {
			origin,
			seal,
			app: match (mock, config.github_app_client) {
				(true, _) => tedi_web::SignIn::StandIn,
				(false, Some(crate::config::AppClient { id, secret })) => tedi_web::SignIn::App(ev_lib::accounts_server::Client { id, secret }),
				(false, None) => bail!("people sign in to this board through its GitHub App's OAuth client, and no `github_app_client` names it"),
			},
		},
		(None, _) => tedi_web::Viewer::Operator {
			watch: match (config.watch, pull_every, &config.github_webhook_secret) {
				(Some(watch), ..) => watch,
				(None, Some(_), _) => bail!("--pull-every pulls the config's `watch`, and there is none"),
				(None, _, Some(_)) => bail!("a webhook delivery is pulled only for what the config's `watch` names, and there is none"),
				(None, None, None) => Vec::new(),
			},
		},
		(Some(_), None) => unreachable!("clap requires the seal key with an origin"),
	};
	tedi_web::serve(tedi_web::Settings {
		addr: args.addr,
		public: args.public,
		mode,
		workflows: board.workflows()?,
		views: board.views,
		orgs: config.orgs,
		scopes: board.scopes,
		filters: board.filters,
		workspaces: board.workspaces,
		source: board.source,
		pull_every,
		webhook_secret: config.github_webhook_secret,
		viewer,
	})
	.await
}
