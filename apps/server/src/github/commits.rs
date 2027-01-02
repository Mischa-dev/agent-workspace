//! AWD-353: the commits between two versions of a repository, for the tasks
//! a release holds (`code_host::releases`). Read with the installation the
//! space connected, contents only. A commit's message is read for the tasks
//! its first line names and never kept.

use chrono::{DateTime, Utc};
use serde::{Deserialize, de::DeserializeOwned};
use uuid::Uuid;

use super::{
    GitHubClient, GitHubError, InstallationToken, InstallationTokenScope, decode_response_within,
    github_headers, whole_commit_from,
};
use crate::{
    AppState,
    code_host::releases::{Commit, MAX_COMMITS},
    error::AppError,
};

const PAGE: usize = 100;
/// The first version seen is only read this far back.
const FIRST_COMMITS: usize = 300;
/// A comparison's first page carries the files it changed too.
const COMPARISON_BYTES: usize = 16 * 1024 * 1024;

/// What lies between two versions.
#[derive(Debug)]
pub(crate) enum BetweenCommits {
    Newer(Vec<Commit>),
    /// The version is an older one: a rollback, which brings no work.
    Older,
}

/// Why the commits couldn't be read.
#[derive(Debug)]
pub(crate) enum CommitsUnavailable {
    /// The repository isn't connected to a code host the server can ask.
    NotConnected,
    NoAnswer,
}

#[derive(Deserialize)]
struct GitHubCommit {
    sha: String,
    commit: GitHubCommitDetail,
}

#[derive(Deserialize)]
struct GitHubCommitDetail {
    message: String,
    committer: Option<GitHubCommitter>,
}

#[derive(Deserialize)]
struct GitHubCommitter {
    date: DateTime<Utc>,
}

#[derive(Deserialize)]
struct GitHubComparison {
    status: String,
    total_commits: usize,
    commits: Vec<GitHubCommit>,
}

impl From<GitHubCommit> for Commit {
    fn from(commit: GitHubCommit) -> Self {
        Self {
            sha: commit.sha,
            subject: commit
                .commit
                .message
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned(),
            landed_at: commit
                .commit
                .committer
                .map_or_else(Utc::now, |committer| committer.date),
        }
    }
}

impl GitHubClient {
    async fn commits_page<T: DeserializeOwned>(
        &self,
        token: &InstallationToken,
        path: &[&str],
        query: &[(&str, &str)],
        page: usize,
    ) -> Result<T, GitHubError> {
        let mut url =
            reqwest::Url::parse(&self.config.api_base_url).map_err(|_| GitHubError::Response)?;
        url.path_segments_mut()
            .map_err(|_| GitHubError::Response)?
            .push("repos")
            .extend(path);
        url.query_pairs_mut()
            .extend_pairs(query)
            .append_pair("per_page", &PAGE.to_string())
            .append_pair("page", &page.to_string());
        decode_response_within(
            self.http
                .get(url)
                .headers(github_headers(token.expose())?)
                .send()
                .await
                .map_err(|_| GitHubError::Http)?,
            COMPARISON_BYTES,
        )
        .await
    }

    /// The whole commit that begins with `start`; `None` when what the code
    /// host answers with isn't that.
    pub(super) async fn whole_commit(
        &self,
        token: &InstallationToken,
        owner: &str,
        name: &str,
        start: &str,
    ) -> Result<Option<String>, GitHubError> {
        let commit = self
            .commits_page::<GitHubCommit>(token, &[owner, name, "commits", start], &[], 1)
            .await?;
        Ok(whole_commit_from(start, commit.sha))
    }

    async fn commits_between(
        &self,
        token: &InstallationToken,
        (owner, name): (&str, &str),
        previous: Option<&str>,
        commit: &str,
    ) -> Result<BetweenCommits, GitHubError> {
        let mut found = Vec::new();
        let Some(previous) = previous else {
            for page in 1..=FIRST_COMMITS / PAGE {
                let commits = self
                    .commits_page::<Vec<GitHubCommit>>(
                        token,
                        &[owner, name, "commits"],
                        &[("sha", commit)],
                        page,
                    )
                    .await?;
                let last = commits.len() < PAGE;
                found.extend(commits.into_iter().map(Commit::from));
                if last {
                    break;
                }
            }
            return Ok(BetweenCommits::Newer(found));
        };
        let between = format!("{previous}...{commit}");
        for page in 1..=MAX_COMMITS / PAGE {
            let comparison = self
                .commits_page::<GitHubComparison>(
                    token,
                    &[owner, name, "compare", &between],
                    &[],
                    page,
                )
                .await?;
            if matches!(comparison.status.as_str(), "behind" | "identical") {
                return Ok(BetweenCommits::Older);
            }
            let last = comparison.commits.is_empty();
            found.extend(comparison.commits.into_iter().map(Commit::from));
            if last || found.len() >= comparison.total_commits {
                break;
            }
        }
        Ok(BetweenCommits::Newer(found))
    }
}

/// The commits a repository gained from `previous` to `commit`, or, when
/// nothing was live before, the newest ones up to `commit`.
pub(crate) async fn between(
    state: &AppState,
    space_id: Uuid,
    repository_id: Uuid,
    previous: Option<&str>,
    commit: &str,
) -> Result<Result<BetweenCommits, CommitsUnavailable>, AppError> {
    let Some(config) = state.config.github.as_ref() else {
        return Ok(Err(CommitsUnavailable::NotConnected));
    };
    let scope = sqlx::query_as::<_, (i64, i64, String, String)>(
        r#"
        SELECT installation.installation_id, repository.github_repository_id,
               repository.owner, repository.name
        FROM repositories repository
        JOIN github_installation_repositories access
          ON access.project_id = repository.project_id
         AND access.repository_id = repository.id
         AND access.github_repository_id = repository.github_repository_id
         AND access.access_state = 'selected'
        JOIN github_installations installation
          ON installation.project_id = access.project_id
         AND installation.id = access.github_installation_id
        WHERE repository.project_id = $1 AND repository.id = $2
          AND repository.enabled AND repository.archived_at IS NULL
          AND installation.enabled AND installation.state = 'available'
        LIMIT 1
        "#,
    )
    .bind(space_id)
    .bind(repository_id)
    .fetch_optional(crate::db::scoped(&state.pool))
    .await?;
    let Some((installation, github_repository, owner, name)) = scope else {
        return Ok(Err(CommitsUnavailable::NotConnected));
    };
    let (Ok(installation), Ok(github_repository)) = (
        u64::try_from(installation),
        u64::try_from(github_repository),
    ) else {
        return Err(AppError::Internal("GitHub IDs"));
    };
    let read = async {
        let client = GitHubClient::new(config)?;
        let token = client
            .installation_token(
                installation,
                &[github_repository],
                InstallationTokenScope::ContentsRead,
            )
            .await?;
        client
            .commits_between(&token, (&owner, &name), previous, commit)
            .await
    };
    Ok(read.await.map_err(|error: GitHubError| {
        tracing::info!(%error, "a release's commits weren't read");
        CommitsUnavailable::NoAnswer
    }))
}
