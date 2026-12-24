#![allow(clippy::disallowed_methods, reason = "tooling is exempt")]

mod backend;
mod first_party;
mod git;
mod policy;
#[cfg(test)]
mod test_support;
mod verify;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
use cargo_metadata::MetadataCommand;
use clap::Parser;

use crate::workspace::load_workspace;
use backend::ProcessBackend;
use policy::Policy;
use verify::{FindingCode, Report};

// Measured 2026-12-23 baseline: 1,682,142 bytes. This is an inferred
// headroom limit (about 5x), not an external standard or upload-service quota.
pub(crate) const MAX_LICENSE_ARTIFACT_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) fn read_regular_file_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("cannot inspect license artifact {}", path.display()))?;
    if !metadata.file_type().is_file() {
        bail!("license artifact {} is not a regular file", path.display());
    }
    if metadata.len() > limit {
        bail!(
            "license artifact {} exceeds the {limit}-byte limit",
            path.display()
        );
    }
    let file = fs::File::open(path)
        .with_context(|| format!("cannot open license artifact {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .with_context(|| format!("cannot read license artifact {}", path.display()))?;
    if u64::try_from(bytes.len())
        .map_err(|error| anyhow::anyhow!("license artifact length does not fit u64: {error}"))?
        > limit
    {
        bail!(
            "license artifact {} exceeds the {limit}-byte limit",
            path.display()
        );
    }
    Ok(bytes)
}

#[derive(Parser)]
pub struct LicensesArgs {
    /// Path to the unified Kask license policy.
    #[arg(long, default_value = "kask/registry/licenses/policy.toml")]
    pub policy: PathBuf,

    /// Emit the complete report as JSON instead of human-readable text.
    #[arg(long)]
    pub json: bool,
}

pub fn run_licenses(args: LicensesArgs) -> Result<()> {
    let workspace = load_workspace()?;
    let root = workspace.workspace_root.as_std_path().to_path_buf();
    let policy_path = if args.policy.is_absolute() {
        args.policy
    } else {
        root.join(&args.policy)
    };
    let policy = Policy::load(&policy_path)?;
    let mut groups: BTreeMap<PathBuf, Vec<git::Package>> = BTreeMap::new();
    groups
        .entry(PathBuf::new())
        .or_default()
        .extend(git::workspace_packages(&workspace));
    for workspace_policy in &policy.workspaces {
        let metadata = MetadataCommand::new()
            .current_dir(root.join(&workspace_policy.metadata_path))
            .no_deps()
            .exec()?;
        groups
            .entry(workspace_policy.repository_root.clone())
            .or_default()
            .extend(git::workspace_packages(&metadata));
    }
    let packages = groups
        .values()
        .flatten()
        .cloned()
        .collect::<Vec<git::Package>>();
    validate_no_duplicate_packages(&packages)?;
    validate_exclusions(
        &root,
        &policy.excluded_workspaces,
        &packages,
        &policy.third_party,
    )?;
    let mut report = Report {
        policy_version: policy.version,
        additional_workspaces: policy.workspaces.clone(),
        inventory_scope: policy.inventory_scope.clone(),
        excluded_workspaces: policy.excluded_workspaces.clone(),
        packages_checked: packages.len(),
        ..Report::default()
    };

    for (workspace_root, packages) in groups {
        let workspace_policy = policy
            .workspaces
            .iter()
            .find(|workspace| workspace.repository_root == workspace_root);
        let mut required_root_files = if workspace_root.as_os_str().is_empty() {
            policy::root_license_files()
        } else {
            workspace_policy
                .map(|workspace| workspace.required_root_licenses.clone())
                .unwrap_or_default()
        };
        if let Some(workspace) = workspace_policy {
            required_root_files.extend(workspace.required_notice_files.clone());
        }
        let require_notice_records = workspace_policy
            .map(|workspace| workspace.require_notice_records)
            .unwrap_or(false);
        let additional_package_files = policy
            .workspaces
            .iter()
            .filter(|workspace| workspace.repository_root == workspace_root)
            .flat_map(|workspace| {
                workspace
                    .required_metadata_root_licenses
                    .iter()
                    .map(move |filename| workspace.metadata_path.join(filename))
            })
            .collect::<BTreeSet<PathBuf>>();
        let repository = git::GitRepository::new(root.join(&workspace_root));
        let canonical_root = git::RepositoryPort::canonical_root(&repository)?;
        let inspections = verify::inspect_notices(
            &repository,
            &packages,
            &policy.third_party,
            &workspace_root,
            &required_root_files,
            &additional_package_files,
        )?;
        report.notices_checked += policy
            .third_party
            .iter()
            .filter(|record| record.workspace == workspace_root)
            .count();
        report.findings.extend(verify::verify_notices(
            &inspections,
            &policy.third_party,
            &policy.first_party.denied_families,
            &workspace_root,
            &required_root_files,
            require_notice_records,
            &canonical_root,
        )?);
        report.findings.extend(first_party::verify_packages(
            &repository,
            &packages,
            &policy.first_party,
            &inspections,
        )?);
    }

    let repository = git::GitRepository::new(root.clone());
    let process_backend = ProcessBackend::new(root);
    report.push_backends(backend::verify_backends(
        &repository,
        &process_backend,
        &policy.backend,
    ));

    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_human(&report);
    }

    if report.has_errors() {
        bail!(
            "license verification failed with {} error(s) and {} warning(s)",
            report.error_count(),
            report.warning_count()
        );
    }
    Ok(())
}

fn validate_no_duplicate_packages(packages: &[git::Package]) -> Result<()> {
    let mut manifests = BTreeSet::new();
    for package in packages {
        if !manifests.insert(&package.manifest_path) {
            bail!(
                "duplicate package manifest in registered workspaces: {}",
                package.manifest_path.display()
            );
        }
    }
    Ok(())
}

fn validate_exclusions(
    root: &Path,
    excluded: &BTreeSet<policy::ExcludedWorkspace>,
    packages: &[git::Package],
    records: &[policy::NoticeRecord],
) -> Result<()> {
    for excluded in excluded {
        if let Some(record) = records.iter().find(|record| {
            record
                .workspace
                .join(&record.path)
                .starts_with(&excluded.path)
        }) {
            bail!(
                "excluded workspace {} overlaps registered notice {}: {}",
                excluded.path.display(),
                record.path.display(),
                excluded.reason
            );
        }
        for package in packages {
            let directory = git::package_directory(root, package)?;
            if directory.starts_with(&excluded.path) {
                bail!(
                    "excluded workspace {} overlaps checked package {}: {}",
                    excluded.path.display(),
                    package.name,
                    excluded.reason
                );
            }
        }
    }
    Ok(())
}

fn print_human(report: &Report) {
    println!("Inventory scope: {}", report.inventory_scope);
    for workspace in &report.excluded_workspaces {
        println!(
            "EXCLUDED (not verified): {} — {}",
            workspace.path.display(),
            workspace.reason
        );
    }
    for finding in report.findings.iter().filter(|finding| {
        !matches!(
            finding.code,
            FindingCode::BackendFailed
                | FindingCode::StaleAttribution
                | FindingCode::AttributionNotCompared
        )
    }) {
        println!("{finding}");
    }
    for backend in &report.backends {
        println!(
            "BACKEND {} [{}] {}",
            backend.name,
            backend.status.as_str(),
            backend.detail
        );
    }
    println!(
        "License verification: {} package(s), {} notice(s), {} error(s), {} warning(s)",
        report.packages_checked,
        report.notices_checked,
        report.error_count(),
        report.warning_count()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(manifest_path: &str) -> git::Package {
        git::Package {
            name: "fixture".into(),
            manifest_path: PathBuf::from(manifest_path),
            license: Some("Apache-2.0".into()),
            license_file: None,
        }
    }

    fn exclusion(path: &str) -> BTreeSet<policy::ExcludedWorkspace> {
        BTreeSet::from([policy::ExcludedWorkspace {
            path: PathBuf::from(path),
            reason: "fixture exclusion".into(),
        }])
    }

    #[test]
    fn duplicate_package_manifest_is_rejected() {
        let packages = vec![
            package("/repo/crates/app/Cargo.toml"),
            package("/repo/crates/app/Cargo.toml"),
        ];
        let error = validate_no_duplicate_packages(&packages).expect_err("duplicate accepted");
        assert!(error.to_string().contains("duplicate package manifest"));
    }

    #[test]
    fn excluded_workspace_overlap_is_rejected() {
        let error = validate_exclusions(
            Path::new("/repo"),
            &exclusion("vendor/ardia"),
            &[package("/repo/vendor/ardia/crates/app/Cargo.toml")],
            &[],
        )
        .expect_err("overlap accepted");
        assert!(error.to_string().contains("overlaps checked package"));
    }

    #[test]
    fn disjoint_exclusion_is_accepted() {
        validate_exclusions(
            Path::new("/repo"),
            &exclusion("vendor/ardia"),
            &[package("/repo/crates/app/Cargo.toml")],
            &[],
        )
        .expect("disjoint exclusion");
    }

    #[test]
    fn excluded_workspace_notice_overlap_is_rejected() {
        let record = policy::NoticeRecord {
            path: PathBuf::from("vendor/ardia/LICENSE-APACHE"),
            workspace: PathBuf::new(),
            mode: policy::FileMode::Regular,
            blob: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            source: "ardia@9bba5d7d248be7a3733acef21f3f3f218c64a5e5:LICENSE-APACHE".into(),
            license: "Apache-2.0".into(),
        };
        let error = validate_exclusions(
            Path::new("/repo"),
            &exclusion("vendor/ardia"),
            &[],
            &[record],
        )
        .expect_err("notice overlap accepted");
        assert!(error.to_string().contains("overlaps registered notice"));
    }
}

#[cfg(test)]
mod bounded_read_tests {
    use super::*;

    #[test]
    fn exact_limit_is_accepted_and_limit_plus_one_is_refused() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("licenses.md");
        std::fs::write(&path, b"1234").expect("exact fixture");
        assert_eq!(
            read_regular_file_bounded(&path, 4).expect("exact limit"),
            b"1234"
        );
        std::fs::write(&path, b"12345").expect("overflow fixture");
        let error = read_regular_file_bounded(&path, 4).expect_err("limit+1 accepted");
        assert!(error.to_string().contains("exceeds"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_and_missing_file_are_refused() {
        let directory = tempfile::tempdir().expect("tempdir");
        let target = directory.path().join("target.md");
        let link = directory.path().join("link.md");
        std::fs::write(&target, b"content").expect("target");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        assert!(
            read_regular_file_bounded(&link, 100)
                .expect_err("symlink accepted")
                .to_string()
                .contains("regular file")
        );
        assert!(read_regular_file_bounded(&directory.path().join("missing.md"), 100).is_err());
    }
}
