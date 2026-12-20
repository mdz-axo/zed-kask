#![allow(clippy::disallowed_methods, reason = "tooling is exempt")]

mod backend;
mod first_party;
mod git;
mod policy;
#[cfg(test)]
mod test_support;
mod verify;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use anyhow::{Result, bail};
use clap::Parser;

use crate::workspace::load_workspace;
use backend::ProcessBackend;
use policy::Policy;
use verify::{FindingCode, Report};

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
    let repository = git::GitRepository::new(root.clone());
    let packages = git::workspace_packages(&workspace);
    validate_exclusions(
        &root,
        &policy.excluded_workspaces,
        &packages,
        &policy.third_party,
    )?;
    let process_backend = ProcessBackend::new(root);
    let mut report = Report {
        policy_version: policy.version,
        inventory_scope: policy.inventory_scope.clone(),
        excluded_workspaces: policy.excluded_workspaces.clone(),
        packages_checked: packages.len(),
        notices_checked: policy.third_party.len(),
        ..Report::default()
    };

    let inspections = verify::inspect_notices(&repository, &packages, &policy.third_party)?;
    report.findings.extend(verify::verify_notices(
        &inspections,
        &policy.third_party,
        &policy.first_party.denied_families,
    ));
    report.findings.extend(first_party::verify_packages(
        &repository,
        &packages,
        &policy.first_party,
        &inspections,
    )?);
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

fn validate_exclusions(
    root: &Path,
    excluded: &BTreeSet<policy::ExcludedWorkspace>,
    packages: &[git::Package],
    records: &[policy::NoticeRecord],
) -> Result<()> {
    for excluded in excluded {
        if let Some(record) = records
            .iter()
            .find(|record| record.path.starts_with(&excluded.path))
        {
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
