//! An issue tab, laid out as GitHub's: the conversation, its properties beside it. Every property is set in
//! place, against the value it showed; a clash shows both values with three ways out. A pull request's tab
//! only shows it, its reviewers aside.

use std::{
	collections::{BTreeMap, BTreeSet},
	sync::{
		Arc,
		atomic::{AtomicU64, Ordering},
	},
};

use dioxus::{core::spawn_forever, prelude::*, web::WebEventExt as _};
use ev_lib::{
	keymap::{Binding, Chord, Node, Trigger},
	uikit_dioxus::{Dialog, DialogContent, DialogHeader, DialogTitle, Leaf, Popover, PopoverContent, PopoverTrigger, Spinner, Textarea, Where, use_binding},
};
use tedi_core::{
	IssueLink, PrState, RepoInfo, Review, Sprint, Status,
	board::{Card, Query, Said, Shown, Target},
	chain::Point,
	conflict::{CommentEdit, Conflict, Field as EditedField, FieldEdit, list, sides},
	labels::{Color, check},
};
use wasm_bindgen::JsCast as _;

use super::{
	Ctx,
	card::{Avatar, CardView, Chip, KindIcon, Tone, ago},
	editor::{Draft, keep_focus, mine, quote_into},
	icons::{Glyph, Icon},
	kit::{Btn, IconBtn, Kbd, Menu, MenuItem, Picker, Style},
	route::Go,
};
use crate::api;

#[component]
pub fn IssuePanel(link: IssueLink) -> Element {
	rsx! { super::view::Behind { what: "issue {link}", need: super::Need::Cards { links: vec![link.clone()], bodies: true }, Opened { link } } }
}

/// The issue panel the page's keys act on: the last one pointed at, focused or opened.
static ACTIVE: GlobalSignal<Option<u64>> = Signal::global(|| None);

#[component]
fn Opened(link: IssueLink) -> Element {
	let ctx = use_context::<Ctx>();
	static PANELS: AtomicU64 = AtomicU64::new(0);
	let me = use_hook(|| PANELS.fetch_add(1, Ordering::Relaxed));
	let mut root = use_signal(|| None::<web_sys::Element>);
	let card = ctx.card(&link);
	hotkeys(root, ACTIVE() == Some(me) && card.as_ref().is_some_and(|c| c.pr.is_none()));
	let Some(card) = card else {
		return rsx! { div { class: "p-4 text-body text-ink-soft", "{link} is not on the board: not stored here" } };
	};
	let Some(body) = card.body.clone() else {
		return rsx! {}; // behind the loader until the board is read with bodies
	};
	let conflict = ctx.conflicts.read().get(&link).cloned();
	let claim = move || {
		if *ACTIVE.peek() != Some(me) {
			*ACTIVE.write() = Some(me);
		}
	};
	rsx! {
		div {
			class: "@container h-full overflow-auto bg-card",
			"data-issue-panel": "",
			onmounted: move |e| {
				root.set(Some(e.as_web_event()));
				claim();
			},
			onmouseenter: move |_| claim(),
			onfocusin: move |_| claim(),
			div { class: "flex flex-col gap-3 px-4 py-3",
				div { class: "flex h-6 shrink-0 items-center gap-1.5",
					KindIcon { card: card.clone() }
					a { class: "truncate text-mono-s text-ink-soft hover:underline", href: "{link}", target: "_blank", "{link.project()}" }
					Number { link: link.clone() }
					div { class: "flex-1" }
					IconBtn { glyph: Glyph::Scope, title: "Scope to it", onclick: { let link = link.clone(); move |_| ctx.scope_to(Point::Issue(link.clone())) } }
					IconBtn { glyph: Glyph::Link, title: "Copy its link", onclick: { let link = link.clone(); move |_| copy(ctx, link.to_string()) } }
				}
				if card.pr.is_none() {
					Title { link: link.clone(), current: card.title.clone() }
				} else {
					h2 { class: "cursor-pointer text-h2 text-ink", title: "Click to copy its link", onclick: { let link = link.clone(); move |_| copy(ctx, link.to_string()) }, "{card.title}" }
				}
				Standing { card: card.clone() }
				if let Some(conflict) = conflict { Clashes { link: link.clone(), conflict } }
				if card.conflicted { Recorded { link: link.clone() } }
				div { class: "flex flex-col gap-4 @2xl:flex-row",
					div { class: "flex min-w-0 flex-1 flex-col gap-4",
						if card.pr.is_none() {
							Conversation { key: "{link}", card: card.clone() }
						} else {
							Markdown { text: body }
						}
					}
					div { class: "order-first flex shrink-0 flex-col @2xl:order-last @2xl:w-60", Sidebar { card } }
				}
			}
		}
	}
}

/// GitHub's keys on an issue: each opens a menu of its sidebar (⌥⇧P and `m` the same one), `r` quotes what is selected
/// into a comment.
fn hotkeys(root: Signal<Option<web_sys::Element>>, on: bool) {
	let chord = |key: &'static str| -> Trigger {
		Chord {
			key,
			ctrl: false,
			alt: false,
			meta: false,
		}
		.into()
	};
	for (key, id, label) in [("a", "issue-assignees", "Assignees"), ("l", "issue-labels", "Labels"), ("m", "issue-milestones", "Set milestone")] {
		use_binding(
			move || Binding {
				on: chord(key),
				node: Node::Run {
					id: id.into(),
					command: Leaf::new(label, move || summon(root, key)),
				},
			},
			on.then_some(Where::Root),
		);
	}
	use_binding(
		move || Binding {
			on: chord("b"),
			node: Node::Scope {
				label: "Relationships".into(),
				children: vec![
					Binding {
						on: chord("b"),
						node: Node::Run {
							id: "issue-blocked-by".into(),
							command: Leaf::new("Mark as blocked by", move || summon(root, "b b")),
						},
					},
					Binding {
						on: chord("x"),
						node: Node::Run {
							id: "issue-blocking".into(),
							command: Leaf::new("Mark as blocking", move || summon(root, "b x")),
						},
					},
					Binding {
						on: chord("r"),
						node: Node::Run {
							id: "issue-related".into(),
							command: Leaf::new("Add relates to", move || summon(root, "b r")),
						},
					},
				],
			},
		},
		on.then_some(Where::Root),
	);
	use_binding(
		move || Binding {
			on: Chord {
				key: "P",
				ctrl: false,
				alt: true,
				meta: false,
			}
			.into(),
			node: Node::Run {
				id: "issue-parent".into(),
				command: Leaf::new("Add parent", move || summon(root, "m")),
			},
		},
		on.then_some(Where::Root),
	);
	use_binding(
		move || Binding {
			on: chord("r"),
			node: Node::Run {
				id: "issue-quote".into(),
				command: Leaf::new("Quote reply", move || {
					let root = root.peek().clone().expect("bound once mounted");
					let composer = composer(&root);
					let selection = web_sys::window().expect("a browser window").get_selection().expect("a window has a selection");
					let said = match selection {
						Some(s) if s.anchor_node().is_some_and(|n| root.contains(Some(&n))) => String::from(s.to_string()),
						_ => String::new(), // nothing selected in this issue: the comment takes focus alone
					};
					match said.trim().is_empty() {
						true => composer.focus().expect("a textarea takes focus"),
						false => quote_into(&composer, &said),
					}
				}),
			},
		},
		on.then_some(Where::Root),
	);
}

fn composer(panel: &web_sys::Element) -> web_sys::HtmlTextAreaElement {
	panel
		.query_selector("[data-composer] textarea")
		.expect("a valid selector")
		.expect("an issue's panel holds its composer")
		.unchecked_into()
}

/// `said` quoted into the comment of the panel clicked in.
fn quote_from(e: &MouseEvent, said: &str) {
	let at = e.as_web_event().target().expect("a click has a target").unchecked_into::<web_sys::Element>();
	let panel = at.closest("[data-issue-panel]").expect("a valid selector").expect("clicked in an issue's panel");
	quote_into(&composer(&panel), said);
}

/// Opens the menu marked `data-hotkey={key}` in the panel.
fn summon(root: Signal<Option<web_sys::Element>>, key: &str) {
	let root = root.peek().clone().expect("bound once mounted");
	let menu = root
		.query_selector(&format!("[data-hotkey=\"{key}\"] button"))
		.expect("a valid selector")
		.expect("bound while the issue's menus show");
	menu.unchecked_into::<web_sys::HtmlElement>().click();
}

/// An address can open an issue before the board arrives: its title joins it then.
#[component]
pub(super) fn IssueTab(link: IssueLink) -> Element {
	let ctx = use_context::<Ctx>();
	let title = ctx.card(&link).map_or_else(|| format!("#{}", link.number()), |c| format!("#{} {}", link.number(), c.title));
	ctx.tab_label(Glyph::Issue, &title, None)
}

/// Its status, closing it, and whose sub-issue it is.
#[component]
fn Standing(card: Arc<Card>) -> Element {
	let ctx = use_context::<Ctx>();
	let link = card.link.clone();
	let (glyph, face, text) = match (&card.pr, &card.state) {
		(Some(pr), _) => (
			Glyph::Pr,
			match pr.state {
				PrState::Draft => "bg-secondary text-ink-mid",
				PrState::Open => "bg-positive/14 text-positive-ink",
				PrState::Merged => "bg-chart-6/14 text-chart-6",
				PrState::Closed => "bg-accent-error/14 text-accent-error",
			},
			pr.state.to_string(),
		),
		(None, Status::Done) => (Glyph::Check, "bg-chart-6/14 text-chart-6", "done".to_string()),
		(None, s) if s.is_closed() => (Glyph::Blocker, "bg-secondary text-ink-mid", "not planned".to_string()),
		(None, s) => (Glyph::Issue, "bg-positive/14 text-positive-ink", s.to_github_status().expect("open").to_lowercase()),
	};
	let parent = card.parent.as_ref().and_then(|p| ctx.card(p));
	rsx! {
		div { class: "flex flex-wrap items-center gap-2",
			span { class: "inline-flex h-6 items-center gap-1.5 rounded-full px-2.5 text-body-s font-medium capitalize {face}", Icon { glyph, class: "size-3.5" } "{text}" }
			if card.pr.is_none() { Closing { card: card.clone(), said: None } }
			StatePicker { card: card.clone() }
			if let Some(at) = card.updated {
				span { class: "text-caption text-ink-faint", title: "{at}", "changed {ago(at)}" }
			}
		}
		if let Some(parent) = parent {
			Go {
				to: ctx.at.read().with_issue(&parent.link),
				class: "flex min-w-0 items-center gap-1.5 text-left text-body-s text-ink-soft hover:underline",
				Icon { glyph: Glyph::Group, class: "size-3.5 shrink-0" }
				span { class: "truncate", "sub-issue of {parent.link.shorthand(link.project())} {parent.title}" }
			}
		}
	}
}

/// Closes it, as completed or as not planned; closed, reopens it. `said`: a comment posted first, then dropped.
#[component]
fn Closing(card: Arc<Card>, said: Option<Signal<String>>) -> Element {
	let ctx = use_context::<Ctx>();
	let closed = card.state.is_closed();
	let set = {
		let card = card.clone();
		move |new: &'static str| {
			let (link, seen) = (card.link.clone(), card.state.to_checkbox_contents());
			// outlives this button, gone with the comment's text
			spawn_forever(async move {
				if let Some(mut said) = said {
					let body = said.peek().clone();
					if !ctx.comment(link.clone(), CommentEdit::Add { body }).await {
						return;
					}
					said.set(String::new());
				}
				ctx.edit(
					link,
					vec![FieldEdit {
						field: EditedField::State,
						seen,
						new: new.to_string(),
					}],
				);
			});
		}
	};
	let with = if said.is_some() { "with comment" } else { "issue" };
	let mut open = use_signal(|| false);
	if closed {
		return rsx! { Btn { style: Style::Outline, glyph: Glyph::Revert, onclick: move |_| set(" "), "Reopen {with}" } };
	}
	rsx! {
		span { class: "inline-flex items-center",
			Btn { style: Style::Outline, glyph: Glyph::Check, title: "as completed", onclick: { let set = set.clone(); move |_| set("x") }, "Close {with}" }
			Popover { open: open(), on_open_change: move |v| open.set(v),
				PopoverTrigger { class: "inline-flex h-6 w-5 items-center justify-center text-ink-soft hover:text-ink", aria_label: "close as…", Icon { glyph: Glyph::ChevronDown, class: "size-3" } }
				PopoverContent { align: "start", class: "flex w-48 flex-col gap-0.5 rounded-[var(--radius)] border border-border bg-popover p-1 text-ink",
					for (mark , label , glyph) in [("x", "Close as completed", Glyph::Check), ("-", "Close as not planned", Glyph::Blocker)] {
						MenuItem { key: "{mark}", selected: false, label, glyph, onclick: {
							let set = set.clone();
							move |_| {
								open.set(false);
								set(mark);
							}
						} }
					}
				}
			}
		}
	}
}

/// Every property beside the conversation; each is set from its own menu.
#[component]
fn Sidebar(card: Arc<Card>) -> Element {
	let ctx = use_context::<Ctx>();
	let link = card.link.clone();
	let home = link.project();
	let board = ctx.board.read();
	let children: Vec<&Arc<Card>> = board.cards.iter().filter(|c| c.parent.as_ref() == Some(&link)).collect();
	let editable = card.pr.is_none();
	let mut assignable = board.assignable.get(&home.to_string()).cloned().unwrap_or_default(); // a repo no pull read them of yet
	assignable.sort_by_key(|a| (ctx.me().as_ref() != Some(a), a.to_lowercase()));
	let faces = |also: &[String]| -> Vec<Choice> {
		assignable
			.iter()
			.chain(also.iter().filter(|a| !assignable.contains(a)))
			.map(|a| Choice {
				value: a.clone(),
				text: a.clone(),
				meta: if ctx.me().as_ref() == Some(a) { "you".into() } else { String::new() },
				group: None,
				alone: false,
				mark: Mark::Face,
			})
			.collect()
	};
	let assign = {
		let link = link.clone();
		move |seen: Vec<String>, new: Vec<String>| {
			ctx.edit(
				link.clone(),
				vec![FieldEdit {
					field: EditedField::Assignees,
					seen: list(&seen),
					new: list(&new),
				}],
			);
		}
	};
	rsx! {
		if let Some(pr) = card.pr.clone() {
			if let Some(author) = card.author.clone() {
				Section { head: rsx! { "author" }, Person { login: author } }
			}
			Section {
				head: rsx! {
					Chooser {
						label: "reviewers",
						title: "Request reviews",
						choices: faces(&pr.requested).into_iter().filter(|c| Some(&c.value) != card.author.as_ref()).collect::<Vec<_>>(),
						picked: pr.requested.clone(),
						onpick: {
							let link = link.clone();
							move |(seen, new): (Vec<String>, Vec<String>)| {
								ctx.request_reviews(link.clone(), seen, new);
							}
						},
					}
				},
				if pr.requested.is_empty() && pr.reviews.is_empty() { None_ { "no one" } }
				for r in pr.requested.clone() {
					span { key: "asked {r}", class: "flex w-full items-center gap-1.5", Person { login: r } span { class: "text-caption text-accent-warn", "awaited" } }
				}
				for (login , verdict) in pr.reviews.iter().filter(|(l, _)| !pr.requested.contains(l)) {
					span { key: "{login}", class: "flex w-full items-center gap-1.5",
						Person { login: login.clone() }
						match verdict {
							Review::Approved => rsx! { span { class: "text-caption text-positive-ink", "approved" } },
							Review::ChangesRequested => rsx! { span { class: "text-caption text-accent-error", "changes requested" } },
							Review::Commented => rsx! { span { class: "text-caption text-ink-soft", "commented" } },
							Review::Dismissed => rsx! { span { class: "text-caption text-ink-faint", "dismissed" } },
						}
					}
				}
			}
		}
		if editable {
			Section {
				head: rsx! {
					Chooser { label: "assignees", title: "Assign", hotkey: "a", choices: faces(&card.assignees), picked: card.assignees.clone(), onpick: { let assign = assign.clone(); move |(seen, new)| assign(seen, new) } }
				},
				for a in card.assignees.clone() { Person { key: "{a}", login: a } }
				if card.assignees.is_empty() {
					None_ {
						"no one"
						if let Some(me) = ctx.me().filter(|me| assignable.contains(me)) {
							" · "
							button { r#type: "button", class: "text-accent-info-ink hover:underline", onclick: move |_| assign(Vec::new(), vec![me.clone()]), "assign yourself" }
						}
					}
				}
			}
			Labels {
				colors: board.colors.get(&home.to_string()).cloned().unwrap_or_default(), // a repo no pull read them of yet
				held: card.labels.clone(),
				onpick: { let link = link.clone(); move |(seen, new): (Vec<String>, Vec<String>)| ctx.edit(link.clone(), vec![FieldEdit { field: EditedField::Labels, seen: list(&seen), new: list(&new) }]) },
			}
			Parents {
				link: link.clone(),
				repo: home,
				picked: card.parent.iter().map(ToString::to_string).chain(board.targets.iter().filter(|t| t.hosts(&link)).map(|t| t.link.as_str().to_string())).collect::<Vec<_>>(),
				onpick: { let link = link.clone(); move |picked| reparent(ctx, &link, picked) },
			}
		} else {
			Section { head: rsx! { "assignees" },
				for a in card.assignees.clone() { Person { key: "{a}", login: a } }
				if card.assignees.is_empty() { None_ { "no one" } }
			}
			Labels { colors: board.colors.get(&home.to_string()).cloned().unwrap_or_default(), held: card.labels.clone() }
		}
		if let Some(pr) = card.pr.as_ref().filter(|pr| !pr.closes.is_empty()) {
			Section { head: rsx! { "closes" },
				for issue in pr.closes.clone() {
					Go { key: "{issue}", to: ctx.at.read().with_issue(&issue), class: "text-body text-accent-info-ink hover:underline", "{issue.shorthand(home)}" }
				}
			}
		}
		if editable {
			Relationships { card: card.clone() }
		} else if !card.blocked_by.is_empty() {
			Section { head: rsx! { "blocked by" },
				for b in card.blocked_by.clone() { Related { key: "{b}", home, link: b, blocks: true, unlink: None } }
			}
		}
		if !card.prs.is_empty() {
			Section { head: rsx! { "development" },
				for pr in card.prs.iter() {
					a { key: "{pr.url}", class: "flex items-center gap-1 text-body text-accent-info-ink hover:underline", href: "{pr.url}", target: "_blank",
						Icon { glyph: Glyph::Pr, class: "size-3" }
						"#{pr.url.rsplit('/').next().expect(\"a url has a last segment\")} · {pr.state}"
					}
				}
			}
		}
		if !children.is_empty() {
			Section { head: rsx! { "sub-issues" }, span { class: "text-body-s text-ink-mid", "{children.iter().filter(|c| !c.open()).count()} of {children.len()} closed" } }
		}
	}
}

/// What blocks it, what it blocks, and what it relates to, each set from here: a block is a ref in the blocked one's
/// `# Blockers`.
#[component]
fn Relationships(card: Arc<Card>) -> Element {
	let ctx = use_context::<Ctx>();
	let link = card.link.clone();
	let home = link.project();
	let board = ctx.board.read();
	let blocking: Vec<IssueLink> = board.cards.iter().filter(|c| c.blocked_by.contains(&link)).map(|c| c.link.clone()).collect();
	let choices = |picked: &[IssueLink]| -> Vec<Choice> {
		let mut offered: Vec<&Arc<Card>> = board
			.cards
			.iter()
			.filter(|c| c.link != link && c.pr.is_none() && (c.open() || picked.contains(&c.link)))
			.collect();
		offered.sort_by_key(|c| (!picked.contains(&c.link), c.link.project() != home, c.rank.clone()));
		offered
			.into_iter()
			.map(|c| Choice {
				value: c.link.to_string(),
				text: c.title.clone(),
				meta: c.link.shorthand(home),
				group: None,
				alone: false,
				mark: Mark::Glyph(if c.open() { Glyph::Issue } else { Glyph::Check }),
			})
			.collect()
	};
	let strs = |links: &[IssueLink]| links.iter().map(|l| l.to_string()).collect::<Vec<_>>();
	// `blocked`'s body gains or loses `blocker`
	let link_one = move |blocked: IssueLink, blocker: IssueLink, on: bool| {
		let Some(held) = ctx.card(&blocked) else {
			return ctx.say(format!("link:{blocked}"), super::toast::Tone::Error, format!("{blocked} is not on the board"), None);
		};
		match held.link_blocker(&blocker, on) {
			Some(edit) => ctx.edit(blocked, vec![edit]),
			None if on => {}
			None => ctx.say(
				format!("link:{blocked}"),
				super::toast::Tone::Warn,
				format!("{} holds blockers or notes under it in {}: edit them there", blocker.shorthand(home), blocked.shorthand(home)),
				None,
			),
		}
	};
	let diff = |(seen, new): (Vec<String>, Vec<String>)| -> Vec<(IssueLink, bool)> {
		let parse = |s: &String| IssueLink::parse(s).expect("offered as an issue's link");
		new.iter()
			.filter(|v| !seen.contains(v))
			.map(|v| (parse(v), true))
			.chain(seen.iter().filter(|v| !new.contains(v)).map(|v| (parse(v), false)))
			.collect()
	};
	let relate = {
		let (link, held) = (link.clone(), card.related.clone());
		move |new: Vec<IssueLink>| {
			ctx.edit(
				link.clone(),
				vec![FieldEdit {
					field: EditedField::Related,
					seen: list(&strs(&held)),
					new: list(&strs(&new)),
				}],
			)
		}
	};
	rsx! {
		Section {
			head: rsx! {
				Chooser {
					label: "blocked by",
					title: "Mark as blocked by",
					hotkey: "b b",
					choices: choices(&card.blocked_by),
					picked: strs(&card.blocked_by),
					onpick: {
						let link = link.clone();
						move |picked| {
							// one edit of its body for all of them, made against the body it showed
							let mut held = Card::clone(&ctx.card(&link).expect("its panel is open on it"));
							let seen = held.body.clone().expect("its panel draws once its body is here");
							for (blocker, on) in diff(picked) {
								if let Some(next) = held.link_blocker(&blocker, on) {
									held.body = Some(next.new);
								}
							}
							let new = held.body.expect("its body, edited or not");
							if new != seen {
								ctx.edit(link.clone(), vec![FieldEdit { field: EditedField::Body, seen, new }]);
							}
						}
					},
				}
			},
			if card.blocked_by.is_empty() { None_ { "none" } }
			for b in card.blocked_by.clone() {
				Related { key: "{b}", home, link: b.clone(), blocks: true, unlink: Some(Callback::new({ let link = link.clone(); move |()| link_one(link.clone(), b.clone(), false) })) }
			}
		}
		Section {
			head: rsx! {
				Chooser {
					label: "blocking",
					title: "Mark as blocking",
					hotkey: "b x",
					choices: choices(&blocking),
					picked: strs(&blocking),
					onpick: {
						let link = link.clone();
						move |picked| {
							for (blocked, on) in diff(picked) {
								link_one(blocked, link.clone(), on);
							}
						}
					},
				}
			},
			if blocking.is_empty() { None_ { "none" } }
			for b in blocking.clone() {
				Related { key: "{b}", home, link: b.clone(), blocks: true, unlink: Some(Callback::new({ let link = link.clone(); move |()| link_one(b.clone(), link.clone(), false) })) }
			}
		}
		Section {
			head: rsx! {
				Chooser {
					label: "related",
					title: "Add relates to",
					hotkey: "b r",
					choices: choices(&card.related),
					picked: strs(&card.related),
					onpick: {
						let relate = relate.clone();
						move |(_, new): (Vec<String>, Vec<String>)| relate(new.iter().map(|v| IssueLink::parse(v).expect("offered as an issue's link")).collect())
					},
				}
			},
			if card.related.is_empty() { None_ { "none" } }
			for r in card.related.clone() {
				Related {
					key: "{r}",
					home,
					link: r.clone(),
					blocks: false,
					unlink: Some(Callback::new({
						let (relate, rest) = (relate.clone(), card.related.iter().filter(|l| **l != r).cloned().collect::<Vec<_>>());
						move |()| relate(rest.clone())
					})),
				}
			}
		}
	}
}

/// An issue it relates to, opened on a click; `unlink` takes the relation off.
#[component]
fn Related(home: tedi_core::RepoInfo, link: IssueLink, blocks: bool, unlink: Option<Callback<()>>) -> Element {
	let ctx = use_context::<Ctx>();
	let card = ctx.card(&link);
	let open = card.as_ref().is_none_or(|c| c.open());
	rsx! {
		div { class: "group/rel flex w-full min-w-0 items-center gap-1",
			Go {
				to: ctx.at.read().with_issue(&link),
				class: match (open, blocks) {
					(true, true) => "flex min-w-0 flex-1 items-center gap-1 text-left text-body text-accent-error hover:underline",
					(true, false) => "flex min-w-0 flex-1 items-center gap-1 text-left text-body text-ink hover:underline",
					(false, _) => "flex min-w-0 flex-1 items-center gap-1 text-left text-body text-ink-soft line-through hover:underline",
				},
				Icon { glyph: match (open, blocks) { (true, true) => Glyph::Blocker, (true, false) => Glyph::Issue, (false, _) => Glyph::Check }, class: "size-3 shrink-0" }
				span { class: "truncate whitespace-nowrap",
					"{link.shorthand(home)}"
					if let Some(c) = &card { " {c.title}" }
				}
			}
			if let Some(unlink) = unlink {
				button {
					r#type: "button",
					class: "shrink-0 text-ink-faint opacity-0 group-hover/rel:opacity-100 hover:text-ink focus:opacity-100",
					title: "Remove the relation",
					aria_label: "Remove the relation",
					onclick: move |_| unlink.call(()),
					Icon { glyph: Glyph::X, class: "size-3" }
				}
			}
		}
	}
}

/// What sits in a section holding nothing.
#[component]
fn None_(children: Element) -> Element {
	rsx! { span { class: "text-body text-ink-faint", {children} } }
}

#[component]
fn Person(login: String) -> Element {
	rsx! { span { class: "flex items-center gap-1.5 text-body text-ink", Avatar { login: login.clone() } "{login}" } }
}

/// One property: `head · value` on a line when narrow, stacked beside the conversation. A head that is a menu opens on
/// a click anywhere on it, as GitHub's.
#[component]
fn Section(head: Element, children: Element) -> Element {
	rsx! {
		div { class: "grid min-h-[30px] grid-cols-[88px_1fr] items-center gap-x-2 border-b border-border-subtle py-1 @2xl:grid-cols-1 @2xl:gap-y-1 @2xl:py-2",
			div { class: "flex min-w-0 text-body-s text-ink-soft @2xl:font-medium", {head} }
			div { class: "flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1", {children} }
		}
	}
}

/// What precedes a choice's text.
#[derive(Clone, PartialEq)]
enum Mark {
	Dot(Option<Color>),
	Face,
	Glyph(Glyph),
}

#[derive(Clone, PartialEq)]
struct Choice {
	value: String,
	text: String,
	meta: String,
	/// A heading in the menu.
	group: Option<String>,
	/// At most one choice under its heading is picked.
	alone: bool,
	mark: Mark,
}

/// A section's head, `label`, opening a searched menu of `choices`, picked and unpicked while it is open and sent once,
/// when it closes: what was picked as it opened, and what is now. `hotkey`: what the panel's keys open it by.
#[component]
fn Chooser(label: String, title: String, choices: Vec<Choice>, picked: Vec<String>, onpick: EventHandler<(Vec<String>, Vec<String>)>, hotkey: Option<&'static str>) -> Element {
	let mut open = use_signal(|| false);
	let mut seen = use_signal(Vec::<String>::new);
	let mut draft = use_signal(Vec::<String>::new);
	let mut needle = use_signal(String::new);
	let mut turn = move |on: bool| {
		if on {
			seen.set(picked.clone());
			draft.set(picked.clone());
			needle.set(String::new());
		} else if list(&seen.peek()) != list(&draft.peek()) {
			onpick.call((seen.peek().clone(), draft.peek().clone()));
		}
		open.set(on);
	};
	let toggle = {
		let choices = choices.clone();
		move |choice: &Choice| {
			let rivals: Vec<String> = choices.iter().filter(|c| choice.alone && c.group == choice.group).map(|c| c.value.clone()).collect();
			draft.with_mut(|d| match d.iter().position(|v| *v == choice.value) {
				Some(at) => _ = d.remove(at),
				None => {
					d.retain(|v| !rivals.contains(v));
					d.push(choice.value.clone());
				}
			});
		}
	};
	let hits: Vec<Choice> = match open() {
		true => {
			let needle = needle.read().to_lowercase();
			choices
				.into_iter()
				.filter(|c| c.text.to_lowercase().contains(&needle) || c.meta.to_lowercase().contains(&needle))
				.take(50)
				.collect()
		}
		false => Vec::new(),
	};
	let first = hits.first().cloned();
	let close = turn.clone();
	rsx! {
		span { class: "contents", "data-hotkey": hotkey,
		Popover { open: open(), on_open_change: move |v| turn(v),
			PopoverTrigger { class: "group/head flex min-h-6 w-full min-w-0 items-center justify-between gap-1 text-left hover:text-accent-info-ink", aria_label: title.clone(),
				span { class: "truncate", "{label}" }
				Icon { glyph: Glyph::Gear, class: "size-3.5 shrink-0 text-ink-faint group-hover/head:text-accent-info-ink" }
			}
			PopoverContent { align: "end", class: "flex w-[260px] flex-col gap-0.5 rounded-[var(--radius)] border border-border bg-popover p-1 text-ink",
				div { class: "flex h-7 shrink-0 items-center gap-1.5 rounded-[var(--control-radius)] border border-border-subtle px-2",
					Icon { glyph: Glyph::Search, class: "size-3.5 text-ink-faint" }
					input {
						class: "min-w-0 flex-1 bg-transparent text-body text-ink outline-none placeholder:text-ink-faint",
						placeholder: "{title}…",
						autofocus: true,
						onmounted: move |e| async move {
							_ = e.data().set_focus(true).await; // a menu closed again already has nothing to focus
						},
						value: needle(),
						oninput: move |e| needle.set(e.value()),
						onkeydown: {
							let (mut toggle, mut close) = (toggle.clone(), close.clone());
							move |e: KeyboardEvent| {
								if e.key() == Key::Enter
									&& let Some(first) = &first
								{
									toggle(first);
									if first.alone {
										close(false); // a field taking one value is done once it has it
									}
								}
							}
						},
					}
				}
				div { class: "flex max-h-72 flex-col gap-0.5 overflow-y-auto",
					if hits.is_empty() {
						span { class: "px-2 py-1 text-caption text-ink-soft", "Nothing to pick" }
					}
					for (i , choice) in hits.iter().enumerate() {
						if let Some(group) = choice.group.as_ref().filter(|_| i == 0 || hits[i - 1].group != choice.group) {
							span { class: "shrink-0 px-2 pt-1.5 pb-0.5 text-overline text-ink-faint", "{group}" }
						}
						button {
							r#type: "button",
							class: "flex h-7 shrink-0 items-center gap-2 rounded-[var(--control-radius)] px-2 text-left hover:bg-hover",
							"aria-pressed": draft.read().contains(&choice.value),
							onclick: {
								let (mut toggle, choice) = (toggle.clone(), choice.clone());
								move |_| toggle(&choice)
							},
							span { class: "flex w-3.5 shrink-0 justify-center", if draft.read().contains(&choice.value) { Icon { glyph: Glyph::Check, class: "size-3.5 text-primary-ink" } } }
							match &choice.mark {
								Mark::Dot(Some(Color([r, g, b]))) => rsx! { span { class: "size-3 shrink-0 rounded-full", style: "background: rgb({r} {g} {b})" } },
								Mark::Dot(None) => rsx! { span { class: "size-3 shrink-0 rounded-full border border-border-strong" } },
								Mark::Face => rsx! { Avatar { login: choice.text.clone() } },
								Mark::Glyph(glyph) => rsx! { Icon { glyph: *glyph, class: "size-3.5 shrink-0 text-ink-soft" } },
							}
							span { class: "flex-1 truncate text-body text-ink", "{choice.text}" }
							if !choice.meta.is_empty() { span { class: "shrink-0 text-mono-s text-ink-soft", "{choice.meta}" } }
						}
					}
				}
			}
		}
		}
	}
}

/// A section per prefix the repo's labels take (`t:`, `i:`, …), then one for those with none, while there are such.
/// Each opens every label, its own first, in their GitHub colours; a prefix GitHub's scheme takes one value of takes one.
#[component]
fn Labels(colors: BTreeMap<String, Color>, held: Vec<String>, onpick: Option<EventHandler<(Vec<String>, Vec<String>)>>) -> Element {
	let names: BTreeSet<&String> = colors.keys().chain(&held).collect();
	let prefix = |name: &str| name.split_once(':').map(|(p, _)| p.to_string());
	let mut prefixes: Vec<Option<String>> = names.iter().map(|n| prefix(n)).collect::<BTreeSet<_>>().into_iter().collect();
	let unprefixed = usize::from(prefixes.first() == Some(&None));
	prefixes.rotate_left(unprefixed); // those with none last
	let heading = |p: &Option<String>| p.clone().unwrap_or_else(|| "other".to_string());
	let alone = |p: &Option<String>| {
		if p.as_deref() == Some("c") {
			return true; // picked as one, though an edit holding two isn't refused
		}
		let two: Vec<&String> = names.iter().copied().filter(|n| prefix(n) == *p).take(2).collect();
		two.len() == 2 && check(&two).is_err()
	};
	let mut all: Vec<Choice> = names
		.iter()
		.map(|name| {
			let p = prefix(name);
			Choice {
				value: (*name).clone(),
				text: (*name).clone(),
				meta: String::new(),
				group: Some(heading(&p)),
				alone: alone(&p),
				mark: Mark::Dot(colors.get(*name).copied()),
			}
		})
		.collect();
	all.sort_by_key(|c| {
		let at = prefixes.iter().position(|p| heading(p) == *c.group.as_ref().expect("every label is under its prefix"));
		(at, c.value.split_once(':').and_then(|(_, v)| v.parse::<u32>().ok()), c.text.to_lowercase())
	});
	rsx! {
		for (i , p) in prefixes.iter().enumerate() {
			{
				let label = heading(p);
				let mut choices = all.clone();
				choices.sort_by_key(|c| c.group.as_ref() != Some(&label)); // stable: its own first
				let under: Vec<(String, &str)> = held.iter().filter(|l| prefix(l) == *p).map(|l| (l.clone(), l.split_once(':').map_or(l.as_str(), |(_, v)| v))).collect();
				let head = match onpick {
					Some(onpick) => rsx! { Chooser { label: label.clone(), title: "Label", hotkey: (i == 0).then_some("l"), choices, picked: held.clone(), onpick } },
					None => rsx! { "{label}" },
				};
				rsx! {
					Section { key: "{label}", head,
						if under.is_empty() { None_ { "none" } }
						for (l , bare) in under {
							Chip { key: "{l}", tone: Tone::Neutral, color: colors.get(&l).copied(), "{bare}" }
						}
					}
				}
			}
		}
	}
}

/// What owns it, as the chain has it: a parent issue, and the milestones hosting it, of any repo; `picked` holds both,
/// as their links. The menu offers its repo's open issues it isn't above, and the milestones in the workspace's scope,
/// one a repo. `link`: none for an issue not made yet.
#[component]
fn Parents(link: Option<IssueLink>, repo: RepoInfo, picked: Vec<String>, onpick: EventHandler<(Vec<String>, Vec<String>)>) -> Element {
	let ctx = use_context::<Ctx>();
	let board = ctx.board.read();
	let within = ctx.within().unwrap_or_default(); // nothing of its scope is on the board: the panel shows without one
	let hosts = |t: &Target| picked.iter().any(|v| v == t.link.as_str());
	let mut offered: Vec<&Target> = board
		.targets
		.iter()
		.filter(|t| !matches!(t.sprint(), Some(Sprint::Planning(_))) && (within.offers(&t.link) || hosts(t))) // what is planned is its own file's to say
		.collect();
	offered.sort_by_key(|t| (t.link.repo_info() != repo, t.link.repo_info().to_string(), t.due_on.is_none(), t.due_on, t.title.to_lowercase()));
	let hosting: Vec<&Target> = offered.iter().copied().filter(|t| hosts(t)).collect();
	let parent = picked
		.iter()
		.find(|v| !board.targets.iter().any(|t| t.link.as_str() == v.as_str()))
		.map(|v| IssueLink::parse(v).expect("a parent that is no milestone is an issue"));
	let under = |c: &Card| {
		let Some(link) = &link else { return false };
		let mut up = c.parent.clone();
		for _ in 0..board.cards.len() {
			// GitHub can hold a loop: a walk stops once it has passed every card
			match up {
				Some(p) if p == *link => return true,
				Some(p) => up = board.cards.iter().find(|x| x.link == p).and_then(|x| x.parent.clone()),
				None => return false,
			}
		}
		false
	};
	let mut issues: Vec<&Arc<Card>> = board
		.cards
		.iter()
		.filter(|c| c.link.project() == repo && Some(&c.link) != link.as_ref() && c.pr.is_none() && (c.open() || parent.as_ref() == Some(&c.link)) && !under(c)) // an issue's tree is of its repo
		.collect();
	issues.sort_by_key(|c| (parent.as_ref() != Some(&c.link), c.rank.clone()));
	let due = |at: jiff::Timestamp| at.strftime("%b %-d").to_string();
	let choices: Vec<Choice> = issues
		.into_iter()
		.map(|c| Choice {
			value: c.link.to_string(),
			text: c.title.clone(),
			meta: c.link.shorthand(repo),
			group: Some("issue".to_string()),
			alone: true,
			mark: Mark::Glyph(Glyph::Issue),
		})
		.chain(offered.iter().map(|t| Choice {
			value: t.link.as_str().to_string(),
			text: t.title.clone(),
			meta: t.due_on.map(due).unwrap_or_default(), // no deadline set
			group: Some(t.link.repo_info().to_string()),
			alone: true,
			mark: Mark::Glyph(Glyph::Sprint),
		}))
		.collect();
	let drop = |v: String| {
		let picked = picked.clone();
		move || onpick.call((picked.clone(), picked.iter().filter(|p| **p != v).cloned().collect()))
	};
	rsx! {
		Section {
			head: rsx! { Chooser { label: "parents", title: "Add parent", hotkey: "m", choices, picked: picked.clone(), onpick } },
			if parent.is_none() && hosting.is_empty() { None_ { "none" } }
			if let Some(parent) = parent {
				Related { home: repo, link: parent.clone(), blocks: false, unlink: Some(Callback::new({ let drop = drop(parent.to_string()); move |()| drop() })) }
			}
			for t in hosting {
				{
					let known: Vec<&Arc<Card>> = board.cards.iter().filter(|c| t.hosts(&c.link)).collect();
					let closed = known.iter().filter(|c| !c.open()).count();
					let share = (closed * 100).checked_div(known.len()).unwrap_or(0); // a milestone of nothing on the board, as one an issue not made yet is put in
					let url = t.link.as_str().to_string();
					rsx! {
						div { key: "{url}", class: "group/ms flex w-full min-w-0 flex-col gap-1 py-0.5",
							div { class: "flex min-w-0 items-center gap-1.5",
								Icon { glyph: Glyph::Sprint, class: "size-3.5 shrink-0 text-ink-soft" }
								a { class: "truncate text-body text-ink hover:underline", href: "{url}", target: "_blank", "{t.title}" }
								if t.link.repo_info() != repo { span { class: "shrink-0 truncate text-mono-s text-ink-faint", "{t.link.repo_info().repo()}" } }
								div { class: "flex-1" }
								button {
									r#type: "button",
									class: "shrink-0 text-ink-faint hover:text-ink",
									title: "take it out of {t.title}",
									aria_label: "take it out of {t.title}",
									onclick: { let drop = drop(url.clone()); move |_| drop() },
									Icon { glyph: Glyph::X, class: "size-3" }
								}
							}
							div { class: "flex items-center gap-2",
								div { class: "h-1 flex-1 overflow-hidden rounded-full bg-secondary", div { class: "h-full bg-positive-ink", style: "width: {share}%" } }
								span { class: "shrink-0 text-caption text-ink-soft",
									"{closed}/{known.len()}"
									if let Some(at) = t.due_on { " · due {due(at)}" }
								}
							}
						}
					}
				}
			}
		}
	}
}

/// An edit of what owns `link`: its milestones set against those it showed, its parent issue as a field.
fn reparent(ctx: Ctx, link: &IssueLink, (seen, new): (Vec<String>, Vec<String>)) {
	let milestones: BTreeSet<String> = ctx.board.peek().targets.iter().map(|t| t.link.as_str().to_string()).collect();
	let (seen_in, seen_under): (Vec<String>, Vec<String>) = seen.into_iter().partition(|v| milestones.contains(v));
	let (new_in, new_under): (Vec<String>, Vec<String>) = new.into_iter().partition(|v| milestones.contains(v));
	if list(&seen_in) != list(&new_in) {
		ctx.set_milestones(link.clone(), seen_in, new_in);
	}
	if seen_under != new_under {
		ctx.edit(
			link.clone(),
			vec![FieldEdit {
				field: EditedField::Parent,
				seen: list(&seen_under),
				new: list(&new_under),
			}],
		);
	}
}

/// Its body, its sub-issues, what was said on it, and a comment to add.
#[component]
fn Conversation(card: Arc<Card>) -> Element {
	let ctx = use_context::<Ctx>();
	let link = card.link.clone();
	let thread = use_resource({
		let link = link.clone();
		move || {
			let link = link.clone();
			_ = ctx.board.read(); // reread on every change announced
			async move { api::thread(link).await }
		}
	});
	let children: Vec<Arc<Card>> = ctx.board.read().cards.iter().filter(|c| c.parent.as_ref() == Some(&link)).cloned().collect();
	let held = card.body.clone().expect("its panel draws once its body is here");
	let body = tedi_core::split_blockers(&held).0.trim_end().to_string(); // the blockers show as their own field
	let tick = {
		let (link, held) = (link.clone(), held.clone());
		move |at: usize| {
			let mut new = held.clone();
			let box_ = &held[at..at + 3];
			new.replace_range(at..at + 3, if box_ == "[ ]" { "[x]" } else { "[ ]" });
			ctx.edit(
				link.clone(),
				vec![FieldEdit {
					field: EditedField::Body,
					seen: held.clone(),
					new,
				}],
			);
		}
	};
	let read = thread.read();
	rsx! {
		Editable { link: link.clone(), author: card.author.clone(), opened: card.created, current: held,
			if body.is_empty() { None_ { "No description" } } else { Markdown { text: body.clone(), ontick: tick } }
		}
		if !children.is_empty() {
			div { class: "flex flex-col gap-1.5",
				span { class: "text-overline text-ink-soft", "Sub-issues" }
				for child in children {
					CardView { key: "{child.link}", card: child.clone(), shown: ctx.workflows().into_keys().map(Shown::State).chain([Shown::Assignees]).collect::<Vec<_>>() }
				}
			}
		}
		match &*read {
			None => rsx! { Spinner {} },
			Some(Err(e)) => rsx! { span { class: "text-caption text-accent-error", "{e}" } },
			Some(Ok(thread)) => rsx! {
				for (i , said) in thread.comments.iter().enumerate() {
					Comment { key: "{said.id:?} {i}", link: link.clone(), said: said.clone() }
				}
			},
		}
		Composer { card: card.clone() }
	}
}

/// A comment; its author edits and deletes it.
#[component]
fn Comment(link: IssueLink, said: Said) -> Element {
	let ctx = use_context::<Ctx>();
	let mut draft = use_signal(|| None::<(String, String)>);
	let own = said.id.filter(|_| said.by.is_some() && said.by == ctx.me());
	rsx! {
		div { class: "rounded-[var(--radius)] border border-border-subtle",
			div { class: "flex h-8 items-center gap-1.5 border-b border-border-subtle bg-secondary/40 px-3",
				if let Some(by) = said.by.clone() { Person { login: by } }
				if let Some(at) = said.at { span { class: "text-body-s text-ink-soft", title: "{at}", "commented {ago(at)}" } }
				div { class: "flex-1" }
				Menu { glyph: Glyph::More, title: "Comment actions",
					if let Some(id) = said.id {
						MenuItem { selected: false, label: "Copy link", glyph: Glyph::Link, onclick: { let url = format!("{link}#issuecomment-{id}"); move |_| copy(ctx, url.clone()) } }
					}
					MenuItem { selected: false, label: "Quote reply", glyph: Glyph::Quote, onclick: { let body = said.body.clone(); move |e: MouseEvent| quote_from(&e, &body) } }
					if let Some(id) = own {
						MenuItem { selected: false, label: "Edit", glyph: Glyph::Pencil, onclick: { let body = said.body.clone(); move |_| draft.set(Some((body.clone(), body.clone()))) } }
						MenuItem { selected: false, label: "Delete", glyph: Glyph::X, onclick: {
							let (link, seen) = (link.clone(), said.body.clone());
							move |_| {
								let (link, seen) = (link.clone(), seen.clone());
								ctx.say(format!("delete:{id}"), super::toast::Tone::Warn, "Delete the comment?", Some(("Delete", Callback::new(move |()| {
									let (link, seen) = (link.clone(), seen.clone());
									spawn(async move { _ = ctx.comment(link, CommentEdit::Delete { id, seen }).await });
								}))));
							}
						} }
					}
				}
			}
			div { class: "flex flex-col gap-1.5 px-3 py-2",
				match (draft(), own) {
					(Some((seen, text)), Some(id)) => {
						let save = {
							let link = link.clone();
							move || {
								let (seen, new) = draft.peek().clone().expect("saved from the draft");
								let link = link.clone();
								spawn(async move {
									if seen == new || ctx.comment(link, CommentEdit::Change { id, seen, new }).await {
										draft.set(None);
									}
								});
							}
						};
						rsx! {
							Draft { text, oninput: move |v| draft.set(Some((seen.clone(), v))), onsave: { let save = save.clone(); move |()| save() }, ondrop: move |()| draft.set(None) }
							div { class: "flex items-center gap-1", onmousedown: keep_focus,
								Btn { style: Style::Primary, onclick: move |_| save(), "Save" }
								Btn { style: Style::Ghost, onclick: move |_| draft.set(None), "Cancel" }
							}
						}
					}
					_ => rsx! { Markdown { text: said.body.clone() } },
				}
			}
		}
	}
}

#[component]
fn Composer(card: Arc<Card>) -> Element {
	let ctx = use_context::<Ctx>();
	let mut text = use_signal(String::new);
	let mut sending = use_signal(|| false);
	let blank = text.read().trim().is_empty();
	let send = {
		let link = card.link.clone();
		move || {
			if sending() || text.peek().trim().is_empty() {
				return;
			}
			let link = link.clone();
			spawn(async move {
				sending.set(true);
				let body = text.peek().clone();
				if ctx.comment(link, CommentEdit::Add { body }).await {
					text.set(String::new());
				}
				sending.set(false);
			});
		}
	};
	rsx! {
		div { class: "flex flex-col gap-1.5", "data-composer": "",
			span { class: "text-body font-semibold text-ink", "Add a comment" }
			Draft { text: text(), placeholder: "Use Markdown to format your comment", oninput: move |v| text.set(v), onsave: { let send = send.clone(); move |()| send() } }
			div { class: "flex items-center justify-end gap-1.5",
				span { class: "flex-1 text-caption text-ink-faint", "Markdown · Ctrl+Enter posts · r quotes a selection" }
				Closing { card: card.clone(), said: (!blank).then_some(text) }
				Btn { style: Style::Primary, disabled: blank || sending(), onclick: move |_| send(), "Comment" }
			}
		}
	}
}

/// `#n`, copying its link.
#[component]
pub(super) fn Number(link: IssueLink) -> Element {
	let ctx = use_context::<Ctx>();
	rsx! {
		button {
			r#type: "button",
			class: "shrink-0 cursor-pointer text-mono-s text-ink-faint hover:underline",
			title: "Copy its link",
			onclick: {
				let link = link.clone();
				move |e: MouseEvent| {
					e.stop_propagation();
					copy(ctx, link.to_string());
				}
			},
			"#{link.number()}"
		}
	}
}

fn copy(ctx: Ctx, text: String) {
	ev_lib::uikit_dioxus::write_clipboard(&text.clone(), move |copied| match copied {
		true => ctx.say("copy", super::toast::Tone::Success, format!("Copied {text}"), None),
		false => ctx.say("copy", super::toast::Tone::Error, "the browser refused the clipboard", None),
	});
}

/// The title, edited in place against what it showed; a click copies its link.
#[component]
fn Title(link: IssueLink, current: String) -> Element {
	let ctx = use_context::<Ctx>();
	let mut draft = use_signal(|| None::<(String, String)>);
	let mut clicks = use_signal(|| 0u32); // the last click's, to know a double-click took it
	match draft() {
		None => rsx! {
			h2 {
				class: "cursor-pointer rounded-[var(--control-radius)] text-h2 text-ink",
				title: "Click to copy its link, double-click to edit",
				onclick: {
					let link = link.clone();
					move |_| {
						let n = *clicks.peek() + 1;
						clicks.set(n);
						let link = link.clone();
						spawn(async move {
							gloo_timers::future::sleep(std::time::Duration::from_millis(300)).await;
							if *clicks.peek() == n {
								copy(ctx, link.to_string());
							}
						});
					}
				},
				ondoubleclick: {
					let current = current.clone();
					move |_| {
						clicks += 1;
						draft.set(Some((current.clone(), current.clone())));
					}
				},
				"{current}"
			}
		},
		Some((seen, text)) => rsx! {
			input {
				class: "rounded-[var(--control-radius)] border border-ring bg-transparent px-1 text-h2 text-ink outline-none",
				value: text,
				onmounted: move |e| async move {
					_ = e.set_focus(true).await; // focus is a nicety: a field gone before it lands needs none
				},
				oninput: { let seen = seen.clone(); move |e: FormEvent| draft.set(Some((seen.clone(), e.value()))) },
				onblur: move |_| draft.set(None),
				onkeydown: move |e: KeyboardEvent| match e.key() {
					Key::Enter => {
						let (seen, new) = draft.take().expect("editing");
						if seen != new {
							ctx.edit(link.clone(), vec![FieldEdit { field: EditedField::Title, seen, new }]);
						}
					}
					Key::Escape => {
						mine(&e);
						draft.set(None);
					}
					_ => {}
				},
			}
		},
	}
}

/// One select per workflow the card sits in: `kanban / triage ▾`.
#[component]
fn StatePicker(card: Arc<Card>) -> Element {
	let ctx = use_context::<Ctx>();
	rsx! {
		for (name , workflow , at) in ctx.workflows().into_iter().filter_map(|(n, w)| Some((n.clone(), w, card.states.get(&n)?.clone()))) {
			Picker { key: "{name}", glyph: if name == "pull_requests" { Glyph::Pr } else { Glyph::Board }, label: format!("{name} / {at}"),
				for leaf in workflow.leaves() {
					MenuItem {
						key: "{leaf}",
						selected: at == leaf,
						label: leaf.to_string(),
						onclick: {
							let (card, name, leaf, at) = (card.clone(), name.clone(), leaf.clone(), at.clone());
							move |_| {
								if at != leaf {
									ctx.move_card(card.clone(), name.clone(), leaf.clone());
								}
							}
						},
					}
				}
			}
		}
	}
}

/// The body, as its author wrote it; edited in place against what it showed.
#[component]
fn Editable(link: IssueLink, author: Option<String>, opened: Option<jiff::Timestamp>, current: String, children: Element) -> Element {
	let ctx = use_context::<Ctx>();
	let shown = tedi_core::split_blockers(&current).0.trim_end().to_string();
	let url = link.to_string();
	let mut draft = use_signal(|| None::<(String, String)>);
	let start = move |_| draft.set(Some((current.clone(), current.clone())));
	let save = move || {
		let (seen, new) = draft.take().expect("saved from the draft");
		if seen != new {
			ctx.edit(
				link.clone(),
				vec![FieldEdit {
					field: EditedField::Body,
					seen,
					new,
				}],
			);
		}
	};
	rsx! {
		div { class: "rounded-[var(--radius)] border border-border-subtle",
			div { class: "flex h-8 items-center gap-1.5 border-b border-border-subtle bg-secondary/40 px-3",
				if let Some(author) = author { Person { login: author } }
				if let Some(at) = opened { span { class: "text-body-s text-ink-soft", title: "{at}", "opened {ago(at)}" } }
				div { class: "flex-1" }
				if draft.read().is_none() {
					Btn { style: Style::Ghost, glyph: Glyph::Pencil, title: "or double-click it", onclick: start.clone(), "Edit" }
				}
				Menu { glyph: Glyph::More, title: "Issue actions",
					MenuItem { selected: false, label: "Copy link", glyph: Glyph::Link, onclick: move |_| copy(ctx, url.clone()) }
					MenuItem { selected: false, label: "Quote reply", glyph: Glyph::Quote, onclick: move |e: MouseEvent| quote_from(&e, &shown) }
				}
			}
			div { class: "flex flex-col gap-1.5 px-3 py-2",
				match draft() {
					None => rsx! { div { class: "cursor-text", title: "Double-click to edit", ondoubleclick: start, {children} } },
					Some((seen, text)) => rsx! {
						Draft { text, oninput: move |v| draft.set(Some((seen.clone(), v))), onsave: { let mut save = save.clone(); move |()| save() }, ondrop: move |()| draft.set(None) }
						div { class: "flex items-center gap-1", onmousedown: keep_focus,
							Btn { style: Style::Primary, onclick: { let mut save = save.clone(); move |_| save() }, "Save" }
							Btn { style: Style::Ghost, onclick: move |_| draft.set(None), "Cancel" }
							span { class: "px-1 text-caption text-ink-faint", "Ctrl+Enter keeps · Esc drops" }
						}
					},
				}
			}
		}
	}
}

/// GitHub markdown, read. Raw HTML in it shows as text: a body is anyone's writing, never markup to run.
/// `ontick`: a task's box is clicked, at this byte of `text`.
#[component]
pub(super) fn Markdown(text: String, ontick: Option<EventHandler<usize>>) -> Element {
	use pulldown_cmark::{Event, Options, Parser, html};
	let events = Parser::new_ext(&text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS)
		.into_offset_iter()
		.map(|(e, at)| match e {
			Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
			Event::TaskListMarker(done) if ontick.is_some() => {
				let checked = if done { " checked" } else { "" };
				Event::InlineHtml(format!("<input type=\"checkbox\" data-at=\"{}\"{checked}>", at.start).into())
			}
			e => e,
		});
	let mut out = String::new();
	html::push_html(&mut out, events);
	let onclick = move |e: MouseEvent| {
		use dioxus::web::WebEventExt as _;
		use wasm_bindgen::JsCast as _;
		let Some(box_) = e.as_web_event().target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else {
			return;
		};
		if let (Some(ontick), Some(at)) = (ontick, box_.get_attribute("data-at")) {
			e.prevent_default(); // it shows ticked once the edit landed
			ontick.call(at.parse().expect("written above as an offset"));
		}
	};
	rsx! { div { class: "md text-body text-ink-mid", dangerous_inner_html: out, onclick } }
}

/// An edit that came back clashing: each field as it is now ("theirs"), as you set it ("yours"), and
/// what you saw. Nothing was written, so answering it is just another edit, made against theirs.
#[component]
fn Clashes(link: IssueLink, conflict: Conflict) -> Element {
	let ctx = use_context::<Ctx>();
	let mut merging = use_signal(|| None::<Vec<String>>);
	if !conflict.files.is_empty() {
		return rsx! { Recorded { link: link.clone() } }; // a pull clashed with the store: resolved through its file
	}
	let forget = {
		let link = link.clone();
		move |_| {
			let mut conflicts = ctx.conflicts;
			conflicts.write().remove(&link);
		}
	};
	let resend = {
		let (link, clashes) = (link.clone(), conflict.clashes.clone());
		move |values: Vec<String>| {
			let edits = clashes
				.iter()
				.zip(values)
				.map(|(c, new)| FieldEdit {
					field: c.field,
					seen: c.remote.clone(),
					new,
				})
				.collect();
			ctx.edit(link.clone(), edits);
		}
	};
	let yours: Vec<String> = conflict.clashes.iter().map(|c| c.local.clone()).collect();
	rsx! {
		div { class: "flex flex-col gap-2 rounded-[var(--radius)] border border-chip-warn-border bg-accent-warn/14 px-3 py-2",
			for (i , c) in conflict.clashes.iter().enumerate() {
				div { key: "{c.field}", class: "flex flex-col gap-1.5",
					span { class: "flex items-center gap-1.5 text-body-s font-medium text-accent-warn",
						Icon { glyph: Glyph::Alert, class: "size-3.5" }
						"{c.field} changed on GitHub while you edited"
					}
					div { class: "flex items-start gap-2",
						span { class: "w-[120px] shrink-0 text-caption text-ink-soft", "yours" }
						match merging() {
							Some(values) => rsx! {
								textarea { class: "min-h-16 flex-1 rounded-[var(--control-radius)] border border-ring bg-transparent p-1.5 text-body text-ink outline-none", value: values[i].clone(), oninput: move |e: FormEvent| merging.with_mut(|m| m.as_mut().expect("while merging")[i] = e.value()) }
							},
							None => rsx! { span { class: "text-body whitespace-pre-wrap text-ink", "{c.local}" } },
						}
					}
					div { class: "flex items-start gap-2",
						span { class: "w-[120px] shrink-0 text-caption text-ink-soft", "GitHub" }
						span { class: "text-body whitespace-pre-wrap text-ink", "{c.remote}" }
					}
					if let Some(was) = &c.consensus {
						div { class: "flex items-start gap-2",
							span { class: "w-[120px] shrink-0 text-caption text-ink-soft", "you saw" }
							span { class: "text-body whitespace-pre-wrap text-ink-soft", "{was}" }
						}
					}
				}
			}
			div { class: "flex flex-wrap items-center gap-1.5",
				match merging() {
					Some(values) => rsx! {
						Btn { style: Style::Primary, onclick: { let resend = resend.clone(); move |_| resend(values.clone()) }, "Save merged" }
						Btn { style: Style::Ghost, onclick: move |_| merging.set(None), "Back" }
					},
					None => rsx! {
						Btn { style: Style::Primary, onclick: { let resend = resend.clone(); let yours = yours.clone(); move |_| resend(yours.clone()) }, "Keep mine" }
						Btn { style: Style::Outline, onclick: forget, "Take GitHub" }
						Btn { style: Style::Ghost, onclick: { let yours = yours.clone(); move |_| merging.set(Some(yours.clone())) }, "Merge…" }
					},
				}
			}
		}
	}
}

/// A clash a pull recorded: the node as the store and GitHub hold it, between markers, in its file.
/// Writing a marker-free version there lands it for everyone.
#[component]
fn Recorded(link: IssueLink) -> Element {
	let ctx = use_context::<Ctx>();
	let mut file = use_resource({
		let link = link.clone();
		move || api::pending_conflict(link.clone())
	});
	let mut editing = use_signal(|| None::<String>);
	let resolve = {
		let link = link.clone();
		move |resolution: String| {
			let link = link.clone();
			spawn(async move {
				match api::resolve(link.clone(), resolution).await {
					Ok(None) => {
						editing.set(None);
						let mut conflicts = ctx.conflicts;
						conflicts.write().remove(&link);
						ctx.say(format!("clash:{link}"), super::toast::Tone::Success, "Resolved", None);
					}
					Ok(Some(_)) => ctx.say(format!("clash:{link}"), super::toast::Tone::Warn, "Markers remain: it is still pending", None),
					Err(e) => ctx.say(format!("clash:{link}"), super::toast::Tone::Error, e.to_string(), None),
				}
				file.restart();
			});
		}
	};
	let Some(loaded) = file() else {
		return rsx! { Spinner {} };
	};
	let content = match loaded {
		Ok(Some(content)) => content,
		Ok(None) => return rsx! {},
		Err(e) => return rsx! { span { class: "text-caption text-accent-error", "{e}" } },
	};
	let sides = sides(&content);
	rsx! {
		div { class: "flex flex-col gap-2 rounded-[var(--radius)] border border-chip-warn-border bg-accent-warn/14 px-3 py-2",
			span { class: "flex items-center gap-1.5 text-body-s font-medium text-accent-warn", Icon { glyph: Glyph::Alert, class: "size-3.5" } "changed here and on GitHub since they last agreed" }
			match editing() {
				Some(text) => rsx! {
					Textarea { class: "font-mono", value: text.clone(), rows: 16, oninput: move |e: FormEvent| editing.set(Some(e.value())) }
					div { class: "flex gap-1.5",
						Btn { style: Style::Primary, onclick: { let resolve = resolve.clone(); move |_| resolve(text.clone()) }, "Save merged" }
						Btn { style: Style::Ghost, onclick: move |_| editing.set(None), "Back" }
					}
				},
				None => rsx! {
					pre { class: "max-h-64 overflow-auto text-mono-s whitespace-pre-wrap text-ink-mid", "{content}" }
					div { class: "flex flex-wrap gap-1.5",
						if let Some((local, remote)) = sides {
							Btn { style: Style::Primary, onclick: { let resolve = resolve.clone(); move |_| resolve(local.clone()) }, "Keep mine" }
							Btn { style: Style::Outline, onclick: { let resolve = resolve.clone(); move |_| resolve(remote.clone()) }, "Take GitHub" }
						}
						Btn { style: Style::Ghost, onclick: move |_| editing.set(Some(content.clone())), "Merge…" }
					}
				},
			}
		}
	}
}

/// GitHub's new issue, its repo a field: suggested from what the workspace's scope holds, then as typed from every repo
/// the board holds; any the viewer can create on taken.
#[component]
pub(super) fn NewIssue(onclose: EventHandler<()>) -> Element {
	let ctx = use_context::<Ctx>();
	let (scoped, held): (Vec<RepoInfo>, Vec<String>) = {
		let board = ctx.board.read();
		let within = ctx.within().unwrap_or_default(); // nothing of its scope is on the board: nothing to suggest from it
		let hits = Query::default().run(&within, &board.cards, ctx.me().as_deref()).expect("an empty search runs");
		let scoped: Vec<RepoInfo> = hits.into_iter().map(|i| board.cards[i].link.project()).collect::<BTreeSet<_>>().into_iter().collect();
		(scoped, board.colors.keys().cloned().collect())
	};
	let mut typed = use_signal(|| match scoped.as_slice() {
		[only] => only.to_string(),
		_ => String::new(),
	});
	let mut suggesting = use_signal(|| false);
	let mut title = use_signal(String::new);
	let mut body = use_signal(String::new);
	let mut assignees = use_signal(Vec::<String>::new);
	let mut labels = use_signal(Vec::<String>::new);
	let mut parents = use_signal(Vec::<String>::new);
	let mut more = use_signal(|| false);
	let mut sending = use_signal(|| false);
	let mut fields = use_signal(|| None::<web_sys::Element>);
	let focus = move |field: &str| {
		let held = fields.peek();
		let el = held
			.as_ref()
			.expect("mounted with the dialog")
			.query_selector(field)
			.expect("a valid selector")
			.expect("rendered with the dialog");
		el.unchecked_into::<web_sys::HtmlElement>().focus().expect("a field takes focus");
	};
	let repo = typed.read().trim().parse::<RepoInfo>().ok(); // not a repo yet: what it holds isn't offered until it is
	let needle = typed.read().trim().to_lowercase();
	let mut hits: Vec<String> = scoped.iter().map(ToString::to_string).filter(|r| r.contains(&needle)).collect();
	if !needle.is_empty() {
		let rest: Vec<String> = held.into_iter().filter(|r| r.to_lowercase().contains(&needle) && !hits.contains(r)).collect();
		hits.extend(rest);
	}
	let mut pick = move |to: String| {
		if *typed.peek() != to {
			labels.set(Vec::new());
			assignees.set(Vec::new());
		}
		typed.set(to);
		suggesting.set(false);
	};
	let mut create = move || {
		if *sending.peek() {
			return;
		}
		let Ok(repo) = typed.peek().trim().parse::<RepoInfo>() else {
			return ctx.say("new-issue", super::toast::Tone::Warn, "Name the repo it goes in: owner/repo".to_string(), None);
		};
		if title.peek().trim().is_empty() {
			return ctx.say("new-issue", super::toast::Tone::Warn, "An issue needs a title".to_string(), None);
		}
		let targets = ctx.board.peek().targets.clone();
		let (milestones, parent): (Vec<String>, Vec<String>) = parents.peek().iter().cloned().partition(|v| targets.iter().any(|t| t.link.as_str() == v.as_str()));
		let issue = api::NewIssue {
			repo,
			title: title.peek().trim().to_string(),
			body: body.peek().clone(),
			labels: labels.peek().clone(),
			assignees: assignees.peek().clone(),
			milestones: milestones
				.iter()
				.map(|v| targets.iter().find(|t| t.link.as_str() == v.as_str()).expect("partitioned as one").link.clone())
				.collect(),
			parent: parent.first().map(|v| IssueLink::parse(v).expect("a parent that is no milestone is an issue")),
			blocked_by: Vec::new(),
			related: Vec::new(),
		};
		sending.set(true);
		spawn(async move {
			match api::create_issue(issue).await {
				Ok(link) => {
					ctx.say("new-issue", super::toast::Tone::Info, format!("Created {}#{}", link.project(), link.number()), None);
					match *more.peek() {
						true => {
							title.set(String::new());
							body.set(String::new());
						}
						false => {
							onclose.call(());
							let to = ctx.at.peek().with_issue(&link);
							ctx.go(to);
						}
					}
				}
				Err(e) => ctx.say("new-issue", super::toast::Tone::Error, format!("not created: {e}"), None),
			}
			sending.set(false);
		});
	};
	let facts = use_resource(use_reactive!(|repo| async move {
		match repo {
			Some(repo) => Some(api::repo_facts(repo).await),
			None => None,
		}
	}));
	let (colors, assignable, unreadable) = match &*facts.read() {
		Some(Some(Ok(f))) => (f.colors.clone(), f.assignable.clone(), None),
		Some(Some(Err(e))) => (BTreeMap::new(), Vec::new(), Some(e.to_string())),
		_ => (BTreeMap::new(), Vec::new(), None), // no repo named yet, or its labels and people on their way
	};
	let faces: Vec<Choice> = assignable
		.iter()
		.map(|a| Choice {
			value: a.clone(),
			text: a.clone(),
			meta: if ctx.me().as_ref() == Some(a) { "you".into() } else { String::new() },
			group: None,
			alone: false,
			mark: Mark::Face,
		})
		.collect();
	rsx! {
		Dialog { open: true, on_open_change: move |v: bool| if !v { onclose.call(()) },
			DialogContent { class: "@container flex max-h-[90vh] w-[min(880px,calc(100vw-16px))] flex-col gap-3 sm:max-w-none",
				DialogHeader {
					DialogTitle { class: "flex items-center gap-2 text-h3 text-ink",
						Icon { glyph: Glyph::Issue, class: "size-4 text-positive-ink" }
						"New issue in"
						div { class: "relative",
							input {
								class: "h-7 w-64 rounded-[var(--control-radius)] border border-input bg-transparent px-2 text-mono text-ink outline-none placeholder:text-ink-faint focus:border-ring",
								aria_label: "Repo",
								placeholder: "owner/repo",
								spellcheck: "false",
								value: typed(),
								oninput: move |e: FormEvent| {
									typed.set(e.value());
									suggesting.set(true);
								},
								onfocus: move |_| suggesting.set(true),
								onblur: move |_| suggesting.set(false),
								onkeydown: {
									let first = hits.first().cloned();
									move |e: KeyboardEvent| match e.key() {
										Key::Enter => {
											e.prevent_default();
											if suggesting() && let Some(first) = first.clone() {
												pick(first);
											}
											focus("input");
										}
										Key::Escape if suggesting() => {
											e.stop_propagation();
											suggesting.set(false);
										}
										_ => {}
									}
								},
							}
							if suggesting() {
								div { class: "absolute top-full left-0 z-10 mt-1 flex max-h-72 w-72 flex-col gap-0.5 overflow-y-auto rounded-[var(--radius)] border border-border bg-popover p-1 text-ink",
									for r in hits.clone() {
										button {
											key: "{r}",
											r#type: "button",
											class: "flex h-7 shrink-0 items-center rounded-[var(--control-radius)] px-2 text-left text-mono-s hover:bg-hover",
											onmousedown: move |e: MouseEvent| {
												e.prevent_default(); // the field keeps focus until the pick lands
												pick(r.clone());
											},
											"{r}"
										}
									}
									span { class: "px-2 py-1 text-caption font-normal text-ink-faint", "any repo you can create issues on: type owner/repo" }
								}
							}
						}
					}
				}
				if let Some(e) = unreadable { span { class: "text-caption text-accent-warn", "{e}" } }
				div { class: "flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto @2xl:flex-row",
					div { class: "flex min-w-0 flex-1 flex-col gap-3", onmounted: move |e| fields.set(Some(e.as_web_event())),
						input {
							class: "h-9 rounded-[var(--control-radius)] border border-input bg-transparent px-2 text-h2 text-ink outline-none placeholder:text-ink-faint focus:border-ring",
							aria_label: "Title",
							placeholder: "Title",
							autofocus: true,
							value: title(),
							oninput: move |e: FormEvent| title.set(e.value()),
							onkeydown: move |e: KeyboardEvent| if e.key() == Key::Enter {
								e.prevent_default();
								focus("textarea");
							},
						}
						Draft { text: body(), placeholder: "Type your description here…", oninput: move |v| body.set(v), onsave: move |()| create() }
					}
					div { class: "order-first flex shrink-0 flex-col @2xl:order-last @2xl:w-60",
						Section {
							head: rsx! { Chooser { label: "assignees", title: "Assign", choices: faces, picked: assignees(), onpick: move |(_, new)| assignees.set(new) } },
							for a in assignees() { Person { key: "{a}", login: a } }
							if assignees.read().is_empty() {
								None_ {
									"no one"
									if let Some(me) = ctx.me().filter(|me| assignable.contains(me)) {
										" · "
										button { r#type: "button", class: "text-accent-info-ink hover:underline", onclick: move |_| assignees.set(vec![me.clone()]), "assign yourself" }
									}
								}
							}
						}
						if let Some(repo) = repo {
							Labels { key: "{repo}", colors, held: labels(), onpick: move |(_, new)| labels.set(new) }
							Parents { link: None, repo, picked: parents(), onpick: move |(_, new)| parents.set(new) }
						}
					}
				}
				div { class: "flex shrink-0 items-center gap-2 border-t border-border-subtle pt-3",
					label { class: "flex items-center gap-1.5 text-body text-ink-mid",
						input { r#type: "checkbox", checked: more(), onchange: move |e: FormEvent| more.set(e.checked()) }
						"Create more"
					}
					div { class: "flex-1" }
					Btn { style: Style::Ghost, md: true, onclick: move |_| onclose.call(()), "Cancel" }
					Btn { style: Style::Primary, md: true, onclick: move |_| create(), disabled: sending(), "Create" Kbd { "⌘⏎" } }
				}
			}
		}
	}
}
