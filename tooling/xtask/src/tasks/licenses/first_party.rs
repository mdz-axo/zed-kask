use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

use anyhow::{Result, anyhow};
use spdx::Expression;

use super::{
    git::{FileInspection, Package, RepositoryPort},
    policy::{
        FileMode, FirstPartyPolicy, LICENSE_LINKS, LicenseLink, is_denied_family,
        license_link_names,
    },
    verify::{Finding, FindingCode, NoticeInspections},
};

pub fn verify_packages(
    repository: &dyn RepositoryPort,
    packages: &[Package],
    policy: &FirstPartyPolicy,
    inspections: &NoticeInspections,
) -> Result<Vec<Finding>> {
    let canonical_root = repository.canonical_root()?;
    let mut findings = Vec::new();
    for package in packages {
        let directory = super::git::package_directory(repository.root(), package)?;
        verify_package(
            package,
            &directory,
            &canonical_root,
            policy,
            inspections,
            &mut findings,
        )?;
    }
    Ok(findings)
}

fn verify_package(
    package: &Package,
    directory: &Path,
    canonical_root: &Path,
    policy: &FirstPartyPolicy,
    inspections: &NoticeInspections,
    findings: &mut Vec<Finding>,
) -> Result<()> {
    let expression = verify_metadata(package, policy, findings);
    let mut present: BTreeSet<&LicenseLink> = BTreeSet::new();

    for link in LICENSE_LINKS {
        let filename = link.filename;
        let path = directory.join(filename);
        let inspection = inspections.files.get(&path).ok_or_else(|| {
            anyhow!(
                "repository operation failed: license path {} was not inspected",
                path.display()
            )
        })?;
        if inspection.mode == FileMode::Missing {
            continue;
        }
        present.insert(link);

        if inspection.mode == FileMode::Symlink {
            verify_symlink(
                &path,
                directory,
                filename,
                canonical_root,
                inspection,
                findings,
            )?;
        }
    }

    if present.is_empty() {
        if let Some(expression) = &expression {
            verify_allowlist(expression, package, policy, findings);
        }
        findings.push(Finding::with_severity(
            policy.missing_link,
            FindingCode::MissingLink,
            format!(
                "package {} has no {} link",
                package.name,
                license_link_names()
            ),
        ));
        return Ok(());
    }

    let covered = expression
        .as_ref()
        .is_some_and(|expression| covers_expression(expression, &present));
    if present.len() > 1
        && expression
            .as_ref()
            .is_none_or(|expression| has_undeclared_link(expression, &present, covered))
    {
        findings.push(Finding::with_severity(
            policy.multiple_links,
            FindingCode::MultipleLinks,
            format!(
                "package {} has redundant or non-covering license links {}",
                package.name,
                present_link_names(&present)
            ),
        ));
    }

    if let Some(expression) = &expression {
        verify_expression_policy(expression, &present, covered, package, policy, findings);
    }

    Ok(())
}

fn verify_metadata(
    package: &Package,
    policy: &FirstPartyPolicy,
    findings: &mut Vec<Finding>,
) -> Option<Expression> {
    if let Some(license_file) = &package.license_file {
        findings.push(Finding::error(
            FindingCode::LicenseFileField,
            format!(
                "package {} uses license-file {}; declare an SPDX license field and a verified license link instead",
                package.name,
                license_file.display()
            ),
        ));
    }

    let Some(license) = package.license.as_deref() else {
        findings.push(Finding::with_severity(
            policy.missing_license_field,
            FindingCode::MissingLicenseField,
            format!("package {} has no license field", package.name),
        ));
        return None;
    };

    let expression = match Expression::parse(license) {
        Ok(expression) => expression,
        Err(error) => {
            findings.push(Finding::error(
                FindingCode::InvalidLicenseExpression,
                format!(
                    "package {} has invalid SPDX expression {license:?}: {error}",
                    package.name
                ),
            ));
            return None;
        }
    };

    let denied = expression
        .requirements()
        .filter(|requirement| {
            let requirement = &requirement.req;
            let searchable = match &requirement.license {
                spdx::LicenseItem::Spdx { id, .. } => {
                    format!("{} {}", id.name, id.full_name)
                }
                spdx::LicenseItem::Other { .. } => requirement.license.to_string(),
            };
            is_denied_family(&searchable, &policy.denied_families)
        })
        .map(|requirement| requirement.req.to_string())
        .collect::<BTreeSet<_>>();

    if !denied.is_empty() {
        findings.push(Finding::error(
            FindingCode::DeniedLicense,
            format!(
                "package {} declares denied license family in {:?}: {}",
                package.name,
                license,
                denied.into_iter().collect::<Vec<_>>().join(", ")
            ),
        ));
    }

    Some(expression)
}

fn verify_symlink(
    path: &Path,
    directory: &Path,
    filename: &str,
    canonical_root: &Path,
    inspection: &FileInspection,
    findings: &mut Vec<Finding>,
) -> Result<()> {
    let expected = expected_link_target(directory, filename)?;
    if inspection.link_target.as_deref() != Some(expected.as_path()) {
        findings.push(Finding::error(
            FindingCode::WrongLinkTarget,
            format!(
                "{} points to {:?}; expected {}",
                path.display(),
                inspection.link_target,
                expected.display()
            ),
        ));
    }

    if inspection.resolved_is_file != Some(true) {
        findings.push(Finding::error(
            FindingCode::BrokenLink,
            format!(
                "{} does not resolve to a regular file; target {:?}",
                path.display(),
                inspection.link_target
            ),
        ));
    } else {
        let expected_canonical = canonical_root.join(filename);
        if inspection.canonical_path.as_deref() != Some(expected_canonical.as_path()) {
            findings.push(Finding::error(
                FindingCode::WrongLinkTarget,
                format!(
                    "{} resolves to {:?}; expected {}",
                    path.display(),
                    inspection.canonical_path,
                    expected_canonical.display()
                ),
            ));
        }
    }
    Ok(())
}

fn present_link_names(present: &BTreeSet<&LicenseLink>) -> String {
    present
        .iter()
        .map(|link| link.filename)
        .collect::<Vec<_>>()
        .join(", ")
}

fn covers_expression(expression: &Expression, present: &BTreeSet<&LicenseLink>) -> bool {
    expression.evaluate(|requirement| requirement_covered(requirement, present))
}

fn requirement_covered(requirement: &spdx::LicenseReq, present: &BTreeSet<&LicenseLink>) -> bool {
    let license = requirement.license.to_string();
    present.iter().any(|link| link.matches_license(&license))
}

fn requirement_allowed(requirement: &spdx::LicenseReq, policy: &FirstPartyPolicy) -> bool {
    policy
        .allowed_licenses
        .contains(requirement.to_string().as_str())
}

fn verify_allowlist(
    expression: &Expression,
    package: &Package,
    policy: &FirstPartyPolicy,
    findings: &mut Vec<Finding>,
) {
    if !expression.evaluate(|requirement| requirement_allowed(requirement, policy)) {
        findings.push(Finding::error(
            FindingCode::DeniedLicense,
            format!(
                "package {} declares license {:?}, outside the configured allowlist",
                package.name, package.license
            ),
        ));
    }
}

fn verify_expression_policy(
    expression: &Expression,
    present: &BTreeSet<&LicenseLink>,
    covered: bool,
    package: &Package,
    policy: &FirstPartyPolicy,
    findings: &mut Vec<Finding>,
) {
    let allowed = expression.evaluate(|requirement| requirement_allowed(requirement, policy));
    if allowed && covered {
        let compatible = expression.evaluate(|requirement| {
            requirement_allowed(requirement, policy) && requirement_covered(requirement, present)
        });
        if !compatible {
            findings.push(Finding::error(
                FindingCode::DeniedLicense,
                format!(
                    "package {} has no SPDX OR branch that is both allowlisted and covered by links {} for manifest license {:?}",
                    package.name,
                    present_link_names(present),
                    package.license
                ),
            ));
        }
        return;
    }

    if !allowed {
        verify_allowlist(expression, package, policy, findings);
    }
    if !covered {
        findings.push(Finding::with_severity(
            policy.metadata_link_mismatch,
            FindingCode::MetadataMismatch,
            format!(
                "package {} license links {} do not cover manifest license {:?}",
                package.name,
                present_link_names(present),
                package.license
            ),
        ));
    }
}

fn has_undeclared_link(
    expression: &Expression,
    present: &BTreeSet<&LicenseLink>,
    covered: bool,
) -> bool {
    if !covered {
        return true;
    }
    present.iter().any(|candidate| {
        !expression
            .requirements()
            .any(|requirement| candidate.matches_license(&requirement.req.license.to_string()))
    })
}

fn expected_link_target(directory: &Path, filename: &str) -> Result<PathBuf> {
    let mut target = PathBuf::new();
    for component in directory.components() {
        match component {
            Component::Normal(_) => target.push(".."),
            _ => {
                return Err(anyhow!(
                    "repository operation failed: cannot construct a license target from {}",
                    directory.display()
                ));
            }
        }
    }
    target.push(filename);
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::licenses::{
        policy::Severity,
        test_support::{FakeRepository, first_party_policy, symlink},
        verify::inspect_notices,
    };

    fn package(name: &str, license: Option<&str>) -> Package {
        Package {
            name: name.to_owned(),
            manifest_path: PathBuf::from(format!("/repo/crates/{name}/Cargo.toml")),
            license: license.map(str::to_owned),
            license_file: None,
        }
    }

    fn verify(repository: &FakeRepository, packages: &[Package]) -> Vec<Finding> {
        let inspections = inspect_notices(repository, packages, &[]).expect("inspect packages");
        verify_packages(repository, packages, &first_party_policy(), &inspections)
            .expect("verify packages")
    }

    fn codes(findings: &[Finding]) -> Vec<FindingCode> {
        findings.iter().map(|finding| finding.code).collect()
    }

    #[test]
    fn accepts_compound_spdx_and_matching_gpl_and_apache_links() {
        let packages = [
            package("apache", Some("MIT OR Apache-2.0")),
            package("gpl", Some("GPL-3.0-or-later")),
        ];
        let repository = FakeRepository::new()
            .with_inspection(
                "crates/apache/LICENSE-APACHE",
                symlink("../../LICENSE-APACHE", Some("/repo/LICENSE-APACHE")),
            )
            .with_inspection(
                "crates/gpl/LICENSE-GPL",
                symlink("../../LICENSE-GPL", Some("/repo/LICENSE-GPL")),
            );
        assert!(verify(&repository, &packages).is_empty());
    }

    #[test]
    fn mit_and_declared_or_links_are_covered() {
        let packages = [
            package("mit", Some("MIT")),
            package("dual", Some("MIT OR Apache-2.0")),
        ];
        let repository = FakeRepository::new()
            .with_inspection(
                "crates/mit/LICENSE-MIT",
                symlink("../../LICENSE-MIT", Some("/repo/LICENSE-MIT")),
            )
            .with_inspection(
                "crates/dual/LICENSE-MIT",
                symlink("../../LICENSE-MIT", Some("/repo/LICENSE-MIT")),
            )
            .with_inspection(
                "crates/dual/LICENSE-APACHE",
                symlink("../../LICENSE-APACHE", Some("/repo/LICENSE-APACHE")),
            );
        assert!(verify(&repository, &packages).is_empty());
    }

    #[test]
    fn mit_family_does_not_claim_other_mit_prefixed_licenses() {
        let repository = FakeRepository::new().with_inspection(
            "crates/mit0/LICENSE-MIT",
            symlink("../../LICENSE-MIT", Some("/repo/LICENSE-MIT")),
        );
        let findings = verify(&repository, &[package("mit0", Some("MIT-0"))]);
        assert!(codes(&findings).contains(&FindingCode::DeniedLicense));
        assert!(codes(&findings).contains(&FindingCode::MetadataMismatch));
    }

    #[test]
    fn missing_fields_and_links_are_configured_warnings() {
        let findings = verify(&FakeRepository::new(), &[package("missing", None)]);
        assert_eq!(
            codes(&findings),
            vec![FindingCode::MissingLicenseField, FindingCode::MissingLink]
        );
        assert!(
            findings
                .iter()
                .all(|finding| finding.severity == Severity::Warning)
        );
    }

    #[test]
    fn wrong_and_broken_links_are_errors() {
        let repository = FakeRepository::new()
            .with_inspection("crates/gpl/LICENSE-GPL", symlink("../LICENSE-GPL", None));
        let findings = verify(&repository, &[package("gpl", Some("GPL-3.0-or-later"))]);
        assert_eq!(
            codes(&findings),
            vec![FindingCode::WrongLinkTarget, FindingCode::BrokenLink]
        );
        assert!(
            findings
                .iter()
                .all(|finding| finding.severity == Severity::Error)
        );
    }

    #[test]
    fn multiple_links_are_visible_without_false_coverage_mismatch() {
        let repository = FakeRepository::new()
            .with_inspection(
                "crates/gpl/LICENSE-APACHE",
                symlink("../../LICENSE-APACHE", Some("/repo/LICENSE-APACHE")),
            )
            .with_inspection(
                "crates/gpl/LICENSE-GPL",
                symlink("../../LICENSE-GPL", Some("/repo/LICENSE-GPL")),
            );
        let findings = verify(&repository, &[package("gpl", Some("GPL-3.0-or-later"))]);
        assert_eq!(codes(&findings), vec![FindingCode::MultipleLinks]);
        assert!(findings[0].message.contains("LICENSE-APACHE, LICENSE-GPL"));
        assert!(!findings[0].message.contains("LicenseLink"));
    }

    #[test]
    fn mit_does_not_silently_match_a_gpl_link() {
        let repository = FakeRepository::new().with_inspection(
            "crates/mit/LICENSE-GPL",
            symlink("../../LICENSE-GPL", Some("/repo/LICENSE-GPL")),
        );
        let findings = verify(&repository, &[package("mit", Some("MIT"))]);
        assert_eq!(codes(&findings), vec![FindingCode::MetadataMismatch]);
        assert_eq!(findings[0].severity, Severity::Warning);
    }

    #[test]
    fn spdx_coverage_respects_and_or_topology() {
        let and_package = package("and", Some("GPL-3.0-or-later AND Apache-2.0"));
        let gpl_only = FakeRepository::new().with_inspection(
            "crates/and/LICENSE-GPL",
            symlink("../../LICENSE-GPL", Some("/repo/LICENSE-GPL")),
        );
        assert_eq!(
            codes(&verify(&gpl_only, std::slice::from_ref(&and_package))),
            vec![FindingCode::MetadataMismatch]
        );

        let both = gpl_only.with_inspection(
            "crates/and/LICENSE-APACHE",
            symlink("../../LICENSE-APACHE", Some("/repo/LICENSE-APACHE")),
        );
        assert!(verify(&both, &[and_package]).is_empty());

        let or_package = package("or", Some("GPL-3.0-or-later OR Apache-2.0"));
        let or_repository = FakeRepository::new().with_inspection(
            "crates/or/LICENSE-GPL",
            symlink("../../LICENSE-GPL", Some("/repo/LICENSE-GPL")),
        );
        assert!(verify(&or_repository, &[or_package]).is_empty());
    }

    #[test]
    fn or_branch_must_satisfy_allowlist_and_coverage_together() {
        let repository = FakeRepository::new().with_inspection(
            "crates/branch/LICENSE-GPL",
            symlink("../../LICENSE-GPL", Some("/repo/LICENSE-GPL")),
        );
        let findings = verify(
            &repository,
            &[package("branch", Some("MIT OR GPL-2.0-only"))],
        );
        assert_eq!(codes(&findings), vec![FindingCode::DeniedLicense]);
        assert_eq!(findings[0].severity, Severity::Error);
    }

    #[test]
    fn canonical_target_identity_and_file_type_are_enforced() {
        let wrong_identity = FakeRepository::new().with_inspection(
            "crates/gpl/LICENSE-GPL",
            symlink("../../LICENSE-GPL", Some("/repo/LICENSE-APACHE")),
        );
        assert_eq!(
            codes(&verify(
                &wrong_identity,
                &[package("gpl", Some("GPL-3.0-or-later"))]
            )),
            vec![FindingCode::WrongLinkTarget]
        );

        let mut directory = symlink("../../LICENSE-GPL", Some("/repo/LICENSE-GPL"));
        directory.resolved_is_file = Some(false);
        let directory_repository =
            FakeRepository::new().with_inspection("crates/gpl/LICENSE-GPL", directory);
        assert_eq!(
            codes(&verify(
                &directory_repository,
                &[package("gpl", Some("GPL-3.0-or-later"))]
            )),
            vec![FindingCode::BrokenLink]
        );
    }

    #[test]
    fn agpl_and_license_file_fields_are_errors() {
        let mut package = package("denied", Some("AGPL-3.0-only OR MIT"));
        package.license_file = Some(PathBuf::from("LICENSE"));
        let findings = verify(&FakeRepository::new(), &[package]);
        assert!(codes(&findings).contains(&FindingCode::LicenseFileField));
        assert!(codes(&findings).contains(&FindingCode::DeniedLicense));
        assert!(
            findings
                .iter()
                .filter(|finding| finding.code != FindingCode::MissingLink)
                .all(|finding| finding.severity == Severity::Error)
        );
    }

    #[test]
    fn invalid_spdx_is_an_error() {
        let findings = verify(
            &FakeRepository::new(),
            &[package("invalid", Some("Not-A-License"))],
        );
        assert_eq!(
            codes(&findings),
            vec![
                FindingCode::InvalidLicenseExpression,
                FindingCode::MissingLink
            ]
        );
        assert_eq!(findings[0].severity, Severity::Error);
    }

    #[test]
    fn license_targets_account_for_repository_depth() {
        assert_eq!(
            expected_link_target(Path::new(""), "LICENSE-GPL").expect("root package target"),
            PathBuf::from("LICENSE-GPL")
        );
        assert_eq!(
            expected_link_target(Path::new("crates/nested/example"), "LICENSE-APACHE")
                .expect("nested package target"),
            PathBuf::from("../../../LICENSE-APACHE")
        );
    }
}
