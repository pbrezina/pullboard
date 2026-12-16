//! Forge adapters expose discovery only. No write method exists in this interface.
mod forgejo;
mod github;
mod gitlab;
pub(crate) use github::segment;

use crate::{
    cache::SourceData,
    config::{ForgeConfig, Upstream},
    error::Result,
    model::{Identity, Kind, Person, UpstreamIssue},
    sync::Progress,
    transport::ReadTransport,
};
use async_trait::async_trait;
use std::sync::Arc;

#[async_trait]
pub trait Forge: Send + Sync {
    fn source_id(&self) -> &str;
    async fn identity(&self) -> Result<Identity>;
    async fn discover(&self) -> Result<SourceData> {
        self.discover_with_progress(Progress::default()).await
    }
    async fn discover_with_progress(&self, progress: Progress) -> Result<SourceData>;
    /// Reuse the identity verified at this source attempt's start. Implementations
    /// must not perform a second identity lookup while fetching the card snapshot.
    async fn discover_verified(
        &self,
        _identity: Identity,
        progress: Progress,
    ) -> Result<SourceData> {
        self.discover_with_progress(progress).await
    }
    async fn issue(
        &self,
        _route: &crate::upstream::IssueRoute,
        _identity: &Identity,
    ) -> Result<UpstreamIssue> {
        Err(crate::error::Error::upstream())
    }
}
pub async fn build(config: &ForgeConfig, limits: &Upstream) -> anyhow::Result<Arc<dyn Forge>> {
    let transport = ReadTransport::new(config, limits).await?;
    Ok(match config.kind {
        Kind::Github => Arc::new(github::Github::new(config.clone(), transport)),
        Kind::Gitlab => Arc::new(gitlab::Gitlab::new(config.clone(), transport)),
        Kind::Codeberg | Kind::Forgejo => {
            Arc::new(forgejo::Forgejo::new(config.clone(), transport))
        }
        Kind::Jira => anyhow::bail!("Jira is not a forge"),
    })
}
pub fn people(mut people: Vec<Person>, me: &str) -> Vec<Person> {
    people.retain(|p| !p.username.eq_ignore_ascii_case(me));
    let mut seen = std::collections::BTreeSet::new();
    people.retain(|p| seen.insert(p.id.clone()));
    people.sort_by(|a, b| {
        a.username
            .to_lowercase()
            .cmp(&b.username.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    people
}
/// Infer Jira references only from explicit, complete description trailers.
pub fn references(description: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"^Resolves:[ \t]+([A-Z][A-Z0-9_]+-[1-9][0-9]*)$")
            .expect("constant regex")
    });
    description
        .lines()
        .filter_map(|line| re.captures(line.trim_matches([' ', '\t'])))
        .map(|captures| captures[1].to_owned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::references;

    #[test]
    fn references_require_complete_resolves_description_lines() {
        assert_eq!(
            references(
                "Bare IDM-9257 and OTHER-2 references do not count.\n\
                 Assisted-by: OpenCode (GPT-6.1 Sol)\n\
                 Resolves: IDM-9257\n\
                 Resolves: OTHER-2\n\
                 Resolves: IDM-9257"
            ),
            ["IDM-9257", "OTHER-2"]
        );
    }

    #[test]
    fn references_allow_horizontal_whitespace_and_crlf() {
        assert_eq!(
            references(" \tResolves:\t DEV_2-17 \t\r\n\r\nResolves: DEV-1\r\n"),
            ["DEV-1", "DEV_2-17"]
        );
    }

    #[test]
    fn references_ignore_other_text_and_malformed_trailers() {
        for description in [
            "",
            "IDM-9257",
            "Assisted-by: OpenCode (GPT-6.1 Sol)",
            "Closes: IDM-9257",
            "Fixes: IDM-9257",
            "resolves: IDM-9257",
            "RESOLVES: IDM-9257",
            "Text Resolves: IDM-9257",
            "> Resolves: IDM-9257",
            "- Resolves: IDM-9257",
            "Resolves:IDM-9257",
            "Resolves:\nIDM-9257",
            "Resolves: idm-9257",
            "Resolves: IDM-0",
            "Resolves: IDM-01",
            "Resolves: IDM-9257.",
            "Resolves: IDM-9257 OTHER-2",
            "Resolves: IDM-9257, OTHER-2",
            "Resolves: IDM-9257 and explanation",
            "Resolves: GPT-6.1",
            "Resolves: IDM-9257-suffix",
            "Resolves: https://jira.example/browse/IDM-9257",
        ] {
            assert!(references(description).is_empty(), "{description:?}");
        }
    }
}
