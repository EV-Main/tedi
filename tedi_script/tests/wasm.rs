//! The browser runs a view's script.
#![cfg(target_arch = "wasm32")]

use tedi_script::{Badge, Event, Program, Role};
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test]
fn a_view_runs_in_the_browser() {
	let p = Program::load("def on_changed(ctx):\n    ctx.badge(len([c for c in ctx.cards() if c['open']]))\n", Role::View).unwrap();
	let cards = || -> Option<tedi_script::Cards> { Some(Box::new(|_| Ok(serde_json::json!([{"open": true}, {"open": false}, {"open": true}])))) };
	let writes = p.call(Event::OnChanged, Default::default(), cards()).unwrap();
	assert_eq!(writes.badges.get(&None), Some(&Badge::Count(2)));
	let forever = Program::load("def on_changed(ctx):\n    for i in range(1000000000):\n        pass\n", Role::View).unwrap();
	assert!(forever.call(Event::OnChanged, Default::default(), cards()).is_err());
}

#[wasm_bindgen_test]
fn a_lens_runs_in_the_browser() {
	let lens = || Role::Lens {
		me: Some("ann".into()),
		now: "2026-12-08T00:00:00Z".into(),
	};
	assert!(Program::load("def on_seen(ctx):\n    pass\n", lens()).is_err());
	let p = Program::load(
		"def keep(c):\n    return me in c['assignees']\ndef urgency(c):\n    return c['importance'] / c['hours']\n",
		lens(),
	)
	.unwrap();
	assert_eq!(p.apply("keep", &serde_json::json!({"assignees": ["ann"]})), Ok(serde_json::json!(true)));
	assert_eq!(p.apply("urgency", &serde_json::json!({"importance": 6, "hours": 3})), Ok(serde_json::json!(2.0)));
}
