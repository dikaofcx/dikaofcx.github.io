// Builds snapshot.json from the public GitHub API.
// Runs in GitHub Actions with the workflow token, so the 60/hour per-IP limit
// that hits anonymous visitors does not apply. The page fetches this file
// same-origin and only uses it when the live API refuses.
//
// Only the fields the Rust renderer reads are kept, and the file is left
// untouched when that data has not changed, so a quiet account does not add a
// commit to the repository every run.

import { readFile, writeFile } from "node:fs/promises";

const owner = process.env.GH_USER || process.env.GITHUB_REPOSITORY_OWNER;
if (!owner) {
  console.error("no owner to snapshot: set GH_USER or GITHUB_REPOSITORY_OWNER");
  process.exit(1);
}

const token = process.env.GITHUB_TOKEN;
const headers = {
  accept: "application/vnd.github+json",
  "user-agent": `${owner}-pages-snapshot`,
  "x-github-api-version": "2022-11-28",
};
if (token) headers.authorization = `Bearer ${token}`;

const api = "https://api.github.com";

// The page shows the ticker (14), the activity list (12) and a 14-day chart.
// 50 is enough history for the chart to stay accurate without carrying 100
// fat event objects.
const EVENT_LIMIT = 50;

async function get(path) {
  const res = await fetch(api + path, { headers });
  if (!res.ok) throw new Error(`${path} -> ${res.status} ${res.statusText}`);
  return res.json();
}

async function repos() {
  const all = [];
  for (let page = 1; page <= 3; page++) {
    const batch = await get(`/users/${owner}/repos?per_page=100&page=${page}&sort=pushed&type=owner`);
    all.push(...batch);
    if (batch.length < 100) break;
  }
  return all;
}

const str = (v) => (typeof v === "string" ? v : v == null ? "" : String(v));
const num = (v) => (typeof v === "number" && Number.isFinite(v) ? v : 0);

// Mirrors the User struct in src/lib.rs.
const slimUser = (u) => ({
  login: str(u.login),
  name: str(u.name),
  avatar_url: str(u.avatar_url),
  html_url: str(u.html_url),
  bio: str(u.bio),
  company: str(u.company),
  blog: str(u.blog),
  location: str(u.location),
  twitter_username: str(u.twitter_username),
  followers: num(u.followers),
  public_repos: num(u.public_repos),
  created_at: str(u.created_at),
  hireable: u.hireable === true,
});

// Mirrors the Repo + License structs in src/lib.rs.
const slimRepo = (r) => ({
  name: str(r.name),
  html_url: str(r.html_url),
  description: str(r.description),
  language: str(r.language),
  stargazers_count: num(r.stargazers_count),
  forks_count: num(r.forks_count),
  open_issues_count: num(r.open_issues_count),
  size: num(r.size),
  pushed_at: str(r.pushed_at),
  updated_at: str(r.updated_at),
  topics: Array.isArray(r.topics) ? r.topics.filter((t) => typeof t === "string") : [],
  fork: r.fork === true,
  archived: r.archived === true,
  homepage: str(r.homepage),
  license: { spdx_id: str(r.license && r.license.spdx_id) },
});

// Mirrors Event/EventRepo/EventPayload/IssueNum. The event body (commits,
// issue text, PR diff stats) is the bulk of the raw response and none of it is
// rendered, so it is dropped here.
const slimEvent = (e) => {
  const p = e.payload || {};
  return {
    type: str(e.type),
    repo: { name: str(e.repo && e.repo.name) },
    created_at: str(e.created_at),
    payload: {
      size: num(p.size),
      action: str(p.action),
      ref_type: str(p.ref_type),
      ref: str(p.ref),
      head: str(p.head),
      issue: { number: num(p.issue && p.issue.number) },
      pull_request: { number: num(p.pull_request && p.pull_request.number) },
    },
  };
};

const [profile, repoList, events] = await Promise.all([
  get(`/users/${owner}`),
  repos(),
  get(`/users/${owner}/events/public?per_page=100`),
]);

const data = {
  source: api,
  profile: slimUser(profile),
  repos: repoList.map(slimRepo),
  events: events.slice(0, EVENT_LIMIT).map(slimEvent),
};

const body = JSON.stringify(data);

// Skip the write — and therefore the commit — when nothing the page renders
// has changed. syncedAt only moves when the data does, so the page can report
// the true age of what it is showing.
try {
  const existing = JSON.parse(await readFile("snapshot.json", "utf8"));
  const previous = JSON.stringify({
    source: existing.source,
    profile: existing.profile,
    repos: existing.repos,
    events: existing.events,
  });
  if (previous === body) {
    console.log(
      `snapshot.json unchanged: ${data.repos.length} repos, ${data.events.length} events`
    );
    process.exit(0);
  }
} catch (_) {
  // No readable snapshot yet; write a fresh one below.
}

const snapshot = { syncedAt: Date.now(), ...data };
await writeFile("snapshot.json", JSON.stringify(snapshot));
console.log(
  `snapshot.json: ${data.repos.length} repos, ${data.events.length} events, ${(
    JSON.stringify(snapshot).length / 1024
  ).toFixed(0)} KB`
);
