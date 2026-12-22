// What the page shows before the client runs: its frame, empty, and in place of the dock how far the load is.
(() => {
	const FAINT = "var(--ink-faint)";
	const days = [[14, 29, FAINT], [24, 29, "#F59E0B"], [34, 29, FAINT], [44, 29, "#3B82F6"], [14, 38, FAINT], [24, 38, FAINT], [34, 38, "#A855F7"], [44, 38, FAINT], [14, 47, "#F59E0B"], [24, 47, FAINT], [34, 47, FAINT]];
	// shell.rs's `Mark`
	const mark = (cls) => `<svg viewBox="0 0 64 64" aria-hidden="true" class="${cls}"><rect x="8" y="12" width="48" height="44" rx="8" fill="none" stroke-width="2.5" class="stroke-ink-faint"/><line x1="8" y1="24" x2="56" y2="24" stroke-width="2.5" class="stroke-ink-faint"/><rect x="19" y="7" width="4" height="10" rx="2" class="fill-ink"/><rect x="41" y="7" width="4" height="10" rx="2" class="fill-ink"/>${days.map(([x, y, fill]) => `<rect x="${x}" y="${y}" width="6" height="6" rx="1.5" style="fill:${fill}"/>`).join("")}<rect x="42" y="45" width="10" height="9" rx="2.5" fill="#22C55E"/><path d="M44.5 49.5 L46.5 51.5 L49.5 47.5" fill="none" stroke="#0B0C0E" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
	const frame = document.createElement("div");
	frame.className = "fixed inset-0 z-10 flex bg-background text-ink";
	frame.dataset.testid = "frame";
	frame.innerHTML = `
		<div class="hidden w-(--size-rail) shrink-0 border-r border-border-subtle bg-card p-2 md:block"><div class="flex h-9 items-center gap-1.25 pl-2 text-h3">${mark("block size-5.5 shrink-0")}tedi</div></div>
		<div class="flex min-w-0 flex-1 flex-col">
			<div class="h-(--size-topbar) shrink-0 border-b border-border-subtle bg-muted"></div>
			<div class="flex flex-1 flex-col items-center justify-center gap-8 text-primary-ink">
				<div data-slot="logo">${mark("block size-14")}</div>
				<div role="progressbar" aria-label="Loading" aria-valuenow="0" class="flex w-48 max-w-[60%] flex-col items-center gap-6">
					<div class="h-px w-full overflow-hidden bg-border"><div class="h-full bg-current" style="width:0"></div></div>
					<span class="pl-[0.2em] text-mono-s tracking-[0.2em] text-ink-soft">0%</span>
				</div>
			</div>
		</div>`;
	const bar = frame.querySelector("[role]");
	document.documentElement.append(frame); // the body isn't parsed yet

	// a load's stages; each is guessed to take what it took the last time, unless the part of it done tells how long the rest takes
	const stages = ["page", "client", "start", "board", "cards"];
	const began = { page: 0 }; // by the page's clock
	let part = 0; // of the client's bytes
	const kept = (() => {
		try {
			return localStorage;
		} catch {
			return null; // withheld by the browser: no load before this one is known
		}
	})();
	// the client's `estimate` alike
	const guess = (took, spent, now) => (took > 0 ? Math.max(took - spent, (took * took) / (2 * (took + spent))) : (now * now) / (2 * (now + spent)));
	const draw = () => {
		const now = performance.now();
		const at = stages.findLastIndex((s) => s in began);
		let left = 0;
		for (const [i, stage] of stages.entries()) {
			if (i < at) continue; // over
			const spent = i === at ? now - began[stage] : 0;
			const done = i === at && stage === "client" ? part : 0;
			left += done > 0 ? (spent * (1 - done)) / done : guess(Number(kept?.getItem(`tedi:took:${stage}`) ?? 0), spent, now);
		}
		const percent = Math.min(99, Math.floor((100 * now) / (now + left))); // 100 is the view
		bar.ariaValueNow = percent;
		bar.lastElementChild.textContent = `${percent}%`;
		bar.querySelector("[style]").style.width = `${percent}%`;
	};
	draw();
	const ticking = setInterval(draw, 50);

	const failed = (why) => {
		clearInterval(ticking);
		const said = document.createElement("p");
		said.role = "alert";
		said.className = "max-w-sm text-center text-body-s text-accent-error";
		said.textContent = `The board didn't start: ${why}`;
		bar.replaceWith(said);
	};
	const starting = new AbortController();
	addEventListener("unhandledrejection", (e) => failed(e.reason), { signal: starting.signal });
	addEventListener("error", (e) => failed(e.message ?? `${e.target.src ?? e.target.href} didn't load`), { signal: starting.signal, capture: true });
	window.loading = {
		/** When it did, by the page's clock. */
		started() {
			began.board = performance.now();
			if (!("start" in began)) throw new Error("the client ran before all of it was here");
			for (const [i, stage] of stages.slice(0, 3).entries()) kept?.setItem(`tedi:took:${stage}`, began[stages[i + 1]] - began[stage]);
			clearInterval(ticking);
			starting.abort();
			frame.remove();
			return began.board;
		},
	};

	// asked for along with the client, which takes them over; the board, the most of it, is the client's to ask for, in the order of what it shows
	const base = new URL("..", document.currentScript.src);
	const fetched = window.fetch.bind(window);
	const early = new Map(["changes", "setup", "library"].map((path) => [new URL(`api/${path}`, base).href, fetched(new URL(`api/${path}`, base))]));
	// the board as the last load first read it, which this one most likely reads first too: a guess the client's own read takes or lets go,
	// asked once the client's bytes are in, so the two don't share the line
	const board = new URL("api/board", base).href;
	let [ahead, asked] = [null, false];
	const readAhead = () => {
		const first = kept?.getItem("tedi:board");
		if (!first || asked) return;
		ahead = { body: first, letGo: new AbortController() };
		ahead.response = fetched(board, { method: "POST", headers: { "content-type": "application/json", "x-request-client": "dioxus" }, body: first, signal: ahead.letGo.signal });
		ahead.response.catch(() => {}); // a guess failing fails no page: the client's read tells it, if it takes this one
	};
	window.fetch = async (input, init) => {
		const url = new URL(input instanceof Request ? input.url : input, location).href;
		if (early.has(url)) {
			const response = early.get(url);
			early.delete(url);
			return response;
		}
		if (url === board) {
			asked = true;
			[input, init] = [input instanceof Request ? input : new Request(input, init), undefined]; // read here, and sent as it was
			const body = await input.clone().text();
			if (JSON.parse(body).held.length === 0) kept?.setItem("tedi:board", body); // a page's first read: none held yet
			const guessed = ahead;
			ahead = null;
			if (guessed?.body === body) return guessed.response;
			guessed?.letGo.abort();
		}
		const response = await fetched(input, init);
		if (new URL(url).pathname.endsWith(".wasm")) {
			began.client = performance.now();
			// a page of an earlier deploy names a client that is gone: once, the page as it is now
			if (response.status === 404 && !sessionStorage.getItem("tedi:stale")) {
				sessionStorage.setItem("tedi:stale", "1");
				location.reload();
			}
			if (response.ok) {
				sessionStorage.removeItem("tedi:stale");
				count(response.clone());
			}
		}
		return response;
	};
	/** `x-bytes`, which survives a proxy's compression; a dev server tells the length only. */
	const count = async ({ headers, url, body }) => {
		const of = Number(headers.get("x-bytes") ?? (headers.has("content-encoding") ? Number.NaN : headers.get("content-length")));
		if (!(of > 0)) throw new Error(`${url} doesn't say how long it is`);
		const reader = body.getReader();
		for (let loaded = 0, read; !(read = await reader.read()).done; ) {
			loaded += read.value.length;
			part = loaded / of;
		}
		began.start = performance.now();
		readAhead();
	};
})();
