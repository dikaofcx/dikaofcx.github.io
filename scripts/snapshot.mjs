// Builds snapshot.json from the public GitHub API.
// Runs in GitHub Actions (30 min cron) with the workflow token, so the 60/hour
// per-IP limit that hits anonymous visitors does not apply. The page fetches
// this file same-origin and only uses it when the live API refuses.

import { writeFile } from "node:fs/promises";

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

async function get(path) {
  const res = await fetch(api + path, { headers });
  if (!res.ok) throw new Error(`${path} -> ${res.status} ${res.statusText}`);
  return res.json();
}

async function repos() {
  const all = [];
  for (let page = 1; page <= 3; page++) {
    const batch = await get(`/users/${owner}/repos?per_page=100&page=${page}&sort=pushed`);
    all.push(...batch);
    if (batch.length < 100) break;
  }
  return all;
}

const [profile, repoList, events] = await Promise.all([
  get(`/users/${owner}`),
  repos(),
  get(`/users/${owner}/events/public?per_page=100`),
]);

const snapshot = {
  syncedAt: Date.now(),
  source: api,
  profile,
  repos: repoList,
  events,
};

await writeFile("snapshot.json", JSON.stringify(snapshot));
console.log(
  `snapshot.json: ${repoList.length} repos, ${events.length} events, ${(JSON.stringify(snapshot).length / 1024).toFixed(0)} KB`
);
