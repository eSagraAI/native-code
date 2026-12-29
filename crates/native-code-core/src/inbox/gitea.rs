//! Gitea Inbox provider: issues and pull requests from a self-hosted Gitea
//! instance through its v1 REST API.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DEFAULT_LIMIT: u32 = 40;
const MAX_PAGE_SIZE: u32 = 50;
const MAX_PAGES: u32 = 4;
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_DIFF_BYTES: usize = 2 * 1024 * 1024;
const MAX_DIFF_FILES: u32 = 300;
const MAX_THREAD_ITEMS: u32 = 100;
const USER_AGENT: &str = "Native Code";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GiteaStatus {
    pub connected: bool,
    pub url: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct GiteaConfig {
    url: String,
    token: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GiteaLabel {
    pub name: String,
    pub color: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GiteaAssignee {
    pub login: String,
    pub avatar_url: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GiteaWorkItem {
    pub kind: String,
    pub number: i64,
    pub title: String,
    pub url: String,
    pub state: String,
    pub state_reason: String,
    pub created_at: String,
    pub updated_at: String,
    pub labels: Vec<GiteaLabel>,
    pub assignees: Vec<GiteaAssignee>,
    pub draft: bool,
    pub mergeable: bool,
    pub repo: String,
    pub attention_reason: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GiteaWorkItemDetails {
    pub body: String,
    pub author: String,
    pub author_avatar_url: String,
    pub base_ref_name: String,
    pub head_ref_name: String,
    pub review_decision: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GiteaWorkItemComment {
    pub id: String,
    pub kind: String,
    pub author: String,
    pub author_avatar_url: String,
    pub body: String,
    pub created_at: String,
    pub url: String,
    pub state: String,
    pub path: String,
    pub line: Option<i64>,
    pub resolved: bool,
    pub thread_id: String,
    pub replies: Vec<GiteaWorkItemComment>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GiteaWorkItemThread {
    pub comments: Vec<GiteaWorkItemComment>,
    pub truncated: bool,
    pub review_decision: String,
    pub base_ref_name: String,
    pub head_ref_name: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GiteaMrFile {
    pub path: String,
    pub additions: i64,
    pub deletions: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GiteaMrDiff {
    pub additions: i64,
    pub deletions: i64,
    pub files: Vec<GiteaMrFile>,
    pub patch: String,
    pub truncated: bool,
}

pub fn gitea_status(app: PathBuf) -> Result<GiteaStatus, String> {
    let config = read_config(&app)?;
    Ok(GiteaStatus {
        connected: config.is_some(),
        url: config.map(|config| config.url).unwrap_or_default(),
    })
}

pub fn gitea_set_config(app: PathBuf, url: String, token: String) -> Result<GiteaStatus, String> {
    let url = normalize_gitea_url(&url)?;
    let token = token.trim().to_string();
    if token.is_empty() {
        delete_config(&app)?;
        return Ok(GiteaStatus {
            connected: false,
            url,
        });
    }
    let config = GiteaConfig { url, token };
    let response = gitea_get(&config, "/user")?;
    let has_id = response.value.get("id").is_some_and(|id| {
        id.as_i64().is_some() || id.as_str().is_some_and(|id| !id.trim().is_empty())
    });
    if !has_id && user_login(&response.value).is_none() {
        return Err("Gitea did not return the current user".into());
    }
    write_config(&app, &config)?;
    Ok(GiteaStatus {
        connected: true,
        url: config.url,
    })
}

pub fn gitea_repo(app: PathBuf, cwd: String) -> Result<String, String> {
    let config = require_config(&app)?;
    gitea_repo_for(&expand_home(&cwd), &config.url)
}

pub fn gitea_list_work_items(
    app: PathBuf,
    cwd: String,
    kind: String,
    assigned_to_me: bool,
    state: String,
    limit: Option<u32>,
) -> Result<Vec<GiteaWorkItem>, String> {
    let config = require_config(&app)?;
    let repo = gitea_repo_for(&expand_home(&cwd), &config.url)?;
    gitea_list_work_items_for(
        &config,
        &repo,
        &kind,
        assigned_to_me,
        &state,
        limit.unwrap_or(DEFAULT_LIMIT),
    )
}

pub fn gitea_list_todos(
    app: PathBuf,
    kind: String,
    limit: Option<u32>,
) -> Result<Vec<GiteaWorkItem>, String> {
    let config = require_config(&app)?;
    gitea_list_todos_for(&config, &kind, limit.unwrap_or(DEFAULT_LIMIT))
}

pub fn gitea_work_item_details(
    app: PathBuf,
    repo: String,
    kind: String,
    number: i64,
) -> Result<GiteaWorkItemDetails, String> {
    let config = require_config(&app)?;
    let repo = validate_repo(&repo)?;
    gitea_work_item_details_for(&config, &repo, &kind, number)
}

pub fn gitea_work_item_thread(
    app: PathBuf,
    repo: String,
    kind: String,
    number: i64,
) -> Result<GiteaWorkItemThread, String> {
    let config = require_config(&app)?;
    let repo = validate_repo(&repo)?;
    gitea_work_item_thread_for(&config, &repo, &kind, number)
}

pub fn gitea_work_item_comment(
    app: PathBuf,
    repo: String,
    kind: String,
    number: i64,
    body: String,
) -> Result<String, String> {
    let config = require_config(&app)?;
    let repo = validate_repo(&repo)?;
    gitea_work_item_comment_for(&config, &repo, &kind, number, &body)
}

pub fn gitea_mr_diff(app: PathBuf, repo: String, number: i64) -> Result<GiteaMrDiff, String> {
    let config = require_config(&app)?;
    let repo = validate_repo(&repo)?;
    gitea_mr_diff_for(&config, &repo, number)
}

fn gitea_list_work_items_for(
    config: &GiteaConfig,
    repo: &str,
    kind: &str,
    assigned_to_me: bool,
    state: &str,
    limit: u32,
) -> Result<Vec<GiteaWorkItem>, String> {
    validate_kind(kind)?;
    let (owner, name) = split_repo(repo)?;
    let resource = if kind == "pr" { "pulls" } else { "issues" };
    let state = if state.trim().eq_ignore_ascii_case("all") {
        "all"
    } else {
        "open"
    };
    let limit = limit.clamp(1, 100);
    let path = format!(
        "/repos/{}/{}/{}",
        encode_path_component(owner),
        encode_path_component(name),
        resource
    );
    let extra = if kind == "issue" {
        format!("state={state}&type=issues")
    } else {
        format!("state={state}")
    };
    let (rows, _) = gitea_get_pages(config, &path, &extra, limit, MAX_PAGES, "work items")?;
    let mut items: Vec<GiteaWorkItem> = rows
        .iter()
        .filter_map(|row| parse_work_item(row, kind, repo, "", &config.url))
        .collect();
    if assigned_to_me {
        let user = gitea_get(config, "/user")?;
        let login = user_login(&user.value)
            .ok_or_else(|| "Gitea did not return the current user".to_string())?;
        items.retain(|item| {
            item.assignees
                .iter()
                .any(|person| person.login.eq_ignore_ascii_case(&login))
        });
    }
    Ok(items)
}

fn gitea_list_todos_for(
    config: &GiteaConfig,
    kind: &str,
    limit: u32,
) -> Result<Vec<GiteaWorkItem>, String> {
    validate_kind(kind)?;
    let limit = limit.clamp(1, 100);
    let type_param = if kind == "pr" { "pulls" } else { "issues" };
    let (rows, _) = gitea_get_pages(
        config,
        "/repos/issues/search",
        &format!("state=open&type={type_param}&assigned=true"),
        limit,
        MAX_PAGES,
        "work items",
    )?;
    let mut items: Vec<GiteaWorkItem> = rows
        .iter()
        .filter_map(|row| parse_search_row(row, kind, "assigned", &config.url))
        .collect();
    if kind == "pr" {
        let (review_rows, _) = gitea_get_pages(
            config,
            "/repos/issues/search",
            "state=open&type=pulls&review_requested=true",
            limit,
            MAX_PAGES,
            "work items",
        )?;
        let mut seen: std::collections::HashSet<String> = items
            .iter()
            .map(|item| format!("{}:{}", item.repo.to_lowercase(), item.number))
            .collect();
        for row in &review_rows {
            if let Some(item) = parse_search_row(row, kind, "review_requested", &config.url) {
                if seen.insert(format!("{}:{}", item.repo.to_lowercase(), item.number)) {
                    items.push(item);
                }
            }
        }
    }
    items.truncate(limit as usize);
    Ok(items)
}

fn gitea_work_item_details_for(
    config: &GiteaConfig,
    repo: &str,
    kind: &str,
    number: i64,
) -> Result<GiteaWorkItemDetails, String> {
    validate_item(kind, number)?;
    let response = gitea_get(config, &item_path(repo, kind, number)?)?;
    let mut details = parse_work_item_details(&response.value, kind)?;
    if kind == "pr" {
        let (reviews, _) = gitea_get_pages(
            config,
            &reviews_path(repo, number)?,
            "",
            MAX_THREAD_ITEMS,
            2,
            "reviews",
        )?;
        details.review_decision = review_decision_from_reviews(&reviews);
    }
    Ok(details)
}

fn gitea_work_item_thread_for(
    config: &GiteaConfig,
    repo: &str,
    kind: &str,
    number: i64,
) -> Result<GiteaWorkItemThread, String> {
    validate_item(kind, number)?;
    let (comment_rows, mut truncated) = gitea_get_pages(
        config,
        &comments_path(repo, number)?,
        "",
        MAX_THREAD_ITEMS,
        2,
        "comments",
    )?;
    let mut comments: Vec<GiteaWorkItemComment> = comment_rows
        .iter()
        .filter_map(|row| parse_comment(row, &config.url, repo, kind, number))
        .collect();
    let mut review_decision = String::new();
    if kind == "pr" {
        let (review_rows, reviews_truncated) = gitea_get_pages(
            config,
            &reviews_path(repo, number)?,
            "",
            MAX_THREAD_ITEMS,
            2,
            "reviews",
        )?;
        truncated |= reviews_truncated;
        review_decision = review_decision_from_reviews(&review_rows);
        comments.extend(
            review_rows
                .iter()
                .filter_map(|row| parse_review(row, &config.url, repo, number)),
        );
    }
    comments.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(GiteaWorkItemThread {
        comments,
        truncated,
        review_decision,
        base_ref_name: String::new(),
        head_ref_name: String::new(),
    })
}

fn gitea_work_item_comment_for(
    config: &GiteaConfig,
    repo: &str,
    kind: &str,
    number: i64,
    body: &str,
) -> Result<String, String> {
    validate_item(kind, number)?;
    let body = body.trim();
    if body.is_empty() {
        return Err("Comment cannot be empty".into());
    }
    let response = gitea_post_json(
        config,
        &comments_path(repo, number)?,
        &json!({ "body": body }),
    )?;
    let id = response
        .value
        .get("id")
        .and_then(Value::as_i64)
        .or_else(|| {
            response
                .value
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| id.parse().ok())
        })
        .ok_or_else(|| "Gitea did not return a comment".to_string())?;
    let url = string_field(&response.value, "html_url")
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| comment_url(&config.url, repo, kind, number, id));
    Ok(url)
}

fn gitea_mr_diff_for(config: &GiteaConfig, repo: &str, number: i64) -> Result<GiteaMrDiff, String> {
    validate_item("pr", number)?;
    let (file_rows, mut truncated) = gitea_get_pages(
        config,
        &files_path(repo, number)?,
        "",
        MAX_DIFF_FILES,
        6,
        "pull request files",
    )?;
    let files = parse_files(&file_rows);
    let additions = files.iter().map(|file| file.additions).sum();
    let deletions = files.iter().map(|file| file.deletions).sum();
    let patch_path = format!("{}.diff", item_path(repo, "pr", number)?);
    let (patch, patch_truncated) = gitea_get_text(config, &patch_path, MAX_DIFF_BYTES)?;
    truncated |= patch_truncated;
    Ok(GiteaMrDiff {
        additions,
        deletions,
        files,
        patch,
        truncated,
    })
}

fn validate_kind(kind: &str) -> Result<(), String> {
    if kind == "issue" || kind == "pr" {
        Ok(())
    } else {
        Err("Unknown Gitea task kind".into())
    }
}

fn validate_item(kind: &str, number: i64) -> Result<(), String> {
    validate_kind(kind)?;
    if number <= 0 {
        return Err("Invalid Gitea item number".into());
    }
    Ok(())
}

fn split_repo(repo: &str) -> Result<(&str, &str), String> {
    let repo = repo.trim();
    let mut parts = repo.split('/');
    let owner = parts.next().unwrap_or("");
    let name = parts.next().unwrap_or("");
    if owner.is_empty() || name.is_empty() || parts.next().is_some() {
        return Err("Invalid Gitea repository".into());
    }
    Ok((owner, name))
}

fn validate_repo(repo: &str) -> Result<String, String> {
    let repo = repo.trim();
    if valid_repo_path(repo) {
        Ok(repo.to_string())
    } else {
        Err("Invalid Gitea repository".into())
    }
}

fn item_path(repo: &str, kind: &str, number: i64) -> Result<String, String> {
    let (owner, name) = split_repo(repo)?;
    let resource = if kind == "pr" { "pulls" } else { "issues" };
    Ok(format!(
        "/repos/{}/{}/{}/{number}",
        encode_path_component(owner),
        encode_path_component(name),
        resource
    ))
}

fn issue_path(repo: &str, number: i64) -> Result<String, String> {
    let (owner, name) = split_repo(repo)?;
    Ok(format!(
        "/repos/{}/{}/issues/{number}",
        encode_path_component(owner),
        encode_path_component(name)
    ))
}

fn comments_path(repo: &str, number: i64) -> Result<String, String> {
    Ok(format!("{}/comments", issue_path(repo, number)?))
}

fn files_path(repo: &str, number: i64) -> Result<String, String> {
    let (owner, name) = split_repo(repo)?;
    Ok(format!(
        "/repos/{}/{}/pulls/{number}/files",
        encode_path_component(owner),
        encode_path_component(name)
    ))
}

fn reviews_path(repo: &str, number: i64) -> Result<String, String> {
    let (owner, name) = split_repo(repo)?;
    Ok(format!(
        "/repos/{}/{}/pulls/{number}/reviews",
        encode_path_component(owner),
        encode_path_component(name)
    ))
}

fn parse_search_row(
    row: &Value,
    kind: &str,
    attention: &str,
    base_url: &str,
) -> Option<GiteaWorkItem> {
    let repo = row.get("repository").and_then(|repository| {
        string_field(repository, "full_name").or_else(|| {
            let owner = string_field(repository, "owner")?;
            let name = string_field(repository, "name")?;
            Some(format!("{owner}/{name}"))
        })
    })?;
    if !valid_repo_path(&repo) {
        return None;
    }
    parse_work_item(row, kind, &repo, attention, base_url)
}

fn item_number(row: &Value) -> Option<i64> {
    row.get("number")
        .and_then(Value::as_i64)
        .or_else(|| row.get("index").and_then(Value::as_i64))
        .or_else(|| row.get("id").and_then(Value::as_i64))
        .filter(|number| *number > 0)
}

fn parse_work_item(
    row: &Value,
    kind: &str,
    repo: &str,
    attention: &str,
    base_url: &str,
) -> Option<GiteaWorkItem> {
    let number = item_number(row)?;
    let title = string_field(row, "title").unwrap_or_default();
    let title_lower = title.to_ascii_lowercase();
    let merged = kind == "pr"
        && (row.get("merged").and_then(Value::as_bool).unwrap_or(false)
            || row.get("merged_at").is_some_and(|value| !value.is_null())
            || row
                .get("pull_request")
                .and_then(|pull| pull.get("merged"))
                .and_then(Value::as_bool)
                .unwrap_or(false));
    let state = if merged {
        "merged".to_string()
    } else {
        normalize_state(&string_field(row, "state").unwrap_or_default())
    };
    let draft = kind == "pr"
        && (row.get("draft").and_then(Value::as_bool).unwrap_or(false)
            || row
                .get("pull_request")
                .and_then(|pull| pull.get("draft"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
            || title_lower.starts_with("draft:")
            || title_lower.starts_with("wip:"));
    let mergeable = if kind == "pr" {
        row.get("mergeable")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    } else {
        true
    };
    let mut attention_reason = attention.to_string();
    if attention_reason.is_empty()
        && kind == "pr"
        && state == "open"
        && !draft
        && row.get("mergeable").and_then(Value::as_bool) == Some(false)
    {
        attention_reason = "unmergeable".into();
    }
    let url = string_field(row, "html_url")
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| web_url(base_url, repo, kind, number));
    Some(GiteaWorkItem {
        kind: kind.into(),
        number,
        title,
        url,
        state,
        state_reason: string_field(row, "state_reason").unwrap_or_default(),
        created_at: string_field(row, "created_at").unwrap_or_default(),
        updated_at: string_field(row, "updated_at").unwrap_or_default(),
        labels: parse_labels(row),
        assignees: parse_assignees(row),
        draft,
        mergeable,
        repo: repo.into(),
        attention_reason,
    })
}

fn parse_work_item_details(value: &Value, kind: &str) -> Result<GiteaWorkItemDetails, String> {
    if !value.is_object() {
        return Err("Gitea did not return that item".into());
    }
    let author = value.get("user");
    Ok(GiteaWorkItemDetails {
        body: string_field(value, "body").unwrap_or_default(),
        author: author.and_then(user_login).unwrap_or_default(),
        author_avatar_url: author
            .and_then(|author| string_field(author, "avatar_url"))
            .unwrap_or_default(),
        base_ref_name: if kind == "pr" {
            branch_ref(value.get("base"))
        } else {
            String::new()
        },
        head_ref_name: if kind == "pr" {
            branch_ref(value.get("head"))
        } else {
            String::new()
        },
        review_decision: String::new(),
    })
}

fn branch_ref(branch: Option<&Value>) -> String {
    let Some(branch) = branch else {
        return String::new();
    };
    string_field(branch, "ref")
        .filter(|value| !value.is_empty())
        .or_else(|| string_field(branch, "label"))
        .unwrap_or_default()
}

fn parse_comment(
    row: &Value,
    base_url: &str,
    repo: &str,
    kind: &str,
    number: i64,
) -> Option<GiteaWorkItemComment> {
    let id = row
        .get("id")
        .and_then(Value::as_i64)
        .map(|id| id.to_string())
        .or_else(|| string_field(row, "id"))?;
    let author = row.get("user");
    let url = string_field(row, "html_url")
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| {
            id.parse::<i64>()
                .map(|id| comment_url(base_url, repo, kind, number, id))
                .unwrap_or_default()
        });
    Some(GiteaWorkItemComment {
        id,
        kind: "comment".into(),
        author: author.and_then(user_login).unwrap_or_default(),
        author_avatar_url: author
            .and_then(|author| string_field(author, "avatar_url"))
            .unwrap_or_default(),
        body: string_field(row, "body").unwrap_or_default(),
        created_at: string_field(row, "created_at").unwrap_or_default(),
        url,
        state: String::new(),
        path: String::new(),
        line: None,
        resolved: false,
        thread_id: String::new(),
        replies: Vec::new(),
    })
}

fn parse_review(
    row: &Value,
    base_url: &str,
    repo: &str,
    number: i64,
) -> Option<GiteaWorkItemComment> {
    let id = row
        .get("id")
        .and_then(Value::as_i64)
        .map(|id| format!("review-{id}"))
        .or_else(|| string_field(row, "id").map(|id| format!("review-{id}")))?;
    let author = row.get("user");
    let state = string_field(row, "state")
        .unwrap_or_default()
        .to_ascii_uppercase();
    let url = string_field(row, "html_url")
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| web_url(base_url, repo, "pr", number));
    Some(GiteaWorkItemComment {
        id,
        kind: "review".into(),
        author: author.and_then(user_login).unwrap_or_default(),
        author_avatar_url: author
            .and_then(|author| string_field(author, "avatar_url"))
            .unwrap_or_default(),
        body: string_field(row, "body").unwrap_or_default(),
        created_at: string_field(row, "submitted_at")
            .filter(|value| !value.is_empty())
            .or_else(|| string_field(row, "updated_at"))
            .unwrap_or_default(),
        url,
        state,
        path: String::new(),
        line: None,
        resolved: row
            .get("dismissed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        thread_id: String::new(),
        replies: Vec::new(),
    })
}

fn review_decision_from_reviews(rows: &[Value]) -> String {
    let mut latest: Option<(i64, i64, &'static str)> = None;
    for row in rows {
        if row
            .get("dismissed")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || row.get("stale").and_then(Value::as_bool).unwrap_or(false)
        {
            continue;
        }
        let state = string_field(row, "state")
            .unwrap_or_default()
            .to_ascii_uppercase();
        let decision = match state.as_str() {
            "APPROVED" => "APPROVED",
            "REQUEST_CHANGES" => "CHANGES_REQUESTED",
            "COMMENT" => "COMMENTED",
            _ => continue,
        };
        let at = string_field(row, "submitted_at")
            .filter(|value| !value.is_empty())
            .or_else(|| string_field(row, "updated_at"))
            .unwrap_or_default();
        let at = crate::inbox::timestamp_ms(&at);
        let id = row.get("id").and_then(Value::as_i64).unwrap_or(0);
        if latest.is_none_or(|(latest_at, latest_id, _)| (at, id) >= (latest_at, latest_id)) {
            latest = Some((at, id, decision));
        }
    }
    latest
        .map(|(_, _, decision)| decision.to_string())
        .unwrap_or_default()
}

fn parse_files(rows: &[Value]) -> Vec<GiteaMrFile> {
    rows.iter()
        .filter_map(|row| {
            let path = string_field(row, "filename")
                .filter(|path| !path.is_empty())
                .or_else(|| string_field(row, "previous_filename"))?;
            Some(GiteaMrFile {
                path,
                additions: row
                    .get("additions")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .max(0),
                deletions: row
                    .get("deletions")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .max(0),
            })
        })
        .collect()
}

fn parse_labels(row: &Value) -> Vec<GiteaLabel> {
    row.get("labels")
        .and_then(Value::as_array)
        .map(|labels| {
            labels
                .iter()
                .filter_map(|label| {
                    if let Some(name) = label.as_str() {
                        let name = name.trim();
                        if name.is_empty() {
                            return None;
                        }
                        return Some(GiteaLabel {
                            name: name.to_string(),
                            color: String::new(),
                        });
                    }
                    let name = string_field(label, "name")?;
                    if name.is_empty() {
                        return None;
                    }
                    Some(GiteaLabel {
                        name,
                        color: string_field(label, "color")
                            .unwrap_or_default()
                            .trim_start_matches('#')
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_assignees(row: &Value) -> Vec<GiteaAssignee> {
    let mut people: Vec<&Value> = row
        .get("assignees")
        .and_then(Value::as_array)
        .map(|people| people.iter().collect())
        .unwrap_or_default();
    if people.is_empty() {
        if let Some(assignee) = row.get("assignee").filter(|value| value.is_object()) {
            people.push(assignee);
        }
    }
    people
        .into_iter()
        .filter_map(|person| {
            if let Some(login) = person.as_str() {
                let login = login.trim();
                if login.is_empty() {
                    return None;
                }
                return Some(GiteaAssignee {
                    login: login.to_string(),
                    avatar_url: String::new(),
                });
            }
            let login = user_login(person)?;
            Some(GiteaAssignee {
                login,
                avatar_url: string_field(person, "avatar_url").unwrap_or_default(),
            })
        })
        .collect()
}

fn user_login(user: &Value) -> Option<String> {
    string_field(user, "login")
        .filter(|login| !login.is_empty())
        .or_else(|| string_field(user, "username").filter(|login| !login.is_empty()))
        .or_else(|| string_field(user, "full_name").filter(|login| !login.is_empty()))
}

fn normalize_state(state: &str) -> String {
    match state.trim().to_ascii_lowercase().as_str() {
        "opened" | "open" => "open".into(),
        "closed" => "closed".into(),
        "merged" => "merged".into(),
        other => other.into(),
    }
}

fn web_url(base_url: &str, repo: &str, kind: &str, number: i64) -> String {
    let resource = if kind == "pr" { "pulls" } else { "issues" };
    format!(
        "{}/{}/{resource}/{number}",
        base_url.trim_end_matches('/'),
        repo
    )
}

fn comment_url(base_url: &str, repo: &str, kind: &str, number: i64, id: i64) -> String {
    format!(
        "{}#issuecomment-{id}",
        web_url(base_url, repo, kind, number)
    )
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
}

fn join_query(extra: &str, page: u32, limit: u32) -> String {
    if extra.is_empty() {
        format!("?page={page}&limit={limit}")
    } else {
        format!("?{extra}&page={page}&limit={limit}")
    }
}

fn link_has_next(link: &str) -> bool {
    let lower = link.to_ascii_lowercase();
    lower.contains("rel=\"next\"") || lower.contains("rel=next")
}

#[derive(Debug)]
struct GiteaResponse {
    value: Value,
    link_next: bool,
    total_count: Option<u64>,
}

fn gitea_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(HTTP_TIMEOUT)
        .redirects(0)
        .build()
}

fn api_url(config: &GiteaConfig, path: &str) -> String {
    format!(
        "{}/api/v1{}",
        config.url.trim_end_matches('/'),
        if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        }
    )
}

fn authorization(token: &str) -> String {
    format!("token {token}")
}

fn gitea_get(config: &GiteaConfig, path: &str) -> Result<GiteaResponse, String> {
    let url = api_url(config, path);
    let agent = gitea_agent();
    let result = agent
        .get(&url)
        .set("Authorization", &authorization(&config.token))
        .set("Accept", "application/json")
        .set("User-Agent", USER_AGENT)
        .call();
    read_gitea_response(result)
}

fn gitea_post_json(
    config: &GiteaConfig,
    path: &str,
    body: &Value,
) -> Result<GiteaResponse, String> {
    let url = api_url(config, path);
    let payload = serde_json::to_string(body).map_err(|error| error.to_string())?;
    let agent = gitea_agent();
    let result = agent
        .post(&url)
        .set("Authorization", &authorization(&config.token))
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .set("User-Agent", USER_AGENT)
        .send_string(&payload);
    read_gitea_response(result)
}

fn gitea_get_text(
    config: &GiteaConfig,
    path: &str,
    max_bytes: usize,
) -> Result<(String, bool), String> {
    let url = api_url(config, path);
    let agent = gitea_agent();
    let response = match agent
        .get(&url)
        .set("Authorization", &authorization(&config.token))
        .set("Accept", "text/plain, application/json")
        .set("User-Agent", USER_AGENT)
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let body = response.into_string().unwrap_or_default();
            return Err(gitea_http_error(status, &body));
        }
        Err(_) => return Err("Could not reach Gitea".into()),
    };
    let status = response.status();
    if !(200..300).contains(&status) {
        let body = response.into_string().unwrap_or_default();
        return Err(gitea_http_error(status, &body));
    }
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| "Gitea returned an unreadable response".to_string())?;
    let truncated = bytes.len() > max_bytes;
    if truncated {
        bytes.truncate(max_bytes);
    }
    Ok((String::from_utf8_lossy(&bytes).into_owned(), truncated))
}

fn read_gitea_response(
    result: Result<ureq::Response, ureq::Error>,
) -> Result<GiteaResponse, String> {
    let response = match result {
        Ok(response) => response,
        Err(ureq::Error::Status(401, _)) | Err(ureq::Error::Status(403, _)) => {
            return Err("Gitea access token is invalid or lacks permission".into());
        }
        Err(ureq::Error::Status(status, response)) => {
            let body = response.into_string().unwrap_or_default();
            return Err(gitea_http_error(status, &body));
        }
        Err(_) => return Err("Could not reach Gitea".into()),
    };
    let status = response.status();
    let link_next = response.header("Link").is_some_and(link_has_next);
    let total_count = response
        .header("X-Total-Count")
        .and_then(|total| total.trim().parse::<u64>().ok());
    let body = response
        .into_string()
        .map_err(|_| "Gitea returned an unreadable response".to_string())?;
    if !(200..300).contains(&status) {
        return Err(gitea_http_error(status, &body));
    }
    let value =
        serde_json::from_str(&body).map_err(|_| "Gitea returned invalid JSON".to_string())?;
    Ok(GiteaResponse {
        value,
        link_next,
        total_count,
    })
}

fn gitea_http_error(status: u16, body: &str) -> String {
    if status == 401 || status == 403 {
        return "Gitea access token is invalid or lacks permission".into();
    }
    let message = serde_json::from_str::<Value>(body).ok().and_then(|value| {
        value
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .map(str::to_string)
    });
    if status == 404 {
        return match message {
            Some(message) if !message.eq_ignore_ascii_case("not found") => {
                format!("Gitea not found: {message}")
            }
            _ => {
                "Gitea did not find what was requested (404). Check the URL and repository.".into()
            }
        };
    }
    message.unwrap_or_else(|| format!("Gitea request failed ({status})"))
}

fn gitea_get_pages(
    config: &GiteaConfig,
    path: &str,
    extra: &str,
    max_items: u32,
    max_pages: u32,
    what: &str,
) -> Result<(Vec<Value>, bool), String> {
    let max_items = max_items.max(1);
    let per_page = max_items.min(MAX_PAGE_SIZE);
    let max_pages = max_pages.max(1);
    let mut items = Vec::new();
    let mut page = 1;
    let mut truncated = false;
    loop {
        let response = gitea_get(
            config,
            &format!("{path}{}", join_query(extra, page, per_page)),
        )?;
        let rows = response
            .value
            .as_array()
            .ok_or_else(|| format!("Gitea did not return {what}"))?;
        let remaining = (max_items as usize).saturating_sub(items.len());
        if rows.len() > remaining {
            items.extend(rows.iter().take(remaining).cloned());
            truncated = true;
            break;
        }
        items.extend(rows.iter().cloned());
        let has_next = response.link_next
            || response
                .total_count
                .is_some_and(|total| (items.len() as u64) < total);
        if items.len() >= max_items as usize {
            truncated |= has_next;
            break;
        }
        if rows.is_empty() || !has_next {
            break;
        }
        if page >= max_pages {
            truncated = true;
            break;
        }
        page += 1;
    }
    Ok((items, truncated))
}

fn normalize_gitea_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("Enter your Gitea URL (e.g. https://git.example.com)".into());
    }
    if raw.chars().any(char::is_whitespace) || raw.contains(['?', '#', '\\']) {
        return Err("Gitea URL is invalid".into());
    }
    if raw.contains("://") && !raw.starts_with("https://") && !raw.starts_with("http://") {
        return Err("Gitea URL must use HTTP or HTTPS".into());
    }
    let value = if raw.starts_with("https://") || raw.starts_with("http://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let (scheme, rest) = value
        .split_once("://")
        .ok_or_else(|| "Gitea URL must use HTTP or HTTPS".to_string())?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if authority.is_empty() || authority.contains('@') {
        return Err("Gitea URL is invalid".into());
    }
    let segments: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.iter().any(|segment| {
        matches!(
            segment.to_ascii_lowercase().as_str(),
            "." | ".." | "%2e" | "%2e%2e" | "%2e." | ".%2e"
        )
    }) {
        return Err("Gitea URL is invalid".into());
    }
    let mut normalized = format!("{scheme}://{authority}");
    if !segments.is_empty() {
        normalized.push('/');
        normalized.push_str(&segments.join("/"));
    }
    let trimmed = normalized.trim_end_matches('/');
    let trimmed = if trimmed.to_ascii_lowercase().ends_with("/api/v1") {
        &trimmed[..trimmed.len() - "/api/v1".len()]
    } else {
        trimmed
    };
    Ok(trimmed.trim_end_matches('/').to_string())
}

fn encode_path_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn gitea_repo_for(root: &Path, gitea_url: &str) -> Result<String, String> {
    let mut cmd = Command::new("git");
    crate::process::configure_child(&mut cmd);
    crate::scm::shell::apply_gui_env(&mut cmd);
    let output = cmd
        .args(["config", "--get-regexp", r"^remote\..*\.url$"])
        .current_dir(root)
        .output()
        .map_err(|_| "Could not run git".to_string())?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err("Could not read git remotes".into());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut matches = Vec::new();
    for line in stdout.lines() {
        let Some((name, remote)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if let Some(repo) = project_from_remote(remote.trim(), gitea_url) {
            matches.push((name == "remote.origin.url", repo));
        }
    }
    matches
        .iter()
        .find(|(origin, _)| *origin)
        .or_else(|| matches.first())
        .map(|(_, repo)| repo.clone())
        .ok_or_else(|| "No Gitea remote matches the configured host".to_string())
}

fn project_from_remote(remote: &str, gitea_url: &str) -> Option<String> {
    let configured = configured_remote(gitea_url)?;
    let (authority, mut path) = remote_authority_path(remote)?;
    if host_without_port(&authority) != host_without_port(&configured.authority) {
        return None;
    }
    path = path.trim_matches('/').to_string();
    let prefix = configured.path.trim_matches('/');
    if !prefix.is_empty() {
        path = path.strip_prefix(&format!("{prefix}/"))?.to_string();
    }
    if let Some(stripped) = path.strip_suffix(".git") {
        path = stripped.to_string();
    }
    if !valid_repo_path(&path) {
        return None;
    }
    Some(path)
}

struct ConfiguredRemote {
    authority: String,
    path: String,
}

fn configured_remote(url: &str) -> Option<ConfiguredRemote> {
    let normalized = normalize_gitea_url(url).ok()?;
    let (_, rest) = normalized.split_once("://")?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    Some(ConfiguredRemote {
        authority: authority.to_ascii_lowercase(),
        path: path.to_string(),
    })
}

fn remote_authority_path(remote: &str) -> Option<(String, String)> {
    let remote = remote.trim();
    if let Some((_, rest)) = remote.split_once("://") {
        let (authority, path) = rest.split_once('/')?;
        let authority = authority.rsplit('@').next()?.to_ascii_lowercase();
        return Some((authority, path.to_string()));
    }
    let (user_host, path) = remote.split_once(':')?;
    if user_host.contains('/') {
        return None;
    }
    let authority = user_host.rsplit('@').next()?.to_ascii_lowercase();
    Some((authority, path.to_string()))
}

fn host_without_port(authority: &str) -> String {
    let authority = authority.trim().to_ascii_lowercase();
    if authority.starts_with('[') {
        return authority
            .split(']')
            .next()
            .map(|host| format!("{host}]"))
            .unwrap_or(authority);
    }
    authority
        .split(':')
        .next()
        .unwrap_or(&authority)
        .to_string()
}

fn valid_repo_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|part| {
            !part.is_empty()
                && *part != "."
                && *part != ".."
                && !part.chars().any(char::is_whitespace)
                && !part.contains(['?', '#', '\\'])
                && !part.chars().any(char::is_control)
        })
}

fn config_path(app: &Path) -> Result<PathBuf, String> {
    Ok(app.join("gitea-config.json"))
}

fn read_config(app: &Path) -> Result<Option<GiteaConfig>, String> {
    let path = config_path(app)?;
    match fs::read_to_string(path) {
        Ok(raw) => {
            let mut config: GiteaConfig =
                serde_json::from_str(&raw).map_err(|_| "Gitea settings are invalid".to_string())?;
            config.url = normalize_gitea_url(&config.url)?;
            config.token = config.token.trim().to_string();
            if config.token.is_empty() {
                Ok(None)
            } else {
                Ok(Some(config))
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn require_config(app: &Path) -> Result<GiteaConfig, String> {
    read_config(app)?.ok_or_else(|| "Connect Gitea in Settings".to_string())
}

fn write_config(app: &Path, config: &GiteaConfig) -> Result<(), String> {
    let path = config_path(app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let value = serde_json::to_string(config).map_err(|error| error.to_string())?;
    write_secret_file(&path, &value)
}

fn delete_config(app: &Path) -> Result<(), String> {
    let path = config_path(app)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

fn write_secret_file(path: &Path, value: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|error| error.to_string())?;
        file.write_all(value.as_bytes())
            .map_err(|error| error.to_string())?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, value).map_err(|error| error.to_string())
    }
}

fn expand_home(input: &str) -> PathBuf {
    if input == "~" {
        return crate::scm::shell::dirs_home()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(input));
    }
    if let Some(rest) = input.strip_prefix("~/") {
        return crate::scm::shell::dirs_home()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("~"))
            .join(rest);
    }
    PathBuf::from(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;

    #[derive(Clone, Debug)]
    struct RecordedRequest {
        method: String,
        path: String,
        headers: HashMap<String, String>,
        body: String,
    }

    struct MockReply {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    }

    impl MockReply {
        fn json(status: u16, body: Value) -> Self {
            Self {
                status,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: body.to_string(),
            }
        }
        fn text(status: u16, body: &str) -> Self {
            Self {
                status,
                headers: vec![("Content-Type".into(), "text/plain".into())],
                body: body.to_string(),
            }
        }
        fn header(mut self, name: &str, value: &str) -> Self {
            self.headers.push((name.into(), value.into()));
            self
        }
    }

    struct MockServer {
        base: String,
        requests: Arc<Mutex<Vec<RecordedRequest>>>,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl MockServer {
        fn start(handler: impl Fn(&RecordedRequest) -> MockReply + Send + Sync + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
            let addr = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let handler = Arc::new(handler);
            let requests_thread = requests.clone();
            let stop_thread = stop.clone();
            let handle = std::thread::spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            serve(stream, &*handler, &requests_thread);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                base: format!("http://{addr}"),
                requests,
                stop,
                handle: Some(handle),
            }
        }

        fn requests(&self) -> Vec<RecordedRequest> {
            self.requests.lock().unwrap().clone()
        }

        fn url(&self, path: &str) -> String {
            format!("{}{path}", self.base)
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn serve(
        stream: TcpStream,
        handler: &(dyn Fn(&RecordedRequest) -> MockReply + Send + Sync),
        requests: &Mutex<Vec<RecordedRequest>>,
    ) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let mut headers = HashMap::new();
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }
        let length = headers
            .get("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; length];
        if length > 0 {
            let _ = reader.read_exact(&mut body);
        }
        let request = RecordedRequest {
            method,
            path,
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        };
        let reply = handler(&request);
        requests.lock().unwrap().push(request);
        let reason = match reply.status {
            200 => "OK",
            201 => "Created",
            401 => "Unauthorized",
            404 => "Not Found",
            500 => "Internal Server Error",
            _ => "Status",
        };
        let mut response = format!(
            "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
            reply.status,
            reason,
            reply.body.len()
        );
        for (name, value) in reply.headers {
            response.push_str(&format!("{name}: {value}\r\n"));
        }
        response.push_str("\r\n");
        response.push_str(&reply.body);
        let mut stream = stream;
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
    }

    fn mock_config(server: &MockServer, url_suffix: &str) -> GiteaConfig {
        GiteaConfig {
            url: server.url(url_suffix),
            token: "secret-token".into(),
        }
    }

    #[test]
    fn normalizes_urls_with_trailing_slash_subpath_and_api_suffix() {
        assert_eq!(
            normalize_gitea_url("https://vps-zeryn.tailee4fac.ts.net/").unwrap(),
            "https://vps-zeryn.tailee4fac.ts.net"
        );
        assert_eq!(
            normalize_gitea_url("https://vps-zeryn.tailee4fac.ts.net/gitea/").unwrap(),
            "https://vps-zeryn.tailee4fac.ts.net/gitea"
        );
        assert_eq!(
            normalize_gitea_url("https://vps-zeryn.tailee4fac.ts.net/gitea/api/v1/").unwrap(),
            "https://vps-zeryn.tailee4fac.ts.net/gitea"
        );
        assert_eq!(
            normalize_gitea_url("git.example.com").unwrap(),
            "https://git.example.com"
        );
        assert_eq!(
            normalize_gitea_url("http://git.example.com:3000/gitea").unwrap(),
            "http://git.example.com:3000/gitea"
        );
        for bad in [
            "",
            "ftp://git.example.com",
            "https://user@git.example.com",
            "https://git.example.com/../gitea",
            "https://git.example.com/gitea?x=1",
            "https://git example.com",
        ] {
            assert!(normalize_gitea_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn detects_repo_from_remotes_matching_host_and_subpath() {
        let base = "https://vps-zeryn.tailee4fac.ts.net/gitea/";
        assert_eq!(
            project_from_remote(
                "https://vps-zeryn.tailee4fac.ts.net/gitea/eSagra/lab.git",
                base
            ),
            Some("eSagra/lab".into())
        );
        assert_eq!(
            project_from_remote(
                "ssh://git@vps-zeryn.tailee4fac.ts.net:2222/gitea/eSagra/lab.git",
                base
            ),
            Some("eSagra/lab".into())
        );
        assert_eq!(
            project_from_remote("git@vps-zeryn.tailee4fac.ts.net:gitea/eSagra/lab.git", base),
            Some("eSagra/lab".into())
        );
        assert_eq!(
            project_from_remote(
                "https://vps-zeryn.tailee4fac.ts.net/other/eSagra/lab.git",
                base
            ),
            None
        );
        assert_eq!(
            project_from_remote("https://github.com/eSagra/lab.git", base),
            None
        );
        assert_eq!(
            project_from_remote(
                "https://vps-zeryn.tailee4fac.ts.net/gitea/onlyowner.git",
                base
            ),
            None
        );
        assert_eq!(
            project_from_remote(
                "https://vps-zeryn.tailee4fac.ts.net/root/repo.git",
                "https://vps-zeryn.tailee4fac.ts.net/"
            ),
            Some("root/repo".into())
        );
    }

    #[test]
    fn reads_configured_repo_remote_from_git() {
        let dir = tempfile::tempdir().unwrap();
        let status = Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .expect("run git init");
        assert!(status.success());
        let status = Command::new("git")
            .args([
                "remote",
                "add",
                "origin",
                "https://vps-zeryn.tailee4fac.ts.net/gitea/eSagra/lab.git",
            ])
            .current_dir(dir.path())
            .status()
            .expect("run git remote add");
        assert!(status.success());
        assert_eq!(
            gitea_repo_for(dir.path(), "https://vps-zeryn.tailee4fac.ts.net/gitea/").unwrap(),
            "eSagra/lab"
        );
    }

    #[test]
    fn connects_with_token_header_and_stores_secret_file() {
        let server = MockServer::start(|request| match request.path.as_str() {
            "/gitea/api/v1/user" if request.method == "GET" => {
                MockReply::json(200, json!({ "id": 7, "login": "eSagra" }))
            }
            "/gitea/api/v1/user" => MockReply::json(401, json!({ "message": "unauthorized" })),
            _ => MockReply::json(404, json!({ "message": "not found" })),
        });
        let app = tempfile::tempdir().unwrap();
        let status = gitea_set_config(
            app.path().into(),
            format!("{}/gitea/", server.base),
            "  secret-token  ".into(),
        )
        .unwrap();
        assert!(status.connected);
        assert_eq!(status.url, server.url("/gitea"));
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/gitea/api/v1/user");
        assert_eq!(
            requests[0].headers.get("authorization").map(String::as_str),
            Some("token secret-token")
        );
        let saved = fs::read_to_string(app.path().join("gitea-config.json")).unwrap();
        assert!(saved.contains("secret-token"));
        assert!(gitea_status(app.path().into()).unwrap().connected);

        let status =
            gitea_set_config(app.path().into(), server.url("/gitea"), String::new()).unwrap();
        assert!(!status.connected);
        assert!(!app.path().join("gitea-config.json").exists());
    }

    #[test]
    fn rejects_invalid_token_with_clear_error() {
        let server =
            MockServer::start(|_| MockReply::json(401, json!({ "message": "invalid token" })));
        let app = tempfile::tempdir().unwrap();
        let error =
            gitea_set_config(app.path().into(), server.url("/gitea"), "bad".into()).unwrap_err();
        assert!(error.contains("token"), "{error}");
        assert!(!app.path().join("gitea-config.json").exists());
    }

    #[test]
    fn lists_issues_and_pulls_with_metadata_and_pagination() {
        let server = MockServer::start(|request| match request.path.as_str() {
            path if path.starts_with("/gitea/api/v1/repos/eSagra/lab/issues?") => {
                let page = path
                    .split("page=")
                    .nth(1)
                    .and_then(|value| value.split('&').next())
                    .and_then(|value| value.parse::<u32>().ok())
                    .unwrap_or(1);
                if page == 1 {
                    MockReply::json(
                        200,
                        json!([
                            {
                                "id": 101,
                                "number": 4,
                                "title": "Fix the lab pipeline",
                                "body": "Details",
                                "state": "open",
                                "html_url": "https://gitea.example/eSagra/lab/issues/4",
                                "created_at": "2026-10-01T10:00:00Z",
                                "updated_at": "2026-10-02T10:00:00Z",
                                "labels": [
                                    { "name": "bug", "color": "#e11d21" }
                                ],
                                "assignees": [
                                    { "login": "eSagra", "avatar_url": "https://gitea.example/avatar.png" }
                                ]
                            }
                        ]),
                    )
                    .header(
                        "Link",
                        "<https://gitea.example/api/v1/repos/eSagra/lab/issues?page=2&limit=2>; rel=\"next\"",
                    )
                } else {
                    MockReply::json(
                        200,
                        json!([
                            {
                                "id": 102,
                                "number": 5,
                                "title": "Second issue",
                                "state": "closed",
                                "html_url": "https://gitea.example/eSagra/lab/issues/5",
                                "updated_at": "2026-10-03T10:00:00Z"
                            }
                        ]),
                    )
                }
            }
            path if path.starts_with("/gitea/api/v1/repos/eSagra/lab/pulls?") => MockReply::json(
                200,
                json!([
                    {
                        "id": 201,
                        "number": 9,
                        "title": "Draft: Rework inbox",
                        "body": "PR body",
                        "state": "open",
                        "draft": true,
                        "mergeable": false,
                        "html_url": "https://gitea.example/eSagra/lab/pulls/9",
                        "created_at": "2026-10-04T10:00:00Z",
                        "updated_at": "2026-10-05T10:00:00Z",
                        "labels": [],
                        "assignees": [],
                        "user": { "login": "eSagra", "avatar_url": "https://gitea.example/avatar.png" },
                        "base": { "ref": "main", "label": "main" },
                        "head": { "ref": "feature/inbox", "label": "feature/inbox" }
                    },
                    {
                        "id": 202,
                        "number": 10,
                        "title": "Merged change",
                        "state": "closed",
                        "merged": true,
                        "merged_at": "2026-10-06T10:00:00Z",
                        "mergeable": false,
                        "html_url": "https://gitea.example/eSagra/lab/pulls/10",
                        "updated_at": "2026-10-06T10:00:00Z"
                    }
                ]),
            ),
            _ => MockReply::json(404, json!({ "message": "not found" })),
        });
        let config = mock_config(&server, "/gitea");
        let issues =
            gitea_list_work_items_for(&config, "eSagra/lab", "issue", false, "open", 2).unwrap();
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].number, 4);
        assert_eq!(issues[0].title, "Fix the lab pipeline");
        assert_eq!(issues[0].state, "open");
        assert_eq!(issues[0].labels[0].name, "bug");
        assert_eq!(issues[0].labels[0].color, "e11d21");
        assert_eq!(issues[0].assignees[0].login, "eSagra");
        assert_eq!(issues[0].created_at, "2026-10-01T10:00:00Z");
        assert_eq!(issues[0].updated_at, "2026-10-02T10:00:00Z");
        assert_eq!(issues[1].number, 5);
        assert_eq!(issues[1].state, "closed");

        let request_paths: Vec<String> = server.requests().into_iter().map(|r| r.path).collect();
        assert!(request_paths
            .iter()
            .any(|path| path
                .contains("/repos/eSagra/lab/issues?state=open&type=issues&page=1&limit=2")));
        assert!(request_paths
            .iter()
            .any(|path| path
                .contains("/repos/eSagra/lab/issues?state=open&type=issues&page=2&limit=2")));

        let pulls =
            gitea_list_work_items_for(&config, "eSagra/lab", "pr", false, "all", 40).unwrap();
        assert_eq!(pulls.len(), 2);
        assert_eq!(pulls[0].number, 9);
        assert!(pulls[0].draft);
        assert!(!pulls[0].mergeable);
        assert_eq!(pulls[0].attention_reason, "");
        assert_eq!(pulls[1].state, "merged");
        assert_eq!(pulls[1].attention_reason, "");
        assert_eq!(pulls[1].url, "https://gitea.example/eSagra/lab/pulls/10");
    }

    #[test]
    fn marks_unmergeable_open_pull_requests_for_attention() {
        let server = MockServer::start(|_| {
            MockReply::json(
                200,
                json!([
                    {
                        "number": 3,
                        "title": "Conflicting change",
                        "state": "open",
                        "mergeable": false,
                        "html_url": "https://gitea.example/eSagra/lab/pulls/3"
                    }
                ]),
            )
        });
        let config = mock_config(&server, "/gitea");
        let pulls =
            gitea_list_work_items_for(&config, "eSagra/lab", "pr", false, "open", 10).unwrap();
        assert!(!pulls[0].mergeable);
        assert_eq!(pulls[0].attention_reason, "unmergeable");
    }

    #[test]
    fn paginates_with_x_total_count_when_link_header_is_absent() {
        let server = MockServer::start(|request| {
            let page = request
                .path
                .split("page=")
                .nth(1)
                .and_then(|value| value.split('&').next())
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(1);
            if page == 1 {
                MockReply::json(
                    200,
                    json!([
                        { "number": 1, "title": "One", "state": "open" },
                        { "number": 2, "title": "Two", "state": "open" }
                    ]),
                )
                .header("X-Total-Count", "3")
            } else {
                MockReply::json(
                    200,
                    json!([{ "number": 3, "title": "Three", "state": "open" }]),
                )
                .header("X-Total-Count", "3")
            }
        });
        let config = mock_config(&server, "/gitea");
        let items =
            gitea_list_work_items_for(&config, "eSagra/lab", "issue", false, "open", 3).unwrap();
        assert_eq!(
            items.iter().map(|item| item.number).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn lists_needs_attention_from_assigned_and_review_requested_searches() {
        let server = MockServer::start(|request| {
            if request.path.contains("assigned=true") {
                MockReply::json(
                    200,
                    json!([
                        {
                            "number": 14,
                            "title": "Assigned PR",
                            "state": "open",
                            "html_url": "https://gitea.example/eSagra/lab/pulls/14",
                            "repository": { "full_name": "eSagra/lab" },
                            "pull_request": { "draft": false, "merged": false }
                        }
                    ]),
                )
            } else if request.path.contains("review_requested=true") {
                MockReply::json(
                    200,
                    json!([
                        {
                            "number": 14,
                            "title": "Assigned PR",
                            "state": "open",
                            "repository": { "full_name": "eSagra/lab" }
                        },
                        {
                            "number": 15,
                            "title": "Review PR",
                            "state": "open",
                            "html_url": "https://gitea.example/eSagra/lab/pulls/15",
                            "repository": { "full_name": "eSagra/lab" }
                        }
                    ]),
                )
            } else {
                MockReply::json(404, json!({ "message": "not found" }))
            }
        });
        let config = mock_config(&server, "/gitea");
        let items = gitea_list_todos_for(&config, "pr", 20).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].number, 14);
        assert_eq!(items[0].attention_reason, "assigned");
        assert_eq!(items[0].repo, "eSagra/lab");
        assert_eq!(items[1].number, 15);
        assert_eq!(items[1].attention_reason, "review_requested");
        let paths: Vec<String> = server.requests().into_iter().map(|r| r.path).collect();
        assert!(paths
            .iter()
            .any(|path| path.contains("/repos/issues/search?state=open&type=pulls&assigned=true")));
        assert!(paths.iter().any(|path| path
            .contains("/repos/issues/search?state=open&type=pulls&review_requested=true")));
    }

    #[test]
    fn reads_details_thread_reviews_and_posts_comments() {
        let server = MockServer::start(|request| {
            match (request.method.as_str(), request.path.as_str()) {
                ("GET", "/gitea/api/v1/repos/eSagra/lab/pulls/9") => MockReply::json(
                    200,
                    json!({
                        "number": 9,
                        "title": "Rework inbox",
                        "body": "PR description",
                        "state": "open",
                        "draft": false,
                        "mergeable": true,
                        "user": { "login": "eSagra", "avatar_url": "https://gitea.example/avatar.png" },
                        "base": { "ref": "main" },
                        "head": { "ref": "feature/inbox" }
                    }),
                ),
                ("GET", path)
                    if path.starts_with("/gitea/api/v1/repos/eSagra/lab/pulls/9/reviews?") =>
                {
                    MockReply::json(
                        200,
                        json!([
                            {
                                "id": 50,
                                "state": "COMMENT",
                                "body": "Looks reasonable",
                                "user": { "login": "reviewer" },
                                "submitted_at": "2026-10-02T09:00:00Z",
                                "html_url": "https://gitea.example/eSagra/lab/pulls/9#review-50"
                            },
                            {
                                "id": 51,
                                "state": "APPROVED",
                                "body": "",
                                "user": { "login": "maintainer" },
                                "submitted_at": "2026-10-03T09:00:00Z",
                                "html_url": "https://gitea.example/eSagra/lab/pulls/9#review-51"
                            }
                        ]),
                    )
                }
                ("GET", path)
                    if path.starts_with("/gitea/api/v1/repos/eSagra/lab/issues/9/comments?") =>
                {
                    MockReply::json(
                        200,
                        json!([
                            {
                                "id": 77,
                                "body": "First comment",
                                "user": { "login": "alice", "avatar_url": "https://gitea.example/alice.png" },
                                "created_at": "2026-10-01T09:00:00Z",
                                "html_url": "https://gitea.example/eSagra/lab/pulls/9#issuecomment-77"
                            }
                        ]),
                    )
                }
                ("POST", "/gitea/api/v1/repos/eSagra/lab/issues/9/comments") => {
                    assert_eq!(
                        request.headers.get("authorization").map(String::as_str),
                        Some("token secret-token")
                    );
                    assert_eq!(
                        request.headers.get("content-type").map(String::as_str),
                        Some("application/json")
                    );
                    assert_eq!(
                        serde_json::from_str::<Value>(&request.body).unwrap(),
                        json!({ "body": "New comment" })
                    );
                    MockReply::json(
                        201,
                        json!({
                            "id": 78,
                            "body": "New comment",
                            "html_url": "https://gitea.example/eSagra/lab/pulls/9#issuecomment-78"
                        }),
                    )
                }
                ("GET", "/gitea/api/v1/repos/eSagra/lab/issues/4") => MockReply::json(
                    200,
                    json!({
                        "number": 4,
                        "title": "Issue",
                        "body": "Issue description",
                        "state": "open",
                        "user": { "login": "alice" }
                    }),
                ),
                _ => MockReply::json(404, json!({ "message": "not found" })),
            }
        });
        let config = mock_config(&server, "/gitea");
        let details = gitea_work_item_details_for(&config, "eSagra/lab", "pr", 9).unwrap();
        assert_eq!(details.body, "PR description");
        assert_eq!(details.author, "eSagra");
        assert_eq!(
            details.author_avatar_url,
            "https://gitea.example/avatar.png"
        );
        assert_eq!(details.base_ref_name, "main");
        assert_eq!(details.head_ref_name, "feature/inbox");
        assert_eq!(details.review_decision, "APPROVED");

        let issue_details = gitea_work_item_details_for(&config, "eSagra/lab", "issue", 4).unwrap();
        assert_eq!(issue_details.body, "Issue description");
        assert_eq!(issue_details.author, "alice");
        assert!(issue_details.base_ref_name.is_empty());

        let thread = gitea_work_item_thread_for(&config, "eSagra/lab", "pr", 9).unwrap();
        assert_eq!(thread.comments.len(), 3);
        assert_eq!(thread.comments[0].id, "77");
        assert_eq!(thread.comments[0].kind, "comment");
        assert_eq!(thread.comments[0].author, "alice");
        assert_eq!(thread.comments[1].id, "review-50");
        assert_eq!(thread.comments[1].kind, "review");
        assert_eq!(thread.comments[1].state, "COMMENT");
        assert_eq!(thread.comments[2].id, "review-51");
        assert_eq!(thread.comments[2].state, "APPROVED");
        assert_eq!(thread.review_decision, "APPROVED");
        assert!(!thread.truncated);

        let url =
            gitea_work_item_comment_for(&config, "eSagra/lab", "pr", 9, "New comment").unwrap();
        assert_eq!(
            url,
            "https://gitea.example/eSagra/lab/pulls/9#issuecomment-78"
        );
        let post = server
            .requests()
            .into_iter()
            .find(|request| request.method == "POST")
            .unwrap();
        assert_eq!(
            post.path,
            "/gitea/api/v1/repos/eSagra/lab/issues/9/comments"
        );
    }

    #[test]
    fn reads_pull_request_files_and_diff() {
        let server = MockServer::start(|request| match request.path.as_str() {
            path if path.starts_with("/gitea/api/v1/repos/eSagra/lab/pulls/9/files?") => {
                MockReply::json(
                    200,
                    json!([
                        { "filename": "src/lib.rs", "additions": 4, "deletions": 2, "changes": 6 },
                        { "filename": "README.md", "additions": 1, "deletions": 0, "changes": 1 }
                    ]),
                )
            }
            "/gitea/api/v1/repos/eSagra/lab/pulls/9.diff" => {
                MockReply::text(200, "diff --git a/src/lib.rs b/src/lib.rs\n+new line\n")
            }
            _ => MockReply::json(404, json!({ "message": "not found" })),
        });
        let config = mock_config(&server, "/gitea");
        let diff = gitea_mr_diff_for(&config, "eSagra/lab", 9).unwrap();
        assert_eq!(diff.files.len(), 2);
        assert_eq!(diff.files[0].path, "src/lib.rs");
        assert_eq!(diff.additions, 5);
        assert_eq!(diff.deletions, 2);
        assert!(diff.patch.contains("+new line"));
        assert!(!diff.truncated);
    }

    #[test]
    fn surfaces_401_and_404_with_clear_errors() {
        let server = MockServer::start(|request| {
            if request
                .headers
                .get("authorization")
                .is_some_and(|value| value.contains("bad"))
            {
                MockReply::json(401, json!({ "message": "invalid token" }))
            } else {
                MockReply::json(404, json!({ "message": "Issue does not exist" }))
            }
        });
        let config = mock_config(&server, "/gitea");
        let error = gitea_work_item_details_for(&config, "eSagra/lab", "issue", 99).unwrap_err();
        assert!(
            error.contains("404") || error.contains("not found"),
            "{error}"
        );
        assert!(
            error.contains("Issue does not exist") || error.contains("not find"),
            "{error}"
        );

        let unauthorized = GiteaConfig {
            url: server.url("/gitea"),
            token: "bad".into(),
        };
        let error = gitea_get(&unauthorized, "/user").unwrap_err();
        assert!(error.contains("token"), "{error}");
    }

    #[test]
    fn rejects_invalid_repo_and_item_inputs_before_network() {
        assert!(validate_repo("").is_err());
        assert!(validate_repo("owner").is_err());
        assert!(validate_repo("owner/repo/extra").is_err());
        assert!(validate_repo("owner/../repo").is_err());
        assert!(validate_repo("owner/repo name").is_err());
        assert!(validate_kind("discussion").is_err());
        assert!(validate_item("issue", 0).is_err());
        assert!(validate_item("pr", -1).is_err());
    }
}
