use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use spdx::Expression;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileMode {
    Regular,
    Symlink,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LicenseFamily {
    Apache,
    Gpl,
    Mit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LicenseLink {
    pub filename: &'static str,
    pub family: LicenseFamily,
    pub authoritative_root: bool,
}

pub const LICENSE_LINKS: &[LicenseLink] = &[
    LicenseLink {
        filename: "LICENSE-APACHE",
        family: LicenseFamily::Apache,
        authoritative_root: true,
    },
    LicenseLink {
        filename: "LICENSE-GPL",
        family: LicenseFamily::Gpl,
        authoritative_root: true,
    },
    LicenseLink {
        filename: "LICENSE-MIT",
        family: LicenseFamily::Mit,
        authoritative_root: true,
    },
];

pub const ROOT_WORKSPACE_SCOPE: &str = "root and registered additional Cargo workspaces";

impl LicenseLink {
    pub fn matches_license(&self, license: &str) -> bool {
        match self.family {
            LicenseFamily::Apache => license.starts_with("Apache-"),
            LicenseFamily::Gpl => license.starts_with("GPL-"),
            LicenseFamily::Mit => license == "MIT",
        }
    }
}

pub fn license_link_names() -> String {
    LICENSE_LINKS
        .iter()
        .map(|link| link.filename)
        .collect::<Vec<_>>()
        .join(" or ")
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirstPartyPolicy {
    pub allowed_licenses: BTreeSet<String>,
    pub denied_families: BTreeSet<String>,
    pub missing_license_field: Severity,
    pub missing_link: Severity,
    pub metadata_link_mismatch: Severity,
    pub multiple_links: Severity,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenyPolicy {
    pub config: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationPolicy {
    pub about_script: PathBuf,
    pub attribution_output: PathBuf,
    pub stale_attribution: Severity,
    pub missing_attribution: Severity,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackendPolicy {
    #[serde(default)]
    pub deny: Option<DenyPolicy>,
    #[serde(default)]
    pub generation: Option<GenerationPolicy>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePolicy {
    pub metadata_path: PathBuf,
    #[serde(default)]
    pub repository_root: PathBuf,
    #[serde(default)]
    pub required_root_licenses: BTreeSet<String>,
    #[serde(default)]
    pub required_notice_files: BTreeSet<String>,
    #[serde(default)]
    pub required_metadata_root_licenses: BTreeSet<String>,
    #[serde(default)]
    pub require_notice_records: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticeRecord {
    pub path: PathBuf,
    #[serde(default)]
    pub workspace: PathBuf,
    pub mode: FileMode,
    pub blob: String,
    /// Operator-reviewed origin attestation; the verifier does not fetch it.
    pub source: String,
    /// Operator-reviewed SPDX classification; only its syntax is machine-checked.
    pub license: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExcludedWorkspace {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub version: u32,
    pub inventory_scope: String,
    pub excluded_workspaces: BTreeSet<ExcludedWorkspace>,
    pub first_party: FirstPartyPolicy,
    #[serde(default)]
    pub workspaces: BTreeSet<WorkspacePolicy>,
    #[serde(default)]
    pub third_party: Vec<NoticeRecord>,
    pub backend: BackendPolicy,
}

impl Policy {
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).map_err(|error| {
            anyhow!(
                "invalid license policy: cannot read {}: {error}",
                path.display()
            )
        })?;
        let policy: Self = toml::from_str(&text).map_err(|error| {
            anyhow!(
                "invalid license policy: cannot parse {}: {error}",
                path.display()
            )
        })?;
        policy.validate()?;
        Ok(policy)
    }

    fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(anyhow!(
                "invalid license policy: unsupported policy version {}; expected 1",
                self.version
            ));
        }
        if self.inventory_scope != ROOT_WORKSPACE_SCOPE {
            return Err(anyhow!(
                "invalid license policy: unsupported inventory_scope {:?}; expected {:?}",
                self.inventory_scope,
                ROOT_WORKSPACE_SCOPE
            ));
        }
        for workspace in &self.excluded_workspaces {
            validate_relative_path(&workspace.path, "excluded_workspaces.path")?;
            if workspace.reason.trim().is_empty() {
                return Err(anyhow!(
                    "invalid license policy: excluded workspace {} needs a reason",
                    workspace.path.display()
                ));
            }
        }
        let mut metadata_paths = BTreeSet::new();
        let mut repository_roots = BTreeSet::new();
        for workspace in &self.workspaces {
            validate_relative_path(&workspace.metadata_path, "workspaces.metadata_path")?;
            if !workspace.repository_root.as_os_str().is_empty()
                && !repository_roots.insert(&workspace.repository_root)
            {
                return Err(anyhow!(
                    "invalid license policy: duplicate repository root {}",
                    workspace.repository_root.display()
                ));
            }
            validate_optional_relative_path(
                &workspace.repository_root,
                "workspaces.repository_root",
            )?;
            for filename in &workspace.required_root_licenses {
                if !LICENSE_LINKS
                    .iter()
                    .any(|link| link.filename == filename.as_str())
                {
                    return Err(anyhow!(
                        "invalid license policy: unsupported required root license {filename:?}"
                    ));
                }
            }
            for path in &workspace.required_notice_files {
                validate_relative_path(Path::new(path), "workspaces.required_notice_files")?;
            }
            for filename in &workspace.required_metadata_root_licenses {
                if !LICENSE_LINKS
                    .iter()
                    .any(|link| link.filename == filename.as_str())
                {
                    return Err(anyhow!(
                        "invalid license policy: unsupported metadata-root license {filename:?}"
                    ));
                }
            }
            if !metadata_paths.insert(&workspace.metadata_path) {
                return Err(anyhow!(
                    "invalid license policy: duplicate metadata path {}",
                    workspace.metadata_path.display()
                ));
            }
        }
        for notice in &self.third_party {
            if !notice.workspace.as_os_str().is_empty()
                && !self
                    .workspaces
                    .iter()
                    .any(|workspace| workspace.repository_root == notice.workspace)
            {
                return Err(anyhow!(
                    "invalid license policy: notice {} uses unregistered workspace {}",
                    notice.path.display(),
                    notice.workspace.display()
                ));
            }
        }
        if self.first_party.allowed_licenses.is_empty() {
            return Err(anyhow!(
                "invalid license policy: first_party.allowed_licenses must not be empty"
            ));
        }
        for license in &self.first_party.allowed_licenses {
            let expression = Expression::parse(license).map_err(|error| {
                anyhow!(
                    "invalid license policy: allowed license {license:?} is not valid SPDX: {error}"
                )
            })?;
            if expression.iter().count() != 1 || expression.requirements().count() != 1 {
                return Err(anyhow!(
                    "invalid license policy: allowed license {license:?} must be one SPDX requirement"
                ));
            }
        }
        if self
            .first_party
            .denied_families
            .iter()
            .any(|family| family.trim().is_empty())
        {
            return Err(anyhow!(
                "invalid license policy: first_party.denied_families must not contain empty values"
            ));
        }
        if let Some(deny) = &self.backend.deny {
            validate_relative_path(&deny.config, "backend.deny.config")?;
        }
        if let Some(generation) = &self.backend.generation {
            validate_relative_path(&generation.about_script, "backend.generation.about_script")?;
            validate_relative_path(
                &generation.attribution_output,
                "backend.generation.attribution_output",
            )?;
        }

        let mut paths = BTreeSet::new();
        for notice in &self.third_party {
            validate_relative_path(&notice.path, "notice path")?;
            validate_optional_relative_path(&notice.workspace, "notice workspace")?;
            if notice.mode == FileMode::Missing {
                return Err(anyhow!(
                    "invalid license policy: notice {} has no verifiable file mode",
                    notice.path.display()
                ));
            }
            if !valid_blob(&notice.blob) {
                return Err(anyhow!(
                    "invalid license policy: notice {} has an invalid blob id",
                    notice.path.display()
                ));
            }
            validate_source(&notice.source).map_err(|error| {
                anyhow!(
                    "invalid license policy: notice {} has an invalid source pin: {error}",
                    notice.path.display()
                )
            })?;
            Expression::parse(&notice.license).map_err(|error| {
                anyhow!(
                    "invalid license policy: notice {} has an invalid SPDX expression: {error}",
                    notice.path.display()
                )
            })?;
            if !paths.insert((&notice.workspace, &notice.path)) {
                return Err(anyhow!(
                    "invalid license policy: duplicate notice path: {}:{}",
                    notice.workspace.display(),
                    notice.path.display()
                ));
            }
        }
        Ok(())
    }
}

pub fn is_denied_family(searchable: &str, families: &BTreeSet<String>) -> bool {
    let searchable = searchable.to_uppercase();
    families
        .iter()
        .any(|family| searchable.contains(&family.to_uppercase()))
}

fn validate_source(source: &str) -> Result<()> {
    let (origin, path) = source
        .split_once(':')
        .ok_or_else(|| anyhow!("expected repository@full-commit:path, found {source:?}"))?;
    let (repository, commit) = origin
        .rsplit_once('@')
        .ok_or_else(|| anyhow!("expected repository@full-commit:path, found {source:?}"))?;
    if repository.trim().is_empty() || !valid_blob(commit) {
        return Err(anyhow!(
            "expected a repository and full 40/64-character commit, found {source:?}"
        ));
    }
    validate_relative_path(Path::new(path), "source path")
}

fn validate_optional_relative_path(path: &Path, field: &str) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    validate_relative_path(path, field)
}

fn validate_relative_path(path: &Path, field: &str) -> Result<()> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(anyhow!(
            "invalid license policy: {field} must be relative and normalized: {}",
            path.display()
        ));
    }
    Ok(())
}

pub fn root_license_files() -> BTreeSet<String> {
    LICENSE_LINKS
        .iter()
        .map(|link| link.filename.to_owned())
        .collect()
}

fn valid_blob(blob: &str) -> bool {
    matches!(blob.len(), 40 | 64) && blob.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    const VALID_POLICY: &str = r#"
version = 1
inventory_scope = "root and registered additional Cargo workspaces"

[[excluded_workspaces]]
path = "vendor/ardia"
reason = "separate workspace"

[first_party]
allowed_licenses = ["MIT", "Apache-2.0", "GPL-3.0-only", "GPL-3.0-or-later"]
denied_families = ["AGPL", "Affero"]
missing_license_field = "warning"
missing_link = "warning"
metadata_link_mismatch = "warning"
multiple_links = "warning"

[backend.deny]
config = "kask/deny.toml"

[backend.generation]
about_script = "script/generate-licenses"
attribution_output = "assets/licenses.md"
stale_attribution = "warning"
missing_attribution = "warning"

[[third_party]]
path = "crates/gpui/LICENSE-APACHE"
mode = "regular"
blob = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
source = "example/arda@0123456789abcdef0123456789abcdef01234567:third_party/gpui/LICENSE-APACHE"
license = "Apache-2.0"
"#;

    fn write_policy(text: &str) -> tempfile::TempPath {
        let mut file = tempfile::NamedTempFile::new().expect("temporary policy file");
        file.write_all(text.as_bytes())
            .expect("write policy fixture");
        file.into_temp_path()
    }

    #[test]
    fn loads_the_production_policy() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kask/registry/licenses/policy.toml");
        let policy = Policy::load(&path).expect("load production policy");
        assert_eq!(policy.version, 1);
        assert_eq!(
            policy.inventory_scope,
            "root and registered additional Cargo workspaces"
        );
        assert!(policy.backend.deny.is_some());
        assert!(policy.backend.generation.is_some());
        assert_eq!(policy.workspaces.len(), 4);
        assert!(policy.excluded_workspaces.is_empty());
        assert_eq!(policy.third_party.len(), 32);
    }

    #[test]
    fn rejects_missing_keys_instead_of_restoring_defaults() {
        let text = VALID_POLICY.replace("missing_link = \"warning\"\n", "");
        let error = Policy::load(&write_policy(&text)).expect_err("missing key accepted");
        assert!(error.to_string().contains("missing field"));
    }

    #[test]
    fn allows_same_notice_path_in_different_registered_workspaces() {
        let record = VALID_POLICY
            .split("[[third_party]]")
            .nth(1)
            .expect("notice fixture")
            .replacen("path =", "workspace = \"vendor/ardia\"\npath =", 1);
        let workspace = "[[workspaces]]\nmetadata_path = \"vendor/ardia\"\nrepository_root = \"vendor/ardia\"\nrequired_root_licenses = []\n\n";
        let text = format!("{VALID_POLICY}\n{workspace}[[third_party]]{record}");
        let policy = Policy::load(&write_policy(&text)).expect("load workspace-scoped notices");
        assert_eq!(policy.third_party.len(), 2);
    }

    #[test]
    fn rejects_duplicate_nonempty_repository_roots() {
        let text = format!(
            "{VALID_POLICY}\n[[workspaces]]\nmetadata_path = \"a\"\nrepository_root = \"shared\"\n\n[[workspaces]]\nmetadata_path = \"b\"\nrepository_root = \"shared\"\n"
        );
        let error = Policy::load(&write_policy(&text)).expect_err("duplicate root accepted");
        assert!(error.to_string().contains("duplicate repository root"));
    }

    #[test]
    fn rejects_notice_with_unregistered_workspace() {
        let record = VALID_POLICY
            .split("[[third_party]]")
            .nth(1)
            .expect("notice fixture")
            .replacen("path =", "workspace = \"unregistered\"\npath =", 1);
        let text = format!("{VALID_POLICY}\n[[third_party]]{record}");
        let error =
            Policy::load(&write_policy(&text)).expect_err("unregistered workspace accepted");
        assert!(error.to_string().contains("unregistered workspace"));
    }

    #[test]
    fn rejects_duplicate_notice_paths() {
        let record = VALID_POLICY
            .split("[[third_party]]")
            .nth(1)
            .expect("notice fixture");
        let text = format!("{VALID_POLICY}\n[[third_party]]{record}");
        let error = Policy::load(&write_policy(&text)).expect_err("duplicate path accepted");
        assert!(error.to_string().contains("duplicate notice path"));
    }

    #[test]
    fn rejects_invalid_blob_and_parent_paths() {
        for text in [
            VALID_POLICY.replace("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "not-a-blob"),
            VALID_POLICY.replace("crates/gpui/LICENSE-APACHE", "../LICENSE-APACHE"),
            VALID_POLICY.replace("crates/gpui/LICENSE-APACHE", ""),
        ] {
            let error = Policy::load(&write_policy(&text)).expect_err("invalid record accepted");
            assert!(error.to_string().contains("invalid license policy"));
        }
    }

    #[test]
    fn rejects_unknown_policy_keys_instead_of_restoring_defaults() {
        let text = VALID_POLICY.replace(
            "allowed_licenses =",
            "allowed_license = [\"MIT\"]\nallowed_licenses =",
        );
        let error = Policy::load(&write_policy(&text)).expect_err("unknown key accepted");
        assert!(error.to_string().contains("unknown field"));
    }

    #[test]
    fn rejects_unnormalized_backend_paths() {
        let text = VALID_POLICY.replace(
            "about_script = \"script/generate-licenses\"",
            "about_script = \"../generate-licenses\"",
        );
        let error = Policy::load(&write_policy(&text)).expect_err("parent path accepted");
        assert!(
            error
                .to_string()
                .contains("backend.generation.about_script")
        );
    }

    #[test]
    fn disabled_backends_do_not_require_configuration() {
        let prefix = VALID_POLICY
            .split("[backend.deny]")
            .next()
            .expect("policy prefix");
        let record = VALID_POLICY
            .split("[[third_party]]")
            .nth(1)
            .expect("notice fixture");
        let text = format!("{prefix}[backend]\n\n[[third_party]]{record}");
        let policy = Policy::load(&write_policy(&text)).expect("load disabled backends");
        assert!(policy.backend.deny.is_none());
        assert!(policy.backend.generation.is_none());
    }

    #[test]
    fn rejects_unknown_spdx_expression() {
        let text = VALID_POLICY.replace("license = \"Apache-2.0\"", "license = \"Not-A-License\"");
        let error = Policy::load(&write_policy(&text)).expect_err("unknown SPDX id accepted");
        assert!(error.to_string().contains("invalid SPDX expression"));
    }

    #[test]
    fn rejects_a_source_that_is_not_a_full_commit_pin() {
        let text = VALID_POLICY.replace(COMMIT, "x");
        let error = Policy::load(&write_policy(&text)).expect_err("short source pin accepted");
        assert!(error.to_string().contains("invalid source pin"));
    }

    #[test]
    fn rejects_unsupported_version() {
        let text = VALID_POLICY.replace("version = 1", "version = 2");
        let error = Policy::load(&write_policy(&text)).expect_err("unsupported version accepted");
        assert!(error.to_string().contains("unsupported policy version"));
    }
}
