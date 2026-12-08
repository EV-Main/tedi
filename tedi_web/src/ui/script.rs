//! Starlark being written (Figma: LensScript's editor): highlighted under a transparent field, each line numbered,
//! the line an error names marked, and what `fields` names inserted at the caret.

use dioxus::{prelude::*, web::WebEventExt as _};
use wasm_bindgen::JsCast as _;

use super::{
	editor::{keep_focus, type_in},
	icons::{Glyph, Icon},
};

const KEYWORDS: [&str; 18] = [
	"def", "return", "if", "elif", "else", "for", "in", "not", "and", "or", "lambda", "pass", "break", "continue", "True", "False", "None", "load",
];

//#[codestyle::skip(swappable-args)]
#[component]
pub(super) fn ScriptEditor(
	src: String,
	label: String,
	#[props(default)] placeholder: String,
	error: Option<String>,
	#[props(default)] fields: Vec<String>,
	oninput: EventHandler<String>,
) -> Element {
	let mut area = use_signal(|| None::<web_sys::HtmlTextAreaElement>);
	let failing = error.as_deref().and_then(line_of);
	let said = error
		.as_deref()
		.map(|e| e.lines().find_map(|l| l.split_once("error: ").map(|(_, why)| why)).unwrap_or(e).to_string()); // past a traceback, what failed
	rsx! {
		div { class: "flex flex-col",
			div { class: "relative font-mono text-mono",
				pre { aria_hidden: "true", class: "pointer-events-none m-0 py-2 pr-2 break-all whitespace-pre-wrap text-ink",
					for (i , line) in src.split('\n').enumerate() {
						div { key: "{i}", class: if failing == Some(i + 1) { "relative min-h-4 bg-accent-error/14 pl-10" } else { "relative min-h-4 pl-10" },
							span { class: if failing == Some(i + 1) { "absolute left-0 w-8 pr-2 text-right text-accent-error" } else { "absolute left-0 w-8 pr-2 text-right text-ink-faint" }, "{i + 1}" }
							for (j , (class , text)) in tokens(line).into_iter().enumerate() {
								span { key: "{j}", class, "{text}" }
							}
						}
					}
				}
				textarea {
					class: "absolute inset-0 h-full w-full resize-none overflow-hidden bg-transparent py-2 pr-2 pl-10 break-all whitespace-pre-wrap text-transparent caret-ink outline-none placeholder:text-ink-faint",
					aria_label: label,
					spellcheck: "false",
					placeholder,
					value: src.clone(),
					onmounted: move |e| area.set(Some(e.as_web_event().unchecked_into())),
					oninput: move |e: FormEvent| oninput.call(e.value()),
				}
			}
			if let Some(said) = said {
				div { class: "flex items-start gap-1.5 bg-accent-error/14 px-2.5 py-1 text-mono-s text-accent-error", role: "alert",
					Icon { glyph: Glyph::Alert, class: "mt-px size-3.5 shrink-0" }
					span { class: "break-all whitespace-pre-wrap",
						if let Some(n) = failing { "line {n} · " }
						"{said}"
					}
				}
			}
			if !fields.is_empty() {
				div { class: "flex flex-wrap items-center gap-1 border-t border-border-subtle px-2 py-1.5", onmousedown: keep_focus,
					span { class: "text-overline text-ink-soft", "insert" }
					for f in fields {
						button {
							key: "{f}",
							r#type: "button",
							class: "inline-flex h-5 items-center rounded-[var(--control-radius)] bg-secondary px-1.5 text-mono-s text-ink-mid hover:bg-hover hover:text-ink",
							onclick: {
								let f = f.clone();
								move |_| {
									if let Some(area) = area.peek().as_ref() {
										type_in(area, &f);
									}
								}
							},
							"{f}"
						}
					}
				}
			}
		}
	}
}

/// The line a Starlark error points at: its `--> name:line:col`.
fn line_of(error: &str) -> Option<usize> {
	let at = &error[error.find("--> ")? + 4..];
	at.split(':').nth(1)?.trim().parse().ok()
}

/// `line` cut into spans, each with the class it is drawn in.
// shortcut: a string or comment is read within its line; a triple-quoted string spanning lines is drawn as code past its first line
fn tokens(line: &str) -> Vec<(&'static str, String)> {
	let mut out: Vec<(&'static str, String)> = Vec::new();
	let mut rest = line;
	let mut after_def = false;
	while let Some(c) = rest.chars().next() {
		let (class, len) = match c {
			'#' => ("text-ink-faint", rest.len()),
			'"' | '\'' => {
				let mut escaped = false;
				let end = rest[1..]
					.char_indices()
					.find(|&(_, ch)| {
						let ends = ch == c && !escaped;
						escaped = ch == '\\' && !escaped;
						ends
					})
					.map_or(rest.len(), |(i, _)| i + 2);
				("text-positive-ink", end)
			}
			c if c.is_ascii_digit() => ("text-tint-orange", rest.find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '.').unwrap_or(rest.len())),
			c if c.is_alphabetic() || c == '_' => {
				let len = rest.find(|ch: char| !ch.is_alphanumeric() && ch != '_').unwrap_or(rest.len());
				let word = &rest[..len];
				let class = match () {
					_ if after_def => "text-chart-1",
					_ if KEYWORDS.contains(&word) => "text-tint-purple",
					_ => "",
				};
				after_def = word == "def";
				(class, len)
			}
			c => ("", c.len_utf8()),
		};
		match out.last_mut() {
			Some((held, text)) if *held == class && class.is_empty() => text.push_str(&rest[..len]),
			_ => out.push((class, rest[..len].to_string())),
		}
		rest = &rest[len..];
	}
	out
}
