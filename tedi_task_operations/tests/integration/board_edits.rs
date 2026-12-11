//! What the board's issue tab edits past an issue's own fields: the milestones it sits in, its comments, a pull
//! request's reviewers.

use std::path::Path;

use serde_json::json;
use tedi_core::PrState;

use crate::{
	common::{Seed, TestContext, parse_virtual},
	web::{BOARD, board, call, serve},
};

const ISSUE: &str = "https://github.com/o/r/issues/1";

/// `o/r#1` and `o/r#2` in the store, and what `remote` seeds pulled with them.
fn pulled(ctx: &TestContext, remote: impl FnOnce(&TestContext)) {
	for n in [1, 2] {
		ctx.remote(
			&parse_virtual(&format!("- [ ] Task {n} <!-- @mock_user https://github.com/o/r/issues/{n} -->\n  body\n")),
			Some(Seed::new(0)),
		);
	}
	remote(ctx);
	pull(ctx);
}

fn pull(ctx: &TestContext) {
	let out = ctx.run(&["--mock", "pull", "o/r", "o/s"]);
	assert!(out.status.success(), "stderr: {}", out.stderr);
}

/// `repo#number title` of each milestone the board shows `o/r#1` in.
fn milestones(port: u16) -> Vec<String> {
	let mut held: Vec<String> = board(port)["targets"]
		.as_array()
		.unwrap()
		.iter()
		.filter(|t| t["nodes"].as_array().unwrap().contains(&json!(ISSUE)))
		.map(|t| format!("{} {}", t["link"].as_str().unwrap().strip_prefix("https://github.com/").unwrap(), t["title"].as_str().unwrap()))
		.collect();
	held.sort();
	held
}

fn set(port: u16, repo: &str, seen: Option<u64>, new: Option<u64>) -> serde_json::Value {
	let link = |n: u64| format!("https://github.com/{repo}/milestone/{n}");
	let (status, body) = call(
		port,
		"POST",
		"/api/milestone",
		None,
		Some(json!({ "link": ISSUE, "repo": repo, "seen": seen.map(link), "new": new.map(link) })),
	);
	assert_eq!(status, 200, "{body}");
	serde_json::from_str(&body).unwrap()
}

#[test]
fn the_board_shows_open_milestones_an_orgs_sprints_among_them() {
	let ctx = TestContext::build();
	pulled(&ctx, |ctx| {
		ctx.remote_milestone("o/r", 1, "v1", "ship it", &[1]);
		ctx.remote_milestone("o/r", 2, "1d", "the day\n\n# grouped\n- #1\n- https://github.com/o/.github/milestone/3", &[]);
		ctx.remote_milestone("o/.github", 3, "Bottlenecks", "- o/r#1", &[]);
	});
	let (_server, port) = serve(&ctx, BOARD, &[]);
	let targets = board(port)["targets"].clone();
	let shown: Vec<String> = targets
		.as_array()
		.unwrap()
		.iter()
		.map(|t| format!("{} {} {}", t["title"], t["description"], t["nodes"]))
		.collect();
	insta::assert_snapshot!(shown.join("\n"), @r#"
	"Bottlenecks" "" ["https://github.com/o/r/issues/1"]
	"v1" "ship it" ["https://github.com/o/r/issues/1"]
	"1d" "the day" ["https://github.com/o/r/issues/1","https://github.com/o/.github/milestone/3"]
	"#);

	// what is planned is not the board's to say; what is a bottleneck is
	assert!(set(port, "o/r", Some(1), Some(2)).get("Rejected").is_some());
	assert_eq!(set(port, "o/.github", Some(3), None), "Landed");
}

#[test]
fn within_a_repo_a_milestone_is_swapped_and_its_description_left_alone() {
	let ctx = TestContext::build();
	pulled(&ctx, |ctx| {
		ctx.remote_milestone("o/r", 1, "v1", "ship it", &[1, 2]);
		ctx.remote_milestone("o/r", 2, "v2", "ship more", &[]);
	});
	let (_server, port) = serve(&ctx, BOARD, &[]);

	assert_eq!(set(port, "o/r", Some(1), Some(2)), "Landed");

	assert_eq!(milestones(port), ["o/r/milestone/2 v2"]);
	let snap_before = ctx.remote_milestones();
	assert_eq!(set(port, "o/r", Some(2), None), "Landed");
	assert_eq!(milestones(port), [""; 0]);
	insta::assert_snapshot!(format!("{snap_before}\n---\n{}", ctx.remote_milestones()), @"
	o/r#1 v1 [2]
	ship it
	o/r#2 v2 [1]
	ship more
	---
	o/r#1 v1 [2]
	ship it
	o/r#2 v2 []
	ship more
	");
}

#[test]
fn another_repos_milestone_names_the_issue_in_its_description() {
	let ctx = TestContext::build();
	pulled(&ctx, |ctx| {
		ctx.remote_milestone("o/r", 1, "v1", "ship it", &[1]);
		ctx.remote_in(
			("o", "s").into(),
			&parse_virtual("- [ ] Other <!-- @mock_user https://github.com/o/s/issues/7 -->\n  body\n"),
			Some(Seed::new(0)),
		);
		ctx.remote_milestone("o/s", 4, "launch", "go live", &[7]);
	});
	let (_server, port) = serve(&ctx, BOARD, &[]);

	assert_eq!(set(port, "o/s", None, Some(4)), "Landed");

	assert_eq!(milestones(port), ["o/r/milestone/1 v1", "o/s/milestone/4 launch"]);
	let snap_before = ctx.remote_milestones();
	assert_eq!(set(port, "o/s", Some(4), None), "Landed");
	assert_eq!(milestones(port), ["o/r/milestone/1 v1"]);
	insta::assert_snapshot!(format!("{snap_before}\n---\n{}", ctx.remote_milestones()), @"
	o/r#1 v1 [1]
	ship it
	o/s#4 launch [7]
	go live

	- https://github.com/o/r/issues/1
	---
	o/r#1 v1 [1]
	ship it
	o/s#4 launch [7]
	go live
	");
}

#[test]
fn an_edit_against_a_milestone_it_left_lands_nothing() {
	let ctx = TestContext::build();
	pulled(&ctx, |ctx| {
		ctx.remote_milestone("o/r", 1, "v1", "", &[1]);
		ctx.remote_milestone("o/r", 2, "v2", "", &[]);
		ctx.remote_milestone("o/r", 3, "v3", "", &[]);
	});
	ctx.remote_milestone("o/r", 1, "v1", "", &[]);
	ctx.remote_milestone("o/r", 3, "v3", "", &[1]);
	let (_server, port) = serve(&ctx, BOARD, &[]);

	let refused = set(port, "o/r", Some(1), Some(2));
	assert!(refused["Rejected"].as_str().is_some_and(|why| why.contains("v3")), "{refused}");

	assert_eq!(milestones(port), ["o/r/milestone/3 v3"]);
	assert!(!ctx.github_calls().iter().any(|c| c.starts_with("set_issue_milestone")), "{:?}", ctx.github_calls());
}

/// A description may name what the `milestone` field held: unassigned on Github, it is neither shown nor named.
#[test]
fn an_issue_unassigned_on_github_leaves_the_milestone_naming_it() {
	let ctx = TestContext::build();
	pulled(&ctx, |ctx| ctx.remote_milestone("o/r", 1, "v1", "ship\n\n- https://github.com/o/r/issues/1", &[1]));
	ctx.remote_milestone("o/r", 1, "v1", "ship\n\n- https://github.com/o/r/issues/1", &[]);
	pull(&ctx);
	let (_server, port) = serve(&ctx, BOARD, &[]);
	assert_eq!(milestones(port), [""; 0]);
	insta::assert_snapshot!(ctx.remote_milestones(), @"
	o/r#1 v1 []
	ship
	");
}

#[test]
fn a_milestone_renamed_on_github_is_stored_once() {
	let ctx = TestContext::build();
	pulled(&ctx, |ctx| ctx.remote_milestone("o/r", 1, "v1", "ship", &[1]));
	ctx.remote_milestone("o/r", 1, "v1.0", "ship", &[1]);
	pull(&ctx);
	let (_server, port) = serve(&ctx, BOARD, &[]);
	assert_eq!(milestones(port), ["o/r/milestone/1 v1.0"]);
	let mut files: Vec<String> = std::fs::read_dir(ctx.xdg.data_dir().join("issues/__milestones__/o/r"))
		.unwrap()
		.map(|f| f.unwrap().file_name().into_string().unwrap())
		.collect();
	files.sort();
	assert_eq!(files, [".meta.json", "1_-_v10.md"]);
}

#[test]
fn comments_are_added_changed_and_deleted_by_their_author() {
	let ctx = TestContext::build();
	pulled(&ctx, |_| {});
	let (_server, port) = serve(&ctx, BOARD, &[]);
	let thread = || -> serde_json::Value {
		let (status, body) = call(port, "POST", "/api/thread", None, Some(json!({ "link": ISSUE })));
		assert_eq!(status, 200, "{body}");
		serde_json::from_str(&body).unwrap()
	};
	let comment = |edit: serde_json::Value| -> serde_json::Value {
		let (status, body) = call(port, "POST", "/api/comment", None, Some(json!({ "link": ISSUE, "edit": edit })));
		assert_eq!(status, 200, "{body}");
		serde_json::from_str(&body).unwrap()
	};
	let card = board(port)["cards"].as_array().unwrap().iter().find(|c| c["link"] == ISSUE).unwrap().clone();
	assert_eq!(card["author"], "mock_user");

	assert_eq!(comment(json!({ "Add": { "body": "first" } })), "Landed");
	assert!(comment(json!({ "Add": { "body": "  " } }))["Rejected"].is_string());
	let said = thread()["comments"][0].clone();
	assert_eq!((&said["by"], &said["body"]), (&json!("mock_user"), &json!("first")));
	let id = &said["id"];

	assert!(
		comment(json!({ "Change": { "id": id, "seen": "else", "new": "second" } }))["Rejected"].is_string(),
		"against what it doesn't hold"
	);
	assert_eq!(comment(json!({ "Change": { "id": id, "seen": "first", "new": "second" } })), "Landed");
	assert_eq!(thread()["comments"][0]["body"], "second");
	assert_eq!(comment(json!({ "Delete": { "id": id, "seen": "second" } })), "Landed");
	assert_eq!(thread()["comments"], json!([]));
}

#[test]
fn a_review_is_requested_and_withdrawn() {
	let ctx = TestContext::build();
	pulled(&ctx, |ctx| {
		ctx.remote_pull_request(
			("o", "r").into(),
			tedi_core::PullRequest {
				number: 5,
				title: "Fix".into(),
				body: String::new(),
				state: PrState::Open,
				author: "mock_user".into(),
				assignees: Vec::new(),
				labels: Vec::new(),
				closes: Vec::new(),
				requested: Vec::new(),
				reviews: Default::default(),
				updated_at: "2026-11-14T00:00:00Z".parse().unwrap(),
				created_at: None,
				closed_at: None,
			},
		)
	});
	let (_server, port) = serve(&ctx, BOARD, &[]);
	let requested = || -> serde_json::Value { board(port)["cards"].as_array().unwrap().iter().find(|c| c["link"].as_str().unwrap().ends_with("/5")).unwrap()["pr"]["requested"].clone() };
	let ask = |on: bool| {
		call(
			port,
			"POST",
			"/api/review",
			None,
			Some(json!({ "link": "https://github.com/o/r/issues/5", "reviewer": "alice", "on": on })),
		)
		.0
	};

	assert_eq!(ask(true), 200);
	assert_eq!(requested(), json!(["alice"]));
	assert_eq!(ask(false), 200);
	assert_eq!(requested(), json!([]));
	assert_eq!(
		ctx.github_calls().into_iter().filter(|c| c.starts_with("request_review")).collect::<Vec<_>>(),
		["request_review(o/r, 5, alice, true)", "request_review(o/r, 5, alice, false)"]
	);
}

#[test]
fn the_board_carries_who_a_repos_issues_go_to() {
	let ctx = TestContext::build();
	pulled(&ctx, |_| {});
	let (_server, port) = serve(&ctx, BOARD, &[]);
	assert_eq!(board(port)["assignable"]["o/r"], json!(["mock_user"]));
}

/// `#1` holding `#3`, and `#2`, stored.
fn tree(ctx: &TestContext) {
	ctx.remote(
		&parse_virtual("- [ ] Task 1 <!-- @mock_user https://github.com/o/r/issues/1 -->\n  body\n\n  - [ ] Task 3 <!-- @mock_user https://github.com/o/r/issues/3 -->\n    child body\n"),
		Some(Seed::new(0)),
	);
	ctx.remote(&parse_virtual("- [ ] Task 2 <!-- @mock_user https://github.com/o/r/issues/2 -->\n  body\n"), Some(Seed::new(0)));
	pull(ctx);
}

fn edit(port: u16, n: u64, field: &str, seen: &str, new: &str) -> serde_json::Value {
	let link = format!("https://github.com/o/r/issues/{n}");
	let (status, body) = call(
		port,
		"POST",
		"/api/edit",
		None,
		Some(json!({ "link": link, "edits": [{ "field": field, "seen": seen, "new": new }] })),
	);
	assert_eq!(status, 200, "{body}");
	serde_json::from_str(&body).unwrap()
}

fn card(port: u16, n: u64) -> serde_json::Value {
	let link = format!("https://github.com/o/r/issues/{n}");
	board(port)["cards"]
		.as_array()
		.unwrap()
		.iter()
		.find(|c| c["link"] == link)
		.unwrap_or_else(|| panic!("no card {link}"))
		.clone()
}

/// Each file `o/r` stores, its parents' dirs before it.
fn files(ctx: &TestContext) -> String {
	fn walk(dir: &Path, at: &str, out: &mut Vec<String>) {
		for entry in std::fs::read_dir(dir).unwrap() {
			let entry = entry.unwrap();
			let name = format!("{at}{}", entry.file_name().to_string_lossy());
			match entry.file_type().unwrap().is_dir() {
				true => walk(&entry.path(), &format!("{name}/"), out),
				false if !name.ends_with(".json") => out.push(name),
				false => {}
			}
		}
	}
	let mut out = Vec::new();
	walk(&ctx.xdg.data_dir().join("issues/o/r"), "", &mut out);
	out.sort();
	out.join("\n")
}

fn sub_issue_calls(ctx: &TestContext) -> String {
	ctx.github_calls().into_iter().filter(|c| c.contains("sub_issue(")).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_sub_issue_moves_to_another_parent_then_to_the_top_and_back_under() {
	let ctx = TestContext::build();
	tree(&ctx);
	let (_server, port) = serve(&ctx, BOARD, &[]);
	let (one, two) = ("https://github.com/o/r/issues/1", "https://github.com/o/r/issues/2");

	assert_eq!(edit(port, 3, "parent", one, two), "Landed");
	assert_eq!(card(port, 3)["parent"], two);
	let under_two = files(&ctx);
	assert_eq!(edit(port, 3, "parent", two, ""), "Landed");
	assert_eq!(card(port, 3)["parent"], serde_json::Value::Null);
	let top = files(&ctx);
	assert_eq!(edit(port, 2, "parent", "", one), "Landed");
	assert_eq!(card(port, 2)["parent"], one);
	insta::assert_snapshot!(format!("{under_two}\n---\n{top}\n---\n{}\n---\n{}", files(&ctx), sub_issue_calls(&ctx)), @"
	1_-_Task_1.md
	2_-_Task_2/3_-_Task_3.md
	2_-_Task_2/__main__.md
	---
	1_-_Task_1.md
	2_-_Task_2.md
	3_-_Task_3.md
	---
	1_-_Task_1/2_-_Task_2.md
	1_-_Task_1/__main__.md
	3_-_Task_3.md
	---
	remove_sub_issue(o, r, parent=1, child_id=1001)
	add_sub_issue(o, r, parent=2, child_id=1001)
	remove_sub_issue(o, r, parent=2, child_id=1001)
	add_sub_issue(o, r, parent=1, child_id=1002)
	");
}

#[test]
fn a_move_that_would_loop_or_leave_its_repo_is_refused_before_github_hears_of_it() {
	let ctx = TestContext::build();
	tree(&ctx);
	let (_server, port) = serve(&ctx, BOARD, &[]);

	let under_child = edit(port, 1, "parent", "", "https://github.com/o/r/issues/3");
	assert!(under_child["Rejected"].as_str().is_some_and(|why| why.contains("own itself")), "{under_child}");
	let elsewhere = edit(port, 2, "parent", "", "https://github.com/o/s/issues/7");
	assert!(elsewhere["Rejected"].as_str().is_some_and(|why| why.contains("another repo")), "{elsewhere}");
	assert_eq!(sub_issue_calls(&ctx), "");
}

#[test]
fn a_move_against_a_parent_it_left_is_a_conflict() {
	let ctx = TestContext::build();
	tree(&ctx);
	let (_server, port) = serve(&ctx, BOARD, &[]);

	let moved_on = edit(port, 3, "parent", "", "https://github.com/o/r/issues/2");
	assert_eq!(moved_on["Conflict"]["clashes"][0]["field"], "parent", "{moved_on}");
	assert_eq!(card(port, 3)["parent"], "https://github.com/o/r/issues/1");
	assert_eq!(sub_issue_calls(&ctx), "");
}

#[test]
fn a_relation_set_on_the_board_shows_at_both_ends() {
	let ctx = TestContext::build();
	tree(&ctx);
	let (_server, port) = serve(&ctx, BOARD, &[]);

	assert_eq!(edit(port, 1, "related", "", "https://github.com/o/r/issues/2"), "Landed");
	assert_eq!(card(port, 1)["related"], json!(["https://github.com/o/r/issues/2"]));
	assert_eq!(card(port, 2)["related"], json!(["https://github.com/o/r/issues/1"]));
}

fn create(port: u16, issue: serde_json::Value) -> (u16, String) {
	call(port, "POST", "/api/create", None, Some(json!({ "issue": issue })))
}

fn new_issue(labels: &[&str]) -> serde_json::Value {
	json!({
		"repo": "o/r", "title": "New", "body": "made here", "labels": labels, "assignees": ["mock_user"],
		"milestones": ["https://github.com/o/r/milestone/1"], "parent": "https://github.com/o/r/issues/1",
		"blocked_by": ["https://github.com/o/r/issues/2"], "related": ["https://github.com/o/r/issues/2"],
	})
}

#[test]
fn an_issue_is_created_with_all_the_board_sets_on_it() {
	let ctx = TestContext::build();
	ctx.remote_labels("o", "r", &["bug"]);
	ctx.remote_milestone("o/r", 1, "v1", "ship it", &[]);
	tree(&ctx);
	let (_server, port) = serve(&ctx, BOARD, &[]);

	let (status, body) = create(port, new_issue(&["bug"]));
	assert_eq!(status, 200, "{body}");
	let link: String = serde_json::from_str(&body).unwrap();
	let n: u64 = link.rsplit('/').next().unwrap().parse().unwrap();
	let made = card(port, n);
	insta::assert_snapshot!(
		format!("{link}\n{} {} {} {} {} {}", made["title"], made["labels"], made["assignees"], made["parent"], made["blocked_by"], made["related"]),
		@r#"
	https://github.com/o/r/issues/4
	"New" ["bug"] ["mock_user"] "https://github.com/o/r/issues/1" ["https://github.com/o/r/issues/2"] ["https://github.com/o/r/issues/2"]
	"#
	);
	assert!(
		board(port)["targets"]
			.as_array()
			.unwrap()
			.iter()
			.any(|t| t["title"] == "v1" && t["nodes"].as_array().unwrap().contains(&json!(link))),
		"put in its milestone"
	);
	let calls: Vec<String> = ctx
		.github_calls()
		.into_iter()
		.filter(|c| {
			["create_issue", "set_labels", "set_assignees", "sub_issue", "blocked_by", "relate", "set_issue_milestone"]
				.iter()
				.any(|k| c.contains(k))
		})
		.collect();
	insta::assert_snapshot!(calls.join("\n"), @r#"
	create_issue(o, r, New, "made here\n# Blockers\n- #2")
	set_labels(o, r, 4, ["bug"])
	set_assignees(o, r, 4, ["mock_user"])
	add_sub_issue(o, r, parent=1, child_id=1003)
	add_blocked_by(o/r#4, blocker=o/r#2)
	relate(o/r#4, #2, true)
	set_issue_milestone(o, r, 4, Some(1))
	"#);
}

#[test]
fn an_issue_with_a_label_its_repo_lacks_is_refused_before_anything_is_created() {
	let ctx = TestContext::build();
	ctx.remote_labels("o", "r", &["bug"]);
	ctx.remote_milestone("o/r", 1, "v1", "ship it", &[]);
	tree(&ctx);
	let (_server, port) = serve(&ctx, BOARD, &[]);

	let (status, body) = create(port, new_issue(&["nope"]));
	assert_ne!(status, 200, "{body}");
	assert!(body.contains("no label nope"), "{body}");
	assert!(!ctx.github_calls().iter().any(|c| c.starts_with("create_issue")), "{:?}", ctx.github_calls());
}
