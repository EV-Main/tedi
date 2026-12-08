//! A view's logic, run in this browser on what the view shows (`tedi_script`): its badges, and what it remembers.

use std::{collections::BTreeMap, rc::Rc};

use dioxus::prelude::*;
use tedi_core::board::Query;
use tedi_script::{Badge, Cards, Event, Program, Role};
use tilers::dioxus::PanelId;

use super::{Ctx, Unsaved};
use crate::api::{Item, Library, LibraryEdit, Setup};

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
	use_effect({
		let name = name.clone();
		move || {
			let ran = match &*program.read() {
				None => None,
				Some(Err(why)) => Some(Err(why.clone())),
				Some(Ok(p)) => {
					let memo = ctx.remembered(&name, true).1.or_else(|| unkept());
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

/// What a view's logic runs on: the board and the open workspace's lens.
fn watch(ctx: &Ctx) {
	ctx.board.read();
	ctx.lens.read();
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
		let lens = ctx.lens.peek().clone().ok_or("no workspace is open")?;
		let query: Query = match narrowed {
			Some(q) => format!("{} {q}", lens.search).parse().map_err(|e| format!("{q}: {e}"))?,
			None => lens.search,
		};
		let within = ctx.within()?;
		let board = ctx.board.peek();
		let hits = query.run(&within, &board.cards, ctx.me().as_deref()).map_err(|e| e.to_string())?;
		Ok(hits.into_iter().map(|i| serde_json::to_value(&board.cards[i]).expect("a card serializes")).collect())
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
