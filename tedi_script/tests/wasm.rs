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
