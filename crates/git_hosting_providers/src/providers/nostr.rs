use git::{BuildCommitPermalinkParams, BuildPermalinkParams, GitHostingProvider, ParsedGitRemote};
use hkask_git_nostr::{NostrRemoteOwner, NostrRemoteRef, parse_nostr_remote};
use url::Url;

pub struct NostrGit {
    name: String,
    base_url: Url,
}

impl NostrGit {
    pub fn new(name: &str, base_url: Url) -> Self {
        Self {
            name: name.to_string(),
            base_url,
        }
    }

    pub fn public_instance() -> Self {
        Self::new(
            "Git on Nostr (NIP-34)",
            Url::parse("https://gitworkshop.dev").unwrap(),
        )
    }

    fn join_path(&self, path: &str) -> Url {
        self.base_url.join(&format!("/{path}")).unwrap()
    }
}

impl GitHostingProvider for NostrGit {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn base_url(&self) -> Url {
        self.base_url.clone()
    }

    fn supports_avatars(&self) -> bool {
        false
    }

    fn format_line_number(&self, line: u32) -> String {
        format!("L{line}")
    }

    fn format_line_numbers(&self, start_line: u32, end_line: u32) -> String {
        format!("L{start_line}-L{end_line}")
    }

    fn parse_remote_url(&self, url: &str) -> Option<ParsedGitRemote> {
        match parse_nostr_remote(url).ok()? {
            NostrRemoteRef::Address { naddr } => Some(ParsedGitRemote {
                owner: "naddr".into(),
                repo: naddr.into(),
            }),
            NostrRemoteRef::Named {
                owner, identifier, ..
            } => {
                let owner_str = match owner {
                    NostrRemoteOwner::Npub { npub, .. } => npub,
                    NostrRemoteOwner::Nip05(nip05) => nip05,
                };
                Some(ParsedGitRemote {
                    owner: owner_str.into(),
                    repo: identifier.into(),
                })
            }
        }
    }

    fn build_commit_permalink(
        &self,
        remote: &ParsedGitRemote,
        params: BuildCommitPermalinkParams,
    ) -> Url {
        let BuildCommitPermalinkParams { sha } = params;
        let ParsedGitRemote { owner, repo } = remote;
        self.join_path(&format!(
            "{}/{}/commits/{sha}",
            urlencoding::encode(owner),
            urlencoding::encode(repo)
        ))
    }

    fn build_permalink(&self, remote: ParsedGitRemote, params: BuildPermalinkParams) -> Url {
        let ParsedGitRemote { owner, repo } = remote;
        let BuildPermalinkParams {
            sha,
            path,
            selection,
        } = params;
        let mut permalink = self.join_path(&format!(
            "{}/{}/tree/{sha}/{path}",
            urlencoding::encode(&owner),
            urlencoding::encode(&repo)
        ));
        permalink.set_fragment(
            selection
                .map(|selection| self.line_fragment(&selection))
                .as_deref(),
        );
        permalink
    }
}

#[cfg(test)]
mod tests {
    use git::repository::repo_path;
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn test_parse_nostr_remote_urls() {
        let provider = NostrGit::public_instance();

        let parsed = provider
            .parse_remote_url("nostr://purplekarrot.net/git-nostr")
            .expect("bare NIP-05 nostr:// URL parses");
        assert_eq!(
            parsed,
            ParsedGitRemote {
                owner: "purplekarrot.net".into(),
                repo: "git-nostr".into(),
            }
        );

        let with_relay = provider
            .parse_remote_url("nostr://alice@example.com/relay.ngit.dev/my%20repo")
            .expect("nostr:// URL with relay hint parses");
        assert_eq!(
            with_relay,
            ParsedGitRemote {
                owner: "alice@example.com".into(),
                repo: "my repo".into(),
            }
        );

        assert_eq!(
            provider.parse_remote_url("https://github.com/zed-industries/zed.git"),
            None
        );
    }

    #[test]
    fn test_build_nostr_permalinks() {
        let provider = NostrGit::public_instance();
        let remote = ParsedGitRemote {
            owner: "purplekarrot.net".into(),
            repo: "git-nostr".into(),
        };

        let commit_url = provider.build_commit_permalink(
            &remote,
            BuildCommitPermalinkParams {
                sha: "385f175f1735f0341535182e793a40be4cb8a023",
            },
        );
        assert_eq!(
            commit_url.as_str(),
            "https://gitworkshop.dev/purplekarrot.net/git-nostr/commits/385f175f1735f0341535182e793a40be4cb8a023"
        );

        let file_url = provider.build_permalink(
            remote,
            BuildPermalinkParams::new(
                "385f175f1735f0341535182e793a40be4cb8a023",
                &repo_path("README.md"),
                Some(9..19),
            ),
        );
        assert_eq!(
            file_url.as_str(),
            "https://gitworkshop.dev/purplekarrot.net/git-nostr/tree/385f175f1735f0341535182e793a40be4cb8a023/README.md#L10-L20"
        );
    }
}
