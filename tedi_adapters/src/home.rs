//! The home: the `tedi web` that holds the workflow states, asked over its own API, through whatever gate stands before it.

use std::path::PathBuf;

use ev_lib::accounts_server::cli;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tedi_core::{
	IssueLink,
	board::{Answer, GroupBy, Listing},
	conflict::Edited,
	workflow::State,
};

/// `<rev> <the commit's unix time>`, given by the flake's build; none: a build no commit was named to (`cargo b`).
pub const BUILD: Option<&str> = option_env!("TEDI_BUILD");

const BUILD_HEADER: &str = "tedi-build";
#[derive(Debug, thiserror::Error)]
pub enum HomeError {
	#[error("{0} can't be reached")]
	Unreachable(String, #[source] reqwest::Error),
	#[error("{0} doesn't know this session: run `tedi login`")]
	SignedOut(String),
	#[error("{0}")]
	Refused(String),
	/// Most often the home and this tedi a deploy apart: what one sends, the other no longer (or not yet) reads.
	#[error("{url}/api/{what} answered in a shape this tedi can't read, at `{at}`: {error}\n{}", behind(.theirs.as_deref()))]
	Unreadable {
		url: String,
		what: String,
		at: String,
		error: String,
		/// The home's `tedi-build`; none: it predates naming one.
		theirs: Option<String>,
	},
	#[error("`home` is not a url: {0}")]
	Url(String),
	#[error("reading the session at {}", .0.display())]
	Session(PathBuf, #[source] std::io::Error),
}
impl HomeError {
	/// Worth another try later, nothing having been decided: out of reach, or signed out.
	pub fn is_away(&self) -> bool {
		matches!(self, Self::Unreachable(..) | Self::SignedOut(_))
	}
}

/// `headers` naming this build, as each answer of a home does: whoever can't read one tells by it which side is behind.
pub fn stamp(headers: &mut reqwest::header::HeaderMap) {
	headers.insert(BUILD_HEADER, reqwest::header::HeaderValue::from_static(BUILD.unwrap_or("dev")));
}

pub struct Home {
	url: String,
	http: reqwest::Client,
	/// Where `tedi login` keeps the session.
	session: PathBuf,
	/// `github:<login>`: whom every call acts as there, sent as `Tedi-Profile`; none: the one signed in.
	profile: Option<String>,
}
impl Home {
	pub fn new(url: &str, session: PathBuf, profile: Option<String>) -> Self {
		Self {
			url: url.trim_end_matches('/').to_string(),
			http: crate::client_builder().redirect(reqwest::redirect::Policy::none()).build().expect("default client config"),
			session,
			profile,
		}
	}

	pub async fn query(&self, query: &str) -> Result<Answer, HomeError> {
		self.ask("query", &serde_json::json!({ "asked": query })).await
	}

	pub async fn view(&self, query: &str, group: &GroupBy) -> Result<Listing, HomeError> {
		self.ask("view", &serde_json::json!({ "query": query, "group": group })).await
	}

	/// `link`'s card to `to` of `workflow`, made against it sitting at `seen` (`None`: wherever it sits).
	pub async fn move_card(&self, link: &IssueLink, workflow: &str, to: &State, seen: Option<&State>) -> Result<Edited, HomeError> {
		self.ask("move", &serde_json::json!({ "link": link, "workflow": workflow, "to": to, "seen": seen })).await
	}

	/// A session of this home's, got as a native app gets one (RFC 8252): the browser, sent where the home says by `open`,
	/// comes back to a loopback port with a code, exchanged by whoever holds its verifier.
	pub async fn login(&self, open: impl FnOnce(&str)) -> Result<(), LoginError> {
		let refused = self.http.post(format!("{}/api/query", self.url)).bearer_auth("-").send().await?;
		if refused.status() != reqwest::StatusCode::UNAUTHORIZED {
			return Err(LoginError::Ungated(self.url.clone(), refused.status()));
		}
		let authorize = cli::authorization_uri(&refused).ok_or_else(|| LoginError::NoUri(self.url.clone()))?;
		let kept = Session {
			home: self.url.clone(),
			session: cli::sign_in(&self.http, &authorize, open).await?,
		};
		self.keep(&kept)?;
		Ok(())
	}

	fn keep(&self, session: &Session) -> std::io::Result<()> {
		use std::{io::Write as _, os::unix::fs::OpenOptionsExt as _};

		let fresh = self.session.with_extension("json.new");
		match std::fs::remove_file(&fresh) {
			Ok(()) => {} // a crash's: `mode` is only a new file's
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
			Err(e) => return Err(e),
		}
		let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&fresh)?;
		out.write_all(&serde_json::to_vec(session)?)?;
		std::fs::rename(&fresh, &self.session)
	}

	/// The server fn at `/api/{what}`, its args `body`.
	pub async fn ask<T: DeserializeOwned>(&self, what: &str, body: &serde_json::Value) -> Result<T, HomeError> {
		self.answer(what, self.http.post(format!("{}/api/{what}", self.url)).json(body)).await
	}

	/// The server fn at `/api/{what}` that takes no args.
	pub async fn get<T: DeserializeOwned>(&self, what: &str) -> Result<T, HomeError> {
		self.answer(what, self.http.get(format!("{}/api/{what}", self.url))).await
	}

	/// Each tick `/api/changes` sends, to `tick`, until the home ends the stream.
	pub async fn follow<T: DeserializeOwned>(&self, mut tick: impl AsyncFnMut(T)) -> Result<(), HomeError> {
		let away = |e| HomeError::Unreachable(self.url.clone(), e);
		let mut res = self.authorized(self.http.get(format!("{}/api/changes", self.url)))?.send().await.map_err(away)?;
		if res.status() == reqwest::StatusCode::UNAUTHORIZED || res.status().is_redirection() {
			return Err(HomeError::SignedOut(self.url.clone()));
		}
		let status = res.status();
		if !status.is_success() {
			return Err(HomeError::Refused(format!("{}/api/changes ({status}): {}", self.url, res.text().await.map_err(away)?)));
		}
		let theirs = built(res.headers());
		let mut held = String::new();
		while let Some(chunk) = res.chunk().await.map_err(away)? {
			held.push_str(&String::from_utf8_lossy(&chunk));
			while let Some(end) = held.find("\n\n") {
				let event: String = held.drain(..end + 2).collect();
				for data in event.lines().filter_map(|l| l.strip_prefix("data:")) {
					let told = self.read("changes", data.trim(), &theirs)?;
					tick(told).await;
				}
			}
		}
		Ok(())
	}

	/// `request` as the session kept, acting as the profile.
	fn authorized(&self, request: reqwest::RequestBuilder) -> Result<reqwest::RequestBuilder, HomeError> {
		let session = match (self.session()?, &self.profile) {
			(Some(session), _) => session,
			(None, Some(_)) => return Err(HomeError::SignedOut(self.url.clone())), // nobody acts as another signed out
			(None, None) => "-".to_string(),                                       // a gate lets a request naming no session in signed out; one naming a dead one it sends to sign in
		};
		let request = request.bearer_auth(session);
		Ok(match &self.profile {
			Some(profile) => request.header("tedi-profile", profile),
			None => request,
		})
	}

	async fn answer<T: DeserializeOwned>(&self, what: &str, request: reqwest::RequestBuilder) -> Result<T, HomeError> {
		let away = |e| HomeError::Unreachable(self.url.clone(), e);
		let res = self.authorized(request)?.send().await.map_err(away)?;
		let status = res.status();
		if status == reqwest::StatusCode::UNAUTHORIZED || status.is_redirection() {
			return Err(HomeError::SignedOut(self.url.clone())); // a gate sends a browser off to sign in
		}
		if status.is_server_error() && res.headers().get(reqwest::header::CONTENT_TYPE).is_none_or(|t| !t.as_bytes().starts_with(b"application/json")) {
			return Err(away(res.error_for_status().expect_err("a 5xx")));
		}
		let theirs = built(res.headers());
		let body = res.text().await.map_err(away)?;
		match status.is_success() {
			true => self.read(what, &body, &theirs),
			false => {
				let said = serde_json::from_str::<serde_json::Value>(&body)
					.ok()
					.and_then(|v| v.pointer("/data/ServerError/message")?.as_str().map(str::to_owned)); //IGNORED_ERROR: what isn't a server fn's error is shown whole
				Err(HomeError::Refused(said.unwrap_or_else(|| format!("{}/api/{what} ({status}): {body}", self.url))))
			}
		}
	}

	fn read<T: DeserializeOwned>(&self, what: &str, body: &str, theirs: &Option<String>) -> Result<T, HomeError> {
		serde_path_to_error::deserialize(&mut serde_json::Deserializer::from_str(body)).map_err(|e| {
			tracing::debug!("{}/api/{what} answered: {body}", self.url);
			HomeError::Unreadable {
				url: self.url.clone(),
				what: what.to_string(),
				at: e.path().to_string(),
				error: e.into_inner().to_string(),
				theirs: theirs.clone(),
			}
		})
	}

	fn session(&self) -> Result<Option<String>, HomeError> {
		match std::fs::read_to_string(&self.session) {
			Ok(kept) => {
				let kept: Session = serde_json::from_str(&kept).map_err(|e| HomeError::Session(self.session.clone(), e.into()))?;
				Ok((kept.home == self.url).then_some(kept.session)) // signed in somewhere else is signed out here
			}
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), // an ungated home takes anyone
			Err(e) => Err(HomeError::Session(self.session.clone(), e)),
		}
	}
}

#[derive(Debug, thiserror::Error)]
pub enum LoginError {
	#[error("{0} takes anyone ({1}): there is nothing to sign in to")]
	Ungated(String, reqwest::StatusCode),
	#[error("{0} names no place to sign in at")]
	NoUri(String),
	#[error(transparent)]
	SignIn(#[from] cli::CliError),
	#[error(transparent)]
	Request(#[from] reqwest::Error),
	#[error(transparent)]
	Io(#[from] std::io::Error),
}

/// Which of the home (its build `theirs`) and this tedi is behind, and what brings it up.
fn behind(theirs: Option<&str>) -> String {
	let commit = |build: &str| {
		let (rev, at) = build.split_once(' ')?;
		let at = jiff::Timestamp::from_second(at.parse().ok()?).ok()?;
		Some((rev.to_string(), at))
	};
	let told = |build: Option<&str>| match build.and_then(commit) {
		Some((rev, at)) => format!("{rev} (committed {})", at.strftime("%Y-%m-%d %H:%M UTC")),
		None => match build {
			Some("dev") | None => "a dev build".to_string(),
			Some(named) => format!("`{named}`"), // named by no build of ours
		},
	};
	let (home, here) = (told(theirs), told(BUILD));
	let Some(theirs) = theirs else {
		return format!("The home runs a tedi from before homes named their build, this one is {here}: the home is behind, and needs a newer tedi deployed.");
	};
	match (commit(theirs), BUILD.and_then(commit)) {
		(Some((a, _)), Some((b, _))) if a == b => format!("The home and this tedi are both {here}: tedi misreads its own answer, which is a bug."),
		(Some((_, a)), Some((_, b))) if a < b => format!("The home runs {home}, this one {here}: the home is behind, and needs this tedi or a later one deployed."),
		(Some(_), Some(_)) => format!("The home runs {home}, this one {here}: this tedi is behind, and needs updating to the home's or a later one."),
		_ => format!("The home runs {home}, this one {here}: whichever of the two is behind needs updating."),
	}
}

fn built(headers: &reqwest::header::HeaderMap) -> Option<String> {
	headers.get(BUILD_HEADER).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
}

/// What `tedi login` keeps of a sign-in.
#[derive(Deserialize, Serialize)]
struct Session {
	home: String,
	session: String,
}
