//! Live GitHub dashboard, compiled to `wasm32-unknown-unknown`.
//!
//! The browser only fetches JSON from the GitHub REST API and hands it to this
//! module. Everything else — parsing, aggregation, charts and markup — happens
//! here in Rust.

use serde::Deserialize;
use std::cell::RefCell;

thread_local! {
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buf: Vec<u8> = Vec::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

#[no_mangle]
pub extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    unsafe {
        let _ = Vec::from_raw_parts(ptr, 0, len);
    }
}

/// Parse the payload, render HTML, return the pointer of the result buffer.
#[no_mangle]
pub extern "C" fn render(ptr: *const u8, len: usize) -> u32 {
    let input = unsafe { std::slice::from_raw_parts(ptr, len) };
    let json = String::from_utf8_lossy(input).into_owned();
    let html = render_page(&json);
    OUT.with(|cell| {
        let mut buf = cell.borrow_mut();
        buf.clear();
        buf.reserve(html.len());
        buf.extend_from_slice(html.as_bytes());
        buf.as_ptr() as u32
    })
}

#[no_mangle]
pub extern "C" fn result_len() -> u32 {
    OUT.with(|cell| cell.borrow().len() as u32)
}

// ---------------------------------------------------------------------------
// Payload model (every field optional so a changing API never breaks the page)
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct Payload {
    user: User,
    repos: Vec<Repo>,
    events: Vec<Event>,
    now: u64,
    error: String,
    synced_at: u64,
    cached: bool,
    visits: u64,
    rate_limit: u64,
    rate_remaining: u64,
    rate_reset: u64,
    mirror_at: u64,
    mirror: bool,
    pages: u64,
    wasm_kb: u64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct User {
    login: String,
    name: String,
    avatar_url: String,
    html_url: String,
    bio: String,
    company: String,
    blog: String,
    location: String,
    twitter_username: String,
    followers: u64,
    following: u64,
    public_repos: u64,
    public_gists: u64,
    created_at: String,
    updated_at: String,
    hireable: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Repo {
    name: String,
    full_name: String,
    html_url: String,
    description: String,
    language: String,
    stargazers_count: u64,
    forks_count: u64,
    watchers_count: u64,
    open_issues_count: u64,
    size: u64,
    pushed_at: String,
    updated_at: String,
    created_at: String,
    topics: Vec<String>,
    fork: bool,
    archived: bool,
    homepage: String,
    default_branch: String,
    license: License,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct License {
    spdx_id: String,
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    repo: EventRepo,
    created_at: String,
    payload: EventPayload,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct EventRepo {
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct EventPayload {
    size: u64,
    action: String,
    ref_type: String,
    #[serde(rename = "ref")]
    git_ref: String,
    head: String,
    issue: IssueNum,
    pull_request: IssueNum,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct IssueNum {
    number: u64,
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Only ever emit http(s) or site-relative hrefs.
fn safe_url(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    let low = t.to_ascii_lowercase();
    if low.starts_with("https://") || low.starts_with("http://") || low.starts_with('/') {
        esc(t)
    } else if t.contains('.') && !t.contains(' ') && !t.contains(':') {
        esc(&format!("https://{}", t))
    } else {
        String::new()
    }
}

fn parse_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |from: usize, to: usize| -> i64 {
        let mut v = 0i64;
        for &c in &b[from..to] {
            if !c.is_ascii_digit() {
                return -1;
            }
            v = v * 10 + (c - b'0') as i64;
        }
        v
    };
    let (y, mo, d) = (num(0, 4), num(5, 7), num(8, 10));
    let (h, mi, se) = (num(11, 13), num(14, 16), num(17, 19));
    if y < 0 || mo < 1 || mo > 12 || d < 1 || d > 31 || h < 0 || mi < 0 || se < 0 {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn ago(from_ts: i64, now: i64) -> String {
    let d = now - from_ts;
    if d < 0 {
        return "just now".into();
    }
    match d {
        0..=44 => "just now".into(),
        45..=2699 => format!("{} min ago", (d / 60).max(1)),
        2700..=86399 => format!("{} h ago", d / 3600),
        86400..=2591999 => format!("{} d ago", d / 86400),
        2592000..=31535999 => format!("{} mo ago", d / 2592000),
        _ => format!("{} y ago", d / 31536000),
    }
}

fn date_label(iso: &str) -> String {
    match parse_iso(iso) {
        Some(ts) => {
            let (y, m, d) = civil_from_days(ts.div_euclid(86400));
            format!("{} {:02}, {}", MONTHS[(m - 1) as usize], d, y)
        }
        None => "—".into(),
    }
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=999_999 => format!("{:.1}k", n as f64 / 1000.0),
        _ => format!("{:.1}m", n as f64 / 1_000_000.0),
    }
}

fn hsl_hex(h: f64, s: f64, l: f64) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    format!("#{:02x}{:02x}{:02x}", to(r1), to(g1), to(b1))
}

fn lang_color(lang: &str) -> String {
    let hex = match lang {
        "Rust" => "#dea584",
        "TypeScript" => "#3178c6",
        "JavaScript" => "#f1e05a",
        "Python" => "#3572A5",
        "Go" => "#00ADD8",
        "C" => "#555555",
        "C++" => "#f34b7d",
        "C#" => "#178600",
        "Java" => "#b07219",
        "Kotlin" => "#A97BFF",
        "Swift" => "#F05138",
        "Dart" => "#00B4AB",
        "Ruby" => "#701516",
        "PHP" => "#4F5D95",
        "Shell" => "#89e051",
        "HTML" => "#e34c26",
        "CSS" => "#563d7c",
        "SCSS" => "#c6538c",
        "Vue" => "#41b883",
        "Svelte" => "#ff3e00",
        "Astro" => "#ff5a03",
        "Lua" => "#000080",
        "Zig" => "#ec915c",
        "Nim" => "#ffc200",
        "Elixir" => "#6e4a7e",
        "Erlang" => "#B83998",
        "Haskell" => "#5e5086",
        "OCaml" => "#ef7a08",
        "Scala" => "#c22d40",
        "R" => "#198CE7",
        "Julia" => "#a270ba",
        "Haxe" => "#df7900",
        "Nix" => "#7e7eff",
        "Dockerfile" => "#384d54",
        "Makefile" => "#427819",
        "Assembly" => "#6E4C13",
        "GLSL" => "#5686a5",
        "Solidity" => "#AA6746",
        "TeX" => "#3D6117",
        "Jupyter Notebook" => "#DA5B0B",
        "MDX" => "#fcb32c",
        _ => {
            let h = lang.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
            return hsl_hex((h % 360) as f64, 0.58, 0.52);
        }
    };
    hex.to_string()
}

// ---------------------------------------------------------------------------
// Aggregation
// ---------------------------------------------------------------------------

struct Agg {
    stars: u64,
    forks: u64,
    issues: u64,
    size_kb: u64,
    /// (language, repo count, stars) sorted by repo count
    langs: Vec<(String, u64, u64)>,
    last_push: Option<i64>,
    top_repo: Option<usize>,
    freshest: Option<usize>,
    forked: u64,
    archived: u64,
    topics: u64,
}

fn aggregate(repos: &[Repo]) -> Agg {
    let mut a = Agg {
        stars: 0,
        forks: 0,
        issues: 0,
        size_kb: 0,
        langs: Vec::new(),
        last_push: None,
        top_repo: None,
        freshest: None,
        forked: 0,
        archived: 0,
        topics: 0,
    };
    for (i, r) in repos.iter().enumerate() {
        a.stars += r.stargazers_count;
        a.forks += r.forks_count;
        a.issues += r.open_issues_count;
        a.size_kb += r.size;
        if r.fork {
            a.forked += 1;
        }
        if r.archived {
            a.archived += 1;
        }
        a.topics += r.topics.len() as u64;

        if a.top_repo.map_or(true, |t| r.stargazers_count > repos[t].stargazers_count) {
            a.top_repo = Some(i);
        }

        let pushed = parse_iso(&r.pushed_at).or_else(|| parse_iso(&r.updated_at));
        if let Some(ts) = pushed {
            if a.last_push.map_or(true, |cur| ts > cur) {
                a.last_push = Some(ts);
                a.freshest = Some(i);
            }
        }

        let lang = if r.language.trim().is_empty() {
            "Other".to_string()
        } else {
            r.language.clone()
        };
        match a.langs.iter_mut().find(|(l, _, _)| *l == lang) {
            Some(entry) => {
                entry.1 += 1;
                entry.2 += r.stargazers_count;
            }
            None => a.langs.push((lang, 1, r.stargazers_count)),
        }
    }
    a.langs.sort_by(|x, y| y.1.cmp(&x.1).then(y.2.cmp(&x.2)));
    a
}

fn repo_order(repos: &[Repo]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..repos.len()).collect();
    idx.sort_by(|&x, &y| {
        repos[y]
            .stargazers_count
            .cmp(&repos[x].stargazers_count)
            .then_with(|| {
                let px = parse_iso(&repos[x].pushed_at).unwrap_or(0);
                let py = parse_iso(&repos[y].pushed_at).unwrap_or(0);
                py.cmp(&px)
            })
    });
    idx
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn panel(title: &str, body: &str, extra: &str) -> String {
    format!(
        "<section class=\"panel {}\"><h2 class=\"panel-title\">{}</h2><div class=\"panel-body\">{}</div></section>",
        extra, title, body
    )
}

fn stat(label: &str, value: &str, note: &str) -> String {
    format!(
        "<div class=\"stat\"><span class=\"stat-value\">{}</span><span class=\"stat-label\">{}</span><span class=\"stat-note\">{}</span></div>",
        value, label, note
    )
}

/// The REST API returns `null` for plenty of optional fields (license,
/// language, hireable, homepage...). Dropping those keys lets every struct
/// fall back to its own default instead of failing the whole parse.
fn strip_nulls(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(map) => {
            map.retain(|_, val| !val.is_null());
            for (_, val) in map.iter_mut() {
                strip_nulls(val);
            }
        }
        serde_json::Value::Array(items) => {
            for val in items.iter_mut() {
                strip_nulls(val);
            }
        }
        _ => {}
    }
}

fn parse_payload(json: &str) -> Payload {
    let mut value: serde_json::Value = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(_) => return Payload::default(),
    };
    strip_nulls(&mut value);
    serde_json::from_value(value).unwrap_or_default()
}

fn render_page(json: &str) -> String {
    let p = parse_payload(json);
    let now = (p.now / 1000) as i64;
    let synced = (p.synced_at / 1000) as i64;
    let agg = aggregate(&p.repos);
    let mut h = String::with_capacity(48_000);

    h.push_str("<div class=\"page\">");
    h.push_str(&masthead(&p.user, now));
    h.push_str(&ticker(&p.events, now));

    if !p.error.is_empty() {
        let head = if p.mirror {
            "Live API unavailable — showing the site mirror."
        } else {
            "GitHub API said no."
        };
        h.push_str(&format!(
            "<div class=\"notice\" role=\"alert\"><strong>{}</strong> {} <button class=\"btn btn-small\" data-retry>Try again</button></div>",
            head,
            esc(&p.error)
        ));
    }

    h.push_str(&format!(
        "<div class=\"strip\">{}{}{}{}{}{}</div>",
        stat("repos", &thousands(p.user.public_repos), "public"),
        stat("stars earned", &thousands(agg.stars), "across all repos"),
        stat("forks", &thousands(agg.forks), "by other people"),
        stat("followers", &thousands(p.user.followers), "watching you"),
        stat("languages", &thousands(agg.langs.len() as u64), "distinct"),
        stat("code size", &format!("{} MB", (agg.size_kb / 1024).max(1)), "git objects"),
    ));

    h.push_str("<div class=\"layout\"><main class=\"col-main\">");
    h.push_str(&spotlight(&p.repos, &agg, now));
    h.push_str(&languages_panel(&agg, p.user.public_repos));
    h.push_str(&repos_panel(&p.repos, now));
    h.push_str("</main><aside class=\"col-side\">");
    h.push_str(&activity_panel(&p.events, now));
    h.push_str(&chart_panel(&p.events, now));
    h.push_str(&status_panel(&p, now, synced, &agg));
    h.push_str(&links_panel(&p.user));
    h.push_str("</aside></div>");
    h.push_str(&footer(&p, now, synced, agg.langs.len() as u64));
    h.push_str("</div>");
    h
}

fn masthead(u: &User, now: i64) -> String {
    let display = if u.name.trim().is_empty() {
        u.login.clone()
    } else {
        u.name.clone()
    };
    let mut facts = String::new();
    let mut push_fact = |key: &str, value: String| {
        facts.push_str(&format!(
            "<li><span class=\"fact-key\">{}</span><span class=\"fact-value\">{}</span></li>",
            key, value
        ));
    };
    if !u.location.trim().is_empty() {
        push_fact("based in", esc(&u.location));
    }
    if !u.company.trim().is_empty() {
        let name = u.company.trim_start_matches('@');
        push_fact(
            "works at",
            format!(
                "<a href=\"https://github.com/{}\" rel=\"noopener\">{}</a>",
                esc(name),
                esc(u.company.trim())
            ),
        );
    }
    if let Some(ts) = parse_iso(&u.created_at) {
        let years = (now - ts) as f64 / 31_536_000.0;
        push_fact(
            "on github since",
            format!("{} ({}y)", date_label(&u.created_at), years.floor() as i64),
        );
    }
    let joined = if facts.is_empty() {
        String::new()
    } else {
        format!("<ul class=\"facts\">{}</ul>", facts)
    };

    let bio = if u.bio.trim().is_empty() {
        "This account has no bio yet. The repos below do the talking.".to_string()
    } else {
        esc(&u.bio)
    };

    let hire = if u.hireable {
        "<span class=\"chip chip-hire\">open to work</span>"
    } else {
        ""
    };

    let mut web = String::new();
    if !u.blog.trim().is_empty() {
        let href = safe_url(&u.blog);
        if !href.is_empty() {
            let label = u.blog.trim().trim_start_matches("https://").trim_start_matches("http://");
            web.push_str(&format!(
                "<a class=\"btn\" href=\"{}\" rel=\"me noopener\">website</a>",
                href
            ));
            let _ = label;
        }
    }
    if !u.twitter_username.trim().is_empty() {
        web.push_str(&format!(
            "<a class=\"btn\" href=\"https://twitter.com/{}\" rel=\"me noopener\">@{}</a>",
            esc(&u.twitter_username),
            esc(&u.twitter_username)
        ));
    }
    web.push_str(&format!(
        "<a class=\"btn btn-ghost\" href=\"{}\" rel=\"me noopener\">github profile</a>",
        safe_url(&u.html_url)
    ));

    format!(
        "<header class=\"masthead\">\
           <div class=\"masthead-shine\"></div>\
           <a class=\"avatar\" href=\"{profile}\" rel=\"me noopener\"><img src=\"{avatar}\" alt=\"Avatar of {login}\" width=\"112\" height=\"112\"></a>\
           <div class=\"ident\">\
             <p class=\"eyebrow\">{eyebrow}</p>\
             <h1>{name}<span class=\"at\">@{login}</span></h1>\
             <p class=\"bio\">{bio}</p>\
             {joined}\
             <div class=\"masthead-actions\">{hire}{web}</div>\
           </div>\
         </header>",
        profile = safe_url(&u.html_url),
        avatar = safe_url(&u.avatar_url),
        login = esc(&u.login),
        eyebrow = "GitHub, live — no copy, no cache of my own",
        name = esc(&display),
        bio = bio,
        joined = joined,
        hire = hire,
        web = web
    )
}

fn ticker(events: &[Event], now: i64) -> String {
    let mut items = String::new();
    for e in events.iter().take(14) {
        let (verb, extra) = describe_event(e);
        let when = parse_iso(&e.created_at).map(|t| ago(t, now)).unwrap_or_default();
        items.push_str(&format!(
            "<span class=\"tick\"><i class=\"tick-dot\"></i><b>{}</b> {} <em>{}</em></span>",
            esc(&e.repo.name),
            esc(&verb),
            esc(&extra)
        ));
        let _ = when;
    }
    if items.is_empty() {
        items.push_str("<span class=\"tick\"><i class=\"tick-dot\"></i>waiting for the next public event…</span>");
    }
    format!(
        "<div class=\"ticker\" aria-label=\"Latest public GitHub activity\">\
           <span class=\"ticker-tag\">live feed</span>\
           <div class=\"ticker-view\"><div class=\"ticker-track\">{}</div></div>\
         </div>",
        items
    )
}

fn describe_event(e: &Event) -> (String, String) {
    let n = e.payload.issue.number.max(e.payload.pull_request.number);
    let num = if n > 0 { format!("#{}", n) } else { String::new() };
    match e.kind.as_str() {
        "PushEvent" => {
            // GitHub's event payload no longer carries the commit count, so
            // only mention it when the API actually sent one.
            let at = if e.payload.git_ref.is_empty() {
                &e.payload.head
            } else {
                &e.payload.git_ref
            };
            (
                "pushed commits to".into(),
                if e.payload.size > 0 {
                    format!("{} · {} commit(s)", at, e.payload.size)
                } else {
                    at.to_string()
                },
            )
        }
        "CreateEvent" => ("created".into(), format!("{} {}", e.payload.ref_type, e.payload.git_ref)),
        "DeleteEvent" => ("deleted".into(), format!("{} {}", e.payload.ref_type, e.payload.git_ref)),
        "WatchEvent" => ("starred".into(), "a repository".into()),
        "ForkEvent" => ("forked".into(), "a repository".into()),
        "IssuesEvent" => (format!("{} issue {}", e.payload.action, num), String::new()),
        "IssueCommentEvent" => ("commented on".into(), format!("issue {}", num)),
        "PullRequestEvent" => (format!("{} pull request {}", e.payload.action, num), String::new()),
        "PullRequestReviewEvent" => ("reviewed".into(), format!("pull request {}", num)),
        "ReleaseEvent" => ("published a release".into(), String::new()),
        "PublicEvent" => ("open sourced".into(), String::new()),
        "GollumEvent" => ("edited the wiki of".into(), String::new()),
        "MemberEvent" => (format!("{} a collaborator on", e.payload.action), String::new()),
        other => (other.to_string(), String::new()),
    }
}

fn spotlight(repos: &[Repo], agg: &Agg, now: i64) -> String {
    let order = repo_order(repos);
    if order.is_empty() {
        return String::new();
    }
    let pool = order.len().min(8);
    let slot = ((now / 21_600) as usize) % pool;
    let r = &repos[order[slot]];
    let desc = if r.description.trim().is_empty() {
        "No description committed yet.".to_string()
    } else {
        esc(&r.description)
    };
    let pushed = parse_iso(&r.pushed_at).map(|t| ago(t, now)).unwrap_or_else(|| "unknown".into());
    let lang = if r.language.trim().is_empty() { "plain files".to_string() } else { r.language.clone() };
    let color = lang_color(&r.language);
    format!(
        "<section class=\"spotlight\">\
           <div class=\"spotlight-glow\"></div>\
           <p class=\"eyebrow\">repository of the moment <span class=\"rotator\">rotates every 6h</span></p>\
           <h2 class=\"spotlight-title\"><a href=\"{url}\" rel=\"noopener\">{name}</a></h2>\
           <p class=\"spotlight-desc\">{desc}</p>\
           <div class=\"spotlight-meta\">\
             <span class=\"lang\"><i style=\"background:{color}\"></i>{lang}</span>\
             <span class=\"stars\">★ {stars}</span>\
             <span>{forks}</span>\
             <span>pushed {pushed}</span>\
           </div>\
           <div class=\"spotlight-foot\">\
             <span>{repos} public repos · {langs} languages · {free} unarchived</span>\
             <a class=\"btn btn-ghost\" href=\"{url}\" rel=\"noopener\">open repo</a>\
           </div>\
         </section>",
        url = safe_url(&r.html_url),
        name = esc(&r.name),
        desc = desc,
        color = color,
        lang = esc(&lang),
        stars = thousands(r.stargazers_count),
        forks = plural(r.forks_count, "fork"),
        pushed = esc(&pushed),
        repos = thousands(repos.len() as u64),
        langs = lang_cell(agg.langs.len() as u64),
        free = thousands((repos.len() as u64).saturating_sub(agg.archived))
    )
}

fn plural(n: u64, word: &str) -> String {
    format!("{} {}{}", thousands(n), word, if n == 1 { "" } else { "s" })
}

fn lang_cell(n: u64) -> String {
    thousands(n)
}

fn languages_panel(agg: &Agg, public_repos: u64) -> String {
    if agg.langs.is_empty() {
        return panel("language mix", "<p class=\"empty\">No languages to chart yet.</p>", "panel-wide");
    }
    let total: u64 = agg.langs.iter().map(|(_, n, _)| *n).sum();
    let total = total.max(1);
    let shown = agg.langs.len().min(9);

    // Integer percentages via largest remainder, so the column adds up to 100
    // instead of 101 after rounding (only when every language is listed).
    let mut share: Vec<u64> = Vec::new();
    if agg.langs.len() <= shown {
        let mut base: Vec<u64> = Vec::new();
        let mut rest: Vec<(f64, usize)> = Vec::new();
        for (i, (_, count, _)) in agg.langs.iter().enumerate() {
            let exact = (*count as f64 / total as f64) * 100.0;
            base.push(exact.floor() as u64);
            rest.push((exact - exact.floor(), i));
        }
        rest.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut sum: u64 = base.iter().sum();
        let mut k = 0;
        while sum < 100 && k < rest.len() {
            base[rest[k].1] += 1;
            sum += 1;
            k += 1;
        }
        share = base;
    }

    let mut strip = String::new();
    let mut rows = String::new();
    for (idx, (lang, count, _stars)) in agg.langs.iter().take(shown).enumerate() {
        let pct = (*count as f64 / total as f64) * 100.0;
        let shown_pct = share.get(idx).map(|v| *v as f64).unwrap_or(pct);
        let color = lang_color(lang);
        strip.push_str(&format!(
            "<span class=\"seg\" style=\"width:{:.2}%;background:{}\" title=\"{} {:.0}%\"></span>",
            pct.max(0.8),
            color,
            esc(lang),
            pct
        ));
        rows.push_str(&format!(
            "<li class=\"lang-row\"><i class=\"swatch\" style=\"background:{}\"></i><span class=\"lang-name\">{}</span><span class=\"lang-bar\"><span style=\"width:{:.1}%;background:{}\"></span></span><span class=\"lang-pct\">{:.0}%</span><span class=\"lang-count\">{} repo{}</span></li>",
            color,
            esc(lang),
            pct.max(1.0),
            color,
            shown_pct,
            count,
            if *count == 1 { "" } else { "s" }
        ));
    }
    if agg.langs.len() > shown {
        let rest: u64 = agg.langs.iter().skip(shown).map(|(_, n, _)| *n).sum();
        rows.push_str(&format!(
            "<li class=\"lang-row lang-row-rest\"><i class=\"swatch swatch-muted\"></i><span class=\"lang-name\">{} more</span><span class=\"lang-count\">{} repo{}</span></li>",
            agg.langs.len() - shown,
            rest,
            if rest == 1 { "" } else { "s" }
        ));
    }
    let body = format!(
        "<div class=\"spectrum\">{}</div><ul class=\"lang-list\">{}</ul><p class=\"panel-foot\">Primary language of each of the {} public repositories.</p>",
        strip, rows, thousands(public_repos)
    );
    panel("language mix", &body, "panel-wide")
}

fn repos_panel(repos: &[Repo], now: i64) -> String {
    if repos.is_empty() {
        return panel(
            "repositories",
            "<p class=\"empty\">No public repositories returned by the API.</p>",
            "panel-wide",
        );
    }
    let order = repo_order(repos);
    let mut cards = String::with_capacity(repos.len() * 700);
    for (rank, &i) in order.iter().enumerate() {
        let r = &repos[i];
        let desc = if r.description.trim().is_empty() {
            String::new()
        } else {
            format!("<p class=\"repo-desc\">{}</p>", esc(&r.description))
        };
        let mut tags = String::new();
        for t in r.topics.iter().take(6) {
            tags.push_str(&format!("<span class=\"tag\">{}</span>", esc(t)));
        }
        if r.archived {
            tags.push_str("<span class=\"tag tag-warn\">archived</span>");
        }
        if r.fork {
            tags.push_str("<span class=\"tag tag-fork\">fork</span>");
        }
        let tags_html = if tags.is_empty() {
            String::new()
        } else {
            format!("<div class=\"repo-tags\">{}</div>", tags)
        };
        let lang = if r.language.trim().is_empty() {
            String::new()
        } else {
            format!(
                "<span class=\"lang\"><i style=\"background:{}\"></i>{}</span>",
                lang_color(&r.language),
                esc(&r.language)
            )
        };
        let pushed = parse_iso(&r.pushed_at).map(|t| ago(t, now)).unwrap_or_else(|| "—".into());
        let stars = if r.stargazers_count > 0 {
            format!("<span class=\"metric\">★ {}</span>", compact(r.stargazers_count))
        } else {
            String::new()
        };
        let forks = if r.forks_count > 0 {
            format!("<span class=\"metric\">{}</span>", plural(r.forks_count, "fork"))
        } else {
            String::new()
        };
        let license = if r.license.spdx_id.trim().is_empty() || r.license.spdx_id == "NOASSERTION" {
            String::new()
        } else {
            format!("<span class=\"metric\">{}</span>", esc(&r.license.spdx_id))
        };
        let home = {
            let href = safe_url(&r.homepage);
            if href.is_empty() {
                String::new()
            } else {
                format!(
                    "<a class=\"repo-home\" href=\"{}\" rel=\"noopener\">↗ live</a>",
                    href
                )
            }
        };
        cards.push_str(&format!(
            "<article class=\"repo\">\
               <div class=\"repo-head\"><span class=\"repo-rank\">{rank:02}</span><a class=\"repo-name\" href=\"{url}\" rel=\"noopener\">{name}</a>{home}</div>\
               {desc}{tags}\
               <div class=\"repo-meta\">{lang}{stars}{forks}<span class=\"metric\">{issues} issues</span>{license}<span class=\"repo-when\">pushed {pushed}</span></div>\
             </article>",
            rank = rank + 1,
            url = safe_url(&r.html_url),
            name = esc(&r.name),
            home = home,
            desc = desc,
            tags = tags_html,
            lang = lang,
            stars = stars,
            forks = forks,
            issues = compact(r.open_issues_count),
            license = license,
            pushed = esc(&pushed)
        ));
    }
    let body = format!(
        "<div class=\"repo-grid\">{}</div><p class=\"panel-foot\">Sorted by stars, then most recent push. {} repositories, refreshed from the API — nothing typed by hand.</p>",
        cards,
        thousands(repos.len() as u64)
    );
    panel("repositories", &body, "panel-wide")
}

fn activity_panel(events: &[Event], now: i64) -> String {
    if events.is_empty() {
        return panel(
            "recent activity",
            "<p class=\"empty\">No public events in the last 90 days — or the API returned nothing.</p>",
            "panel-side",
        );
    }
    let mut list = String::new();
    for e in events.iter().take(12) {
        let (verb, extra) = describe_event(e);
        let when = parse_iso(&e.created_at).map(|t| ago(t, now)).unwrap_or_default();
        let extra_html = if extra.is_empty() {
            String::new()
        } else {
            format!("<span class=\"ev-extra\">{}</span>", esc(&extra))
        };
        list.push_str(&format!(
            "<li class=\"ev\"><span class=\"ev-kind ev-{kind}\">{kind}</span><div class=\"ev-text\"><a class=\"ev-repo\" href=\"https://github.com/{repo}\" rel=\"noopener\">{repo}</a><span class=\"ev-verb\">{verb} {extra}</span></div><time class=\"ev-when\">{when}</time></li>",
            kind = esc(&e.kind.replace("Event", "")),
            repo = esc(&e.repo.name),
            verb = esc(&verb),
            extra = extra_html,
            when = esc(&when)
        ));
    }
    let body = format!("<ul class=\"feed\">{}</ul>", list);
    panel("recent activity", &body, "panel-side")
}

fn chart_panel(events: &[Event], now: i64) -> String {
    const DAYS: usize = 14;
    let today = now.div_euclid(86400);
    let mut buckets = [0u64; DAYS];
    for e in events {
        if let Some(ts) = parse_iso(&e.created_at) {
            let day = ts.div_euclid(86400);
            let back = today - day;
            if back >= 0 && (back as usize) < DAYS {
                buckets[DAYS - 1 - back as usize] += 1;
            }
        }
    }
    let peak = buckets.iter().copied().max().unwrap_or(0).max(1);
    let total: u64 = buckets.iter().sum();
    let mut bars = String::new();
    for (i, count) in buckets.iter().enumerate() {
        let day = today - (DAYS as i64 - 1 - i as i64);
        let (_, m, d) = civil_from_days(day);
        let h = (*count as f64 / peak as f64 * 100.0).max(if *count > 0 { 6.0 } else { 2.0 });
        bars.push_str(&format!(
            "<div class=\"bar\" title=\"{} {:02}: {} event(s)\">\
               <span class=\"bar-fill{zero}\" style=\"height:{:.1}%\"></span>\
               <span class=\"bar-x\">{}</span>\
             </div>",
            MONTHS[(m - 1) as usize],
            d,
            count,
            h,
            d,
            zero = if *count == 0 { " bar-zero" } else { "" }
        ));
    }
    let body = format!(
        "<div class=\"chart-head\"><strong>{}</strong><span>public events, last {} days</span></div><div class=\"bars\">{}</div>",
        thousands(total),
        DAYS,
        bars
    );
    panel("pulse", &body, "panel-side")
}

fn status_panel(p: &Payload, now: i64, synced: i64, agg: &Agg) -> String {
    let remaining = p.rate_remaining;
    let limit = p.rate_limit.max(1);
    let pct = (remaining as f64 / limit as f64) * 100.0;
    let reset = if p.rate_reset > 0 {
        let r = (p.rate_reset as i64) - now;
        if r > 0 {
            format!("resets in {} min", (r / 60).max(1))
        } else {
            "reset".to_string()
        }
    } else {
        String::new()
    };
    let sync = if p.mirror {
        format!(
            "served from the site mirror, {} · live API unavailable",
            ago((p.mirror_at / 1000) as i64, now)
        )
    } else if synced > 0 {
        if p.cached {
            format!("served from local cache, {}", ago(synced, now))
        } else {
            format!("fetched {}", ago(synced, now))
        }
    } else {
        "not synced yet".to_string()
    };
    let source = if p.mirror {
        "<a href=\"snapshot.json\" rel=\"noopener\">snapshot.json</a>, refreshed every 3 hours by a GitHub Action".to_string()
    } else if p.cached {
        "<a href=\"https://docs.github.com/rest\" rel=\"noopener\">api.github.com</a>, earlier response kept in this browser".to_string()
    } else {
        format!(
            "<a href=\"https://docs.github.com/rest\" rel=\"noopener\">api.github.com</a>, {} page(s)",
            p.pages.max(1)
        )
    };
    let budget = if p.mirror || p.cached {
        String::new()
    } else {
        format!(
            "<dt>api budget</dt><dd>{remaining}/{limit} calls left <span class=\"reset\">{reset}</span></dd>",
            remaining = remaining,
            limit = limit,
            reset = esc(&reset)
        )
    };
    let visits = format!("{:06}", p.visits.min(999_999));
    let last_push = agg
        .last_push
        .map(|t| format!("{} ({} d)", ago(t, now), (now - t) / 86_400))
        .unwrap_or_else(|| "—".into());

    let body = format!(
        "<dl class=\"kv\">\
           <dt>last sync</dt><dd>{sync}</dd>\
           {budget}\
           <dt>last push anywhere</dt><dd>{last_push}</dd>\
           <dt>rendered by</dt><dd>Rust → WebAssembly, {size} KB</dd>\
           <dt>data from</dt><dd>{source}</dd>\
         </dl>\
         <div class=\"meter\" aria-hidden=\"true\"><span style=\"width:{pct:.0}%\"></span></div>\
         <div class=\"led\"><span class=\"led-label\">visits from this browser</span><span class=\"led-digits\">{visits}</span></div>\
         <div class=\"status-actions\"><button class=\"btn btn-primary\" data-retry>refresh now</button><span class=\"auto-note\">auto-refreshes every 5 min</span></div>",
        sync = esc(&sync),
        budget = budget,
        last_push = esc(&last_push),
        size = p.wasm_kb,
        source = source,
        pct = pct.clamp(0.0, 100.0),
        visits = visits
    );
    panel("connection", &body, "panel-side")
}

fn links_panel(u: &User) -> String {
    let mut items = String::new();
    let mut link = |label: &str, href: String, note: &str| {
        if href.is_empty() {
            return;
        }
        items.push_str(&format!(
            "<li><a href=\"{}\" rel=\"me noopener\">{}</a><span>{}</span></li>",
            href, label, note
        ));
    };
    link(
        &format!("github.com/{}", esc(&u.login)),
        safe_url(&u.html_url),
        "profile",
    );
    let site = safe_url(&u.blog);
    if !site.is_empty() {
        link("personal site", site, "linked from GitHub");
    }
    if !u.twitter_username.trim().is_empty() {
        link(
            "twitter",
            format!("https://twitter.com/{}", esc(&u.twitter_username)),
            "same handle",
        );
    }
    link(
        "gists",
        format!("https://gist.github.com/{}", esc(&u.login)),
        "public snippets",
    );
    link(
        "followers",
        format!("{}/followers", safe_url(&u.html_url)),
        "who is watching",
    );
    let body = format!("<ul class=\"links\">{}</ul>", items);
    panel("elsewhere", &body, "panel-side")
}

fn footer(p: &Payload, now: i64, synced: i64, lang_count: u64) -> String {
    let stamp = if synced > 0 { ago(synced, now) } else { "never".into() };
    format!(
        "<footer class=\"footer\">\
           <p>Everything on this page is computed in Rust, compiled to WebAssembly, and drawn from the public GitHub API for <strong>{login}</strong>.</p>\
           <p class=\"footer-meta\"><span>last sync: {stamp}</span><span>{langs} languages tracked</span><span>{repos} repositories</span><span>Material Design Is Not Invited</span></p>\
         </footer>",
        login = esc(&p.user.login),
        stamp = esc(&stamp),
        langs = thousands(lang_count),
        repos = thousands(p.repos.len() as u64)
    )
}
