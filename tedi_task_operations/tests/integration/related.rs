//! GitHub's "relates to" links are an issue's own, held in its file under its title line and synced as any field.

use crate::common::{
	RunOutput, Seed, TestContext,
	are_you_sure::{UnsafePathExt, read_issue_file},
	parse_virtual,
};

const URL: &str = "https://github.com/o/r/issues/1";
const TWO: &str = "https://github.com/o/r/issues/2";
const ISSUE: &str = "- [ ] Task <!-- @mock_user https://github.com/o/r/issues/1 -->\n  body\n";
const RELATED: &str = "- [ ] Task <!-- @mock_user https://github.com/o/r/issues/1 -->\n  <!-- related: https://github.com/o/r/issues/2 -->\n  body\n";

fn other(n: u64) -> tedi_task_operations::VirtualIssue {
	parse_virtual(&format!("- [ ] Other {n} <!-- @mock_user https://github.com/o/r/issues/{n} -->\n  body\n"))
}

/// `local` agreed on everywhere, then GitHub holds `remote` beside `#2` and `#3`; `tedi set` runs `args`.
async fn check(ctx: &TestContext, local: &str, remote: &str, args: &[&str]) -> (RunOutput, String) {
	let issue = ctx.consensus(&parse_virtual(local), Some(Seed::new(-100))).await;
	ctx.remote(&parse_virtual(remote), Some(Seed::new(100)));
	for n in [2, 3] {
		ctx.remote(&other(n), Some(Seed::new(-100)));
	}
	let out = ctx.run(&[&["--mock", "set", URL][..], args].concat());
	(out, read_issue_file(&ctx.resolve_issue_path(&issue)))
}

fn relate_calls(ctx: &TestContext) -> Vec<String> {
	ctx.github_calls().into_iter().filter(|c| c.starts_with("relate(")).collect()
}

#[test]
fn a_relation_made_on_github_is_pulled_to_both_ends() {
	let ctx = TestContext::build();
	ctx.remote(&parse_virtual(RELATED), Some(Seed::new(0)));
	ctx.remote(&other(2), Some(Seed::new(0)));
	let out = ctx.run(&["--mock", "pull", "o/r"]);
	assert!(out.status.success(), "stderr: {}", out.stderr);

	let stored = |n: u64| {
		ctx.set_issues_dir_override();
		let path = tedi_task_operations::local::Local::find_by_number(("o", "r").into(), n, tedi_task_operations::local::FsReader).unwrap();
		std::fs::read_to_string(path).unwrap()
	};
	insta::assert_snapshot!(format!("{}{}", stored(1), stored(2)), @"
	- [ ] Task <!-- @mock_user https://github.com/o/r/issues/1 -->
	  <!-- related: https://github.com/o/r/issues/2 -->
	  body
	- [ ] Other 2 <!-- @mock_user https://github.com/o/r/issues/2 -->
	  <!-- related: https://github.com/o/r/issues/1 -->
	  body
	");
}

#[tokio::test]
async fn a_relation_made_here_lands_on_github_and_unmade_leaves_it() {
	let ctx = TestContext::build();
	let (out, stored) = check(&ctx, ISSUE, ISSUE, &["related", TWO, "--seen", ""]).await;
	assert!(out.status.success(), "stderr: {}", out.stderr);
	insta::assert_snapshot!(stored, @"
	- [ ] Task <!-- @mock_user https://github.com/o/r/issues/1 -->
	  <!-- related: https://github.com/o/r/issues/2 -->
	  body
	");

	let out = ctx.run(&["--mock", "set", URL, "related", "", "--seen", TWO]);
	assert!(out.status.success(), "stderr: {}", out.stderr);
	insta::assert_snapshot!(relate_calls(&ctx).join("\n"), @"
	relate(o/r#1, #2, true)
	relate(o/r#1, #2, false)
	");
}

#[tokio::test]
async fn a_relation_against_a_stale_set_is_a_conflict_and_writes_nothing() {
	let ctx = TestContext::build();
	let remote = ISSUE.replace("\n  body", "\n  <!-- related: https://github.com/o/r/issues/3 -->\n  body");
	let (out, stored) = check(&ctx, ISSUE, &remote, &["related", TWO, "--seen", ""]).await;

	assert!(!out.status.success(), "stdout: {}", out.stdout);
	assert!(out.stderr.contains("related:"), "the clashing field is named: {}", out.stderr);
	insta::assert_snapshot!(stored, @"
	- [ ] Task <!-- @mock_user https://github.com/o/r/issues/1 -->
	  <!-- related: https://github.com/o/r/issues/3 -->
	  body
	");
	assert_eq!(relate_calls(&ctx), Vec::<String>::new());
}

#[tokio::test]
async fn a_relation_dropped_on_github_leaves_while_another_field_is_edited_here() {
	let ctx = TestContext::build();
	let (out, stored) = check(&ctx, RELATED, ISSUE, &["title", "Renamed", "--seen", "Task"]).await;

	assert!(out.status.success(), "stderr: {}", out.stderr);
	insta::assert_snapshot!(stored, @"
	- [ ] Renamed <!-- @mock_user https://github.com/o/r/issues/1 -->
	  body
	");
	assert_eq!(relate_calls(&ctx), Vec::<String>::new());
}
