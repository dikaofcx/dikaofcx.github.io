use std::collections::{BTreeSet, HashMap, HashSet};

use futures::future::join_all;
use gloo_net::http::Request;
use serde::{de::DeserializeOwned, Deserialize};
use wasm_bindgen_futures::spawn_local;
use web_sys::MouseEvent;
use yew::prelude::*;

const USERNAME: &str = "dikaofcx";
const API_ROOT: &str = "https://api.github.com";

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Profile {
    login: String,
    name: Option<String>,
    bio: Option<String>,
    avatar_url: String,
    html_url: String,
    followers: u64,
    following: u64,
    created_at: String,
    location: Option<String>,
    company: Option<String>,
    blog: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Repository {
    name: String,
    full_name: String,
    description: Option<String>,
    html_url: String,
    homepage: Option<String>,
    fork: bool,
    archived: bool,
    stargazers_count: u64,
    forks_count: u64,
    open_issues_count: u64,
    language: Option<String>,
    updated_at: String,
    topics: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct Contributor {
    login: String,
}

#[derive(Clone, Debug)]
struct LiveData {
    profile: Profile,
    repositories: Vec<Repository>,
    contributors_by_repository: HashMap<String, Option<usize>>,
    unique_contributors: Option<usize>,
    synced_at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortMode {
    RecentlyUpdated,
    MostStarred,
}

async fn get_json<T: DeserializeOwned>(url: &str) -> Result<T, String> {
    let response = Request::get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|error| format!("Could not reach GitHub: {error}"))?;

    if response.status() == 403 {
        return Err(
            "GitHub's public API rate limit was reached. Wait a little, then sync again."
                .to_owned(),
        );
    }
    if !response.ok() {
        return Err(format!(
            "GitHub returned HTTP {} while loading public data.",
            response.status()
        ));
    }
    response
        .json::<T>()
        .await
        .map_err(|error| format!("GitHub returned data the page could not read: {error}"))
}

async fn fetch_all_repositories() -> Result<Vec<Repository>, String> {
    let mut repositories = Vec::new();
    let mut page = 1;
    loop {
        let url = format!(
            "{API_ROOT}/users/{USERNAME}/repos?type=owner&sort=updated&direction=desc&per_page=100&page={page}"
        );
        let mut batch: Vec<Repository> = get_json(&url).await?;
        let reached_end = batch.len() < 100;
        repositories.append(&mut batch);
        if reached_end {
            break;
        }
        page += 1;
    }
    Ok(repositories)
}

async fn fetch_repository_contributors(
    repository: &Repository,
) -> Result<Vec<Contributor>, String> {
    let mut contributors = Vec::new();
    let mut page = 1;
    loop {
        let url = format!(
            "{API_ROOT}/repos/{}/contributors?per_page=100&page={page}",
            repository.full_name
        );
        let mut batch: Vec<Contributor> = get_json(&url).await?;
        let reached_end = batch.len() < 100;
        contributors.append(&mut batch);
        if reached_end {
            break;
        }
        page += 1;
    }
    Ok(contributors)
}

async fn load_live_data() -> Result<LiveData, String> {
    let profile_url = format!("{API_ROOT}/users/{USERNAME}");
    let (profile, repositories): (Profile, Vec<Repository>) =
        futures::try_join!(get_json(&profile_url), fetch_all_repositories())?;

    let contributor_results = join_all(repositories.iter().map(|repository| async move {
        (
            repository.full_name.clone(),
            fetch_repository_contributors(repository).await,
        )
    }))
    .await;

    let mut contributors_by_repository = HashMap::new();
    let mut unique_logins = HashSet::new();
    let mut all_contributor_requests_succeeded = true;
    for (full_name, result) in contributor_results {
        match result {
            Ok(contributors) => {
                for contributor in &contributors {
                    unique_logins.insert(contributor.login.to_ascii_lowercase());
                }
                contributors_by_repository.insert(full_name, Some(contributors.len()));
            }
            Err(_) => {
                all_contributor_requests_succeeded = false;
                contributors_by_repository.insert(full_name, None);
            }
        }
    }

    Ok(LiveData {
        profile,
        repositories,
        contributors_by_repository,
        unique_contributors: all_contributor_requests_succeeded.then_some(unique_logins.len()),
        synced_at: utc_now(),
    })
}

fn utc_now() -> String {
    let iso = js_sys::Date::new_0().to_iso_string();
    let value = iso.as_string().unwrap_or_default();
    if value.len() >= 16 {
        format!("{} · {} UTC", &value[..10], &value[11..16])
    } else {
        "just now".to_owned()
    }
}

fn day(value: &str) -> &str {
    value.get(..10).unwrap_or(value)
}

fn count(value: u64) -> String {
    let digits = value.to_string();
    let mut output = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            output.push(',');
        }
        output.push(character);
    }
    output
}

fn short_link(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        String::new()
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    }
}

#[function_component(App)]
fn app() -> Html {
    let live_data = use_state(|| None::<LiveData>);
    let is_loading = use_state(|| false);
    let error = use_state(|| None::<String>);
    let search = use_state(String::new);
    let language = use_state(|| "All languages".to_owned());
    let sort_mode = use_state(|| SortMode::RecentlyUpdated);

    let sync = {
        let live_data = live_data.clone();
        let is_loading = is_loading.clone();
        let error = error.clone();
        Callback::from(move |_| {
            let live_data = live_data.clone();
            let is_loading = is_loading.clone();
            let error = error.clone();
            spawn_local(async move {
                is_loading.set(true);
                error.set(None);
                match load_live_data().await {
                    Ok(data) => live_data.set(Some(data)),
                    Err(message) => error.set(Some(message)),
                }
                is_loading.set(false);
            });
        })
    };

    let on_sync_click = {
        let sync = sync.clone();
        Callback::from(move |_: MouseEvent| sync.emit(()))
    };

    {
        let sync = sync.clone();
        use_effect_with((), move |_| {
            sync.emit(());
            || ()
        });
    }

    let on_search = {
        let search = search.clone();
        Callback::from(move |event: InputEvent| {
            let input: web_sys::HtmlInputElement = event.target_unchecked_into();
            search.set(input.value());
        })
    };
    let on_language = {
        let language = language.clone();
        Callback::from(move |event: Event| {
            let select: web_sys::HtmlSelectElement = event.target_unchecked_into();
            language.set(select.value());
        })
    };

    let profile = live_data.as_ref().map(|data| data.profile.clone());
    let repositories = live_data
        .as_ref()
        .map(|data| data.repositories.clone())
        .unwrap_or_default();
    let contributors_by_repository = live_data
        .as_ref()
        .map(|data| data.contributors_by_repository.clone())
        .unwrap_or_default();
    let unique_contributors = live_data.as_ref().and_then(|data| data.unique_contributors);
    let synced_at = live_data
        .as_ref()
        .map(|data| data.synced_at.clone())
        .unwrap_or_else(|| "Waiting for GitHub".to_owned());

    let display_name = profile
        .as_ref()
        .and_then(|user| user.name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| USERNAME.to_owned());
    let total_stars: u64 = repositories
        .iter()
        .map(|repository| repository.stargazers_count)
        .sum();
    let total_forks: u64 = repositories
        .iter()
        .map(|repository| repository.forks_count)
        .sum();
    let mut languages = BTreeSet::new();
    for repository in &repositories {
        if let Some(value) = repository
            .language
            .as_ref()
            .filter(|value| !value.is_empty())
        {
            languages.insert(value.clone());
        }
    }

    let query = search.trim().to_ascii_lowercase();
    let mut visible_repositories: Vec<&Repository> = repositories
        .iter()
        .filter(|repository| {
            let language_matches = *language == "All languages"
                || repository.language.as_deref() == Some(language.as_str());
            let search_matches = query.is_empty()
                || repository.name.to_ascii_lowercase().contains(&query)
                || repository.full_name.to_ascii_lowercase().contains(&query)
                || repository
                    .description
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .contains(&query)
                || repository
                    .language
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .contains(&query)
                || repository
                    .topics
                    .iter()
                    .any(|topic| topic.to_ascii_lowercase().contains(&query));
            language_matches && search_matches
        })
        .collect();
    match *sort_mode {
        SortMode::RecentlyUpdated => {
            visible_repositories.sort_by(|left, right| right.updated_at.cmp(&left.updated_at))
        }
        SortMode::MostStarred => visible_repositories.sort_by(|left, right| {
            right
                .stargazers_count
                .cmp(&left.stargazers_count)
                .then_with(|| right.updated_at.cmp(&left.updated_at))
        }),
    }

    let known_count = |value: u64| {
        if live_data.is_some() {
            count(value)
        } else {
            "—".to_owned()
        }
    };

    let statistic = |label: &'static str,
                     value: String,
                     note: &'static str,
                     symbol: &'static str| {
        html! {
            <article class="stat-card">
                <div class="stat-heading"><span class="stat-symbol">{symbol}</span><span>{label}</span></div>
                <strong>{value}</strong>
                <small>{note}</small>
            </article>
        }
    };

    html! {
        <div class="desktop">
            <header class="system-bar">
                <div class="system-brand"><span class="brand-mark">{"D"}</span><strong>{"DikaCode"}</strong><span class="brand-divider">{"/"}</span><span>{"Portfolio Explorer"}</span></div>
                <nav class="system-menu" aria-label="Main navigation">
                    <a href="#projects">{"Projects"}</a>
                    <a href="#about">{"About"}</a>
                    <a href={format!("https://github.com/{USERNAME}")} target="_blank" rel="noopener noreferrer">{"GitHub ↗"}</a>
                </nav>
                <span class="system-clock">{"LIVE PROFILE"}</span>
            </header>

            <main class="window">
                <div class="titlebar">
                    <div class="window-title"><span class="window-app-icon">{"◈"}</span><strong>{format!("{} — GitHub Home", display_name)}</strong></div>
                    <div class="window-controls" aria-hidden="true"><span>{"_"}</span><span>{"□"}</span><span class="close-control">{"×"}</span></div>
                </div>
                <div class="menu-row"><span>{"File"}</span><span>{"Edit"}</span><span>{"View"}</span><span>{"Favorites"}</span><span>{"Tools"}</span><span>{"Help"}</span></div>
                <div class="toolbar">
                    <button class="sync-button" onclick={on_sync_click.clone()} disabled={*is_loading} aria-label="Refresh GitHub data">
                        <span class={if *is_loading { "sync-icon spinning" } else { "sync-icon" }}>{"↻"}</span>
                        {if *is_loading { "Syncing…" } else { "Sync now" }}
                    </button>
                    <span class="toolbar-separator"></span>
                    <span class="breadcrumb"><span class="folder-icon">{"▣"}</span>{"My GitHub / Public projects"}</span>
                    <span class="sync-time">{format!("Last sync: {synced_at}")}</span>
                </div>

                <div class="workspace-grid">
                    <aside class="sidebar" id="about">
                        <div class="sidebar-label">{"PROFILE CARD"}</div>
                        {if let Some(user) = profile.as_ref() {
                            html! {
                                <>
                                    <div class="avatar-frame"><img src={user.avatar_url.clone()} alt={format!("{}'s GitHub avatar", user.login)} /></div>
                                    <h1>{display_name.clone()}</h1>
                                    <a class="handle" href={user.html_url.clone()} target="_blank" rel="noopener noreferrer">{format!("@{} ↗", user.login)}</a>
                                    <p class="bio">{user.bio.clone().filter(|value| !value.trim().is_empty()).unwrap_or_else(|| "No public bio has been added yet.".to_owned())}</p>
                                    <div class="profile-facts">
                                        {if let Some(value) = user.location.as_ref().filter(|value| !value.trim().is_empty()) { html! { <div class="fact"><span class="fact-icon">{"⌖"}</span><span>{value}</span></div> } } else { html! {} }}
                                        {if let Some(value) = user.company.as_ref().filter(|value| !value.trim().is_empty()) { html! { <div class="fact"><span class="fact-icon">{"▤"}</span><span>{value}</span></div> } } else { html! {} }}
                                        {if let Some(value) = user.blog.as_ref().filter(|value| !value.trim().is_empty()) { html! { <div class="fact"><span class="fact-icon">{"↗"}</span><a href={short_link(value)} target="_blank" rel="noopener noreferrer">{value}</a></div> } } else { html! {} }}
                                        <div class="fact"><span class="fact-icon">{"◷"}</span><span>{format!("On GitHub since {}", day(&user.created_at))}</span></div>
                                    </div>
                                    <div class="profile-follow">
                                        <span><strong>{count(user.followers)}</strong>{" followers"}</span>
                                        <span><strong>{count(user.following)}</strong>{" following"}</span>
                                    </div>
                                    <a class="profile-button" href={user.html_url.clone()} target="_blank" rel="noopener noreferrer">{"Open GitHub profile ↗"}</a>
                                </>
                            }
                        } else if *is_loading {
                            html! { <div class="profile-loading"><span class="loading-indicator"></span><span>{"Loading public profile…"}</span></div> }
                        } else {
                            html! { <div class="profile-loading"><span>{"Profile will appear when GitHub responds."}</span></div> }
                        }}
                        <div class="sidebar-note"><span class="note-pin">{"i"}</span><span>{"Profile and project details are read from GitHub's public API."}</span></div>
                    </aside>

                    <section class="content-area">
                        <section class="welcome-panel">
                            <div class="welcome-copy">
                                <div class="eyebrow"><span class="status-dot"></span>{"PUBLIC GITHUB PROFILE · LIVE DATA"}</div>
                                <h2>{format!("{}'s project desk", display_name)}</h2>
                                <p>{"A live index of public repositories, sorted by the latest activity. Nothing here is hand-counted."}</p>
                            </div>
                            <div class="welcome-stamp" aria-hidden="true"><span>{"GITHUB"}</span><strong>{"GH"}</strong><span>{"PUBLIC API"}</span></div>
                        </section>

                        {if let Some(message) = error.as_ref() {
                            html! { <div class="error-banner" role="alert"><strong>{"GitHub sync paused"}</strong><span>{message}</span><button onclick={on_sync_click.clone()}>{"Try again"}</button></div> }
                        } else { html! {} }}

                        <section class="stats-grid" aria-label="GitHub statistics">
                            {statistic("Public repositories", known_count(repositories.len() as u64), "Loaded from GitHub", "▤")}
                            {statistic("Stars", known_count(total_stars), "Across public repositories", "☆")}
                            {statistic("Forks", known_count(total_forks), "Across public repositories", "⑂")}
                            {statistic("Contributors", unique_contributors.map(|value| count(value as u64)).unwrap_or_else(|| "—".to_owned()), "Unique named contributors", "♙")}
                            {statistic("Followers", profile.as_ref().map(|user| count(user.followers)).unwrap_or_else(|| "—".to_owned()), "From the public profile", "♡")}
                            {statistic("Visitors", "Not tracked".to_owned(), "Analytics not connected", "◉")}
                        </section>

                        <section class="projects-panel" id="projects">
                            <div class="projects-heading">
                                <div>
                                    <div class="eyebrow">{"FILE CABINET / REPOSITORIES"}</div>
                                    <h2>{"Projects"}<span class="result-count">{known_count(repositories.len() as u64)}</span></h2>
                                </div>
                                <div class="project-controls">
                                    <label class="search-box"><span aria-hidden="true">{"⌕"}</span><input type="search" value={(*search).clone()} oninput={on_search} placeholder="Find a project…" aria-label="Search projects" /></label>
                                    <select class="language-select" onchange={on_language} aria-label="Filter by language">
                                        <option value="All languages" selected={*language == "All languages"}>{"All languages"}</option>
                                        {for languages.iter().map(|value| html! { <option value={value.clone()} selected={*language == *value}>{value}</option> })}
                                    </select>
                                </div>
                            </div>
                            <div class="list-toolbar">
                                <span>{format!("{} shown", known_count(visible_repositories.len() as u64))}</span>
                                <div class="sort-toggle" role="group" aria-label="Sort projects">
                                    <button class={if *sort_mode == SortMode::RecentlyUpdated { "active" } else { "" }} onclick={{ let sort_mode = sort_mode.clone(); Callback::from(move |_| sort_mode.set(SortMode::RecentlyUpdated)) }}>{"Recently updated"}</button>
                                    <button class={if *sort_mode == SortMode::MostStarred { "active" } else { "" }} onclick={{ let sort_mode = sort_mode.clone(); Callback::from(move |_| sort_mode.set(SortMode::MostStarred)) }}>{"Most stars"}</button>
                                </div>
                            </div>

                            {if *is_loading && repositories.is_empty() {
                                html! { <div class="empty-state"><span class="loading-indicator"></span><strong>{"Connecting to GitHub…"}</strong><span>{"Fetching public profile, projects and contributor data."}</span></div> }
                            } else if error.is_some() && repositories.is_empty() {
                                html! { <div class="empty-state"><strong>{"GitHub data is unavailable right now."}</strong><span>{"Use Sync now to retry the public API request."}</span></div> }
                            } else if visible_repositories.is_empty() {
                                html! { <div class="empty-state"><strong>{if repositories.is_empty() { "No public repositories were returned." } else { "No projects match this search." }}</strong><span>{"Try another name, topic or language."}</span></div> }
                            } else {
                                html! {
                                    <div class="repo-grid">
                                        {for visible_repositories.iter().map(|repository| {
                                            let contributor_count = contributors_by_repository.get(&repository.full_name).and_then(|value| *value);
                                            let contributor_label = contributor_count.map(|value| count(value as u64)).unwrap_or_else(|| "—".to_owned());
                                            let description = repository.description.as_deref().filter(|value| !value.trim().is_empty()).unwrap_or("No public description provided.");
                                            let language_label = repository.language.as_deref().unwrap_or("Language not specified");
                                            let website = repository.homepage.as_deref().filter(|value| !value.trim().is_empty()).map(short_link);
                                            html! {
                                                <article class="repo-card">
                                                    <div class="repo-card-top">
                                                        <span class="repo-icon" aria-hidden="true">{"▤"}</span>
                                                        <div class="repo-title-group">
                                                            <a class="repo-title" href={repository.html_url.clone()} target="_blank" rel="noopener noreferrer">{repository.name.clone()}</a>
                                                            <span class="repo-owner">{repository.full_name.clone()}</span>
                                                        </div>
                                                        <span class="repo-visibility">{"PUBLIC"}</span>
                                                    </div>
                                                    <p class="repo-description">{description}</p>
                                                    {if !repository.topics.is_empty() {
                                                        html! { <div class="topic-row">{for repository.topics.iter().map(|topic| html! { <span class="topic">{topic}</span> })}</div> }
                                                    } else { html! {} }}
                                                    <div class="repo-metrics">
                                                        <span class="language-dot"><i></i>{language_label}</span>
                                                        <span title="GitHub stars">{"☆ "}{count(repository.stargazers_count)}</span>
                                                        <span title="Forks">{"⑂ "}{count(repository.forks_count)}</span>
                                                        <span title="Named contributors returned by the GitHub API">{"♙ "}{contributor_label}</span>
                                                    </div>
                                                    <div class="repo-bottom">
                                                        <span title="Open issues plus pull requests">{"Open items "}<strong>{count(repository.open_issues_count)}</strong></span>
                                                        <span>{"Updated "}{day(&repository.updated_at)}</span>
                                                    </div>
                                                    <div class="repo-links">
                                                        <a href={repository.html_url.clone()} target="_blank" rel="noopener noreferrer">{"Repository ↗"}</a>
                                                        {if let Some(url) = website { html! { <a href={url} target="_blank" rel="noopener noreferrer">{"Website ↗"}</a> } } else { html! {} }}
                                                        {if repository.fork { html! { <span class="fork-label">{"Fork"}</span> } } else { html! {} }}
                                                        {if repository.archived { html! { <span class="fork-label">{"Archived"}</span> } } else { html! {} }}
                                                    </div>
                                                </article>
                                            }
                                        })}
                                    </div>
                                }
                            }}
                        </section>

                        <div class="honesty-note"><span class="note-pin">{"i"}</span><span><strong>{"About the numbers: "}</strong>{"GitHub stats and contributors are requested live from its public API. Visitors are not counted by GitHub Pages; a separate analytics provider or backend must be added to measure them."}</span></div>
                    </section>
                </div>
                <footer class="window-footer"><span>{"DikaCode · GitHub Home"}</span><span>{format!("{} public repositories loaded", known_count(repositories.len() as u64))}</span></footer>
            </main>
            <footer class="desktop-footer"><span>{"A small portfolio with a classic desktop feel."}</span><a href={format!("https://github.com/{USERNAME}")} target="_blank" rel="noopener noreferrer">{"Source data: GitHub public API ↗"}</a></footer>
        </div>
    }
}

fn main() {
    yew::Renderer::<App>::new().render();
}
