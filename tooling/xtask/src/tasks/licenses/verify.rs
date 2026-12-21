use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fmt,
    path::{Component, Path, PathBuf},
};

use anyhow::{Result, anyhow};
use serde::{Serialize, Serializer};

use super::{
    git::{FileInspection, Package, RepositoryPort, package_directory},
    policy::{
        ExcludedWorkspace, FileMode, LICENSE_LINKS, NoticeRecord, Severity, WorkspacePolicy,
        is_denied_family,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingCode {
    ProvenanceMismatch,
    MissingNotice,
    UnregisteredNotice,
    MissingLink,
    WrongLinkTarget,
    BrokenLink,
    MissingLicenseField,
    InvalidLicenseExpression,
    MetadataMismatch,
    MultipleLinks,
    DeniedLicense,
    LicenseFileField,
    BackendFailed,
    StaleAttribution,
    AttributionNotCompared,
}

impl FindingCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProvenanceMismatch => "provenance_mismatch",
            Self::MissingNotice => "missing_notice",
            Self::UnregisteredNotice => "unregistered_notice",
            Self::MissingLink => "missing_link",
            Self::WrongLinkTarget => "wrong_link_target",
            Self::BrokenLink => "broken_link",
            Self::MissingLicenseField => "missing_license_field",
            Self::InvalidLicenseExpression => "invalid_license_expression",
            Self::MetadataMismatch => "metadata_link_mismatch",
            Self::MultipleLinks => "multiple_license_links",
            Self::DeniedLicense => "denied_license",
            Self::LicenseFileField => "license_file_field",
            Self::BackendFailed => "backend_failed",
            Self::StaleAttribution => "stale_attribution",
            Self::AttributionNotCompared => "attribution_not_compared",
        }
    }
}

impl Serialize for FindingCode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub severity: Severity,
    pub code: FindingCode,
    pub message: String,
}

impl Finding {
    pub fn with_severity(
        severity: Severity,
        code: FindingCode,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            code,
            message: message.into(),
        }
    }

    pub fn error(code: FindingCode, message: impl Into<String>) -> Self {
        Self::with_severity(Severity::Error, code, message)
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let severity = match self.severity {
            Severity::Warning => "WARNING",
            Severity::Error => "ERROR",
        };
        write!(
            formatter,
            "{severity} [{}] {}",
            self.code.as_str(),
            self.message
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendStatus {
    Passed,
    Warning,
    Failed,
    NotCompared,
}

impl BackendStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Warning => "warning",
            Self::Failed => "failed",
            Self::NotCompared => "not_compared",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackendReport {
    pub name: String,
    pub status: BackendStatus,
    pub detail: String,
    #[serde(skip)]
    pub finding: Option<Finding>,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub policy_version: u32,
    pub additional_workspaces: BTreeSet<WorkspacePolicy>,
    pub inventory_scope: String,
    pub excluded_workspaces: BTreeSet<ExcludedWorkspace>,
    pub findings: Vec<Finding>,
    pub packages_checked: usize,
    pub notices_checked: usize,
    pub backends: Vec<BackendReport>,
}

impl Report {
    pub fn push_backends(&mut self, mut backends: Vec<BackendReport>) {
        self.findings.retain(|finding| {
            !matches!(
                finding.code,
                FindingCode::BackendFailed
                    | FindingCode::StaleAttribution
                    | FindingCode::AttributionNotCompared
            )
        });
        self.findings.extend(
            backends
                .iter_mut()
                .filter_map(|backend| backend.finding.take()),
        );
        self.backends = backends;
    }

    pub fn has_errors(&self) -> bool {
        self.findings
            .iter()
            .any(|finding| finding.severity == Severity::Error)
    }

    pub fn error_count(&self) -> usize {
        self.findings
            .iter()
            .filter(|finding| finding.severity == Severity::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.findings
            .iter()
            .filter(|finding| finding.severity == Severity::Warning)
            .count()
    }
}

pub struct NoticeInspections {
    pub files: BTreeMap<PathBuf, FileInspection>,
    pub package_files: BTreeSet<PathBuf>,
}

pub fn inspect_notices(
    repository: &dyn RepositoryPort,
    packages: &[Package],
    records: &[NoticeRecord],
    workspace: &Path,
    required_root_files: &BTreeSet<String>,
    additional_package_files: &BTreeSet<PathBuf>,
) -> Result<NoticeInspections> {
    let mut paths = BTreeSet::new();
    for filename in required_root_files {
        paths.insert(PathBuf::from(filename));
    }
    paths.insert(PathBuf::from("LICENSE-AGPL"));
    let mut package_files = additional_package_files.clone();
    for path in additional_package_files {
        paths.insert(path.clone());
    }
    for package in packages {
        let directory = package_directory(repository.root(), package)?;
        for link in LICENSE_LINKS {
            let path = directory.join(link.filename);
            paths.insert(path.clone());
            package_files.insert(path);
        }
        let path = directory.join("LICENSE-AGPL");
        paths.insert(path.clone());
        package_files.insert(path);
    }
    for record in records
        .iter()
        .filter(|record| record.workspace == workspace)
    {
        paths.insert(record.path.clone());
    }

    let mut files = BTreeMap::new();
    for path in paths {
        let inspection = repository.inspect(&path)?;
        files.insert(path, inspection);
    }
    Ok(NoticeInspections {
        files,
        package_files,
    })
}

pub fn verify_notices(
    inspections: &NoticeInspections,
    records: &[NoticeRecord],
    denied_families: &BTreeSet<String>,
    workspace: &Path,
    required_root_files: &BTreeSet<String>,
    require_notice_records: bool,
    canonical_root: &Path,
) -> Result<Vec<Finding>> {
    let mut findings = Vec::new();
    for record in records
        .iter()
        .filter(|record| record.workspace == workspace)
    {
        let Some(inspection) = inspections.files.get(&record.path) else {
            findings.push(Finding::error(
                FindingCode::MissingNotice,
                format!("{} was not inspected", record.path.display()),
            ));
            continue;
        };
        if let Some(finding) = verify_notice(inspection, record) {
            findings.push(finding);
        }
    }

    for (path, inspection) in &inspections.files {
        let registered = records
            .iter()
            .any(|record| record.workspace == workspace && record.path == *path);
        if is_root_license(path, required_root_files) {
            if inspection.mode == FileMode::Missing {
                if !registered {
                    findings.push(Finding::error(
                        FindingCode::MissingNotice,
                        format!("authoritative root license {} is missing", path.display()),
                    ));
                }
            } else if inspection.mode != FileMode::Regular
                || inspection.resolved_is_file != Some(true)
            {
                findings.push(Finding::error(
                    FindingCode::WrongLinkTarget,
                    format!(
                        "authoritative root license {} must be a regular file, not a symlink or directory",
                        path.display()
                    ),
                ));
            } else if require_notice_records && !registered {
                findings.push(Finding::error(
                    FindingCode::UnregisteredNotice,
                    format!(
                        "authoritative root artifact {} has no provenance record",
                        path.display()
                    ),
                ));
            }
            continue;
        }

        if path.file_name() == Some(OsStr::new("LICENSE-AGPL"))
            && inspection.mode != FileMode::Missing
            && is_denied_family("AGPL", denied_families)
        {
            findings.push(Finding::error(
                FindingCode::DeniedLicense,
                format!("{} uses a denied license family", path.display()),
            ));
        }

        if inspections.package_files.contains(path) && inspection.mode != FileMode::Missing {
            if inspection.mode == FileMode::Symlink {
                verify_symlink(path, canonical_root, inspection, &mut findings)?;
            }
            if inspection.mode == FileMode::Regular && inspection.resolved_is_file != Some(true) {
                findings.push(Finding::error(
                    FindingCode::WrongLinkTarget,
                    format!("{} is not a regular license file", path.display()),
                ));
            } else if (inspection.mode == FileMode::Regular || require_notice_records)
                && !registered
            {
                findings.push(Finding::error(
                    FindingCode::UnregisteredNotice,
                    format!("{} has no provenance record", path.display()),
                ));
            }
        }
    }
    Ok(findings)
}

fn is_root_license(path: &Path, required_root_files: &BTreeSet<String>) -> bool {
    required_root_files
        .iter()
        .any(|filename| path == Path::new(filename))
}

fn verify_symlink(
    path: &Path,
    canonical_root: &Path,
    inspection: &FileInspection,
    findings: &mut Vec<Finding>,
) -> Result<()> {
    let directory = path.parent().unwrap_or_else(|| Path::new(""));
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow!("license path has no UTF-8 filename: {}", path.display()))?;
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

fn expected_link_target(directory: &Path, filename: &str) -> Result<PathBuf> {
    let mut target = PathBuf::new();
    for component in directory.components() {
        match component {
            Component::Normal(_) => target.push(".."),
            _ => {
                return Err(anyhow!(
                    "cannot construct a license target from {}",
                    directory.display()
                ));
            }
        }
    }
    target.push(filename);
    Ok(target)
}

fn verify_notice(inspection: &FileInspection, record: &NoticeRecord) -> Option<Finding> {
    if inspection.mode == FileMode::Missing {
        return Some(Finding::error(
            FindingCode::MissingNotice,
            format!("{} is missing", record.path.display()),
        ));
    }
    if notice_matches(inspection, record) {
        return None;
    }

    Some(Finding::error(
        FindingCode::ProvenanceMismatch,
        format!(
            "{} does not match its provenance record; expected mode {:?} and blob {}, found {}",
            record.path.display(),
            record.mode,
            record.blob,
            describe(inspection),
        ),
    ))
}

fn notice_matches(inspection: &FileInspection, record: &NoticeRecord) -> bool {
    if inspection.mode != record.mode
        || inspection.mode == FileMode::Missing
        || inspection.resolved_is_file != Some(true)
    {
        return false;
    }
    let expected_index_mode = match record.mode {
        FileMode::Regular => "100644",
        FileMode::Symlink => "120000",
        FileMode::Missing => return false,
    };
    let Some(index) = &inspection.index else {
        return false;
    };
    if index.mode != expected_index_mode
        || inspection.working_mode.as_deref() != Some(expected_index_mode)
        || index.blob != record.blob
        || inspection.working_blob.as_deref() != Some(record.blob.as_str())
    {
        return false;
    }
    if record.mode == FileMode::Symlink
        && (inspection.link_target.is_none() || inspection.canonical_path.is_none())
    {
        return false;
    }
    true
}

fn describe(inspection: &FileInspection) -> String {
    format!(
        "mode {:?}, index {:?}, working mode {} ({:?}), resolved file {:?}, working blob {}",
        inspection.mode,
        inspection.index,
        inspection.working_mode.as_deref().unwrap_or("<unverified>"),
        inspection.working_mode_basis,
        inspection.resolved_is_file,
        inspection.working_blob.as_deref().unwrap_or("<missing>"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::licenses::{
        first_party::verify_packages,
        policy::root_license_files,
        test_support::{
            FakeRepository, denied_families, first_party_policy, index, inspection, symlink,
        },
    };

    const BLOB_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const BLOB_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const PATH: &str = "crates/gpui/LICENSE-APACHE";

    fn record(mode: FileMode, blob: &str) -> NoticeRecord {
        NoticeRecord {
            path: PathBuf::from(PATH),
            workspace: PathBuf::new(),
            mode,
            blob: blob.to_owned(),
            source:
                "ardia@9bba5d7d248be7a3733acef21f3f3f218c64a5e5:third_party/gpui/LICENSE-APACHE"
                    .into(),
            license: "Apache-2.0".into(),
        }
    }

    fn inventory(path: &str, inspection: FileInspection) -> NoticeInspections {
        NoticeInspections {
            files: BTreeMap::from([(PathBuf::from(path), inspection)]),
            package_files: BTreeSet::new(),
        }
    }

    fn verify(inventory: &NoticeInspections, records: &[NoticeRecord]) -> Vec<Finding> {
        verify_notices(
            inventory,
            records,
            &BTreeSet::new(),
            Path::new(""),
            &root_license_files(),
            false,
            Path::new("/repo"),
        )
        .expect("verify notices")
    }

    #[test]
    fn exact_third_party_notice_is_accepted_without_duplicate_findings() {
        let mut inventory = inventory(
            PATH,
            inspection(FileMode::Regular, index("100644", BLOB_A), Some(BLOB_A)),
        );
        inventory.package_files.insert(PathBuf::from(PATH));
        assert!(verify(&inventory, &[record(FileMode::Regular, BLOB_A)]).is_empty());
    }

    #[test]
    fn blob_drift_is_an_error() {
        let inventory = inventory(
            PATH,
            inspection(FileMode::Regular, index("100644", BLOB_A), Some(BLOB_B)),
        );
        let findings = verify(&inventory, &[record(FileMode::Regular, BLOB_A)]);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, FindingCode::ProvenanceMismatch);
        assert_eq!(findings[0].severity, Severity::Error);
    }

    #[test]
    fn index_mode_drift_is_an_error() {
        let inventory = inventory(
            PATH,
            inspection(FileMode::Regular, index("120000", BLOB_A), Some(BLOB_A)),
        );
        let findings = verify(&inventory, &[record(FileMode::Regular, BLOB_A)]);
        assert_eq!(findings[0].code, FindingCode::ProvenanceMismatch);
    }

    #[test]
    fn working_executable_mode_drift_is_an_error() {
        let mut drifted = inspection(FileMode::Regular, index("100644", BLOB_A), Some(BLOB_A));
        drifted.working_mode = Some("100755".into());
        let inventory = inventory(PATH, drifted);
        let findings = verify(&inventory, &[record(FileMode::Regular, BLOB_A)]);
        assert_eq!(findings[0].code, FindingCode::ProvenanceMismatch);
    }

    #[test]
    fn missing_notice_is_an_error() {
        let inventory = inventory(PATH, inspection(FileMode::Missing, None, None));
        let findings = verify(&inventory, &[record(FileMode::Regular, BLOB_A)]);
        assert_eq!(findings[0].code, FindingCode::MissingNotice);
    }

    #[test]
    fn unregistered_regular_file_is_an_error() {
        let mut inventory = inventory(PATH, inspection(FileMode::Regular, None, Some(BLOB_A)));
        inventory.package_files.insert(PathBuf::from(PATH));
        let findings = verify(&inventory, &[]);
        assert_eq!(findings[0].code, FindingCode::UnregisteredNotice);
    }

    #[test]
    fn root_regular_license_is_accepted_but_root_symlink_is_rejected() {
        let mut regular = inventory(
            "LICENSE-GPL",
            inspection(FileMode::Regular, None, Some(BLOB_A)),
        );
        regular.package_files.insert(PathBuf::from("LICENSE-GPL"));
        assert!(verify(&regular, &[]).is_empty());

        let mut symlink = inspection(FileMode::Symlink, None, Some(BLOB_A));
        symlink.resolved_is_file = Some(true);
        let linked = inventory("LICENSE-GPL", symlink);
        assert_eq!(verify(&linked, &[])[0].code, FindingCode::WrongLinkTarget);
    }

    #[test]
    fn registered_missing_root_notice_is_reported_once() {
        let mut inventory = inventory("LICENSE-GPL", inspection(FileMode::Missing, None, None));
        inventory.package_files.insert(PathBuf::from("LICENSE-GPL"));
        let mut record = record(FileMode::Regular, BLOB_A);
        record.path = PathBuf::from("LICENSE-GPL");
        let findings = verify(&inventory, &[record]);
        assert_eq!(
            findings
                .iter()
                .filter(|finding| finding.code == FindingCode::MissingNotice)
                .count(),
            1
        );
    }

    #[test]
    fn agpl_files_use_the_shared_denied_family_policy() {
        let inventory = inventory(
            "crates/gpui/LICENSE-AGPL",
            inspection(FileMode::Regular, None, Some(BLOB_A)),
        );
        let findings = verify_notices(
            &inventory,
            &[],
            &denied_families(),
            Path::new(""),
            &root_license_files(),
            false,
            Path::new("/repo"),
        )
        .expect("verify notices");
        assert_eq!(findings[0].code, FindingCode::DeniedLicense);
        assert!(verify(&inventory, &[]).is_empty());
    }

    #[test]
    fn workspace_records_are_isolated() {
        let inventory = inventory(
            PATH,
            inspection(FileMode::Regular, index("100644", BLOB_A), Some(BLOB_A)),
        );
        let mut record_a = record(FileMode::Regular, BLOB_A);
        record_a.workspace = PathBuf::from("a");
        let mut record_b = record(FileMode::Regular, BLOB_B);
        record_b.workspace = PathBuf::from("b");
        let records = vec![record_a, record_b];

        assert!(
            verify_notices(
                &inventory,
                &records,
                &BTreeSet::new(),
                Path::new("a"),
                &BTreeSet::new(),
                false,
                Path::new("/repo"),
            )
            .expect("verify workspace a")
            .is_empty()
        );
        let findings = verify_notices(
            &inventory,
            &records,
            &BTreeSet::new(),
            Path::new("b"),
            &BTreeSet::new(),
            false,
            Path::new("/repo"),
        )
        .expect("verify workspace b");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, FindingCode::ProvenanceMismatch);
    }

    #[test]
    fn required_symlink_record_cannot_be_deleted() {
        let mut inventory = inventory(
            PATH,
            symlink("../../LICENSE-APACHE", Some("/repo/LICENSE-APACHE")),
        );
        inventory.package_files.insert(PathBuf::from(PATH));
        let findings = verify_notices(
            &inventory,
            &[],
            &BTreeSet::new(),
            Path::new(""),
            &root_license_files(),
            true,
            Path::new("/repo"),
        )
        .expect("verify required symlink record");
        assert_eq!(findings[0].code, FindingCode::UnregisteredNotice);
    }

    #[test]
    fn required_root_artifact_record_cannot_be_deleted() {
        let inventory = inventory("NOTICE", inspection(FileMode::Regular, None, Some(BLOB_A)));
        let findings = verify_notices(
            &inventory,
            &[],
            &BTreeSet::new(),
            Path::new(""),
            &BTreeSet::from(["NOTICE".to_owned()]),
            true,
            Path::new("/repo"),
        )
        .expect("verify required root artifact");
        assert_eq!(findings[0].code, FindingCode::UnregisteredNotice);
    }

    #[test]
    fn virtual_root_symlink_is_checked() {
        let path = "tooling/lints/test_fixture/LICENSE-APACHE";
        let mut inventory = inventory(
            path,
            symlink("../../../LICENSE-APACHE", Some("/repo/LICENSE-GPL")),
        );
        inventory.package_files.insert(PathBuf::from(path));
        let findings = verify(&inventory, &[]);
        assert_eq!(findings[0].code, FindingCode::WrongLinkTarget);
    }

    #[test]
    fn license_targets_account_for_repository_depth() {
        assert_eq!(
            expected_link_target(Path::new(""), "LICENSE-GPL").expect("root target"),
            PathBuf::from("LICENSE-GPL")
        );
        assert_eq!(
            expected_link_target(Path::new("crates/nested/example"), "LICENSE-APACHE")
                .expect("nested target"),
            PathBuf::from("../../../LICENSE-APACHE")
        );
    }

    #[test]
    fn inventory_inspections_are_shared_and_unique() {
        let package = Package {
            name: "gpui".into(),
            manifest_path: PathBuf::from("/repo/crates/gpui/Cargo.toml"),
            license: Some("Apache-2.0".into()),
            license_file: None,
        };
        let repository = FakeRepository::new();
        let inspections = inspect_notices(
            &repository,
            std::slice::from_ref(&package),
            &[record(FileMode::Regular, BLOB_A)],
            Path::new(""),
            &root_license_files(),
            &BTreeSet::new(),
        )
        .expect("inspect inventory");
        assert_eq!(inspections.files.len(), 8);
        assert_eq!(repository.inspection_calls(), 8);
        let _ = verify(&inspections, &[record(FileMode::Regular, BLOB_A)]);
        let _ = verify_packages(
            &repository,
            std::slice::from_ref(&package),
            &first_party_policy(),
            &inspections,
        )
        .expect("verify packages from the same cache");
        assert_eq!(repository.inspection_calls(), 8);
    }

    #[test]
    fn finding_codes_have_stable_json_names() {
        for (code, expected) in [
            (FindingCode::MetadataMismatch, "metadata_link_mismatch"),
            (FindingCode::MultipleLinks, "multiple_license_links"),
        ] {
            let json = serde_json::to_value(code).expect("serialize finding code");
            assert_eq!(json, expected);
        }
    }

    #[test]
    fn backend_findings_have_one_owner_and_do_not_go_stale() {
        let first = BackendReport {
            name: "first".into(),
            status: BackendStatus::Failed,
            detail: "first failure".into(),
            finding: Some(Finding::error(FindingCode::BackendFailed, "first failure")),
        };
        let second = BackendReport {
            name: "second".into(),
            status: BackendStatus::Warning,
            detail: "second warning".into(),
            finding: Some(Finding::with_severity(
                Severity::Warning,
                FindingCode::StaleAttribution,
                "second warning",
            )),
        };
        let mut report = Report::default();
        report.push_backends(vec![first]);
        report.push_backends(vec![second]);
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].code, FindingCode::StaleAttribution);
        assert!(report.backends[0].finding.is_none());
        let json = serde_json::to_value(&report).expect("serialize report");
        assert!(json["backends"][0].get("finding").is_none());
    }

    #[test]
    fn report_counts_errors_and_warnings() {
        let mut report = Report::default();
        report
            .findings
            .push(Finding::error(FindingCode::ProvenanceMismatch, "bad"));
        report.findings.push(Finding::with_severity(
            Severity::Warning,
            FindingCode::MissingLink,
            "legacy",
        ));
        assert!(report.has_errors());
        assert_eq!(report.error_count(), 1);
        assert_eq!(report.warning_count(), 1);
    }
}
