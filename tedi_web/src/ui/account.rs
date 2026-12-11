//! The viewer's account: who signed in, their GitHub, and what of it is stored for them.

use dioxus::prelude::*;
use ev_lib::uikit_dioxus::{AccountMenu, AccountMenuLabels};

use super::{Ctx, card::ago, route::base};
use crate::api::{self, Account, Outcome};

#[component]
pub(super) fn AccountChip() -> Element {
	let ctx = use_context::<Ctx>();
	let account = use_resource(move || {
		_ = ctx.board.read(); // reread on every change announced: a pull's end is one
		async move { api::account().await }
	});
	match &*account.read() {
		None => rsx! { span { class: "text-body-s text-ink-soft", "…" } },
		Some(Err(e)) => rsx! { span { class: "text-body-s text-accent-error", title: "{e}", "account unavailable" } },
		Some(Ok(Account { view, scopes })) => rsx! {
			// shortcut: AccountMenu takes no side, so its content is put above its trigger from outside; until ev_lib's does
			div { class: "[&_[data-slot=dropdown-menu-content]]:top-auto [&_[data-slot=dropdown-menu-content]]:bottom-full [&_[data-slot=dropdown-menu-content]]:mt-0 [&_[data-slot=dropdown-menu-content]]:mb-1 [&_[data-slot=dropdown-menu-content]]:right-auto [&_[data-slot=dropdown-menu-content]]:left-0 relative",
			AccountMenu {
				account: view.clone(),
				switch_href: format!("{}/auth/login/github", base()),
				labels: AccountMenuLabels { manage_connection: "Add orgs or your own repos on {provider}".into(), ..Default::default() },
				on_sign_out: move |()| sign_out(),
				groups: (!scopes.is_empty()).then(|| rsx! {
					div { role: "group", aria_label: "Reached", class: "flex flex-col gap-0.5 px-2 py-1",
						span { class: "text-caption text-ink-soft", "Reached: stored here beside everyone else's, yours alone to see" }
						for s in scopes.iter() {
							div { key: "{s.scope}", class: "flex h-7 items-center gap-2",
								span { class: "text-mono text-ink", "{s.scope}" }
								span { class: "text-caption text-ink-soft", if s.repos.len() == 1 { "1 repo" } else { "{s.repos.len()} repos" } }
								div { class: "flex-1" }
								Ended { outcome: s.outcome.clone() }
							}
						}
					}
				}),
			}
			}
		},
	}
}

/// The session ends, and the page starts again signed out.
fn sign_out() {
	use web_sys::wasm_bindgen::JsCast as _;
	let window = web_sys::window().expect("a browser window");
	let init = web_sys::RequestInit::new();
	init.set_method("POST");
	let sent = window.fetch_with_str_and_init(&format!("{}/auth/logout", base()), &init);
	spawn(async move {
		let answer = wasm_bindgen_futures::JsFuture::from(sent).await.expect("the sign-out is sent to this origin");
		let answer: web_sys::Response = answer.dyn_into().expect("fetch answers a Response");
		assert!(answer.ok(), "signing out answered {}", answer.status());
		web_sys::window().expect("a browser window").location().reload().expect("a page reloads");
	});
}

/// How the last pull ended.
#[component]
fn Ended(outcome: Option<Outcome>) -> Element {
	match outcome {
		None => rsx! { span { class: "text-caption text-ink-faint", "not pulled yet" } },
		Some(Outcome { at, error: None }) => rsx! { span { class: "text-caption text-ink-soft", title: "{at}", "pulled {ago(at)}" } },
		Some(Outcome { at, error: Some(error) }) => rsx! { span { class: "max-w-60 truncate text-caption text-accent-error", title: "{at}: {error}", "{error}" } },
	}
}
