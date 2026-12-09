// What the page shows before the client runs: its frame, empty, and in place of the dock how far the load is.
(() => {
	const frame = document.createElement("div");
	frame.className = "fixed inset-0 z-10 flex bg-background text-ink";
	frame.dataset.testid = "frame";
	frame.innerHTML = `
		<div class="hidden w-(--size-rail) shrink-0 border-r border-border-subtle bg-card p-2 md:block"><div class="flex h-9 items-center pl-2 text-h3">tedi</div></div>
		<div class="flex min-w-0 flex-1 flex-col">
			<div class="h-(--size-topbar) shrink-0 border-b border-border-subtle bg-muted"></div>
			<div class="flex flex-1 flex-col items-center justify-center gap-8 text-primary-ink">
				<span data-slot="logo" aria-hidden="true" class="hidden h-11 [[data-mark]_&]:block" style="background-color:currentColor;mask:var(--brand-mark) center/contain no-repeat;aspect-ratio:var(--brand-aspect,1)"></span>
				<div role="progressbar" aria-label="Loading" aria-valuenow="0" class="flex w-48 max-w-[60%] flex-col items-center gap-6">
					<div class="h-px w-full overflow-hidden bg-border"><div class="h-full bg-current" style="width:0"></div></div>
					<span class="pl-[0.2em] text-mono-s tracking-[0.2em] text-ink-soft">0%</span>
				</div>
			</div>
		</div>`;
	const bar = frame.querySelector("[role]");
	document.documentElement.append(frame); // the body isn't parsed yet
	requestAnimationFrame(() => {
		// the first frame: the theme's sheet has loaded
		document.documentElement.toggleAttribute("data-mark", !!getComputedStyle(frame).getPropertyValue("--brand-mark"));
	});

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
	const draw = () => {
		const now = performance.now();
		const at = stages.findLastIndex((s) => s in began);
		let left = 0;
		for (const [i, stage] of stages.entries()) {
			if (i < at) continue; // over
			const spent = i === at ? now - began[stage] : 0;
			const done = i === at && stage === "client" ? part : 0;
			left += done > 0 ? (spent * (1 - done)) / done : Math.max(Number(kept?.getItem(`tedi:took:${stage}`) ?? 0) - spent, spent / 2); // the client's `estimate` alike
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
	window.fetch = async (input, init) => {
		const url = new URL(input instanceof Request ? input.url : input, location).href;
		if (early.has(url)) {
			const response = early.get(url);
			early.delete(url);
			return response;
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
	};
})();
