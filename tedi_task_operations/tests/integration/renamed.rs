//! A repo GitHub names otherwise by now — renamed, moved to another owner, or its owner renamed — is followed once a
//! read shows it: its store moves under the name GitHub holds, and every reference follows it.

use tedi_task_operations::RepoInfo;

use crate::common::{Seed, TestContext, are_you_sure::read_issue_file, issue_tree, parse_virtual};

fn task(owner: &str, repo: &str, number: u64, title: &str, blockers: &str) -> tedi_task_operations::VirtualIssue {
	let section = match blockers {
		"" => String::new(),
		b => format!("\n  # Blockers\n{}", b.lines().map(|l| format!("  {l}\n")).collect::<String>()),
	};
	parse_virtual(&format!("- [ ] {title} <!-- @mock_user https://github.com/{owner}/{repo}/issues/{number} -->\n  body\n{section}"))
}

fn stored(ctx: &TestContext, path: &str) -> String {
	read_issue_file(&ctx.xdg.data_dir().join("issues").join(path))
}

/// `o/old` is `o/new` on GitHub by now; the store holds it under its old name, and others point at it.
async fn renamed() -> TestContext {
	let ctx = TestContext::build();
	ctx.consensus_in(RepoInfo::new("o", "old"), &task("o", "old", 1, "Moved", ""), Some(Seed::new(0))).await;
	ctx.consensus_in(RepoInfo::new("o", "other"), &task("o", "other", 1, "Blocked", "- old#1"), Some(Seed::new(0)))
		.await;
	ctx.remote_in(RepoInfo::new("o", "new"), &task("o", "new", 1, "Moved", ""), Some(Seed::new(0)));
	ctx.remote_in(RepoInfo::new("o", "other"), &task("o", "other", 1, "Blocked", "- old#1"), Some(Seed::new(0)));
	ctx.remote_renamed("o/old", "o/new");
	std::fs::write(ctx.xdg.data_dir().join("issues/urgent.md"), "- https://github.com/o/old/issues/1\n").unwrap();
	ctx
}

#[tokio::test]
async fn a_pull_of_its_owner_follows_a_renamed_repo() {
	let ctx = renamed().await;

	let out = ctx.run(&["--mock", "pull", "o"]);

	assert!(out.status.success(), "stderr: {}", out.stderr);
	insta::assert_snapshot!(issue_tree(&ctx), @"
	o/new/1_-_Moved.md
	o/other/1_-_Blocked.md
	urgent.md
	");
	assert_eq!(
		std::fs::read_to_string(ctx.xdg.data_dir().join("issues/urgent.md")).unwrap(),
		"- https://github.com/o/new/issues/1"
	);
	assert!(stored(&ctx, "o/other/1_-_Blocked.md").contains("- new#1"), "{}", stored(&ctx, "o/other/1_-_Blocked.md"));
}

#[tokio::test]
async fn an_issue_read_under_its_repos_old_name_moves_the_store() {
	let ctx = renamed().await;

	let out = ctx.open_url(RepoInfo::new("o", "old"), 1).ghost_edit().run();

	assert!(out.status.success(), "stderr: {}", out.stderr);
	insta::assert_snapshot!(issue_tree(&ctx), @"
	o/new/1_-_Moved.md
	o/other/1_-_Blocked.md
	urgent.md
	");
	assert!(
		stored(&ctx, "o/new/1_-_Moved.md").contains("https://github.com/o/new/issues/1"),
		"{}",
		stored(&ctx, "o/new/1_-_Moved.md")
	);
	assert_eq!(
		std::fs::read_to_string(ctx.xdg.data_dir().join("issues/urgent.md")).unwrap(),
		"- https://github.com/o/new/issues/1"
	);
}

/// An open milestone naming it is rewritten on GitHub too: its description is text, which GitHub doesn't follow.
#[tokio::test]
async fn a_milestone_naming_the_old_repo_is_rewritten() {
	let ctx = renamed().await;
	let body = "- https://github.com/o/old/issues/1";
	ctx.remote_milestone("o/new", 1, "1d", body, &[]);

	let out = ctx.run(&["--mock", "pull", "o"]);

	assert!(out.status.success(), "stderr: {}", out.stderr);
	insta::assert_snapshot!(ctx.remote_milestones(), @"
	o/new#1 1d [1]
	- https://github.com/o/new/issues/1
	");
}
