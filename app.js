// Boots the Rust/WebAssembly renderer and feeds it live GitHub API data.
// Nothing about any account is baked in: the username is derived from the URL
// (github.io subdomain, ?user=…, or the last account loaded in this browser).

const WASM_URL = "gh_live.wasm";
// Refreshed every 3 hours by .github/workflows/snapshot.yml when the rendered fields
// change. Same origin, so it costs no API budget and still holds real data when
// the live API refuses.
const MIRROR_URL = "snapshot.json";
const API = "https://api.github.com";
const REFRESH_MS = 5 * 60 * 1000;
const TICK_MS = 30 * 1000;
const CACHE_TTL = 10 * 60 * 1000;

const root = document.getElementById("root");
let tickerStart = 0;
let wasm = null;
let lastPayload = null;
let inFlight = false;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function resolveUser() {
  const q = new URLSearchParams(location.search).get("user");
  if (q) return q.trim().replace(/^@/, "");
  const host = location.hostname;
  if (host.endsWith(".github.io")) return host.split(".")[0];
  try {
    const remembered = localStorage.getItem("ghlive:last-user");
    if (remembered) return remembered;
  } catch (_) {}
  return "octocat";
}

const user = resolveUser();

function store(k, v) {
  try {
    localStorage.setItem(k, v);
  } catch (_) {}
}
function forget(k) {
  try {
    localStorage.removeItem(k);
  } catch (_) {}
}
function load(k) {
  try {
    return localStorage.getItem(k);
  } catch (_) {
    return null;
  }
}

// Counted once per page load, not on every repaint.
let visits = 0;

function countVisit() {
  const key = "ghlive:visits:" + user;
  const n = (parseInt(load(key) || "0", 10) || 0) + 1;
  store(key, String(n));
  return n;
}

const rate = { limit: 0, remaining: 0, reset: 0, pages: 0 };

function blockedUntil() {
  return parseInt(load("ghlive:blocked:" + user) || "0", 10) || 0;
}

function isRateLimited(message) {
  return rate.remaining === 0 || /rate limit|api rate/i.test(message || "");
}

async function loadMirror() {
  try {
    const res = await fetch(MIRROR_URL, { cache: "no-cache" });
    if (!res.ok) return null;
    const data = await res.json();
    if (!data || !data.profile || !data.profile.login) return null;
    // The mirror is one account's snapshot; never pass it off as another user.
    if (data.profile.login.toLowerCase() !== user.toLowerCase()) return null;
    return {
      profile: data.profile,
      repos: data.repos || [],
      events: data.events || [],
      syncedAt: data.syncedAt || 0,
    };
  } catch (_) {
    return null;
  }
}

async function getJSON(path) {
  const res = await fetch(API + path, {
    headers: { Accept: "application/vnd.github+json" },
    cache: "no-store",
  });
  const limit = res.headers.get("x-ratelimit-limit");
  const remaining = res.headers.get("x-ratelimit-remaining");
  const reset = res.headers.get("x-ratelimit-reset");
  if (limit) rate.limit = parseInt(limit, 10) || 0;
  if (remaining !== null) rate.remaining = parseInt(remaining, 10) || 0;
  if (reset) rate.reset = parseInt(reset, 10) || 0;

  if (!res.ok) {
    let detail = res.statusText || "request failed";
    try {
      const body = await res.json();
      if (body && body.message) detail = body.message;
    } catch (_) {}
    throw new Error(detail + " (HTTP " + res.status + ")");
  }
  return res.json();
}

async function fetchAll() {
  const profile = await getJSON("/users/" + encodeURIComponent(user));
  const repos = [];
  rate.pages = 0;
  for (let page = 1; page <= 3; page++) {
    const chunk = await getJSON(
      "/users/" +
        encodeURIComponent(user) +
        "/repos?per_page=100&sort=pushed&type=owner&page=" +
        page
    );
    rate.pages++;
    repos.push(...chunk);
    if (chunk.length < 100) break;
    await sleep(60);
  }
  let events = [];
  try {
    events = await getJSON(
      "/users/" + encodeURIComponent(user) + "/events/public?per_page=100"
    );
  } catch (_) {
    events = [];
  }
  return { profile, repos, events };
}

function payloadFrom(data, extra) {
  return Object.assign(
    {
      user: data.profile || {},
      repos: data.repos || [],
      events: data.events || [],
      now: Date.now(),
      synced_at: data.syncedAt || Date.now(),
      cached: false,
      visits: visits,
      error: "",
      rate_limit: rate.limit,
      rate_remaining: rate.remaining,
      rate_reset: rate.reset,
      pages: rate.pages,
      wasm_kb: wasm ? Math.round(wasm.bytes / 1024) : 0,
    },
    extra || {}
  );
}

function pickNewest(a, b) {
  const options = [a, b].filter((d) => d && d.profile && d.profile.login);
  if (!options.length) return null;
  options.sort((x, y) => (y.syncedAt || 0) - (x.syncedAt || 0));
  return options[0];
}

function paint(payload) {
  lastPayload = payload;
  const json = JSON.stringify(payload);
  const bytes = new TextEncoder().encode(json);
  const ptr = wasm.exports.alloc(bytes.length);
  new Uint8Array(wasm.exports.memory.buffer, ptr, bytes.length).set(bytes);
  const outPtr = wasm.exports.render(ptr, bytes.length);
  wasm.exports.dealloc(ptr, bytes.length);
  const len = wasm.exports.result_len();
  const view = new Uint8Array(wasm.exports.memory.buffer, outPtr, len);
  root.innerHTML = new TextDecoder().decode(view);

  queueMicrotask(() => {
    const track = root.querySelector(".ticker-track");
    if (track && track.children.length) {
      track.innerHTML += track.innerHTML; // seamless marquee loop
      // Keep the marquee mid-flow when the page repaints, instead of snapping
      // back to the start every half minute.
      if (!tickerStart) tickerStart = performance.now();
      const seconds = parseFloat(getComputedStyle(track).animationDuration) || 52;
      const elapsed = (performance.now() - tickerStart) / 1000;
      track.style.animationDelay = "-" + (elapsed % seconds).toFixed(2) + "s";
    }
    const p = payload.user || {};
    const name = (p.name || "").trim() || p.login || user;
    document.title = name + " (@" + (p.login || user) + ") — live GitHub";
  });
}

async function refresh(force) {
  if (inFlight) return;
  inFlight = true;
  const cachedRaw = load("ghlive:data:" + user);
  let cached = null;
  if (cachedRaw) {
    try {
      cached = JSON.parse(cachedRaw);
    } catch (_) {}
  }

      if (!force && cached && cached.profile && Date.now() - (cached.syncedAt || 0) < CACHE_TTL) {
    paint(
      payloadFrom(Object.assign({}, cached, { syncedAt: cached.syncedAt }), {
        cached: true,
      })
    );
  }

  // After a 403 the window stays closed for up to an hour. Do not spend the
  // rest of the page load collecting the same rejection.
  if (!force && blockedUntil() > Date.now()) {
    const mirror = await loadMirror();
    const source = pickNewest(cached, mirror);
    if (source) {
      paint(
        payloadFrom(source, {
          cached: source !== mirror,
          mirror: source === mirror,
          mirror_at: source === mirror ? mirror.syncedAt : 0,
          error:
            "This network has used its anonymous budget. Live data resumes when GitHub resets the window (" +
            (rate.reset
              ? new Date(rate.reset * 1000).toLocaleTimeString()
              : "usually within the hour") +
            ").",
        })
      );
      inFlight = false;
      return;
    }
    // Nothing to show from cache or mirror: fall through and let the API answer.
  }

  try {
    const fresh = await fetchAll();
    const record = {
      profile: fresh.profile,
      repos: fresh.repos,
      events: fresh.events,
      syncedAt: Date.now(),
    };
    store("ghlive:data:" + user, JSON.stringify(record));
    store("ghlive:last-user", user);
    forget("ghlive:blocked:" + user);
    paint(payloadFrom(record));
    root.classList.remove("is-error");
  } catch (err) {
    const message = err && err.message ? err.message : String(err);
    if (isRateLimited(message) && !force) {
      const until = rate.reset ? rate.reset * 1000 + 60_000 : Date.now() + 15 * 60 * 1000;
      store("ghlive:blocked:" + user, String(until));
    }
    const mirror = await loadMirror();
    const source = pickNewest(cached, mirror);
    if (source) {
      paint(
        payloadFrom(source, {
          cached: source !== mirror,
          mirror: source === mirror,
          mirror_at: source === mirror ? mirror.syncedAt : 0,
          synced_at: source.syncedAt || 0,
          error: message,
        })
      );
      root.classList.remove("is-error");
    } else {
      paint({
        user: { login: user },
        repos: [],
        events: [],
        now: Date.now(),
        synced_at: 0,
        cached: false,
        visits: visits,
        error: message,
        rate_limit: rate.limit,
        rate_remaining: rate.remaining,
        rate_reset: rate.reset,
        pages: rate.pages,
        wasm_kb: wasm ? Math.round(wasm.bytes / 1024) : 0,
      });
      root.classList.add("is-error");
    }
  } finally {
    inFlight = false;
  }
}

function wire() {
  root.addEventListener("click", (e) => {
    const btn = e.target.closest("[data-retry]");
    if (btn) {
      e.preventDefault();
      btn.disabled = true;
      btn.textContent = "refreshing…";
      refresh(true);
    }
  });

  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState !== "visible" || !lastPayload) return;
    if (Date.now() - (lastPayload.synced_at || 0) > 60 * 1000) refresh(false);
  });

  setInterval(() => {
    if (document.visibilityState !== "visible") return;
    refresh(false);
  }, REFRESH_MS);

  // Keep "3 min ago" honest without another API call.
  setInterval(() => {
    if (!lastPayload || document.visibilityState !== "visible") return;
    paint(Object.assign({}, lastPayload, { now: Date.now() }));
  }, TICK_MS);
}

async function boot() {
  try {
    const res = await fetch(WASM_URL, { cache: "no-cache" });
    if (!res.ok) throw new Error("could not load " + WASM_URL);
    const buf = await res.arrayBuffer();
    const { instance } = await WebAssembly.instantiate(buf, {});
    wasm = { exports: instance.exports, bytes: buf.byteLength };
    visits = countVisit();
    wire();
    await refresh(false);
  } catch (err) {
    const message = err && err.message ? err.message : String(err);
    root.innerHTML =
      '<div class="page"><div class="notice"><strong>The renderer did not boot.</strong> ' +
      message.replace(/[<>&]/g, "") +
      "</div></div>";
  }
}

boot();
