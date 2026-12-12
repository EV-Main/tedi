//! The board as the store holds it: every stored issue and mirrored pull request carded (the model is `tedi_core::board`).

use std::{
	collections::{BTreeMap, HashMap, hash_map::Entry},
	path::PathBuf,
	sync::{Arc, Mutex},
};

use color_eyre::eyre::{Result, bail, eyre};
pub use tedi_core::board::*;
use tedi_core::{
	IssueContents, IssueIdentity, MAX_INDEX_DEPTH, NodeLink, OwnedEvent, OwnedTag, OwnedTagEnd, PrState, PullRequest, Sprint,
	conflict::{Clash, CommentEdit, Conflict, Field},
	workflow::{State, Trees},
};

use crate::{
	Issue, IssueIndex, IssueLink, IssueSelector, LazyIssue, Milestone, MilestoneLink, RepoInfo, Status, TaskView,
	conflict_resolve::{FieldEdit, check_for_existing_conflict},
	labels::Scheme,
	local::{Consensus, FsReader, GitReader, Local, LocalError, LocalFs, LocalIssueSource, LocalPath, ProjectMeta, States, lock_store},
	open_interactions::{
		BodyWrite, MergeMode, MilestoneModifier, Modifier, Pull, SyncMode, SyncOptions, check_repo_labels, modify_and_sync_issue, modify_and_sync_milestone, pull_issues, rehome,
	},
	pull::pull_milestones,
	rank::{Task, rank},
	reach::{Reach, Reached},
	remote::{Remote, RemoteSource},
	sink::Sink,
	workflow::Rejected,
};

/// What an issue without `i:` counts as (`labels.nix`: "`i:3` is the default").
const DEFAULT_IMPORTANCE: u8 = 3;

/// Issue trees, and pull requests, are read and shown so many at a time.
const TREES_A_UNIT: usize = 4;
const PRS_A_PART: usize = 25;

/// Every issue in the store within `reach`, one card per node, and every pull request, ranked over their
/// `blocked by` links; each placed in every one of `trees`.
pub async fn load(reach: &Reach, trees: &Trees) -> Result<Board> {
	let reading = Reading::begin(trees, |repo| Ok(Local::load_states(repo)?))?;
	let mut board = Board::default();
	board.extend([reading.head(reach)]);
	for (unit, _) in reading.units(reach) {
		board.extend(Box::pin(reading.read(unit)).await?); // a command polls this whole future off main's stack
	}
	board.extend([reading.ranks(reach)]);
	Ok(board)
}

pub fn listing(board: &Board, query: String, group: &GroupBy, trees: &Trees, me: Option<&str>) -> Result<Listing> {
	let mut hits = query.parse::<Query>()?.run(&Within::default(), &board.cards, me)?;
	let all = hits.len();
	hits.retain(|&i| board.cards[i].pr.is_none());
	let groups = tedi_core::board::group(&board.cards, &hits, group, trees, &Within::default())?
		.into_iter()
		.filter(|(_, members)| !members.is_empty())
		.map(|(key, members)| {
			let links = members.into_iter().map(|p| board.cards[p.card].link.clone()).collect();
			((*group != GroupBy::Nothing).then_some(key), links)
		})
		.collect();
	Ok(Listing {
		query,
		groups,
		pull_requests: all - hits.len(),
	})
}

/// Which milestone of `repo` hosts `link`, from `seen` to `new`: an issue sits in at most one a repo.
pub async fn set_milestone(link: &Reached<IssueLink>, repo: &Reached<RepoInfo>, seen: Option<&MilestoneLink>, new: Option<&MilestoneLink>, mode: SyncMode) -> Result<()> {
	let (link, repo) = (&**link, **repo);
	if let Some(new) = new
		&& new.repo_info() != repo
	{
		bail!("{} is no milestone of {repo}", new.as_str());
	}
	stored_index(link)?;
	if mode != SyncMode::Offline {
		let open: Vec<u64> = crate::github::client::get()?.list_milestones(repo).await?.into_iter().map(|m| m.number).collect();
		pull_milestones(repo, &open, &mut Pull::default()).await?; // whatever of the repo hosts it by now
	}
	let (hosting, rest): (Vec<Milestone>, Vec<Milestone>) = Local::stored_milestones()?
		.into_iter()
		.filter(|m| !m.is_closed() && !matches!(m.sprint(), Some(Sprint::Planning(_))) && m.identity.link.repo_info() == repo) // what is planned is its own file's to say
		.partition(|m| m.body.0.issue_links().contains(link));
	let is_in = |at: Option<&MilestoneLink>| match at {
		Some(at) => hosting.iter().any(|m| m.link() == at),
		None => hosting.is_empty(),
	};
	if !is_in(seen) && !is_in(new) {
		let held = hosting.first().map_or("none", |m| &m.identity.title);
		return Err(Rejected(format!("its milestone in {repo} changed since it was seen: it is {held} now")).into());
	}
	let into = match new {
		Some(new) if !is_in(Some(new)) => Some(
			rest.into_iter()
				.find(|m| m.link() == new)
				.ok_or_else(|| Rejected(format!("{} is no longer an open milestone", new.as_str())))?,
		),
		_ => None,
	};
	let write = async |milestone: &Milestone, change: &dyn Fn(&mut TaskView)| {
		let mut body = milestone.body.clone();
		change(&mut body.0);
		let write = BodyWrite {
			rendered: milestone.body.clone(),
			body,
		};
		modify_and_sync_milestone(milestone.link(), mode, MilestoneModifier::BodyWrite(write), SyncOptions::default()).await
	};
	for left in hosting.iter().filter(|m| Some(m.link()) != new) {
		write(left, &|body| body.remove_nodes(&[NodeLink::Issue(link.clone())])).await?;
	}
	let Some(into) = into else { return Ok(()) };
	match mode == SyncMode::Offline || link.project() != repo {
		true => write(&into, &|body| body.push_nodes(&[NodeLink::Issue(link.clone())])).await?,
		false => {
			crate::github::client::get()?.set_issue_milestone(repo, link.number(), Some(into.number())).await?;
			Pull::default().link(into.link(), MergeMode::Normal).await?
		}
	};
	Ok(())
}

/// What is said on `link`, as stored: its comments, oldest first.
pub async fn thread(link: &Reached<IssueLink>) -> Result<Thread> {
	let issue = stored(link).await?;
	let meta = issue.identity.as_linked().expect("stored github issues are linked");
	Ok(Thread {
		comments: issue
			.contents
			.comments
			.iter()
			.skip(1)
			.enumerate()
			.map(|(i, c)| Said {
				id: c.id(),
				by: c.user().map(str::to_string),
				at: meta.timestamps.comments.get(i).copied(),
				body: c.body.to_string(),
			})
			.collect(),
	})
}

pub async fn comment(link: &Reached<IssueLink>, edit: CommentEdit, mode: SyncMode) -> Result<()> {
	modify_and_sync_issue(stored(link).await?, mode, Modifier::Comment(edit), SyncOptions::default()).await?;
	Ok(())
}

/// `reviewer`'s review of the mirrored pull request `link` asked for, or the ask withdrawn, straight on GitHub.
pub async fn request_review(link: &Reached<IssueLink>, reviewer: &str, on: bool) -> Result<()> {
	let repo = link.project();
	if !Local::stored_prs(repo)?.contains_key(&link.number()) {
		bail!("{} is no pull request mirrored here", **link);
	}
	crate::github::client::get()?.request_review(repo, link.number(), reviewer, on).await?;
	let _store = lock_store().await?;
	Local::update_prs(repo, |prs| {
		let pr = prs.get_mut(&link.number()).expect("found above, and a pull only adds");
		pr.requested.retain(|r| r != reviewer);
		if on {
			pr.requested.push(reviewer.to_string());
		}
	})?;
	Ok(())
}

/// `edits` applied to `link`'s stored issue and synced, without an editor: a clash pending on its line
/// is the error, to be resolved through [`pending_conflict`]. Its parent is set on its own, as a move.
pub async fn edit(link: &Reached<IssueLink>, edits: Vec<FieldEdit>, mode: SyncMode) -> Result<()> {
	if let Some(parent) = edits.iter().find(|e| e.field == Field::Parent) {
		if edits.len() > 1 {
			return Err(Rejected("a parent is set on its own, apart from other fields".into()).into());
		}
		return set_parent(link, parent, mode).await;
	}
	let issue = stored(link).await?;
	let was = issue.contents.related.clone();
	let relates = edits.iter().any(|e| e.field == Field::Related);
	modify_and_sync_issue(issue, mode, Modifier::Field { edits }, SyncOptions::default()).await?;
	if relates && mode != SyncMode::Offline {
		let now = stored(link).await?.contents.related;
		let mut ends = Vec::new();
		for end in was.iter().chain(&now).filter(|l| was.contains(l) != now.contains(l)) {
			if Local::find_by_number(end.project(), end.number(), FsReader).is_some() {
				match stored(end).await {
					Ok(end) => ends.push(end),
					Err(e) => tracing::warn!("{end} is not pulled after its relation changed: {e:#}"), // the edit landed; its next pull shows it
				}
			}
		}
		if let Err(e) = pull_issues(&mut ends, MergeMode::Normal).await {
			tracing::warn!("the other ends of {} are not pulled: {e:#}", **link); // as above
		}
	}
	Ok(())
}

/// A new issue of `repo` holding `contents`, created as a `- [ ] task` line is: alone, or under `parent`'s tree, then put
/// in `milestones`. GitHub decides whoever acts may create there; whatever else would refuse it does so before anything is written.
pub async fn create(repo: RepoInfo, contents: IssueContents, parent: Option<&IssueLink>, milestones: &[Reached<MilestoneLink>], mode: SyncMode) -> Result<IssueLink> {
	let refuse = |why: String| Err(Rejected(why).into());
	if mode == SyncMode::Offline {
		return refuse("an issue is created on GitHub, and this runs offline".into());
	}
	if contents.title.trim().is_empty() {
		return refuse("an issue has a title".into());
	}
	if !crate::github::client::get()?.repo_exists(repo).await? {
		return refuse(format!("{repo} is no repo your GitHub connection reaches"));
	}
	let open = Local::stored_milestones()?;
	for (i, m) in milestones.iter().enumerate() {
		if !open.iter().any(|s| s.link() == &**m && !s.is_closed() && !matches!(s.sprint(), Some(Sprint::Planning(_)))) {
			return refuse(format!("{} is no open milestone an issue is put in from here", m.as_str()));
		}
		if milestones[..i].iter().any(|o| o.repo_info() == m.repo_info()) {
			return refuse(format!("an issue sits in at most one milestone of {}", m.repo_info()));
		}
	}
	let selector = IssueSelector::title(&contents.title);
	let (mut tree, held, path) = match parent {
		None => {
			let alone = Issue {
				identity: IssueIdentity::pending(IssueIndex::repo_only(repo)),
				contents,
				children: Default::default(),
			};
			(alone, None, None)
		}
		Some(parent) if parent.project() != repo => return refuse(format!("{parent} is of another repo: a sub-issue is stored under its parent, in its repo")),
		Some(parent) if Local::stored_prs(repo)?.contains_key(&parent.number()) => return refuse(format!("{parent} is a pull request, which owns no issues")),
		Some(parent) => {
			let mut held = [stored(&root(parent)?).await?];
			pull_issues(&mut held, MergeMode::Normal).await?;
			let [held] = held;
			let under = stored_index(parent)?;
			if under.index().len() >= MAX_INDEX_DEPTH {
				return refuse(format!("under {parent}, an issue would nest deeper than {MAX_INDEX_DEPTH} issues"));
			}
			let path: Vec<u64> = under.git_num_path()?.into_iter().skip(1).collect();
			let mut joined = held.clone();
			let child = Issue {
				identity: IssueIdentity::pending(under),
				contents,
				children: Default::default(),
			};
			joined.get_mut(&path).expect("read off this tree").children.insert(selector, child);
			(joined, Some(held), Some(path))
		}
	};
	if let Err(e) = tree.check_edit() {
		return refuse(e.to_string());
	}
	let bare = Issue::pending_with_parent("", IssueIndex::repo_only(repo), false);
	if let Err(missing) = check_repo_labels(held.as_ref().unwrap_or(&bare), &tree).await? {
		return refuse(missing);
	}

	let store = lock_store().await?;
	<Issue as Sink<Remote>>::sink(&mut tree, held.as_ref()).await?;
	<Issue as Sink<LocalFs>>::sink(&mut tree, held.as_ref()).await?;
	<Issue as Sink<Consensus>>::sink(&mut tree, None).await?;
	drop(store);
	let created = match &path {
		None => &tree,
		Some(path) => &tree.get(path).expect("read off this tree").children[&selector],
	};
	let link = created.identity.link().expect("created on GitHub above").clone();
	let mine = Reach::Of([repo.to_string()].into()).issue(link.clone())?;
	for m in milestones {
		let its = Reach::Of([m.repo_info().to_string()].into()).repo(m.repo_info())?;
		set_milestone(&mine, &its, None, Some(m), mode).await?;
	}
	Ok(link)
}

/// `link`'s tree as GitHub holds it, over whatever is stored of it, parsing or not.
pub async fn reset(link: &Reached<IssueLink>) -> Result<Issue> {
	let mut issue = Issue::load(RemoteSource::build((**link).clone(), None)).await?;
	let store = lock_store().await?;
	<Issue as Sink<LocalFs>>::sink(&mut issue, None).await?;
	<Issue as Sink<Consensus>>::sink(&mut issue, None).await?;
	drop(store);
	crate::conflict_resolve::discard_conflicts(issue.full_index())?;
	Ok(issue)
}

/// The clash file waiting on `link`'s line, once every file already freed of its markers has landed.
/// Writing a marker-free resolution there and asking again lands it.
pub async fn pending_conflict(link: &Reached<IssueLink>) -> Result<Option<PathBuf>> {
	check_for_existing_conflict(stored_index(link)?).await
}

/// The store as a board is read from it, a unit at a time: those of open issues first, which the ranks then come of.
pub struct Reading<'a> {
	units: Vec<Unit>,
	milestones: Vec<Milestone>,
	trees: &'a Trees,
	metas: HashMap<RepoInfo, Arc<ProjectMeta>>,
	states: HashMap<RepoInfo, States>,
	/// By the link of an open issue read.
	open: Mutex<HashMap<String, Open>>,
}
impl<'a> Reading<'a> {
	/// All of it: what a caller gets of it is what their reach asks for. Each repo's states are `held`'s.
	pub fn begin(trees: &'a Trees, mut held: impl FnMut(RepoInfo) -> Result<States>) -> Result<Self> {
		struct Tree {
			roots: Vec<PathBuf>,
			bytes: u64,
			open: bool,
		}
		let mut stored: BTreeMap<(String, IssueSelector), (RepoInfo, Tree)> = BTreeMap::new();
		for rel in Local::issue_file_relpaths()? {
			let path = Local::issues_dir().join(&rel);
			let index = Local::extract_index_from_path(&path)?;
			let Some(&root) = index.index().first().filter(|_| !index.repo_info().is_virtual()) else {
				continue; // virtual issues have no board
			};
			let repo = index.repo_info();
			let none = Tree {
				roots: Vec::new(),
				bytes: 0,
				open: false,
			};
			let (_, tree) = stored.entry((repo.to_string(), root)).or_insert((repo, none));
			tree.bytes += std::fs::metadata(&path)?.len();
			tree.open |= path.extension().is_some_and(|e| e == "md"); // closed, it is `.md.bak`
			if index.index().len() == 1 {
				tree.roots.push(path); // a child is carded with its root's tree
			}
		}
		let mut units: Vec<Unit> = Vec::new();
		for ((name, _), (repo, tree)) in stored {
			let source = Source {
				repo: name,
				holds: if tree.open { Holds::OpenIssues } else { Holds::ClosedIssues },
			};
			match units.iter_mut().rfind(|u| u.source == source && u.roots.len() < TREES_A_UNIT) {
				Some(unit) => {
					unit.bytes += tree.bytes;
					unit.roots.extend(tree.roots);
				}
				None => units.push(Unit {
					source,
					repo,
					bytes: tree.bytes,
					roots: tree.roots,
				}),
			}
		}
		let pulled = Local::pulled_repos()?;
		units.extend(pulled.iter().filter_map(|&(repo, prs)| {
			Some(Unit {
				source: Source {
					repo: repo.to_string(),
					holds: Holds::PullRequests,
				},
				repo,
				bytes: prs?,
				roots: Vec::new(),
			})
		}));
		units.sort_by(|a, b| (a.source.holds, &a.source.repo).cmp(&(b.source.holds, &b.source.repo)));

		let (mut metas, mut states) = (HashMap::new(), HashMap::new());
		for unit in &units {
			if let Entry::Vacant(e) = states.entry(unit.repo) {
				e.insert(held(unit.repo)?);
				metas.insert(unit.repo, Arc::new(Local::load_project_meta(unit.repo)));
			}
		}
		for (repo, _) in pulled {
			metas.entry(repo).or_insert_with(|| Arc::new(Local::load_project_meta(repo))); // held with nothing to card: still a repo of the board
		}
		Ok(Self {
			units,
			milestones: Local::stored_milestones()?.into_iter().filter(|m| !m.is_closed()).collect(),
			trees,
			metas,
			states,
			open: Mutex::new(HashMap::new()),
		})
	}

	pub fn head(&self, reach: &Reach) -> Part {
		let mut sizes: BTreeMap<Source, u64> = BTreeMap::new();
		for unit in self.units.iter().filter(|u| reach.covers(u.repo)) {
			*sizes.entry(unit.source.clone()).or_default() += unit.bytes;
		}
		let targets = self
			.milestones
			.iter()
			.filter(|m| reach.covers(m.link().repo_info()))
			.map(|m| Target {
				nodes: m.body.0.nodes(),
				description: m.body.0.description(),
				link: m.identity.link.clone(),
				title: m.identity.title.clone(),
				due_on: m.identity.due_on,
			})
			.collect();
		let metas = || self.metas.iter().filter(|(repo, _)| reach.covers(**repo));
		Part::Head {
			sizes: sizes.into_iter().collect(),
			targets,
			colors: metas().map(|(repo, m)| (repo.to_string(), m.label_colors.clone())).collect(),
			assignable: metas().map(|(repo, m)| (repo.to_string(), m.assignable.clone())).collect(),
		}
	}

	/// Each by its place, those of open issues first.
	pub fn units(&self, reach: &Reach) -> impl Iterator<Item = (usize, &Source)> {
		self.units.iter().enumerate().filter(|(_, u)| reach.covers(u.repo)).map(|(i, u)| (i, &u.source))
	}

	/// What the unit at `i` holds; the same however often it is read.
	pub async fn read(&self, i: usize) -> Result<Vec<Part>> {
		let unit = &self.units[i];
		let states = &self.states[&unit.repo];
		let part = |bytes, cards: Vec<Card>, unreadable| Part::Read {
			source: unit.source.clone(),
			bytes,
			cards: cards.into_iter().map(Arc::new).collect(),
			unreadable,
		};
		if unit.source.holds == Holds::PullRequests {
			let mut cards = Local::stored_prs(unit.repo)?
				.into_values()
				.map(|pr| pr_card(unit.repo, pr, states, self.trees))
				.collect::<Result<Vec<_>>>()?;
			for card in &mut cards {
				let link = card.link.to_string();
				card.rank = rank(&[(link.clone(), task(card))].into(), &[]).ranks.remove(&link); // it blocks and is blocked by nothing
			}
			let (n, mut left) = (cards.len() as u64, unit.bytes);
			let mut parts = Vec::new();
			while !cards.is_empty() {
				let rest = cards.split_off(PRS_A_PART.min(cards.len()));
				let share = if rest.is_empty() { left } else { (unit.bytes * cards.len() as u64).div_euclid(n) };
				left -= share;
				parts.push(part(share, std::mem::replace(&mut cards, rest), Vec::new()));
			}
			if parts.is_empty() {
				parts.push(part(unit.bytes, Vec::new(), Vec::new()));
			}
			return Ok(parts);
		}
		let (mut cards, mut unreadable) = (Vec::new(), Vec::new());
		for path in &unit.roots {
			let index = Local::extract_index_from_path(path)?;
			let loaded = match LocalIssueSource::<FsReader>::build(LocalPath::new(index)).await {
				Ok(source) => {
					let meta = Some(self.metas[&unit.repo].clone());
					Issue::load(LocalIssueSource { meta, ..source }).await.map(|i| (i, false))
				}
				Err(LocalError::ConflictBlocked(_)) => Issue::load(LocalIssueSource::<GitReader>::build(LocalPath::new(index))?).await.map(|i| (i, true)),
				Err(e) => Err(e),
			};
			match loaded {
				Ok((issue, conflicted)) => card_tree(&issue, None, conflicted, states, self.trees, &mut cards)?,
				Err(e) => unreadable.push(Unreadable {
					path: path.clone(),
					link: match index.index().first() {
						Some(IssueSelector::GitId(n)) => Some(IssueLink::in_project(unit.repo, *n)),
						_ => None, // never on GitHub
					},
					why: e.to_string(),
				}),
			}
		}
		let mut open = self.open.lock().expect("nothing panics holding it");
		open.extend(cards.iter().map(|c| {
			let held = Open {
				repo: unit.repo,
				task: task(c),
				blocked_by: c.blocked_by.iter().map(ToString::to_string).collect(),
			};
			(c.link.to_string(), held)
		}));
		Ok(vec![part(unit.bytes, cards, unreadable)])
	}

	/// Of the issues read so far.
	pub fn ranks(&self, reach: &Reach) -> Part {
		let open = self.open.lock().expect("nothing panics holding it");
		let (mut tasks, mut blocks) = (BTreeMap::new(), Vec::new());
		for (link, held) in open.iter().filter(|(_, held)| reach.covers(held.repo)) {
			tasks.insert(link.clone(), held.task);
			blocks.extend(held.blocked_by.iter().map(|b| (b.clone(), link.clone())));
		}
		Part::Ranks(rank(&tasks, &blocks).ranks)
	}
}

/// `link` moved under the issue `edit.new` names, none: made top-level, from under the one `edit.seen` names: GitHub's
/// sub-issue link, then the store as GitHub holds it. Refused before anything is written where the move breaks composition.
async fn set_parent(link: &IssueLink, edit: &FieldEdit, mode: SyncMode) -> Result<()> {
	fn depth(issue: &Issue) -> usize {
		1 + issue.children.values().map(depth).max().unwrap_or(0)
	}
	let refuse = |why: String| Err(Rejected(why).into());
	if mode == SyncMode::Offline {
		return refuse("a parent is set on GitHub, and this runs offline".into());
	}
	let repo = link.project();
	let new = match edit.new.as_str() {
		"" => None,
		s => match IssueLink::parse(s) {
			Some(new) if new.project() == repo => Some(new),
			Some(new) => return refuse(format!("{new} is of another repo: a sub-issue is stored under its parent, in its repo")),
			None => return refuse(format!("{s:?} is no issue's URL")),
		},
	};
	if let Some(new) = &new
		&& Local::stored_prs(repo)?.contains_key(&new.number())
	{
		return refuse(format!("{new} is a pull request, which owns no issues"));
	}
	let mut trees = vec![stored(&root(link)?).await?];
	if let Some(new) = &new
		&& root(new)? != root(link)?
	{
		trees.push(stored(&root(new)?).await?);
	}
	pull_issues(&mut trees, MergeMode::Normal).await?;

	let child = stored(link).await?;
	let now = Field::Parent.read(&child);
	if now == edit.new {
		return Ok(());
	}
	if now != edit.seen {
		let clash = Clash {
			node: link.clone(),
			field: Field::Parent,
			consensus: Some(edit.seen.clone()),
			local: edit.new.clone(),
			remote: now,
		};
		return Err(Conflict {
			link: link.clone(),
			clashes: vec![clash],
			files: Vec::new(),
		}
		.into());
	}
	let under = match &new {
		None => IssueIndex::repo_only(repo),
		Some(new) => stored_index(new)?,
	};
	if under.index().contains(&IssueSelector::GitId(link.number())) {
		return refuse(format!("{} sits under {link}: it would own itself", edit.new));
	}
	if under.index().len() + depth(&child) > MAX_INDEX_DEPTH {
		return refuse(format!("under {}, {link}'s tree would nest deeper than {MAX_INDEX_DEPTH} issues", edit.new));
	}
	let mut moved = child.clone();
	rehome(&mut moved, under);
	let adopted = |mut tree: Issue| {
		let path: Vec<u64> = under.git_num_path().expect("stored issues are numbered").into_iter().skip(1).collect();
		let parent = tree.get_mut(&path).expect("read off this tree");
		parent.children.insert(IssueSelector::GitId(link.number()), moved.clone());
		tree
	};
	let joined = match &new {
		Some(new) => adopted(stored(&root(new)?).await?),
		None => moved.clone(),
	};
	if let Err(e) = joined.check_edit() {
		return refuse(e.to_string());
	}

	let gh = crate::github::client::get()?;
	let id = gh.fetch_issue(repo, link.number()).await?.id;
	if let Some(was) = IssueLink::parse(&now) {
		gh.remove_sub_issue(repo, was.number(), id).await?;
	}
	if let Some(new) = &new {
		gh.add_sub_issue(repo, new.number(), id).await?;
	}

	let store = lock_store().await?;
	match child.identity.parent_index.index().is_empty() {
		true => {
			let file = Local::find_by_number(repo, link.number(), FsReader).expect("loaded above");
			match file.file_name().is_some_and(|f| f.to_string_lossy().starts_with(Local::MAIN_ISSUE_FILENAME)) {
				true => std::fs::remove_dir_all(file.parent().expect("a main file sits in its issue's dir"))?,
				false => std::fs::remove_file(&file)?,
			}
		}
		false => {
			let tree = stored(&root(link)?).await?;
			let mut left = tree.clone();
			let lineage = child.lineage()?;
			left.get_mut(&lineage[1..]).expect("read off this tree").children.remove(&IssueSelector::GitId(link.number()));
			<Issue as Sink<LocalFs>>::sink(&mut left, Some(&tree)).await?;
		}
	}
	match &new {
		Some(new) => {
			let tree = stored(&root(new)?).await?;
			<Issue as Sink<LocalFs>>::sink(&mut adopted(tree.clone()), Some(&tree)).await?;
		}
		None => _ = <Issue as Sink<LocalFs>>::sink(&mut moved, None).await?,
	}
	<Issue as Sink<Consensus>>::sink(&mut moved, None).await?;
	drop(store);
	Ok(())
}

struct Open {
	repo: RepoInfo,
	task: Task,
	blocked_by: Vec<String>,
}

struct Unit {
	source: Source,
	repo: RepoInfo,
	bytes: u64,
	/// The files of the trees' roots; none: the repo's pull requests.
	roots: Vec<PathBuf>,
}

fn task(card: &Card) -> Task {
	Task {
		importance: card.importance.unwrap_or(DEFAULT_IMPORTANCE),
		open: card.open(),
	}
}

fn card_tree(issue: &Issue, parent: Option<&IssueLink>, conflicted: bool, states: &States, trees: &Trees, out: &mut Vec<Card>) -> Result<()> {
	let link = issue.identity.as_linked().expect("stored github issues are linked").link().clone();
	out.push(card(issue, parent.cloned(), conflicted, states, trees)?);
	for child in issue.children.values() {
		card_tree(child, Some(&link), conflicted, states, trees, out)?;
	}
	Ok(())
}

/// `issue`'s own node, carded.
pub(crate) fn card(issue: &Issue, parent: Option<IssueLink>, conflicted: bool, states: &States, trees: &Trees) -> Result<Card> {
	let meta = issue.identity.as_linked().expect("stored github issues are linked");
	let scheme = Scheme::from(issue.contents.labels.as_slice());
	let link = meta.link().clone();
	Ok(Card {
		states: placed(states, link.number(), trees)?,
		link,
		title: issue.contents.title.clone(),
		labels: issue.contents.labels.clone(),
		assignees: issue.contents.assignees.clone(),
		author: meta.user.clone(),
		mentions: mentions(issue.contents.comments.iter().flat_map(|c| c.body.iter())),
		state: issue.contents.state.clone(),
		closed_at: meta.timestamps.state.filter(|_| issue.contents.state.is_closed()),
		updated: {
			let t = &meta.timestamps;
			[t.title, t.description, t.labels, t.state, t.assignees, t.related]
				.into_iter()
				.flatten()
				.chain(t.comments.iter().copied())
				.max()
		},
		created: meta.created,
		rank: None,
		importance: scheme.importance,
		hours: scheme.hours,
		kind: scheme.kind,
		prs: meta.prs.clone(),
		blocked_by: meta.blocked_by.clone(),
		related: issue.contents.related.clone(),
		parent,
		body: Some(issue.body().to_string()),
		conflicted,
		pr: None,
	})
}

pub(crate) fn pr_card(repo: crate::RepoInfo, pr: PullRequest, states: &States, trees: &Trees) -> Result<Card> {
	let scheme = Scheme::from(pr.labels.as_slice());
	Ok(Card {
		link: IssueLink::in_project(repo, pr.number),
		states: placed(states, pr.number, trees)?,
		title: pr.title,
		state: match pr.state {
			PrState::Draft => Status::InProgress,
			PrState::Open => Status::InReview,
			PrState::Merged => Status::Done,
			PrState::Closed => Status::NotPlanned,
		},
		closed_at: pr.closed_at,
		updated: Some(pr.updated_at),
		created: pr.created_at,
		mentions: mentions(tedi_core::Events::parse(&pr.body).iter()),
		labels: pr.labels,
		assignees: pr.assignees,
		author: Some(pr.author),
		rank: None,
		importance: scheme.importance,
		hours: scheme.hours,
		kind: scheme.kind,
		prs: Vec::new(),
		blocked_by: Vec::new(),
		related: Vec::new(),
		parent: None,
		body: Some(pr.body),
		conflicted: false,
		pr: Some(Pr {
			state: pr.state,
			closes: pr.closes,
			requested: pr.requested,
			reviews: pr.reviews,
		}),
	})
}

/// The logins `@`-mentioned in `events` outside code, each once; `@org/team` names no login.
fn mentions<'a>(events: impl IntoIterator<Item = &'a OwnedEvent>) -> Vec<String> {
	let (mut out, mut in_code) = (Vec::<String>::new(), false);
	for event in events {
		let text = match event {
			OwnedEvent::Start(OwnedTag::CodeBlock(_)) => {
				in_code = true;
				continue;
			}
			OwnedEvent::End(OwnedTagEnd::CodeBlock) => {
				in_code = false;
				continue;
			}
			OwnedEvent::Text(text) if !in_code => text,
			_ => continue,
		};
		for (at, _) in text.match_indices('@') {
			if text[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || "_-/.@`".contains(c)) {
				continue; // an address, a path, or no mention at all
			}
			let rest = &text[at + 1..];
			let login = &rest[..rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(rest.len())];
			let login = login.trim_end_matches('-');
			if login.is_empty() || login.starts_with('-') || login.len() > 39 || rest[login.len()..].starts_with('/') {
				continue;
			}
			if !out.iter().any(|seen| seen.eq_ignore_ascii_case(login)) {
				out.push(login.to_string());
			}
		}
	}
	out
}

/// Where issue `number` of `states`' project sits in each workflow: as held, else the intake, if it has one.
fn placed(states: &States, number: u64, trees: &Trees) -> Result<BTreeMap<String, State>> {
	trees
		.iter()
		.filter_map(|(name, tree)| Some((name, tree, states.held.get(name).and_then(|issues| issues.get(&number)).or(tree.intake.as_ref())?.clone())))
		.map(|(name, tree, at)| {
			if let Err(e) = tree.leaf(&at) {
				bail!(
					"{}#{number} sits at {at} in {name}: {e}. Move it to a bucket {name} has (`tedi move`), or name its old one again",
					states.repo
				);
			}
			Ok((name.clone(), at))
		})
		.collect()
}

async fn stored(link: &IssueLink) -> Result<Issue> {
	Ok(Issue::load(LocalIssueSource::<FsReader>::build(LocalPath::new(stored_index(link)?)).await?).await?)
}

/// The top-level issue of the tree `link` is stored in.
fn root(link: &IssueLink) -> Result<IssueLink> {
	match stored_index(link)?.index().first() {
		Some(IssueSelector::GitId(n)) => Ok(IssueLink::in_project(link.project(), *n)),
		other => unreachable!("a stored issue's index starts with its root's number, got {other:?}"),
	}
}

pub(crate) fn stored_index(link: &IssueLink) -> Result<IssueIndex> {
	let path = Local::find_by_number(link.project(), link.number(), FsReader).ok_or_else(|| eyre!("{link} is not stored here: pull it first"))?;
	Local::extract_index_from_path(&path)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn mentions_are_logins_outside_code() {
		let body = "@ann and @Bob-1, again @ann and @bob-1.\nmail a@b.c, path x/@y, team @org/team, `@code`, @-no @\n\n```\n@fenced\n```\n(@cat)";
		assert_eq!(mentions(tedi_core::Events::parse(body).iter()), ["ann", "Bob-1", "cat"]);
	}
}
