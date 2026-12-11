//! The scripts run in this browser (`tedi_script`): a view's logic on what the view shows, its badges and what it
//! remembers; and the open workspace's lens script on every card.

use std::{
	collections::{BTreeMap, HashSet},
	rc::Rc,
};

use dioxus::prelude::*;
use tedi_core::{
	IssueLink,
	board::{Board, Computed, GroupBy, Keys, Query},
	workflow::{Bucket, Hook, Workflow},
};
use tedi_script::{Badge, Cards, Event, Program, Role};
use tilers::dioxus::PanelId;

use super::{
	Ctx, Missed, Unsaved,
	issue::Markdown,
	kit::{Btn, Style},
	script::ScriptEditor,
	toast::Tone,
};
use crate::api::{Boxing, Item, Library, LibraryEdit, Setup, ViewPart};

/// What a view's logic shows, by box (`None`: the view's own tab); or why it failed.
pub(super) type Badges = Result<BTreeMap<Option<String>, Badge>, String>;

/// Every view on the dock, its logic run.
#[component]
pub(super) fn Logic() -> Element {
	let ctx = use_context::<Ctx>();
	let mut shown = use_signal(page_shown);
	use_hook(move || {
		use wasm_bindgen::{JsCast as _, closure::Closure};
		let seen = Closure::<dyn FnMut()>::new(move || shown.set(page_shown()));
		let document = web_sys::window().expect("a browser window").document().expect("a page has one");
		document
			.add_event_listener_with_callback("visibilitychange", seen.as_ref().unchecked_ref())
			.expect("a document takes listeners");
		seen.forget(); // the shell never unmounts
	});
	let names: Vec<String> = (*ctx.api.read())
		.map(|a| a.tab_ids().into_iter().filter_map(|id| id.0.strip_prefix("view:").map(str::to_string)).collect())
		.unwrap_or_default(); // no dock yet
	rsx! {
		for name in names {
			ViewLogic { key: "{name}", name, shown }
		}
	}
}

/// `{view}`, or `{view}#{box}`: the view's logic and, where its columns are a workflow's buckets, theirs.
#[component]
pub(super) fn LogicPanel(at: String) -> Element {
	let ctx = use_context::<Ctx>();
	let (name, boxed) = match at.split_once('#') {
		Some((view, at)) => (view.to_string(), Some(at.to_string())),
		None => (at.clone(), None),
	};
	let Some(view) = ctx.view(&name) else {
		return rsx! { div { class: "p-3 text-body-s text-ink-soft", "The view {name} is no longer kept." } };
	};
	let workflow = match &view.group_by {
		Boxing::Groups(GroupBy::State(workflow)) => Some(workflow.clone()),
		_ => None,
	};
	rsx! {
		div { class: "flex h-full flex-col gap-5 overflow-auto p-3",
			ViewScript { name: name.clone(), logic: view.logic.clone() }
			if let Some(workflow) = workflow {
				BoxScripts { key: "{workflow}", workflow, boxed }
			}
			details { class: "text-body-s text-ink-soft",
				summary { class: "cursor-pointer text-overline", "How a script reads and writes" }
				Markdown { text: tedi_script::HELP.to_string(), ontick: None }
			}
		}
	}
}

/// The view's own logic, and what it would show now, here.
#[component]
fn ViewScript(name: String, logic: Option<String>) -> Element {
	let ctx = use_context::<Ctx>();
	let src = logic.unwrap_or_default();
	let now = (!src.trim().is_empty()).then(|| {
		let program = Program::load(&src, Role::View)?;
		watch(&ctx);
		let memo = ctx.remembered(&name, true).1;
		program.call(Event::OnChanged, read(memo, ctx.me()), Some(cards(ctx))).map(|w| w.badges)
	});
	rsx! {
		section { class: "flex flex-col gap-2",
			span { class: "text-overline text-ink-soft", "View logic · {name}" }
			div { class: "rounded-[var(--control-radius)] border border-border bg-card",
				ScriptEditor {
					src: src.clone(),
					label: "View logic",
					placeholder: "def on_changed(ctx):\n    ctx.badge(len(ctx.cards(\"state:pull_requests/review\")))",
					error: Program::load(&src, Role::View).err(),
					oninput: move |src: String| ctx.edit_view(&name, ViewPart::Logic(Some(src).filter(|s| !s.trim().is_empty()))),
				}
			}
			div { class: "flex flex-wrap items-center gap-2 text-body-s", aria_label: "Now",
				span { class: "text-ink-soft", "Now:" }
				match now {
					None => rsx! { span { class: "text-ink-soft", "no logic" } },
					Some(Err(why)) => rsx! { pre { class: "w-full whitespace-pre-wrap font-mono text-mono-s text-accent-error", "{why}" } },
					Some(Ok(badges)) if badges.is_empty() => rsx! { span { class: "text-ink-soft", "no badge" } },
					Some(Ok(badges)) => rsx! {
						for (at, badge) in badges {
							span { key: "{at:?}", class: "flex items-center gap-1",
								span { class: "text-ink-soft", match &at { Some(at) => at.clone(), None => "the view".to_string() } }
								Mark { badge: Ok(badge) }
							}
						}
					},
				}
			}
			span { class: "text-caption text-ink-soft", "Kept with the view: save or propose it from the view's toolbar." }
		}
	}
}

/// A workflow's bucket: its `on_enter` hooks and the rules moving a card to it, the scripts among them editable here and
/// proposed to the team as the workflow written out.
#[component]
fn BoxScripts(workflow: String, boxed: Option<String>) -> Element {
	let ctx = use_context::<Ctx>();
	let team = ctx.workflows()[&workflow].clone();
	let mut draft = use_signal(|| team.clone());
	let paths = buckets(&draft.read());
	let mut at = use_signal(|| boxed.clone().unwrap_or_else(|| paths[0].clone())); // named by no column: its first bucket
	let mut tried = use_signal(Vec::<String>::new);
	let mut trying = use_signal(|| None::<usize>);
	let mut message = use_signal(String::new);
	if !paths.contains(&at()) {
		return rsx! { div { class: "text-body-s text-ink-soft", "{workflow} has no bucket {at} any more: pick a column's Logic again." } };
	}
	let names: Vec<String> = at().split('/').map(str::to_string).collect();
	let held = draft.read();
	let bucket = held.path(&names).and_then(|p| p.last().copied()).cloned().expect("picked among its buckets");
	let rules: Vec<(usize, Hook)> = held
		.rules
		.iter()
		.cloned()
		.enumerate()
		.filter(|(_, rule)| match params(rule).get("to") {
			Some(to) => to.as_str() == Some(at().as_str()),
			None => matches!(rule, Hook::Script { .. }), // where it moves a card is its code's
		})
		.collect();
	drop(held);
	let cards = shown(&ctx, None);
	let changed = *draft.read() != team;
	let mut edit_enter = move |i: usize, src: String| {
		let names: Vec<String> = at.peek().split('/').map(str::to_string).collect();
		if let Hook::Script { script, .. } = &mut bucket_mut(&mut draft.write().buckets, &names).on_enter[i] {
			*script = src;
		}
	};
	let mut try_on = {
		let workflow = workflow.clone();
		move |card: usize| {
			let board = ctx.board.peek();
			let card = &board.cards[card];
			let names: Vec<String> = at.peek().split('/').map(str::to_string).collect();
			let held = draft.peek();
			let bucket = held.path(&names).and_then(|p| p.last().copied()).expect("picked among its buckets");
			let mover = ctx.me().map_or(serde_json::json!("rule"), |me| serde_json::json!({ "person": me }));
			let mut out = Vec::new();
			for hook in &bucket.on_enter {
				out.push(match hook {
					Hook::Script { script, params } => {
						let read = serde_json::json!({
							"card": card,
							"params": params,
							"workflow": *held,
							"now": jiff::Timestamp::now(),
							"move": { "from": card.states.get(&workflow), "to": at.peek().clone(), "mover": mover },
						});
						let read = match read {
							serde_json::Value::Object(read) => read,
							_ => unreachable!("built as an object"),
						};
						match Program::load(script, Role::Workflow).and_then(|p| p.call(Event::OnEnter, read, None)) {
							Err(why) => format!("fails: {why}"),
							Ok(w) => match w.rejected {
								Some(why) => format!("refuses: {why}"),
								None if w.edits.is_empty() => "edits nothing".to_string(),
								None => w.edits.iter().map(|(f, v)| format!("{f} → {v}")).collect::<Vec<_>>().join(", "),
							},
						}
					}
					Hook::Builtin { builtin, .. } => format!("{builtin}: runs on the server, as a move does"),
					Hook::Dylib { symbol, .. } => format!("{symbol}: runs on the server, as a move does"),
				});
			}
			if out.is_empty() {
				out.push("entering it runs no hook".to_string());
			}
			tried.set(out);
		}
	};
	rsx! {
		section { class: "flex flex-col gap-2",
			div { class: "flex items-center gap-2",
				span { class: "text-overline text-ink-soft", "Box logic · {workflow}" }
				select {
					class: "rounded-[var(--control-radius)] border border-border bg-card px-1 text-body",
					aria_label: "Bucket",
					value: "{at}",
					onchange: move |e| {
						at.set(e.value());
						tried.set(Vec::new());
					},
					for path in paths.iter() {
						option { key: "{path}", value: "{path}", "{path}" }
					}
				}
			}
			span { class: "text-caption text-ink-soft", "on_enter" }
			for (i , hook) in bucket.on_enter.iter().cloned().enumerate() {
				HookRow { key: "{at}-enter-{i}", hook, onedit: move |src| edit_enter(i, src) }
			}
			Btn {
				style: Style::Ghost,
				title: "A script run as a card enters this bucket",
				onclick: move |_| {
					let names: Vec<String> = at.peek().split('/').map(str::to_string).collect();
					bucket_mut(&mut draft.write().buckets, &names).on_enter.push(Hook::Script {
						script: "def on_enter(ctx):\n    pass\n".to_string(),
						params: serde_json::Map::new(),
					});
				},
				"+ script"
			}
			span { class: "text-caption text-ink-soft", "rules moving a card here" }
			if rules.is_empty() {
				span { class: "text-body-s text-ink-soft", "none" }
			}
			for (i , rule) in rules {
				HookRow {
					key: "{at}-rule-{i}",
					hook: rule,
					onedit: move |src| {
						if let Hook::Script { script, .. } = &mut draft.write().rules[i] {
							*script = src;
						}
					},
				}
			}
			div { class: "flex flex-wrap items-center gap-2",
				select {
					class: "max-w-72 rounded-[var(--control-radius)] border border-border bg-card px-1 text-body",
					aria_label: "Card to try on",
					onchange: move |e| trying.set(e.value().parse().ok()),
					match &cards {
						Ok(_) => rsx! { option { value: "", "a card…" } },
						Err(why) => rsx! { option { value: "", "{why}" } },
					}
					for i in cards.iter().flatten().copied().take(200) {
						option { key: "{i}", value: "{i}", "#{ctx.board.peek().cards[i].link.number()} {ctx.board.peek().cards[i].title}" }
					}
				}
				Btn {
					style: Style::Outline,
					disabled: trying().is_none(),
					title: "Run this bucket's on_enter scripts on the card, here: nothing is sent",
					onclick: move |_| {
						if let Some(card) = trying() {
							try_on(card);
						}
					},
					"Try on a card"
				}
			}
			ul { class: "flex flex-col gap-0.5 text-body-s text-ink", aria_label: "Tried",
				for line in tried() {
					li { key: "{line}", "{line}" }
				}
			}
			div { class: "flex items-center gap-2",
				input {
					class: "min-w-0 flex-1 rounded-[var(--control-radius)] border border-border bg-card px-2 py-1 text-body",
					placeholder: "why, for the pull request…",
					value: "{message}",
					oninput: move |e| message.set(e.value()),
				}
				Btn {
					style: Style::Primary,
					disabled: !changed,
					title: "Workflows are the team's: a pull request writes this one out in the team's config",
					onclick: {
						let workflow = workflow.clone();
						move |_| {
							let (workflow, written, why) = (workflow.clone(), draft.peek().clone(), message.peek().clone());
							spawn(async move {
								match crate::api::propose_workflow(workflow.clone(), written, why).await {
									Ok(url) => ctx.say("propose", Tone::Success, format!("Proposed {workflow}: {url}"), None),
									Err(e) => ctx.say("propose", Tone::Error, e.to_string(), None),
								}
							});
						}
					},
					"Propose"
				}
			}
		}
	}
}

/// A hook as the workflow names it: a builtin or a library by name and params, a script as its code.
#[component]
fn HookRow(hook: Hook, onedit: EventHandler<String>) -> Element {
	let shown = |params: &serde_json::Map<String, serde_json::Value>| serde_json::Value::Object(params.clone()).to_string();
	match hook {
		Hook::Builtin { builtin, params } => rsx! { div { class: "font-mono text-mono-s text-ink", "{builtin} {shown(&params)}" } },
		Hook::Dylib { lib, symbol, params } => rsx! { div { class: "font-mono text-mono-s text-ink", "{symbol} in {lib.display()} {shown(&params)}" } },
		Hook::Script { script, params } => rsx! {
			div { class: "flex flex-col gap-1",
				div { class: "rounded-[var(--control-radius)] border border-border bg-card",
					ScriptEditor { src: script.clone(), label: "Script", error: Program::load(&script, Role::Workflow).err(), oninput: move |src| onedit.call(src) }
				}
				if !params.is_empty() {
					span { class: "font-mono text-mono-s text-ink-soft", "params {shown(&params)}" }
				}
			}
		},
	}
}

fn params(hook: &Hook) -> &serde_json::Map<String, serde_json::Value> {
	match hook {
		Hook::Builtin { params, .. } | Hook::Dylib { params, .. } | Hook::Script { params, .. } => params,
	}
}

/// Every bucket's path, in order.
fn buckets(workflow: &Workflow) -> Vec<String> {
	fn walk(buckets: &[Bucket], at: &str, out: &mut Vec<String>) {
		for b in buckets {
			let path = if at.is_empty() { b.name.clone() } else { format!("{at}/{}", b.name) };
			out.push(path.clone());
			walk(&b.buckets, &path, out);
		}
	}
	let mut out = Vec::new();
	walk(&workflow.buckets, "", &mut out);
	out
}

fn bucket_mut<'a>(buckets: &'a mut [Bucket], names: &[String]) -> &'a mut Bucket {
	let (first, rest) = names.split_first().expect("a path names a bucket");
	let bucket = buckets.iter_mut().find(|b| b.name == *first).expect("picked among its buckets");
	match rest.is_empty() {
		true => bucket,
		false => bucket_mut(&mut bucket.buckets, rest),
	}
}

/// A badge as a tab shows it: a dot, a count, or `!` saying why the logic failed.
#[component]
pub(super) fn Mark(badge: Result<Badge, String>) -> Element {
	let (text, why) = match &badge {
		Ok(Badge::Dot) => ("●".to_string(), None),
		Ok(Badge::Count(n)) => (n.to_string(), None),
		Err(why) => ("!".to_string(), Some(why.clone())),
	};
	rsx! {
		span {
			"data-badge": "",
			title: why.clone(),
			class: match why {
				Some(_) => "shrink-0 rounded-full bg-accent-error px-1.5 text-mono-s font-medium text-card",
				None => "shrink-0 rounded-full bg-primary px-1.5 text-mono-s font-medium text-primary-foreground",
			},
			"{text}"
		}
	}
}

/// What the view `name`'s logic shows on box `at` (`None`: on the view's own tab).
pub(super) fn badge(ctx: &Ctx, name: &str, at: Option<&str>) -> Option<Result<Badge, String>> {
	match ctx.badges.read().get(name)? {
		Ok(boxes) => boxes.get(&at.map(str::to_string)).map(|b| Ok(*b)),
		Err(why) => at.is_none().then(|| Err(why.clone())),
	}
}

fn page_shown() -> bool {
	!web_sys::window().expect("a browser window").document().expect("a page has one").hidden()
}

/// `name`'s logic: `on_changed` as what it shows changes, `on_seen` while its tab is up and the page is shown.
#[component]
fn ViewLogic(name: String, shown: ReadSignal<bool>) -> Element {
	let ctx = use_context::<Ctx>();
	let logic = use_memo({
		let name = name.clone();
		move || ctx.view(&name).and_then(|v| v.logic)
	});
	let mut program = use_signal(|| None::<Result<Rc<Program>, String>>);
	use_effect(move || program.set(logic().map(|src| Program::load(&src, Role::View).map(Rc::new))));
	// a view the viewer keeps nowhere remembers on this screen alone
	let mut unkept = use_signal(|| None::<serde_json::Value>);
	let held = use_memo({
		let name = name.clone();
		move || ctx.remembered(&name, true).1 // a memo: the library's edits of anything else don't run the logic
	});
	use_effect({
		let name = name.clone();
		move || {
			let ran = match &*program.read() {
				None => None,
				Some(Err(why)) => Some(Err(why.clone())),
				Some(Ok(p)) => {
					let memo = held().or_else(|| unkept());
					watch(&ctx);
					Some(p.call(Event::OnChanged, read(memo, ctx.me()), Some(cards(ctx))).map(|w| w.badges))
				}
			};
			let mut badges = ctx.badges;
			if badges.peek().get(&name) != ran.as_ref() {
				match ran {
					Some(ran) => _ = badges.write().insert(name.clone(), ran),
					None => _ = badges.write().remove(&name),
				}
			}
		}
	});
	let up = use_memo({
		let id = PanelId(format!("view:{name}"));
		move || shown() && ctx.up(&id)
	});
	use_effect(move || {
		let Some(Ok(p)) = program.read().clone() else { return };
		if !up() {
			return;
		}
		watch(&ctx);
		let (id, held) = ctx.remembered(&name, false); // what it remembers is its own answer, not news
		let memo = held.or_else(|| unkept.peek().clone());
		match p.call(Event::OnSeen, read(memo.clone(), ctx.me()), Some(cards(ctx))) {
			Ok(w) => match (w.memo, id) {
				(Some(new), _) if Some(&new) == memo.as_ref() => {}
				(Some(new), Some(id)) => ctx.settle(LibraryEdit::Memo { view: id, memo: new }),
				(Some(new), None) => unkept.set(Some(new)),
				(None, _) => {}
			},
			Err(why) => {
				let mut badges = ctx.badges;
				badges.write().insert(name.clone(), Err(why));
			}
		}
	});
	rsx! {}
}

/// What the open workspace's lens script makes of the board.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Lensed {
	/// What its `keep` left out.
	pub dropped: HashSet<IssueLink>,
	/// Each `fn:` key of the lens's order, by card.
	pub keys: Keys,
}

/// Whether `script` may read a card's body: one naming no `body` can't.
pub(super) fn reads_bodies(script: &str) -> bool {
	script.contains("body")
}

/// `script` run on each of `board`'s cards, its `keep` and each of `keys`; the error: why the lens shows nothing.
pub(super) fn lensed(board: &Board, script: Option<&str>, keys: &[String], me: Option<String>) -> Result<Lensed, String> {
	let Some(src) = script else {
		return match keys.first() {
			Some(key) => Err(format!("fn:{key}: the lens has no script")),
			None => Ok(Lensed::default()),
		};
	};
	let program = Program::load(
		src,
		Role::Lens {
			me,
			now: jiff::Timestamp::now().to_string(),
		},
	)?;
	if let Some(key) = keys.iter().find(|k| !program.defines(k)) {
		return Err(format!("fn:{key}: the script has no def {key}"));
	}
	let (keeps, bodies) = (program.defines("keep"), reads_bodies(src));
	let mut lensed = Lensed::default();
	let mut columns: Vec<Vec<Option<Computed>>> = keys.iter().map(|_| Vec::with_capacity(board.cards.len())).collect();
	for card in &board.cards {
		let mut read = serde_json::to_value(&**card).expect("a card serializes");
		if !bodies {
			read.as_object_mut().expect("a card is an object").remove("body"); // kept off the script's heap: it reads none
		}
		let kept = match keeps {
			false => true,
			true => match program.apply("keep", &read)? {
				serde_json::Value::Bool(kept) => kept,
				other => return Err(format!("keep gave {other} for {}: a bool keeps or drops it", card.link)),
			},
		};
		if !kept {
			lensed.dropped.insert(card.link.clone());
		}
		for (key, column) in keys.iter().zip(&mut columns) {
			column.push(match kept {
				false => None, // never shown, never sorted
				true => match program.apply(key, &read)? {
					serde_json::Value::Null => None,
					value => Some(Computed::try_from(&value).map_err(|e| format!("{key} on {}: {e}", card.link))?),
				},
			});
		}
	}
	for (key, column) in keys.iter().zip(&columns) {
		let mut kinds = column.iter().flatten().map(kind);
		if let Some(first) = kinds.next()
			&& kinds.any(|k| k != first)
		{
			return Err(format!("fn:{key} gives values of different kinds, which don't compare: give each card the same shape"));
		}
	}
	lensed.keys = keys.iter().cloned().zip(columns).collect();
	Ok(lensed)
}

/// What a value is, all the way down: two of one kind compare.
fn kind(value: &Computed) -> String {
	match value {
		Computed::Bool(_) => "b".into(),
		Computed::Number(_) => "n".into(),
		Computed::Text(_) => "s".into(),
		Computed::Tuple(items) => format!("({})", items.iter().map(kind).collect::<Vec<_>>().join(",")),
	}
}

/// What a view's logic runs on: the board and the open workspace's lens.
fn watch(ctx: &Ctx) {
	ctx.board.read();
	ctx.applied.read();
}

fn read(memo: Option<serde_json::Value>, me: Option<String>) -> serde_json::Map<String, serde_json::Value> {
	let mut read = serde_json::Map::new();
	read.insert("memo".into(), memo.into());
	read.insert("me".into(), me.into());
	read.insert("now".into(), serde_json::to_value(jiff::Timestamp::now()).expect("a timestamp serializes"));
	read
}

/// What the open workspace shows, narrowed by a query of the board's.
fn cards(ctx: Ctx) -> Cards {
	Box::new(move |narrowed| {
		let hits = shown(&ctx, narrowed)?;
		let board = ctx.board.peek();
		Ok(hits.into_iter().map(|i| serde_json::to_value(&board.cards[i]).expect("a card serializes")).collect())
	})
}

/// Indices into the board's cards of what the open workspace shows, narrowed by `narrowed`.
fn shown(ctx: &Ctx, narrowed: Option<&str>) -> Result<Vec<usize>, String> {
	let lens = ctx.applied.peek().clone().ok_or("no workspace is open")?;
	let hits = match narrowed {
		Some(q) => {
			let query: Query = format!("{} {q}", lens.search).parse().map_err(|e| format!("{q}: {e}"))?;
			query.run(&ctx.within()?, &ctx.board.peek().cards, ctx.me().as_deref()).map_err(Missed::from)
		}
		None => ctx.hits.read().clone().ok_or("no workspace is open")?,
	};
	hits.map_err(|missed| match missed {
		Missed::Unbodied => {
			ctx.want_bodies(); // the logic runs again on the board read with them
			"read without bodies: read again with them".to_string()
		}
		Missed::Why(why) => why,
	})
}

impl Ctx {
	/// The id `name` is kept by, the viewer's or the team's, and what its logic remembered for this viewer, unsaved
	/// edits over what the server holds; watched or not. No id: kept by neither, or signed out.
	fn remembered(&self, name: &str, watched: bool) -> (Option<String>, Option<serde_json::Value>) {
		let item = Item::View(name.to_string());
		let of = |library: &Option<Library>, setup: &Option<Setup>, unsaved: &[Unsaved]| {
			let (Some(library), Some(setup)) = (library, setup) else { return (None, None) };
			if setup.viewer.is_none() {
				return (None, None);
			}
			let Some(id) = library.ids.iter().chain(&setup.ids).find(|(_, held)| **held == item).map(|(id, _)| id.clone()) else {
				return (None, None);
			};
			let unsaved = unsaved.iter().rev().find_map(|u| match &u.edit {
				LibraryEdit::Memo { view, memo } if *view == id => Some(memo.clone()),
				_ => None,
			});
			let memo = unsaved.or_else(|| library.memos.get(&id).cloned());
			(Some(id), memo)
		};
		match watched {
			true => of(&self.library.read(), &self.setup.read(), &self.unsaved.read()),
			false => of(&self.library.peek(), &self.setup.peek(), &self.unsaved.peek()),
		}
	}

	/// Whether `id` is its tile's tab on top.
	fn up(&self, id: &PanelId) -> bool {
		let Some(api) = *self.api.read() else { return false };
		let grid = super::kept(api);
		grid.cells.iter().map(|c| &c.group).chain(grid.floats.iter().map(|f| &f.group)).any(|g| g.active_panel() == id)
	}
}
