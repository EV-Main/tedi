//! Accounts: each viewer signs in with GitHub, and the grant they give the App is kept for them. What its token reaches is
//! all they see, and an edit is made as them; whoever is signed out sees and keeps nothing.

use std::{
	collections::BTreeSet,
	time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
	common::{Seed, TestContext, parse_virtual},
	web::{BOARD, GATED, SECRET, call, confirm_tool, deliver, serve, sign_out, viewer_file},
};

const TEAM: &str = "https://github.com/o/r/issues/1";
const PRIVATE: &str = "https://github.com/alice/priv/issues/1";

/// Those that name an issue, a repo or a milestone: refused outright, not answered emptily.
const REFUSED: [&str; 12] = [
	"/api/edit", "/api/move", "/api/states", "/api/milestone", "/api/thread", "/api/comment", "/api/review", "/api/conflict", "/api/resolve", "/api/reset", "/api/create", "/api/repo",
];

/// Sends ticks that say nothing, for as long as it is listened to.
const UNTRIED: &str = "/api/changes";

fn config() -> String {
	format!("github_webhook_secret = \"{SECRET}\"\n\n{BOARD}")
}

/// The team's `o/r#1` and alice's `alice/priv#1` on GitHub; `ka` is alice's token, reaching both, `kb` bob's, reaching neither,
/// `kc` carol's, whom alice lets into her repo.
fn seed(ctx: &TestContext) {
	ctx.remote(&parse_virtual(&format!("- [ ] Team task <!-- @mock_user {TEAM} -->\n  body\n")), Some(Seed::new(0)));
	let secret = parse_virtual(&format!("- [ ] Secret plan <!-- @alice {PRIVATE} -->\n  Secret body\n"));
	ctx.remote_in(("alice", "priv").into(), &secret, Some(Seed::new(0)));
	ctx.remote_milestone("alice/priv", 1, "1d", "Secret day\n\n- #1", &[]);
	// stored with the team's own: GitHub shows the App both ends of the link
	ctx.remote_blocked_by(
		&tedi_task_operations::IssueLink::parse(TEAM).unwrap(),
		&tedi_task_operations::IssueLink::parse(PRIVATE).unwrap(),
		Some(Seed::new(0)),
	);
	ctx.remote_tokens(&[("ka", "alice", &["alice/priv", "o/r"]), ("kb", "bob", &[]), ("kc", "carol", &["alice/priv"])]);
}

fn post(port: u16, user: &str, path: &str, body: Value) -> Value {
	let (status, body) = call(port, "POST", path, Some(user), Some(body));
	assert_eq!(status, 200, "{path}: {body}");
	serde_json::from_str(&body).unwrap()
}

/// The board as `user` is served it, its lines.
fn board(port: u16, user: &str) -> String {
	let (status, body) = call(port, "POST", "/api/board", Some(user), Some(json!({ "first": [], "held": [], "bodied": true })));
	assert_eq!(status, 200, "{body}");
	body
}

fn until(what: &str, mut holds: impl FnMut() -> bool) {
	let since = Instant::now();
	while !holds() {
		assert!(since.elapsed() < Duration::from_secs(30), "never: {what}");
		std::thread::sleep(Duration::from_millis(50));
	}
}

/// `user` empty: signed out.
fn account(port: u16, user: &str) -> Value {
	let (status, body) = call(port, "GET", "/api/account", Some(user).filter(|u| !u.is_empty()), None);
	assert_eq!(status, 200, "{body}");
	serde_json::from_str(&body).unwrap()
}

/// alice signed in, what her GitHub reaches stored and hers, served on the port.
fn with_alice(ctx: &TestContext) -> (crate::web::Server, u16) {
	let (server, port) = serve(ctx, &config(), GATED);
	until("what alice reaches is pulled", || {
		let board = board(port, "alice");
		board.contains("Secret plan") && board.contains("Team task")
	});
	(server, port)
}

/// Every server fn, as bob would use it to see alice's: `(path, body)`, `None` where it names nothing.
fn attempts() -> Vec<(&'static str, &'static str, Option<Value>)> {
	let link = json!(PRIVATE);
	let item = json!({ "View": "Triage" });
	vec![
		("GET", "/api/setup", None),
		("POST", "/api/board", Some(json!({ "first": ["repo:alice/priv"], "held": [], "bodied": true }))),
		("POST", "/api/off", Some(json!({ "what": "view Triage", "percent": 0, "late": 0 }))),
		("POST", "/api/query", Some(json!({ "asked": "" }))),
		("POST", "/api/view", Some(json!({ "query": "", "group": "repo" }))),
		("POST", "/api/refresh", Some(json!({}))),
		(
			"POST",
			"/api/edit",
			Some(json!({ "link": link, "edits": [{ "field": "title", "seen": "Secret plan", "new": "x" }] })),
		),
		("POST", "/api/move", Some(json!({ "link": link, "workflow": "kanban", "to": "selected", "seen": null }))),
		("POST", "/api/states", Some(json!({ "repos": ["alice/priv"] }))),
		("POST", "/api/milestone", Some(json!({ "link": link, "repo": "alice/priv", "seen": null, "new": null }))),
		(
			"POST",
			"/api/milestone",
			Some(json!({ "link": TEAM, "repo": "alice/priv", "seen": null, "new": "https://github.com/alice/priv/milestone/1" })),
		),
		("POST", "/api/create", Some(json!({ "issue": new_issue("alice/priv") }))),
		("POST", "/api/repo", Some(json!({ "repo": "alice/priv" }))),
		("POST", "/api/thread", Some(json!({ "link": link }))),
		("POST", "/api/comment", Some(json!({ "link": link, "edit": { "Add": { "body": "x" } } }))),
		("POST", "/api/review", Some(json!({ "link": link, "reviewer": "bob", "on": true }))),
		("POST", "/api/conflict", Some(json!({ "link": link }))),
		("POST", "/api/resolve", Some(json!({ "link": link, "resolution": "x" }))),
		("POST", "/api/reset", Some(json!({ "link": link, "close": "x" }))),
		("GET", "/api/account", None),
		("GET", "/api/library", None),
		("POST", "/api/library/edit", Some(json!({ "edit": { "Open": "ws 1" } }))),
		("POST", "/api/library/left", Some(json!({ "edits": [{ "Open": "ws 1" }] }))),
		("GET", "/api/catalog", None),
		("GET", "/api/joined", None),
		("POST", "/api/share", Some(json!({ "item": item, "bands": [] }))),
		("POST", "/api/shared", Some(json!({ "link": "/l/view/alice/hers@1" }))),
		("POST", "/api/propose", Some(json!({ "item": item, "onto": { "New": "x" }, "message": "" }))),
		(
			"POST",
			"/api/propose/workflow",
			Some(json!({ "name": "kanban", "workflow": { "buckets": [{ "name": "x" }] }, "message": "" })),
		),
	]
}

#[test]
fn what_one_account_brings_is_out_of_anothers_reach() {
	let api = include_str!("../../../tedi_web/src/api.rs");
	let declared: BTreeSet<&str> = ["#[get(\"", "#[post(\"", "#[put(\"", "#[delete(\"", "#[patch(\""]
		.iter()
		.flat_map(|open| api.split(open).skip(1).map(|rest| rest.split('"').next().unwrap()))
		.collect();
	assert!(!api.contains("#[server]"), "a server fn needs a stable path to be tried here");
	let tried: BTreeSet<&str> = attempts().into_iter().map(|(_, path, _)| path).chain([UNTRIED]).collect();
	assert_eq!(declared, tried, "each server fn is tried against another account's scope");

	let ctx = TestContext::build();
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);
	assert!(board(port, "alice").contains("Secret day"), "a milestone of what it reaches is a target");
	assert!(!board(port, "bob").contains("Team task"), "nothing is everyone's: bob reaches what his connection lists");

	for (method, path, body) in attempts() {
		let (status, answer) = call(port, method, path, Some("bob"), body.clone());
		assert!(!answer.contains("Secret"), "{path}: {answer}");
		if REFUSED.contains(&path) {
			assert_ne!(status, 200, "{path} {body:?}: {answer}");
		}
	}
	let (_, refused) = call(port, "POST", "/api/thread", Some("bob"), Some(json!({ "link": PRIVATE })));
	let (_, unheard_of) = call(port, "POST", "/api/thread", Some("bob"), Some(json!({ "link": "https://github.com/alice/nowhere/issues/1" })));
	assert_eq!(refused.replace("priv", "nowhere"), unheard_of, "nor does a refusal tell whether it is here");

	until("bob's GitHub is pulled", || {
		account(port, "bob")["view"]["handle"] == "@bob" && call(port, "GET", "/api/setup", Some("bob"), None).1.contains("\"2\":\"bob\"")
	});
	assert!(!board(port, "bob").contains("Secret"), "a viewer reaches what their own token lists");

	assert_eq!(
		post(port, "alice", "/api/thread", json!({ "link": PRIVATE }))["comments"],
		json!([]),
		"alice reaches it all along"
	);
}

fn new_issue(repo: &str) -> Value {
	json!({ "repo": repo, "title": "Fresh", "body": "", "labels": [], "assignees": [], "milestones": [], "parent": null, "blocked_by": [], "related": [] })
}

#[test]
fn an_issue_is_created_with_its_viewers_own_grant_in_a_repo_the_board_holds_nothing_of() {
	let ctx = TestContext::build();
	ctx.remote_labels("alice", "fresh", &["bug"]);
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);
	ctx.remote_tokens(&[("ka", "alice", &["alice/priv", "o/r", "alice/fresh"]), ("kb", "bob", &[]), ("kc", "carol", &["alice/priv"])]); // granted since her last pull

	assert_eq!(
		post(port, "alice", "/api/repo", json!({ "repo": "alice/fresh" }))["colors"]
			.as_object()
			.unwrap()
			.keys()
			.collect::<Vec<_>>(),
		["bug"]
	);
	assert_eq!(
		post(port, "alice", "/api/create", json!({ "issue": new_issue("alice/fresh") })),
		"https://github.com/alice/fresh/issues/1"
	);
	until("it shows on her board", || board(port, "alice").contains("Fresh"));
	let parts: Vec<serde_json::Value> = board(port, "alice").lines().map(|l| serde_json::from_str(l).unwrap()).collect();
	let mut cards = parts.iter().filter_map(|p| p["Unit"][1]["Read"]["cards"].as_array()).flatten();
	assert_eq!(cards.find(|c| c["link"] == "https://github.com/alice/fresh/issues/1").unwrap()["author"], "alice");

	for (user, repo, why) in [
		(Some("alice"), "x/y", "doesn't reach x"),
		(Some("alice"), "alice/hidden", "no repo your GitHub connection reaches"),
		(Some("bob"), "alice/fresh", "doesn't reach alice"),
		(None, "alice/fresh", "doesn't reach alice"),
	] {
		let (status, said) = call(port, "POST", "/api/create", user, Some(json!({ "issue": new_issue(repo) })));
		assert!(status != 200, "{user:?} in {repo}: {said}");
		assert!(said.contains(why), "{user:?} in {repo}: {said}");
	}
	assert_eq!(ctx.github_calls().iter().filter(|c| c.starts_with("create_issue")).count(), 1);
}

#[test]
fn what_a_connection_no_longer_reaches_leaves_reach() {
	let ctx = TestContext::build();
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);
	ctx.remote_tokens(&[("ka", "alice", &[])]);
	post(port, "alice", "/api/refresh", json!({}));
	until("it leaves", || !board(port, "alice").contains("Secret"));
	let (status, _) = call(port, "POST", "/api/thread", Some("alice"), Some(json!({ "link": PRIVATE })));
	assert_ne!(status, 200);

	ctx.remote_tokens(&[("ka", "alice", &["alice/priv"])]);
	post(port, "alice", "/api/refresh", json!({}));
	until("it is back", || board(port, "alice").contains("Secret plan"));
	sign_out(port, "alice");
	let (_, signed_out) = call(port, "POST", "/api/board", None, Some(json!({ "first": [], "held": [], "bodied": true })));
	assert!(!signed_out.contains("Secret"), "signing out takes the reach at once");
	until("it is back with a sign-in", || board(port, "alice").contains("Secret plan"));
	ctx.remote_tokens(&[]);
	post(port, "alice", "/api/refresh", json!({}));
	until("it leaves with the token GitHub no longer takes", || !board(port, "alice").contains("Secret"));
}

#[test]
fn a_viewers_github_is_whom_they_signed_in_as_and_its_token_is_never_served() {
	let ctx = TestContext::build();
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);
	let held = account(port, "alice");
	assert_eq!(held["view"]["handle"], "@alice", "the login is GitHub's, never typed");
	assert_eq!(held["view"]["connections"][0]["state"], "active");
	assert_eq!(held["scopes"][0]["scope"], "alice", "what it reaches is the App's installations it sees, never typed either");
	for path in ["/api/account", "/api/setup", "/api/library"] {
		assert!(!call(port, "GET", path, Some("alice"), None).1.contains("\"ka\""), "{path}");
	}
	let kept = std::fs::read_to_string(ctx.xdg.data_dir().join(format!("web/accounts/{}.json", crate::common::github_id("alice")))).unwrap();
	assert!(!kept.contains("ka"), "{kept}");
	assert_eq!(account(port, "")["view"]["kind"], "signedOut");
}

#[test]
fn keys_kept_before_connections_are_dropped_as_the_server_starts() {
	let ctx = TestContext::build();
	seed(&ctx);
	let web = ctx.xdg.data_dir().join("web");
	std::fs::create_dir_all(web.join("accounts")).unwrap();
	std::fs::write(web.join("version"), "3").unwrap();
	std::fs::write(
		web.join("accounts/alice.json"),
		json!({ "login": "alice", "keys": { "alice": "ka" }, "scopes": { "alice": { "listed": ["alice/priv"], "outcome": null } } }).to_string(),
	)
	.unwrap();
	let (_server, _) = serve(&ctx, &config(), GATED);
	assert!(!web.join("accounts/alice.json").exists());
}

#[test]
fn a_move_is_its_viewers() {
	let ctx = TestContext::build();
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);
	let select = |user: &str, link: &str| {
		call(
			port,
			"POST",
			"/api/move",
			Some(user),
			Some(json!({ "link": link, "workflow": "kanban", "to": "selected", "seen": null })),
		)
	};
	let (status, body) = select("carol", TEAM);
	assert_ne!(status, 200, "carol's GitHub reaches no o/r: {body}");

	// created since the last pull
	ctx.remote_in(
		("alice", "priv").into(),
		&parse_virtual("- [ ] Fresh <!-- @alice https://github.com/alice/priv/issues/2 -->\n  body\n"),
		Some(Seed::new(100)),
	);
	ctx.remote_tokens(&[("ka", "alice", &["alice/priv"])]);
	for (link, title) in [(TEAM, "Team task"), (PRIVATE, "Secret plan"), ("https://github.com/alice/priv/issues/2", "Fresh")] {
		assert_eq!(select("alice", link), (200, "\"Landed\"".into()));
		let cards = board(port, "alice");
		let card = cards
			.lines()
			.flat_map(|l| serde_json::from_str::<Value>(l).unwrap()["Unit"][1]["Read"]["cards"].as_array().cloned().unwrap_or_default())
			.find(|c| c["title"] == title);
		let card = card.unwrap_or_else(|| panic!("{title} is stored"));
		assert_eq!((&card["states"]["kanban"], &card["assignees"]), (&json!("selected"), &json!(["alice"])));
	}
}

#[test]
fn a_comment_is_edited_by_its_authors_account_alone() {
	let ctx = TestContext::build();
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);
	until("carol reaches it", || board(port, "carol").contains("Secret plan"));

	assert_eq!(
		post(port, "alice", "/api/comment", json!({ "link": PRIVATE, "edit": { "Add": { "body": "from alice" } } })),
		"Landed"
	);
	let said = post(port, "carol", "/api/thread", json!({ "link": PRIVATE }))["comments"][0].clone();
	assert_eq!((&said["by"], &said["body"]), (&json!("alice"), &json!("from alice")));

	let change = |new: &str, seen: &str| json!({ "link": PRIVATE, "edit": { "Change": { "id": said["id"], "seen": seen, "new": new } } });
	let refused = post(port, "carol", "/api/comment", change("from carol", "from alice"));
	assert!(refused["Rejected"].is_string(), "{refused}");
	assert_eq!(post(port, "alice", "/api/comment", change("from alice again", "from alice")), "Landed");
	let state: Value = serde_json::from_str(&std::fs::read_to_string(&ctx.mock_state_path).unwrap()).unwrap();
	assert_eq!(state["comments"][0]["body"], "from alice again");
	assert_eq!(state["comments"][0]["owner_login"], "alice");

	// whoever acted, the bytes stored are the store's own
	let stored = |ctx: &TestContext| std::fs::read_to_string(ctx.xdg.data_dir().join("issues/alice/priv/1_-_Secret_plan.md")).unwrap();
	let mut other = TestContext::build();
	other.mock_state_path = ctx.mock_state_path.clone();
	let out = other.run(&["--mock", "pull", "alice/priv"]);
	assert!(out.status.success(), "{}", out.stderr);
	assert_eq!(stored(&ctx), stored(&other));
}

#[test]
fn a_delivery_is_taken_for_what_a_connection_reaches() {
	let ctx = TestContext::build();
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);
	assert_eq!(deliver(port, json!({ "repository": { "full_name": "stranger/r" } })), 204);
	ctx.remote_in(
		("alice", "priv").into(),
		&parse_virtual("- [ ] Fresh <!-- @alice https://github.com/alice/priv/issues/2 -->\n  body\n"),
		Some(Seed::new(100)),
	);
	ctx.remote_tokens(&[("ka", "alice", &["alice/priv"])]);
	assert_eq!(deliver(port, json!({ "repository": { "full_name": "alice/priv" } })), 202);
	until("it is pulled", || board(port, "alice").contains("Fresh"));
}

#[test]
fn a_repo_reached_holding_nothing_yet_is_on_the_board_of_whom_it_reaches() {
	let ctx = TestContext::build();
	ctx.remote_labels("alice", "fresh", &["bug"]);
	seed(&ctx);
	ctx.remote_tokens(&[("ka", "alice", &["alice/priv", "o/r", "alice/fresh"]), ("kb", "bob", &[]), ("kc", "carol", &["alice/priv"])]);
	let (_server, port) = with_alice(&ctx);
	let held = |user: &str| {
		let head: Value = serde_json::from_str(board(port, user).lines().next().unwrap()).unwrap();
		head["Part"]["Head"]["colors"].get("alice/fresh").is_some()
	};
	until("it is pulled", || held("alice"));
	until("carol reaches alice's", || board(port, "carol").contains("Secret plan"));
	assert!(!held("carol"), "nor is it anyone else's");
}

#[test]
fn an_installation_changed_is_pulled_for_whom_it_concerns_as_github_tells_it() {
	let ctx = TestContext::build();
	ctx.remote_labels("alice", "fresh", &["bug"]);
	ctx.remote_labels("neworg", "x", &["bug"]);
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);
	let reaches = |user: &str, repo: &str| {
		account(port, user)["scopes"]
			.as_array()
			.unwrap()
			.iter()
			.any(|s| s["repos"].as_array().unwrap().contains(&json!(repo)))
	};
	until("carol reaches alice's", || reaches("carol", "alice/priv"));
	until("bob is pulled", || {
		account(port, "bob")["view"]["handle"] == "@bob" && call(port, "GET", "/api/setup", Some("bob"), None).1.contains("\"2\":\"bob\"")
	});
	ctx.remote_tokens(&[
		("ka", "alice", &["alice/priv", "o/r", "alice/fresh"]),
		("kb", "bob", &["neworg/x"]),
		("kc", "carol", &["alice/priv", "alice/fresh"]),
	]);
	let installation = |owner: &str, sender: u64| json!({ "action": "added", "installation": { "id": 7, "account": { "login": owner } }, "sender": { "id": sender } });

	assert_eq!(deliver(port, installation("stranger", 999)), 204, "the App is public: anyone's install delivers here");
	assert_eq!(deliver(port, installation("alice", crate::common::github_id("alice"))), 202);
	until("alice reaches the repo chosen since", || reaches("alice", "alice/fresh"));
	until("so does carol, whom alice's install reaches too", || reaches("carol", "alice/fresh"));
	assert!(!reaches("bob", "neworg/x"), "neworg's install is none of alice's");
	assert_eq!(deliver(port, installation("neworg", crate::common::github_id("bob"))), 202);
	until("bob reaches where he installed it", || reaches("bob", "neworg/x"));
}

#[test]
fn whoever_is_signed_out_sees_and_keeps_nothing() {
	let ctx = TestContext::build();
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);

	let (status, setup) = call(port, "GET", "/api/setup", None, None);
	assert_eq!(status, 200, "{setup}");
	let setup: Value = serde_json::from_str(&setup).unwrap();
	assert_eq!((&setup["viewer"], &setup["people"]), (&Value::Null, &json!({})), "nor who has an account here");
	let (status, cards) = call(port, "POST", "/api/board", None, Some(json!({ "first": [], "held": [], "bodied": true })));
	assert_eq!(status, 200, "{cards}");
	assert!(!cards.contains("Team task"), "{cards}");
	assert!(!cards.contains("Secret"), "{cards}");
	for path in ["/api/library", "/api/joined", "/api/catalog"] {
		assert_eq!(call(port, "GET", path, None, None).0, 200, "{path}");
	}
	assert_eq!(account(port, "")["view"]["kind"], "signedOut", "it offers a sign-in");

	for (method, path, body) in attempts() {
		let (status, answer) = call(port, method, path, None, body.clone());
		assert!(!answer.contains("Secret"), "{path}: {answer}");
		assert!(!answer.contains("Team task"), "{path}: {answer}");
		if REFUSED.contains(&path) || ["/api/library/edit", "/api/share", "/api/propose", "/api/propose/workflow"].contains(&path) {
			assert_ne!(status, 200, "{path} {body:?}: {answer}");
		}
	}
}

#[test]
fn a_tool_signed_in_through_the_browser_acts_as_its_viewer() {
	let ctx = TestContext::build();
	seed(&ctx);
	let (_server, port) = with_alice(&ctx);
	let tool = TestContext::build();
	tool.xdg
		.write_config("config.toml", &format!("github_token = \"test_token\"\nhome = \"http://127.0.0.1:{port}\"\n"));
	let move_it = || tool.run(&["--mock", "move", TEAM, "kanban/selected"]);
	let out = move_it();
	assert!(out.stderr.contains("tedi login"), "signed out, it is told how to sign in: {}", out.stderr);
	log_in(&tool, port, "alice");

	let out = move_it();
	assert!(out.status.success(), "{}", out.stderr);
	let cards = board(port, "alice");
	let card = cards
		.lines()
		.flat_map(|l| serde_json::from_str::<Value>(l).unwrap()["Unit"][1]["Read"]["cards"].as_array().cloned().unwrap_or_default())
		.find(|c| c["title"] == "Team task")
		.expect("Team task is stored");
	assert_eq!((&card["states"]["kanban"], &card["assignees"]), (&json!("selected"), &json!(["alice"])), "moved as alice");
}

/// `tool`, whose config names the board at `port` its home, signed in there as `login`: `tedi login`, through the browser.
fn log_in(tool: &TestContext, port: u16, login: &str) {
	let opened = tool.xdg.inner.root.join("opened");
	let bin = tool.xdg.inner.root.join("bin");
	std::fs::create_dir(&bin).unwrap();
	std::fs::write(bin.join("xdg-open"), format!("#!/bin/sh\nprintf %s \"$1\" > {0}.new && mv {0}.new {0}\n", opened.display())).unwrap();
	std::fs::set_permissions(bin.join("xdg-open"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
	let mut cmd = std::process::Command::new(crate::common::get_binary_path());
	cmd.args(["--mock", "login"]).envs(crate::common::BINARY_ENV).envs(tool.xdg.env_vars());
	cmd.env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()));
	let mut login_cmd = cmd.spawn().unwrap();
	let since = Instant::now();
	while !opened.exists() {
		assert!(since.elapsed() < Duration::from_secs(30), "no browser was opened");
		std::thread::sleep(Duration::from_millis(20));
	}
	confirm_tool(port, login, &std::fs::read_to_string(&opened).unwrap());
	assert!(login_cmd.wait().unwrap().success());
	std::fs::remove_file(opened).unwrap();
}

/// A dev board's store, sharing `ctx`'s GitHub, signed in to the board at `port` as `login`; its config the team's board.
fn dev_of(ctx: &TestContext, port: u16, login: &str) -> TestContext {
	let mut dev = TestContext::build();
	dev.mock_state_path = ctx.mock_state_path.clone();
	dev.xdg
		.write_config("config.toml", &format!("github_token = \"test_token\"\nhome = \"http://127.0.0.1:{port}\"\n"));
	log_in(&dev, port, login);
	std::fs::remove_file(dev.xdg.config_dir().join("config.toml")).unwrap();
	dev
}

/// `dev` opening `profile` of the board at `port`, refused: why.
fn refused_profile(dev: &TestContext, port: u16, profile: &str) -> String {
	std::fs::write(dev.xdg.inner.root.join("config/tedi.toml"), format!("github_token = \"test_token\"\n{BOARD}")).unwrap();
	let out = dev.run(&["--mock", "web", "--addr", "127.0.0.1:0", "--home", &format!("http://127.0.0.1:{port}"), "--profile", profile]);
	assert!(!out.status.success(), "{profile} is opened: {}", out.stderr);
	out.stderr
}

#[test]
fn a_board_opened_as_a_profile_is_theirs_and_lands_on_its_home() {
	let ctx = TestContext::build();
	seed(&ctx);
	let config = format!("act_as = [{}]\n{}", crate::common::github_id("alice"), config());
	let (_server, port) = serve(&ctx, &config, GATED);
	until("carol reaches alice's", || board(port, "carol").contains("Secret plan"));
	board(port, "bob");
	let home = format!("http://127.0.0.1:{port}");

	let dev = dev_of(&ctx, port, "alice");
	let (_dev, dev_port) = serve(&dev, &format!("github_token = \"test_token\"\n{BOARD}"), &["--home", &home, "--profile", "github:carol"]);
	let dev_board = || call(dev_port, "POST", "/api/board", None, Some(json!({ "first": [], "held": [], "bodied": true }))).1;
	until("carol's reach is pulled with the dev board's own GitHub", || dev_board().contains("Secret plan"));
	assert!(!dev_board().contains("Team task"), "carol's reach alone, never alice's");
	let setup: Value = serde_json::from_str(&call(dev_port, "GET", "/api/setup", None, None).1).unwrap();
	assert_eq!((&setup["me"], &setup["viewer"]), (&json!("carol"), &json!(crate::common::github_id("carol").to_string())));

	assert_eq!(call(dev_port, "POST", "/api/library/edit", None, Some(json!({ "edit": "NewWorkspace" }))).0, 200);
	let library = std::fs::read_to_string(ctx.xdg.data_dir().join("web").join(viewer_file("carol"))).unwrap();
	assert!(library.contains("ws 2"), "the library edited is carol's on the home: {library}");
	assert!(!dev.xdg.data_dir().join("web").join(viewer_file("carol")).exists(), "nor is any kept on the dev board");

	let moved = call(
		dev_port,
		"POST",
		"/api/move",
		None,
		Some(json!({ "link": PRIVATE, "workflow": "kanban", "to": "selected", "seen": null })),
	);
	assert_eq!(moved, (200, "\"Landed\"".into()));
	let states = std::fs::read_to_string(ctx.xdg.data_dir().join("issues/alice/priv/.states.json")).unwrap();
	assert!(states.contains("selected"), "{states}");
	until("the home's state, and the edit its hook made as alice, show on the dev board", || {
		dev_board()
			.lines()
			.flat_map(|l| serde_json::from_str::<Value>(l).unwrap()["Unit"][1]["Read"]["cards"].as_array().cloned().unwrap_or_default())
			.any(|c| c["title"] == "Secret plan" && c["states"]["kanban"] == "selected" && c["assignees"] == json!(["alice"]))
	});

	let bob = dev_of(&ctx, port, "bob");
	assert!(refused_profile(&bob, port, "github:carol").contains("`act_as` lets alice"), "bob is no one `act_as` names");
	serve(&bob, &format!("github_token = \"test_token\"\n{BOARD}"), &["--home", &home, "--profile", "github:bob"]); // his own, he opens

	assert!(refused_profile(&dev, port, "github:nobody").contains("nobody here signed in as nobody"));
	std::fs::write(ctx.xdg.data_dir().join("web/accounts/999.json"), json!({ "login": "carol", "scopes": {} }).to_string()).unwrap();
	assert!(
		refused_profile(&dev, port, "github:carol").contains("2 accounts here last signed in as carol"),
		"a renamed login names nobody"
	);
}
