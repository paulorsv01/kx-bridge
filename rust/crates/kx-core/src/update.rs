//! The update check (docs/update.md §2-§3). It only tells: nothing
//! here downloads or replaces a binary.

use std::time::Duration;

use kx_types::{
    ApplyMode, InstallMode, ReleaseInfo, Timestamp, UpdateApply, UpdateCheckError, UpdateCheckErrorCode, UpdateStatus,
};
use reqwest::StatusCode;
use semver::Version;
use serde::Deserialize;

use crate::GithubToken;

pub const GITHUB_API: &str = "https://api.github.com";
/// Where the releases are.
const REPOSITORY: &str = "paulorsv01/kx-bridge";
const TIMEOUT: Duration = Duration::from_secs(15);

pub struct Checker {
    pub api: String,
    pub token: Option<GithubToken>,
    pub version: String,
    pub install_mode: InstallMode,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    published_at: Timestamp,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

#[derive(Deserialize)]
struct PullRequest {
    html_url: String,
}

impl Checker {
    /// The stored result as seen by this build: after an update, the release
    /// it found may be the one running.
    pub fn status(&self, cached: Option<UpdateStatus>) -> UpdateStatus {
        let (latest, checked_at, check_error, pr) = match cached {
            Some(c) => (c.latest, c.checked_at, c.check_error, c.apply.pipeline_pr_url),
            None => (None, None, None, None),
        };
        let update_available = latest.as_ref().is_some_and(|l| is_newer(&l.version, &self.version));
        let check_error = match (self.install_mode, &self.token) {
            (InstallMode::Dev, _) => None,
            (_, None) => Some(failure(UpdateCheckErrorCode::NoToken, "no GitHub token is configured")),
            // Left by a run without a token.
            (_, Some(_)) => check_error.filter(|e| e.code != UpdateCheckErrorCode::NoToken),
        };
        UpdateStatus {
            current_version: self.version.clone(),
            install_mode: self.install_mode,
            latest,
            update_available,
            checked_at,
            check_error,
            apply: UpdateApply {
                mode: ApplyMode::from(self.install_mode),
                instructions: match self.install_mode {
                    InstallMode::Nix => {
                        "Update the kx-bridge input of the server's flake and rebuild, or land the pull request that \
                         does it when there is one."
                    }
                    InstallMode::Standalone => {
                        "Download the release archive, check it against SHA256SUMS and replace the binary."
                    }
                    InstallMode::Dev => "This is a development build; update it from the repository.",
                }
                .to_owned(),
                pipeline_pr_url: pr.filter(|_| update_available && self.install_mode == InstallMode::Nix),
            },
        }
    }

    /// Asks GitHub. A failure keeps what was known and says why.
    pub async fn check(&self, cached: Option<UpdateStatus>, now: Timestamp) -> UpdateStatus {
        let mut status = self.status(cached);
        let Some(token) = self.token.as_ref().filter(|_| self.install_mode != InstallMode::Dev) else {
            return status;
        };
        match self.latest_release(&token.value).await {
            Ok(latest) => {
                status.latest = Some(latest);
                status.checked_at = Some(now);
                status.check_error = None;
                status = self.status(Some(status));
            }
            Err(error) => {
                tracing::warn!(code = %error.code, message = error.message, "update check failed");
                status.check_error = Some(error);
                return status;
            }
        }
        if status.update_available && self.install_mode == InstallMode::Nix {
            let version = status.latest.as_ref().map(|l| l.version.clone()).unwrap_or_default();
            status.apply.pipeline_pr_url = self.bump_pull_request(token, &version).await;
        }
        status
    }

    async fn get(&self, token: &str, path: &str) -> Result<reqwest::Response, UpdateCheckError> {
        let unreachable = |e: reqwest::Error| {
            failure(UpdateCheckErrorCode::GithubUnreachable, format!("GitHub did not answer: {}", e.without_url()))
        };
        let client = reqwest::Client::builder().timeout(TIMEOUT).build().map_err(unreachable)?;
        let response = client
            .get(format!("{}{path}", self.api))
            .bearer_auth(token)
            .header("accept", "application/vnd.github+json")
            .header("user-agent", "kx-bridge")
            .send()
            .await
            .map_err(unreachable)?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let has_quota = response.headers().get("x-ratelimit-remaining").is_none_or(|left| left != "0");
        Err(match status {
            StatusCode::TOO_MANY_REQUESTS => failure(UpdateCheckErrorCode::RateLimited, "GitHub rate limit reached"),
            StatusCode::FORBIDDEN if !has_quota => {
                failure(UpdateCheckErrorCode::RateLimited, "GitHub rate limit reached")
            }
            StatusCode::NOT_FOUND => failure(
                UpdateCheckErrorCode::NoReleases,
                "no release was found (or the token cannot read the repository)",
            ),
            s if s.is_server_error() => {
                failure(UpdateCheckErrorCode::GithubUnreachable, format!("GitHub answered HTTP {}", s.as_u16()))
            }
            s => failure(UpdateCheckErrorCode::GithubRejected, format!("GitHub answered HTTP {}", s.as_u16())),
        })
    }

    async fn latest_release(&self, token: &str) -> Result<ReleaseInfo, UpdateCheckError> {
        let response = self.get(token, &format!("/repos/{REPOSITORY}/releases/latest")).await?;
        let release: Release = response
            .json()
            .await
            .map_err(|_| failure(UpdateCheckErrorCode::GithubRejected, "GitHub's answer was not a release"))?;
        let version = release.tag_name.strip_prefix('v').and_then(|v| Version::parse(v).ok());
        match version {
            Some(version) if !release.draft && !release.prerelease && version.pre.is_empty() => Ok(ReleaseInfo {
                version: version.to_string(),
                tag: release.tag_name,
                published_at: release.published_at,
                notes_markdown: release.body.unwrap_or_default(),
                html_url: release.html_url,
            }),
            _ => Err(failure(UpdateCheckErrorCode::NoReleases, "there is no stable release")),
        }
    }

    async fn bump_pull_request(&self, token: &GithubToken, version: &str) -> Option<String> {
        let repository = token.deploy_repository.as_deref()?;
        let (owner, _) = repository.split_once('/')?;
        let path = format!("/repos/{repository}/pulls?state=open&head={owner}:kx-bridge/v{version}");
        let found: Vec<PullRequest> = self.get(&token.value, &path).await.ok()?.json().await.ok()?;
        found.into_iter().next().map(|pr| pr.html_url)
    }
}

fn failure(code: UpdateCheckErrorCode, message: impl Into<String>) -> UpdateCheckError {
    UpdateCheckError { code, message: message.into() }
}

fn is_newer(candidate: &str, current: &str) -> bool {
    match (Version::parse(candidate), Version::parse(current)) {
        (Ok(candidate), Ok(current)) => candidate.cmp_precedence(&current).is_gt(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;

    use super::*;

    /// Answers each connection with the next canned response.
    async fn github(answers: Vec<(&'static str, &'static str)>) -> String {
        github_log(answers).await.0
    }

    /// The same, with the request lines it got.
    async fn github_log(answers: Vec<(&'static str, &'static str)>) -> (String, mpsc::UnboundedReceiver<String>) {
        let (log, requests) = mpsc::unbounded_channel();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            for (status, body) in answers {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0u8; 4096];
                let read = socket.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..read]);
                let _ = log.send(request.lines().next().unwrap_or_default().to_owned());
                let answer =
                    format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                socket.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        (address, requests)
    }

    fn checker(api: String, install_mode: InstallMode) -> Checker {
        let token = GithubToken { value: "t".into(), deploy_repository: Some("someone/server".into()) };
        Checker { api, token: Some(token), version: "2.0.0".into(), install_mode }
    }

    fn now() -> Timestamp {
        Timestamp::parse("2026-12-23T18:00:00Z").unwrap()
    }

    const RELEASE: &str = r##"{"tag_name":"v2.1.0","published_at":"2026-12-20T10:00:00Z","body":"# Notes",
        "html_url":"https://github.com/x/releases/v2.1.0","draft":false,"prerelease":false}"##;

    #[test]
    fn versions_follow_semver_precedence() {
        let order = ["0.9.29", "1.0.0-rc1", "1.0.0-rc2", "1.0.0", "2.0.0", "2.0.1", "2.10.0"];
        for (index, older) in order.iter().enumerate() {
            for newer in &order[index + 1..] {
                assert!(is_newer(newer, older) && !is_newer(older, newer), "{older} < {newer}");
            }
            assert!(!is_newer(older, older));
        }
        assert!(!is_newer("nonsense", "1.0.0"));
    }

    #[tokio::test]
    async fn a_new_release_points_to_the_deploy_pull_request() {
        let answers = vec![("200 OK", RELEASE), ("200 OK", r#"[{"html_url":"https://github.com/pr/7"}]"#)];
        let (api, mut requests) = github_log(answers).await;
        let status = checker(api, InstallMode::Nix).check(None, now()).await;
        assert!(status.update_available);
        assert_eq!(status.latest.unwrap().version, "2.1.0");
        assert_eq!(status.apply.mode, ApplyMode::Pipeline);
        assert_eq!(status.apply.pipeline_pr_url.as_deref(), Some("https://github.com/pr/7"));
        requests.recv().await.unwrap();
        assert_eq!(
            requests.recv().await.unwrap(),
            "GET /repos/someone/server/pulls?state=open&head=someone:kx-bridge/v2.1.0 HTTP/1.1"
        );
    }

    #[tokio::test]
    async fn without_a_deployment_repository_no_pull_request_is_looked_for() {
        let answers = vec![("200 OK", RELEASE), ("200 OK", r#"[{"html_url":"https://github.com/pr/7"}]"#)];
        let (api, mut requests) = github_log(answers).await;
        let token = GithubToken { value: "t".into(), deploy_repository: None };
        let status = Checker { token: Some(token), ..checker(api, InstallMode::Nix) }.check(None, now()).await;
        assert_eq!((status.update_available, status.check_error, status.apply.pipeline_pr_url), (true, None, None));
        requests.recv().await.unwrap();
        assert!(requests.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_failure_keeps_what_was_known() {
        let api = github(vec![("200 OK", RELEASE), ("502 Bad Gateway", "")]).await;
        let checker = checker(api, InstallMode::Standalone);
        let known = checker.check(None, now()).await;
        let after = checker.check(Some(known.clone()), now().saturating_add(Duration::from_secs(60))).await;
        assert_eq!((&after.latest, after.checked_at), (&known.latest, known.checked_at));
        assert_eq!(after.check_error.unwrap().code, UpdateCheckErrorCode::GithubUnreachable);
        assert!(after.update_available);
    }

    #[tokio::test]
    async fn prereleases_are_not_offered() {
        let api = github(vec![(
            "200 OK",
            r#"{"tag_name":"v3.0.0-rc.1","published_at":"2026-12-20T10:00:00Z","html_url":"x","prerelease":true}"#,
        )])
        .await;
        let status = checker(api, InstallMode::Standalone).check(None, now()).await;
        assert_eq!((status.latest, status.update_available), (None, false));
        assert_eq!(status.check_error.unwrap().code, UpdateCheckErrorCode::NoReleases);
    }

    /// Nothing listens on the address: a request would be `github_unreachable`.
    #[tokio::test]
    async fn no_request_without_a_token_or_in_a_dev_build() {
        let nowhere = "http://127.0.0.1:1".to_owned();
        let tokenless = Checker { token: None, ..checker(nowhere.clone(), InstallMode::Nix) };
        let status = tokenless.check(None, now()).await;
        assert_eq!(status.check_error.unwrap().code, UpdateCheckErrorCode::NoToken);
        assert_eq!(checker(nowhere, InstallMode::Dev).check(None, now()).await.check_error, None);
    }

    #[test]
    fn the_running_version_is_not_an_update() {
        let latest = ReleaseInfo {
            version: "2.0.0".into(),
            tag: "v2.0.0".into(),
            published_at: now(),
            notes_markdown: String::new(),
            html_url: String::new(),
        };
        let checker = checker(String::new(), InstallMode::Nix);
        let cached = UpdateStatus { latest: Some(latest), update_available: true, ..checker.status(None) };
        assert!(!checker.status(Some(cached)).update_available);
    }
}
