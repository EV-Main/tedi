//! What every tile of the open workspace runs, in one bar above them (Figma: FilterBar, ScopeLine, FiltersMenu,
//! LensScript): the scope's terms, the search, the script and the order, the facets rewriting the search, and the
//! filters applying all of it at once.

use dioxus::{prelude::*, web::WebEventExt as _};
use ev_lib::uikit_dioxus::{Popover, PopoverContent, PopoverTrigger};
use tedi_core::{
	board::{Completion, Computed, Facet, Offer, Order, Person, Query, Scope, Slice, Sort, SortKey, Terms},
	chain::Point,
};
use tilers::dioxus::{Band, PanelId};
use web_sys::wasm_bindgen::JsCast as _;

use super::{
	Ctx, Editing, Modal,
	card::{Avatar, Chip, Tone},
	facets::FacetBar,
	icons::{Glyph, Icon},
	kit::{IconBtn, Kbd, Menu, MenuItem},
	library::NameForm,
	scope::{Offered, ScopeEditor, glyph_at},
	script::ScriptEditor,
	toast,
};
use crate::api::{self, Account, Item, Kept, Lens, LibraryEdit, WorkspacePart};

const FIELDS: [&str; 12] = [
	"title", "link", "labels", "assignees", "state", "states", "importance", "hours", "kind", "created", "updated", "body",
];

const KEEP: &str = "def keep(c):\n    return \"t:bug\" in c[\"labels\"]\n";
const KEY: &str = "def urgency(c):\n    return (c[\"importance\"] or 0) / (c[\"hours\"] or 1)\n";
/// How many offers the search shows at once: past them, typing narrows.
const SUGGESTED: usize = 40;

#[component]
pub(super) fn FilterBar() -> Element {
	let ctx = use_context::<Ctx>();
	let mut sorting = use_signal(|| false);
	let mut scripting = use_signal(|| None::<bool>);
	let Some(lens) = ctx.lens.read().clone() else {
		return rsx! {};
	};
	let scripted = scripting().unwrap_or(lens.script.is_some()); // untouched: open while there is a script
	let compact = ctx.band() == Some(Band::Sm);
	let of = match &*ctx.viewing.read() {
		Some(shared) => shared.link.to_string(),
		None => ctx.workspace.read().clone().expect("a lens is an open workspace's"),
	};
	rsx! {
		div { class: if compact { "flex shrink-0 flex-col gap-2 border-b border-border-subtle bg-card p-2" } else { "flex shrink-0 flex-col gap-1.5 border-b border-border-subtle bg-card px-3 py-2" },
			if compact {
				ScopeLine { scope: lens.scope.clone() } // wider, it sits beside the workspace's name
			}
			div { class: if compact { "flex items-center gap-2" } else { "flex flex-wrap items-start gap-2" },
				Filters {}
				Search { key: "{of}", search: lens.search.clone(), scope: lens.scope.clone() }
				IconBtn {
					glyph: Glyph::Code,
					active: scripted,
					title: if scripted { "Hide the lens script" } else { "The lens script: keep cards, compute sort keys" },
					onclick: move |_| scripting.set(Some(!scripted)),
				}
				if compact {
					Popover { open: sorting(), on_open_change: move |v| sorting.set(v),
						PopoverTrigger { class: "inline-flex size-7 shrink-0 items-center justify-center rounded-[var(--control-radius)] text-ink-soft hover:bg-hover", aria_label: "Order", Icon { glyph: Glyph::Sort } }
						PopoverContent { align: "end", class: "w-72 rounded-[var(--radius)] border border-border bg-popover p-2 text-ink", SortLabels { order: lens.sort.clone(), script: lens.script.clone() } }
					}
				} else {
					SortLabels { order: lens.sort.clone(), script: lens.script.clone() }
				}
			}
			if scripted {
				LensScript { lens: lens.clone(), onclose: move |()| scripting.set(Some(false)) }
			}
			FacetBar { search: lens.search, wrap: !compact, Refresh {} }
		}
	}
}

/// `repo:service-arb/* × +`: plain terms, whatever scope they were copied from; or
/// `ev-main / service-arb / site ×`: a point of the chain. A click opens where else to start from, beside the editor of
/// what it is: a start picked is what the editor starts from.
#[component]
pub(super) fn ScopeLine(scope: Slice) -> Element {
	let ctx = use_context::<Ctx>();
	let mut open = use_signal(|| false);
	let editable = match &scope {
		Slice::Terms(_) | Slice::Point(Point::Org(_) | Point::Repo(_)) => Some(Scope::from(scope.terms(&ctx.orgs()))),
		Slice::Point(Point::Milestone(_) | Point::Issue(_)) => None, // no terms say what they hold
	};
	let here = match &scope {
		Slice::Point(point) => rsx! { Crumbs { point: point.clone() } },
		Slice::Terms(terms) => rsx! { TermsHere { terms: terms.clone() } },
	};
	rsx! {
		div { class: "flex min-h-7", role: "group", aria_label: "Scope",
			Popover { open: open(), on_open_change: move |v| open.set(v),
				div {
					class: if open() { "flex min-h-7 cursor-pointer flex-wrap items-center gap-2 rounded-[var(--control-radius)] bg-hover px-1" } else { "flex min-h-7 cursor-pointer flex-wrap items-center gap-2 rounded-[var(--control-radius)] px-1 hover:bg-hover" },
					title: "Change the scope",
					onclick: move |_| open.set(!open()),
					Icon { glyph: Glyph::Scope, class: "size-3.5 text-chart-3" }
					{here}
				}
				PopoverContent { align: "start", class: "flex w-[760px] max-w-[calc(100vw-1rem)] flex-col rounded-[var(--radius)] border border-border bg-popover p-1 text-ink md:flex-row",
					div { class: "flex w-full shrink-0 flex-col gap-0.5 md:w-[300px]",
						StartFrom { scope: scope.clone(), onleave: move |()| open.set(false) }
					}
					div { class: "flex min-w-0 flex-1 border-border-subtle max-md:border-t md:border-l",
						match editable {
							Some(edited) => rsx! { ScopeEditor { key: "{scope:?}", editing: Editing::Applied(edited), on_done: move |()| open.set(false) } },
							None => rsx! { span { class: "px-3 py-2 text-body text-ink-soft", "No terms say what a milestone or an issue holds: start from terms to edit them." } },
						}
					}
				}
			}
		}
	}
}

/// What holds `point`, from the top, down to it.
#[component]
fn Crumbs(point: Point) -> Element {
	let ctx = use_context::<Ctx>();
	let crumbs = ctx.crumbs(&point);
	let last = crumbs.len() - 1;
	rsx! {
		nav { class: "flex min-w-0 flex-wrap items-center gap-1.5", aria_label: "Scope",
			for (i , at) in crumbs.into_iter().enumerate() {
				Fragment { key: "{at}",
					if i == last {
						span { class: "max-w-64 truncate text-body font-medium text-ink", aria_current: "true", {ctx.called(&at)} }
					} else {
						button {
							r#type: "button",
							class: "max-w-40 truncate text-body text-ink-soft hover:text-ink hover:underline",
							onclick: {
								let at = at.clone();
								move |e: MouseEvent| {
									e.stop_propagation();
									ctx.scope_to(at.clone());
								}
							},
							{ctx.called(&at)}
						}
						span { class: "text-body text-ink-faint", "/" }
					}
				}
			}
			IconBtn { glyph: Glyph::X, title: "Leave this scope", onclick: move |_| ctx.start_from(None) }
		}
	}
}

#[component]
fn TermsHere(terms: Terms) -> Element {
	let ctx = use_context::<Ctx>();
	let mut adding = use_signal(|| false);
	let scope = terms.to_string();
	let terms: Vec<String> = scope.split_whitespace().map(str::to_string).collect();
	let narrow = move |terms: String| match terms.parse::<Terms>() {
		Ok(terms) => ctx.edit_lens(WorkspacePart::Scope(Slice::Terms(terms))),
		Err(e) => ctx.say("scope", toast::Tone::Error, e.to_string(), None),
	};
	rsx! {
			if terms.is_empty() {
				span { class: "text-body text-ink-soft", "All repos" }
			}
			for (i , term) in terms.iter().cloned().enumerate() {
				span { key: "{i}-{term}", class: "inline-flex h-5 max-w-full items-center gap-1 rounded-[var(--control-radius)] bg-secondary pr-1 pl-1.5 text-mono-s text-ink-mid",
					span { class: "truncate", "{term}" }
					button {
						r#type: "button",
						class: "text-ink-soft hover:text-ink",
						title: "Drop {term}",
						aria_label: "Drop {term}",
						onclick: {
							let terms = terms.clone();
							move |e: MouseEvent| {
								e.stop_propagation();
								let mut rest = terms.clone();
								rest.remove(i);
								narrow(rest.join(" "));
							}
						},
						Icon { glyph: Glyph::X, class: "size-3" }
					}
				}
			}
			if adding() {
				div { class: "w-56", onclick: |e: MouseEvent| e.stop_propagation(),
					NameForm {
						placeholder: "repo:owner/*, is:issue, t:bug",
						on_name: move |term: String| {
							adding.set(false);
							narrow(format!("{scope} {term}"));
						},
						on_cancel: move |()| adding.set(false),
					}
				}
			} else {
				IconBtn { glyph: Glyph::Plus, title: "Add a term to the scope", onclick: move |_| adding.set(true) }
			}
	}
}

/// What the point it is at holds, orgs at the top; then the named scopes, starred first: one picked is copied onto
/// the line, and stays open to go further. Each with its open cards.
#[component]
fn StartFrom(scope: Slice, onleave: EventHandler<()>) -> Element {
	let ctx = use_context::<Ctx>();
	let mut needle = use_signal(String::new);
	let library = ctx.library.read();
	let library = library.as_ref().expect("a workspace is open once the library arrived");
	let mut scopes = ctx.scopes();
	scopes.sort_by_key(|s| !library.favorites.contains(&Item::Scope(s.path.clone()))); // stable: the tree's order within each
	let count = |open: Option<usize>| open.map(|n| n.to_string()).unwrap_or_default(); // before the board arrives
	let at = if let Slice::Point(point) = &scope { Some(point) } else { None };
	let found = |name: &str| name.to_lowercase().contains(&needle.read().to_lowercase());
	let below: Vec<Offered> = ctx.below(at).into_iter().filter(|o| found(&o.name)).collect();
	scopes.retain(|s| found(&s.path));
	let accounts = ctx.setup.read().as_ref().expect("read once setup arrived").accounts;
	let account = use_resource(move || async move { accounts.then_some(api::account().await) });
	// the viewer's own account, when the App isn't installed there: GitHub lets its token reach no owner it isn't installed on
	let uninstalled: Option<(String, String)> = match &*account.read() {
		Some(Some(Ok(Account {
			view: ev_lib::accounts::AccountView::SignedIn(signed),
			scopes,
		}))) => signed.connections.iter().find_map(|c| {
			let (login, install) = (c.login.clone()?, c.manage.clone()?); // never connected, or a mock: no App to install
			(!scopes.iter().any(|s| s.scope.eq_ignore_ascii_case(&login))).then_some((login, install))
		}),
		_ => None, // loading, signed out, or unavailable: the account chip says which
	};
	let uninstalled = uninstalled.filter(|(login, _)| at.is_none() && found(login));
	rsx! {
		span { class: "px-2 pt-1 pb-0.5 text-overline text-ink-soft", "Start from" }
		div { class: "flex h-7 items-center gap-1.5 rounded-[var(--control-radius)] border border-border-subtle px-2",
			Icon { glyph: Glyph::Search, class: "size-3.5 text-ink-faint" }
			input {
				class: "min-w-0 flex-1 bg-transparent text-body text-ink outline-none placeholder:text-ink-faint",
				placeholder: "scope…",
				value: needle(),
				oninput: move |e| needle.set(e.value()),
			}
		}
		div { class: "flex max-h-80 flex-col gap-0.5 overflow-y-auto",
			MenuItem { selected: false, glyph: Glyph::Scope, label: "All repos", meta: count(ctx.open_in(&Slice::default())), onclick: move |_| ctx.start_from(None) }
			if !below.is_empty() || uninstalled.is_some() {
				span { class: "truncate px-2 pt-1.5 pb-0.5 text-overline text-ink-soft", if let Some(at) = at { "in {ctx.called(at)}" } else { "orgs" } }
			}
			for o in below {
				div { key: "{o.point}", style: if at.is_none() && o.point.above(&ctx.orgs()).is_some() { "padding-left: 16px" } else { "" },
					MenuItem {
						selected: false,
						glyph: glyph_at(&o.point),
						label: o.name,
						meta: count(o.open),
						onclick: {
							let point = o.point.clone();
							move |_| ctx.scope_to(point.clone())
						},
					}
				}
			}
			if let Some((login, install)) = uninstalled {
				a {
					class: "flex h-7 items-center gap-2 rounded-[var(--control-radius)] px-2 hover:bg-hover",
					href: "{install}",
					target: "_blank",
					rel: "noopener",
					title: "Install the App on {login} for its repos to reach this board",
					Icon { glyph: Glyph::User, class: "size-4 text-ink-soft" }
					span { class: "flex-1 truncate text-left text-body text-ink-soft", "{login}" }
					span { class: "text-caption text-primary-ink", "install the App" }
				}
			}
			if !scopes.is_empty() {
				span { class: "px-2 pt-1.5 pb-0.5 text-overline text-ink-soft", "named scopes" }
			}
			for s in scopes {
				{
					let starred = library.favorites.contains(&Item::Scope(s.path.clone()));
					let pad = if starred { 0 } else { s.depth * 16 }; // out of the tree, ahead of it
					let mine = library.scopes.contains_key(&s.path);
					rsx! {
						div { key: "{s.path}", class: "flex flex-col", style: "padding-left: {pad}px",
							MenuItem {
								selected: false,
								glyph: if starred { Glyph::Star } else { Glyph::Scope },
								label: if mine { format!("{} · mine", s.name()) } else { s.name().to_string() },
								meta: count(ctx.open_in(&Slice::Terms(s.scope.filter()))),
								onclick: {
									let path = s.path.clone();
									move |_| ctx.start_from(Some(path.clone()))
								},
							}
						}
					}
				}
			}
		}
		div { class: "my-0.5 h-px bg-border-subtle" }
		if let Slice::Terms(terms) = scope.clone() && terms != Terms::default() {
			MenuItem {
				selected: false,
				glyph: Glyph::Save,
				label: "Save these terms as a scope…",
				onclick: move |_| {
					onleave.call(());
					let mut m = ctx.modal;
					m.set(Some(Modal::Scope(Editing::New(Scope::from(terms.clone())))));
				},
			}
		}
		button { r#type: "button", class: "flex h-7 items-center gap-2 rounded-[var(--control-radius)] px-2 hover:bg-hover",
			onclick: move |_| { onleave.call(()); ctx.open(PanelId("library:scopes".into())); },
			Icon { glyph: Glyph::Pencil, class: "size-4 text-ink-soft" }
			span { class: "flex-1 text-left text-body text-ink", "Edit scopes…" }
			Kbd { "⌘⇧P" }
		}
	}
}

/// The search as typed, the word at the caret completed from what the facets offer (GitHub's search bar); while it
/// doesn't parse, the tiles stay on the last that did. Flashed as the scope changes under it: what it leaves out is no
/// longer what it did.
#[component]
fn Search(search: Query, scope: Slice) -> Element {
	let ctx = use_context::<Ctx>();
	let mut typed = use_signal(|| search.to_string());
	let mut seen = use_signal(|| scope.clone());
	let mut flashes = use_signal(|| 0u32);
	let mut field = use_signal(|| None::<web_sys::HtmlInputElement>);
	let mut caret = use_signal(|| None::<usize>); // none: nothing is offered
	let mut active = use_signal(|| None::<usize>); // none: Enter and Tab are the field's
	use_effect(use_reactive!(|scope| {
		if *seen.peek() != scope {
			seen.set(scope);
			if !typed.peek().trim().is_empty() {
				flashes += 1;
			}
		}
	}));
	use_effect(use_reactive!(|search| {
		if typed.peek().parse::<Query>().ok().as_ref() != Some(&search) {
			typed.set(search.to_string()); // rewritten by a facet, a chip or Back
			caret.set(None);
		}
	}));
	let error = typed.read().parse::<Query>().err().map(|e| e.to_string());
	let completion = caret().and_then(|at| ctx.offers.read().as_ref()?.complete(&typed.read(), at));
	let offers: Vec<Offer> = completion.iter().flat_map(|c| c.offers.iter().take(SUGGESTED).cloned()).collect();
	let (expanded, listed) = (!offers.is_empty(), completion.clone());
	let mut enter = move |text: String| {
		if let Ok(search) = text.parse::<Query>() {
			ctx.edit_lens(WorkspacePart::Search(search));
		}
		typed.set(text);
	};
	let mut follow = move || {
		let at = field
			.peek()
			.as_ref()
			.and_then(|f| f.selection_start().expect("a text field has a selection"))
			.map(|u| byte_at(&typed.peek(), u));
		caret.set(at);
		let word = at.and_then(|at| ctx.offers.peek().as_ref()?.complete(&typed.peek(), at));
		active.set(word.filter(|c| !c.at.is_empty() || !matches!(c.offers[0], Offer::Key(_))).map(|_| 0)); // a word not begun picks nothing yet
	};
	let mut accept = move |completion: &Completion, offer: &Offer| {
		let now = typed.peek().clone();
		let rest = &now[completion.at.end..];
		let space = offer.ends() && !rest.starts_with(' ');
		let text = format!("{}{}{}{rest}", &now[..completion.at.start], offer.text(), if space { " " } else { "" });
		let to = completion.at.start + offer.text().len() + usize::from(space);
		let utf16 = text[..to].encode_utf16().count() as u32;
		enter(text);
		caret.set(Some(to));
		active.set((!offer.ends()).then_some(0)); // a key opens its values, the first picked
		spawn(async move {
			gloo_timers::future::sleep(std::time::Duration::ZERO).await; // once the field holds the text
			if let Some(f) = field.peek().as_ref() {
				f.set_selection_range(utf16, utf16).expect("a text field takes a selection");
			}
		});
	};
	rsx! {
		label {
			class: if error.is_some() { "relative flex h-7 min-w-64 flex-1 items-center gap-2 rounded-[var(--control-radius)] border border-accent-error px-2" } else { "relative flex h-7 min-w-64 flex-1 items-center gap-2 rounded-[var(--control-radius)] border border-input px-2 focus-within:border-ring" },
			title: error.unwrap_or_default(),
			if flashes() > 0 {
				span { key: "{flashes}", class: "pointer-events-none absolute -inset-px rounded-[var(--control-radius)] motion-safe:animate-scope-flash", "data-flash": "scope" }
			}
			Icon { glyph: Glyph::Search, class: "size-4 text-ink-soft" }
			input {
				class: "min-w-0 flex-1 bg-transparent text-mono text-ink outline-none placeholder:text-ink-faint",
				aria_label: "Search",
				role: "combobox",
				aria_expanded: expanded,
				aria_autocomplete: "list",
				value: typed(),
				placeholder: "repo:, state:, assignee:, author:, mentions:, t:, i:>=5, updated:>@today-1w, OR, ( ) or words in titles and bodies",
				spellcheck: "false",
				onmounted: move |e| field.set(Some(e.as_web_event().unchecked_into())),
				oninput: move |e: FormEvent| {
					enter(e.value());
					follow();
				},
				onfocus: move |_| follow(),
				onclick: move |_| follow(),
				onblur: move |_| caret.set(None),
				onkeyup: move |e: KeyboardEvent| {
					if matches!(e.key(), Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End) {
						follow();
					}
				},
				onkeydown: {
					let completion = completion.clone();
					move |e: KeyboardEvent| {
						let Some(completion) = completion.as_ref() else { return };
						let shown = completion.offers.len().min(SUGGESTED);
						match e.key() {
							Key::ArrowDown => {
								e.prevent_default();
								active.set(Some(active().map_or(0, |a| (a + 1) % shown)));
							}
							Key::ArrowUp => {
								e.prevent_default();
								active.set(Some(active().map_or(shown - 1, |a| (a + shown - 1) % shown)));
							}
							Key::Enter | Key::Tab if let Some(at) = active() => {
								e.prevent_default();
								accept(completion, &completion.offers[at.min(shown - 1)]);
							}
							Key::Escape => {
								e.stop_propagation();
								caret.set(None);
							}
							_ => {}
						}
					}
				},
			}
			if let Some(completion) = listed {
				div { class: "absolute top-full left-0 z-30 mt-1 flex max-h-80 w-[min(30rem,100%)] flex-col gap-0.5 overflow-y-auto rounded-[var(--radius)] border border-border bg-popover p-1 text-ink",
					role: "listbox",
					aria_label: "Suggestions",
					for (i , offer) in offers.into_iter().enumerate() {
						button {
							key: "{offer.text()}",
							r#type: "button",
							role: "option",
							aria_selected: active() == Some(i),
							class: if active() == Some(i) { "flex h-7 shrink-0 items-center gap-2 rounded-[var(--control-radius)] bg-hover px-2 text-left" } else { "flex h-7 shrink-0 items-center gap-2 rounded-[var(--control-radius)] px-2 text-left" },
							onmouseenter: move |_| active.set(Some(i)),
							onmousedown: {
								let completion = completion.clone();
								let offer = offer.clone();
								move |e: MouseEvent| {
									e.prevent_default(); // the field keeps focus, and its caret
									accept(&completion, &offer);
								}
							},
							Suggested { offer: offer.clone() }
						}
					}
				}
			}
		}
	}
}

/// One offer as the list shows it: a key with what it narrows by, a value as a card shows it, with how many cards here take it.
#[component]
fn Suggested(offer: Offer) -> Element {
	let ctx = use_context::<Ctx>();
	let count = |n: usize| rsx! { span { class: "text-mono-s text-ink-soft tabular-nums", "data-count": "", "{n}" } };
	match offer {
		Offer::Key(facet) => rsx! {
			span { class: "text-mono text-ink", "{facet}:" }
			span { class: "flex-1 truncate text-body-s text-ink-soft", "{about(facet)}" }
		},
		Offer::Operator(op) => rsx! {
			span { class: "text-mono text-ink", "{op}" }
			span { class: "flex-1 truncate text-body-s text-ink-soft", if op == "OR" { "either side holds" } else { "both sides hold" } }
		},
		Offer::Value {
			facet: Facet::Label,
			value: label,
			count: n,
		}
		| Offer::Label { label, count: n } => {
			let color = ctx.board.read().colors.values().find_map(|c| c.get(&label).copied());
			rsx! {
				span { class: "flex-1 truncate", Chip { tone: Tone::from(color), color, "{label}" } }
				{count(n)}
			}
		}
		Offer::Value {
			facet: Facet::Assignee | Facet::Author | Facet::Mentions,
			value,
			count: n,
		} if value != "none" => rsx! {
			if value != "@me" {
				Avatar { login: value.clone() }
			}
			span { class: "flex-1 truncate text-mono text-ink", "{value}" }
			{count(n)}
		},
		Offer::Value { value, count: n, .. } => rsx! {
			span { class: "flex-1 truncate text-mono text-ink", "{value}" }
			{count(n)}
		},
	}
}

/// What a clause of `facet` narrows by.
fn about(facet: Facet) -> &'static str {
	match facet {
		Facet::Repo => "a repo: owner/repo, owner/* or its name",
		Facet::Assignee => "who it is assigned to",
		Facet::Author => "who opened it",
		Facet::Mentions => "who its body and comments mention",
		Facet::State => "a bucket of a workflow, its own under it",
		Facet::Type => "its type",
		Facet::Importance => "importance 0–9, or a bound: >=5",
		Facet::Hours => "hours it takes, or a bound: <=3",
		Facet::Label => "a label",
		Facet::Is => "open, closed, blocked, conflicted, issue or pr",
		Facet::Created => "the day it was opened, or a bound: >=@today-1w",
		Facet::Updated => "the day it last changed, or a bound",
		Facet::Closed => "the day it closed, or a bound",
	}
}

/// The byte `utf16` code units into `s` (a field's caret) falls at.
fn byte_at(s: &str, utf16: u32) -> usize {
	let mut seen = 0;
	s.char_indices()
		.find(|(_, c)| {
			let past = seen >= utf16 as usize;
			seen += c.len_utf16();
			past
		})
		.map_or(s.len(), |(at, _)| at)
}

/// The whole order, first key first, each a label: a click reverses it, a drag (or an arrow key) moves it.
#[component]
fn SortLabels(order: Order, script: Option<String>) -> Element {
	let ctx = use_context::<Ctx>();
	let order = order.keys().to_vec();
	let offered: Vec<SortKey> = [SortKey::Rank, SortKey::Created, SortKey::Updated, SortKey::Importance, SortKey::Hours]
		.into_iter()
		.chain(ctx.workflows().into_keys().map(SortKey::State))
		.chain([SortKey::Number, SortKey::Assignee(vec![Person::Me])])
		.chain(defs(script.as_deref().unwrap_or_default()).into_iter().map(SortKey::Fn))
		.filter(|by| !order.iter().any(|s| s.by == *by || matches!((&s.by, by), (SortKey::Assignee(_), SortKey::Assignee(_)))))
		.collect();
	let mut dragged = use_signal(|| None::<usize>);
	let mut over = use_signal(|| None::<usize>);
	let last = order.len() - 1;
	rsx! {
		div {
			role: "group",
			aria_label: "Sort",
			class: "flex min-h-7 flex-wrap items-center gap-1 rounded-[var(--control-radius)] border border-border py-px pr-0.5 pl-2",
			ondragover: move |e| {
				if dragged.peek().is_some() {
					e.prevent_default();
				}
			},
			ondrop: move |e: DragEvent| {
				let (Some(from), Some(to)) = (dragged.take(), over.take()) else { return };
				e.prevent_default();
				reorder(ctx, |keys| {
					let moved = keys.remove(from);
					keys.insert(to, moved);
				});
			},
			Icon { glyph: Glyph::Sort, class: "h-6 w-4 shrink-0 text-ink-soft" }
			for (i , sort) in order.into_iter().enumerate() {
				{
					let (arrow, first) = first(&sort);
					let by = sort.by.to_string();
					let computed = matches!(sort.by, SortKey::Fn(_));
					let face = match (dragged(), over()) {
						(Some(from), _) if from == i => "border-chip-primary-border text-primary-ink opacity-40",
						(Some(from), Some(to)) if to == i && from > i => "border-ring border-l-[3px] text-primary-ink",
						(Some(_), Some(to)) if to == i => "border-ring border-r-[3px] text-primary-ink",
						_ if computed => "border-chart-1 bg-chart-1/10 text-chart-1 hover:bg-hover",
						_ => "border-chip-primary-border text-primary-ink hover:bg-hover",
					};
					rsx! {
						span {
							key: "{by}",
							class: "inline-flex h-[18px] cursor-grab items-center gap-1 rounded-[var(--chip-radius)] border pr-1 pl-1.5 text-mono-s whitespace-nowrap {face}",
							draggable: "true",
							ondragstart: {
								let by = by.clone();
								move |e: DragEvent| {
									e.data_transfer().set_data("text/plain", &by).expect("a dragstart's transfer is writable"); // Firefox starts no drag without data
									dragged.set(Some(i));
								}
							},
							ondragover: move |_| {
								if *over.peek() != Some(i) {
									over.set(Some(i));
								}
							},
							ondragend: move |_| {
								dragged.set(None);
								over.set(None);
							},
							// no <button>: Firefox drags nothing by one
							span {
								role: "button",
								tabindex: "0",
								title: "{first} · click to reverse, drag to move",
								aria_label: "{by}: {first}",
								onclick: move |_| reorder(ctx, |keys| keys[i].reversed = !keys[i].reversed),
								onkeydown: move |e: KeyboardEvent| {
									match e.key() {
										Key::Enter => reorder(ctx, |keys| keys[i].reversed = !keys[i].reversed),
										Key::Character(c) if c == " " => reorder(ctx, |keys| keys[i].reversed = !keys[i].reversed),
										Key::ArrowLeft if i > 0 => reorder(ctx, |keys| keys.swap(i, i - 1)),
										Key::ArrowRight if i < last => reorder(ctx, |keys| keys.swap(i, i + 1)),
										_ => return,
									}
									e.prevent_default();
								},
								if let SortKey::Fn(key) = &sort.by { "ƒ {key} {arrow}" } else { "{by} {arrow}" }
							}
							if let SortKey::Assignee(listed) = &sort.by {
								People { at: i, listed: listed.clone() }
							}
							if last > 0 {
								button {
									r#type: "button",
									class: "opacity-70 hover:opacity-100",
									title: "Drop {by}",
									aria_label: "Drop {by}",
									onclick: move |_| reorder(ctx, |keys| _ = keys.remove(i)),
									Icon { glyph: Glyph::X, class: "size-3" }
								}
							}
						}
					}
				}
			}
			if !offered.is_empty() {
				Menu { glyph: Glyph::Plus, title: "Add a sort key",
					for by in offered {
						MenuItem { key: "{by}", selected: false, label: by.to_string(), onclick: move |_| {
							let by = by.clone();
							reorder(ctx, |keys| {
								let at = keys.len() - usize::from(keys.last().is_some_and(|s| s.by == SortKey::Rank)); // rank leaves no ties: what follows it orders nothing
								keys.insert(at, Sort { by, reversed: false });
							});
						} }
					}
				}
			}
		}
	}
}

fn reorder(ctx: Ctx, f: impl FnOnce(&mut Vec<Sort>)) {
	let Some(Lens { sort, .. }) = ctx.lens_now() else {
		return ctx.none_open();
	};
	let mut keys = sort.keys().to_vec();
	f(&mut keys);
	ctx.edit_lens(WorkspacePart::Sort(keys.into()));
}

/// Which end comes first: as an arrow, down from the high or the late end, and in words.
fn first(sort: &Sort) -> (&'static str, &'static str) {
	let (falls, own, reversed) = match sort.by {
		SortKey::Rank | SortKey::Importance => (true, "highest first", "lowest first"),
		SortKey::Created => (true, "newest first", "oldest first"),
		SortKey::Updated => (true, "latest first", "longest untouched first"),
		SortKey::Hours | SortKey::Number => (false, "lowest first", "highest first"),
		SortKey::State(_) => (false, "in the workflow's order", "against the workflow's order"),
		SortKey::Assignee(_) => (false, "those listed first, then by name", "by name backwards, then those listed last first"),
		SortKey::Fn(_) => (false, "lowest first, as the script computes it", "highest first, as the script computes it"),
	};
	(if falls == sort.reversed { "↑" } else { "↓" }, if sort.reversed { reversed } else { own })
}

/// The people an `assignee` key at `at` lists first: a click on one listed drops it, on another lists it next.
#[component]
fn People(at: usize, listed: Vec<Person>) -> Element {
	let ctx = use_context::<Ctx>();
	let board = ctx.board.read();
	let known: std::collections::BTreeSet<Person> = board
		.assignable
		.values()
		.flatten()
		.chain(board.cards.iter().flat_map(|c| &c.assignees))
		.map(|a| Person::Login(a.clone()))
		.chain([Person::Me])
		.collect();
	let rest: Vec<Person> = known.into_iter().filter(|p| !listed.contains(p)).collect();
	let set = move |listed: Vec<Person>| reorder(ctx, move |keys| keys[at].by = SortKey::Assignee(listed));
	rsx! {
		Menu { glyph: Glyph::Users, title: "Who comes first",
			for (n , p) in listed.clone().into_iter().enumerate() {
				MenuItem { key: "{p}", selected: true, label: p.to_string(), meta: format!("{}", n + 1), onclick: {
					let listed = listed.clone();
					move |_| set(listed.iter().filter(|l| **l != p).cloned().collect())
				} }
			}
			for p in rest {
				MenuItem { key: "{p}", selected: false, label: p.to_string(), onclick: {
					let listed = listed.clone();
					move |_| set(listed.iter().cloned().chain([p.clone()]).collect())
				} }
			}
		}
	}
}

/// `⟳`: every watched repo pulled from GitHub now; spinning until the board reloads, and while the tiles catch up
/// with the lens.
#[component]
fn Refresh() -> Element {
	let ctx = use_context::<Ctx>();
	let mut pulling = use_signal(|| false);
	use_effect(move || {
		ctx.board.read();
		pulling.set(false);
	});
	let (pulling_now, applying) = (pulling(), ctx.applying());
	rsx! {
		button {
			r#type: "button",
			class: if pulling_now { "inline-flex size-6 shrink-0 items-center justify-center rounded-[var(--control-radius)] bg-active text-ink" } else { "inline-flex size-6 shrink-0 items-center justify-center rounded-[var(--control-radius)] text-ink-soft hover:bg-hover hover:text-ink" },
			title: match (pulling_now, applying) {
				(true, _) => "Pulling from GitHub…",
				(false, true) => "Filtering…",
				(false, false) => "Pull every watched repo from GitHub now",
			},
			aria_label: "Pull every watched repo from GitHub now",
			aria_busy: pulling_now || applying,
			onclick: move |e: MouseEvent| {
				e.stop_propagation();
				pulling.set(true);
				spawn(async move {
					if let Err(e) = crate::api::refresh().await {
						pulling.set(false);
						ctx.say("refresh", super::toast::Tone::Error, format!("refresh: {e}"), None);
					}
				});
			},
			Icon { glyph: Glyph::Sync, class: if pulling_now || applying { "size-4 shrink-0 animate-spin" } else { "size-4 shrink-0" } }
		}
	}
}

/// The defs of `script` a sort can name as `fn:<def>`: all but `keep`.
fn defs(script: &str) -> Vec<String> {
	script
		.lines()
		.filter_map(|l| l.strip_prefix("def ")?.split('(').next())
		.map(str::trim)
		.filter(|d| *d != "keep")
		.map(str::to_string)
		.collect()
}

/// The lens as it stands made `lens`, the screen saying so with an undo.
pub(super) fn apply(ctx: Ctx, name: &str, lens: Lens) {
	let Some(was) = ctx.lens_now() else {
		return ctx.none_open();
	};
	ctx.edit_lens(WorkspacePart::Lens(lens));
	let undo = ctx
		.lens_edit(WorkspacePart::Lens(was))
		.map(|back| dioxus::core::Runtime::current().in_scope(ScopeId::ROOT, || Callback::new(move |()| ctx.settle(back.clone())))); // what it is picked from leaves the screen before its note does
	ctx.say("filter", toast::Tone::Info, format!("Applied {name}"), undo.map(|undo| ("Undo", undo)));
}

/// What a filter narrows by, in a word: `ƒ` when it carries a script.
fn gist(lens: &Lens) -> String {
	match (&lens.script, lens.search.to_string()) {
		(Some(_), search) if search.is_empty() => "ƒ".to_string(),
		(Some(_), search) => format!("ƒ {search}"),
		(None, search) => search,
	}
}

/// Every filter the viewer may apply (Figma: FiltersMenu): starred, then the team's, then their own; and the lens as it
/// stands saved as one.
#[component]
fn Filters() -> Element {
	let ctx = use_context::<Ctx>();
	let mut open = use_signal(|| false);
	let mut naming = use_signal(|| false);
	let mut needle = use_signal(String::new);
	let (setup, library) = (ctx.setup.read(), ctx.library.read());
	let (Some(setup), Some(library)) = (setup.as_ref(), library.as_ref()) else {
		return rsx! {};
	};
	let found = |name: &str| name.to_lowercase().contains(&needle.read().to_lowercase());
	let starred = |name: &str| library.favorites.contains(&Item::Filter(name.to_string()));
	let team: Vec<(String, Lens)> = setup.filters.iter().filter(|(n, _)| found(n)).map(|(n, l)| (n.clone(), l.clone())).collect();
	let mine: Vec<(String, Lens)> = library.filters.iter().filter(|(n, _)| found(n)).map(|(n, l)| (n.clone(), l.clone())).collect();
	let sections: Vec<(&str, Vec<(String, Lens)>)> = vec![
		("starred", team.iter().chain(&mine).filter(|(n, _)| starred(n)).cloned().collect()),
		("team", team.iter().filter(|(n, _)| !starred(n)).cloned().collect()),
		("mine", mine.iter().filter(|(n, _)| !starred(n)).cloned().collect()),
	];
	rsx! {
		Popover { open: open(), on_open_change: move |v| { open.set(v); naming.set(false); },
			PopoverTrigger { class: "inline-flex h-7 shrink-0 items-center gap-1.5 rounded-[var(--control-radius)] border border-border px-2 text-body text-ink hover:bg-hover", aria_label: "Filters",
				Icon { glyph: Glyph::Filter, class: "size-3.5 text-chart-1" }
				span { class: "max-sm:hidden", "Filters" }
				Icon { glyph: Glyph::ChevronDown, class: "size-3.5 text-ink-soft" }
			}
			PopoverContent { align: "start", class: "flex w-[300px] flex-col gap-0.5 rounded-[var(--radius)] border border-border bg-popover p-1 text-ink",
				div { class: "flex h-7 items-center gap-1.5 rounded-[var(--control-radius)] border border-border-subtle px-2",
					Icon { glyph: Glyph::Search, class: "size-3.5 text-ink-faint" }
					input {
						class: "min-w-0 flex-1 bg-transparent text-body text-ink outline-none placeholder:text-ink-faint",
						placeholder: "filter…",
						value: needle(),
						oninput: move |e| needle.set(e.value()),
					}
				}
				div { class: "flex max-h-80 flex-col gap-0.5 overflow-y-auto",
					if sections.iter().all(|(_, s)| s.is_empty()) {
						span { class: "px-2 py-1.5 text-body-s text-ink-soft", "No filter yet: save the lens as it stands as one." }
					}
					for (title , filters) in sections.into_iter().filter(|(_, f)| !f.is_empty()) {
						span { key: "{title}", class: "px-2 pt-1.5 pb-0.5 text-overline text-ink-soft", "{title}" }
						for (name , kept) in filters {
							MenuItem {
								key: "{title}-{name}",
								selected: false,
								glyph: if starred(&name) { Glyph::Star } else { Glyph::Filter },
								label: name.clone(),
								meta: gist(&kept),
								onclick: move |_| {
									open.set(false);
									apply(ctx, &name, kept.clone());
								},
							}
						}
					}
				}
				div { class: "my-0.5 h-px bg-border-subtle" }
				if naming() {
					NameForm {
						placeholder: "name this filter",
						on_name: move |name: String| {
							naming.set(false);
							open.set(false);
							let Some(lens) = ctx.lens_now() else {
								return ctx.none_open();
							};
							spawn(async move {
								if ctx.keep(LibraryEdit::Keep(Kept::Filter { name: name.clone(), lens })).await {
									ctx.say("filter", toast::Tone::Success, format!("Saved the lens as {name}"), None);
								}
							});
						},
						on_cancel: move |()| naming.set(false),
					}
				} else {
					MenuItem { selected: false, glyph: Glyph::Save, label: "Save this lens as a filter…", onclick: move |_| naming.set(true) }
				}
				button { r#type: "button", class: "flex h-7 items-center gap-2 rounded-[var(--control-radius)] px-2 hover:bg-hover",
					onclick: move |_| { open.set(false); ctx.open(PanelId("library:filters".into())); },
					Icon { glyph: Glyph::Pencil, class: "size-4 text-ink-soft" }
					span { class: "flex-1 text-left text-body text-ink", "Edit filters…" }
				}
			}
		}
	}
}

/// The lens's script under the search (Figma: LensScript): how many cards it keeps, the first it shows with what its
/// first `fn:` key gives them, or where it fails.
#[component]
fn LensScript(lens: Lens, onclose: EventHandler<()>) -> Element {
	let ctx = use_context::<Ctx>();
	let src = lens.script.clone().unwrap_or_default();
	let edit = move |src: String| ctx.edit_lens(WorkspacePart::Script(Some(src).filter(|s| !s.trim().is_empty())));
	let lensed = ctx.lensed.read().clone();
	let board = ctx.board.read();
	let me = ctx.me();
	let applied = ctx.applied.read().clone(); // what the script ran on, not what is being typed; none before its first run
	let all = applied
		.as_ref()
		.and_then(|a| ctx.left_in(&a.scope).and_then(|w| a.search.run(&w, &board.cards, me.as_deref()).ok()))
		.map_or(0, |h| h.len()); // what the search can't run, it shows nothing of
	let key = applied.as_ref().and_then(|a| a.sort.keys().iter().find(|s| matches!(s.by, SortKey::Fn(_))).cloned());
	let shown: Option<Vec<usize>> = applied.as_ref().and_then(|a| {
		let mut hits = ctx.hits.read().clone()?.ok()?;
		a.sort.apply(&board.cards, &mut hits, &ctx.workflows(), me.as_deref(), &ctx.keys()).ok()?;
		Some(hits)
	});
	let count = match (&lensed, &shown) {
		(Err(_), _) => "fails · no cards shown".to_string(),
		(Ok(l), Some(hits)) if l.dropped.is_empty() && hits.len() == all => format!("keeps all {all}"),
		(Ok(_), Some(hits)) => format!("keeps {} of {all}", hits.len()),
		(Ok(_), None) => String::new(), // the scope says why, over the tiles
	};
	let value = |i: usize| -> String {
		let Some(Sort { by: SortKey::Fn(name), .. }) = &key else { return String::new() };
		ctx.keys().get(name).and_then(|column| column[i].as_ref().map(said)).unwrap_or_else(|| "—".to_string())
	};
	rsx! {
		section { class: "flex flex-col overflow-hidden rounded-[var(--radius)] border border-border bg-background", aria_label: "Lens script",
			div { class: "flex h-7 items-center gap-2 border-b border-border-subtle pr-1 pl-2",
				Icon { glyph: Glyph::Code, class: "size-3.5 text-chart-1" }
				span { class: "text-body-s font-medium text-ink", "Lens script" }
				div { class: "flex-1" }
				span { class: if lensed.is_err() { "text-mono-s text-accent-error" } else { "text-mono-s text-ink-soft" }, "data-count": "", "{count}" }
				IconBtn { glyph: Glyph::X, title: "Hide the lens script", onclick: move |_| onclose.call(()) }
			}
			if src.is_empty() {
				div { class: "flex flex-wrap items-center gap-2 px-2.5 py-2",
					span { class: "flex-1 text-body-s text-ink-soft", "No script: every card the scope and the search leave is kept, in the order of the sort." }
					for (snippet , label , hint , keyed) in [(KEEP, "def keep(c)", "narrows", false), (KEY, "def urgency(c)", "sorts as fn:urgency", true)] {
						button {
							key: "{label}",
							r#type: "button",
							class: "inline-flex h-6 items-center gap-1.5 rounded-[var(--control-radius)] border border-border px-2 hover:bg-hover",
							onclick: move |_| {
								edit(snippet.to_string());
								if keyed {
									reorder(ctx, |keys| keys.insert(0, Sort { by: SortKey::Fn("urgency".into()), reversed: true }));
								}
							},
							Icon { glyph: Glyph::Plus, class: "size-3 text-ink-soft" }
							span { class: "text-mono-s text-chart-1", "{label}" }
							span { class: "text-body-s text-ink-soft", "{hint}" }
						}
					}
				}
			}
			div { class: "flex max-md:flex-col",
					div { class: "min-w-0 flex-1",
						ScriptEditor {
							src: src.clone(),
							label: "Lens script",
							placeholder: "def keep(c):\n    return \"t:bug\" in c[\"labels\"]",
							error: lensed.as_ref().err().cloned(),
							fields: FIELDS.iter().map(|f| format!("c[\"{f}\"]")).collect::<Vec<_>>(),
							oninput: edit,
						}
					}
					div { class: "flex w-80 shrink-0 flex-col border-border-subtle px-1 py-1.5 max-md:w-full max-md:border-t md:border-l", aria_label: "Shown first",
						div { class: "flex items-center gap-1.5 px-1.5 pb-1",
							span { class: "text-overline text-ink-soft", if shown.is_some() { "top of {shown.as_ref().map_or(0, Vec::len)}" } else { "no cards" } }
							div { class: "flex-1" }
							if let Some(key) = &key {
								span { class: "text-mono-s text-chart-1", "{key}" }
							}
						}
						match &shown {
							Some(hits) => rsx! {
								for i in hits.iter().copied().take(5) {
									div { key: "{i}", class: "flex h-6 items-center gap-2 rounded-[var(--control-radius)] px-1.5 hover:bg-hover",
										span { class: "min-w-0 flex-1 truncate text-body-s text-ink", "{board.cards[i].title}" }
										span { class: "text-mono-s text-ink-faint", "#{board.cards[i].link.number()}" }
										span { class: "text-mono-s text-chart-1", "{value(i)}" }
									}
								}
							},
							None => rsx! {
								span { class: "px-1.5 pt-1 text-body-s text-ink-soft", "The board shows none while the script fails: the unscripted lens would show what this one leaves out." }
							},
						}
					}
				}
		}
	}
}

/// A computed key as a cell shows it.
fn said(value: &Computed) -> String {
	match value {
		Computed::Bool(b) => b.to_string(),
		Computed::Number(n) if n.fract() == 0.0 => format!("{n:.0}"),
		Computed::Number(n) => format!("{n:.2}").trim_end_matches('0').to_string(),
		Computed::Text(s) => s.clone(),
		Computed::Tuple(items) => format!("({})", items.iter().map(said).collect::<Vec<_>>().join(", ")),
	}
}
