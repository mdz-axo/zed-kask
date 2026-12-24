use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Result, anyhow};

use super::{
    MAX_LICENSE_ARTIFACT_BYTES,
    git::RepositoryPort,
    policy::{BackendPolicy, GenerationPolicy, Severity},
    read_regular_file_bounded,
    verify::{BackendReport, BackendStatus, Finding, FindingCode},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationOutput {
    pub command: CommandOutput,
    pub artifact: Option<Vec<u8>>,
}

pub trait BackendPort {
    fn cargo_deny(&self, config: &Path) -> Result<CommandOutput>;
    fn generate_licenses(&self, script: &Path) -> Result<GenerationOutput>;
}

pub struct ProcessBackend {
    root: PathBuf,
}

impl ProcessBackend {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn generate_licenses_with_limit(&self, script: &Path, limit: u64) -> Result<GenerationOutput> {
        let canonical_root = fs::canonicalize(&self.root)
            .map_err(|error| anyhow!("backend operation failed: {error}"))?;
        let target = canonical_root.join("target");
        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(anyhow!(
                    "backend operation failed: target directory {} escapes repository root {}",
                    target.display(),
                    canonical_root.display()
                ));
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(anyhow!(
                    "backend operation failed: target path {} is not a directory",
                    target.display()
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(anyhow!("backend operation failed: {error}")),
        }
        fs::create_dir_all(&target)
            .map_err(|error| anyhow!("backend operation failed: {error}"))?;
        let canonical_target = fs::canonicalize(&target)
            .map_err(|error| anyhow!("backend operation failed: {error}"))?;
        if canonical_target != target {
            return Err(anyhow!(
                "backend operation failed: target directory {} escapes repository root {}",
                canonical_target.display(),
                canonical_root.display()
            ));
        }
        let preserved = canonical_target.join("kask-license-candidate.md");
        match fs::remove_file(&preserved) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(anyhow!("backend operation failed: {error}")),
        }
        let temporary = tempfile::tempdir_in(&canonical_target)
            .map_err(|error| anyhow!("backend operation failed: {error}"))?;
        let candidate = temporary.path().join("licenses.md");
        let command = execute(
            Command::new("bash")
                .current_dir(&self.root)
                .arg(script)
                .arg(&candidate)
                .env_remove("ALLOW_MISSING_LICENSES"),
        )?;
        if !command.success {
            return Ok(GenerationOutput {
                command,
                artifact: None,
            });
        }
        fs::rename(&candidate, &preserved)
            .map_err(|error| anyhow!("backend operation failed: {error}"))?;
        let bytes = match read_regular_file_bounded(&preserved, limit) {
            Ok(bytes) => bytes,
            Err(error) => {
                if let Err(cleanup_error) = fs::remove_file(&preserved) {
                    return Err(anyhow!(
                        "{error}; could not remove invalid preserved candidate: {cleanup_error}"
                    ));
                }
                return Err(error);
            }
        };
        Ok(GenerationOutput {
            command,
            artifact: Some(bytes),
        })
    }
}

impl BackendPort for ProcessBackend {
    fn cargo_deny(&self, config: &Path) -> Result<CommandOutput> {
        execute(
            Command::new("cargo")
                .current_dir(&self.root)
                .arg("deny")
                .arg("--config")
                .arg(config)
                .arg("check"),
        )
    }

    fn generate_licenses(&self, script: &Path) -> Result<GenerationOutput> {
        self.generate_licenses_with_limit(script, MAX_LICENSE_ARTIFACT_BYTES)
    }
}

fn execute(command: &mut Command) -> Result<CommandOutput> {
    let output = command
        .output()
        .map_err(|error| anyhow!("backend operation failed: {error}"))?;
    Ok(CommandOutput {
        success: output.status.success(),
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

pub fn verify_backends(
    repository: &dyn RepositoryPort,
    backend: &dyn BackendPort,
    policy: &BackendPolicy,
) -> Vec<BackendReport> {
    let mut reports = Vec::new();

    if let Some(deny) = &policy.deny {
        match backend.cargo_deny(&deny.config) {
            Ok(output) if output.success => reports.push(BackendReport {
                name: "cargo-deny".into(),
                status: BackendStatus::Passed,
                detail: "dependency advisories, bans, licenses, and sources passed".into(),
                finding: None,
            }),
            Ok(output) => {
                let detail = command_failure(&output);
                reports.push(failed_report("cargo-deny", &detail));
            }
            Err(error) => {
                reports.push(failed_report("cargo-deny", &error.to_string()));
            }
        }
    }

    if let Some(generation) = &policy.generation {
        match backend.generate_licenses(&generation.about_script) {
            Ok(output) if !output.command.success => {
                let detail = command_failure(&output.command);
                reports.push(failed_report("generate-licenses", &detail));
            }
            Ok(output) => {
                reports.push(compare_attribution(repository, generation, output.artifact));
            }
            Err(error) => {
                reports.push(failed_report("generate-licenses", &error.to_string()));
            }
        }
    }

    reports
}

fn compare_attribution(
    repository: &dyn RepositoryPort,
    policy: &GenerationPolicy,
    artifact: Option<Vec<u8>>,
) -> BackendReport {
    let name = "generate-licenses";
    let Some(artifact) = artifact else {
        return failed_report(
            name,
            "generator succeeded without producing an attribution candidate",
        );
    };

    let baseline = match repository.read_bytes(&policy.attribution_output) {
        Ok(baseline) => baseline,
        Err(error) => {
            return failed_report(
                name,
                &format!(
                    "cannot read attribution baseline {}: {error}",
                    policy.attribution_output.display()
                ),
            );
        }
    };

    let Some(baseline) = baseline else {
        let detail = format!(
            "generation passed; attribution not compared because {} is absent",
            policy.attribution_output.display()
        );
        let status = match policy.missing_attribution {
            Severity::Warning => BackendStatus::NotCompared,
            Severity::Error => BackendStatus::Failed,
        };
        return BackendReport {
            name: name.into(),
            status,
            finding: Some(Finding::with_severity(
                policy.missing_attribution,
                FindingCode::AttributionNotCompared,
                detail.clone(),
            )),
            detail,
        };
    };

    if artifact == baseline {
        return BackendReport {
            name: name.into(),
            status: BackendStatus::Passed,
            detail: format!(
                "generation passed; attribution matches {}",
                policy.attribution_output.display()
            ),
            finding: None,
        };
    }

    let detail = format!(
        "generated attribution differs from {}",
        policy.attribution_output.display()
    );
    let status = match policy.stale_attribution {
        Severity::Warning => BackendStatus::Warning,
        Severity::Error => BackendStatus::Failed,
    };
    BackendReport {
        name: name.into(),
        status,
        finding: Some(Finding::with_severity(
            policy.stale_attribution,
            FindingCode::StaleAttribution,
            detail.clone(),
        )),
        detail,
    }
}

fn command_failure(output: &CommandOutput) -> String {
    let exit = output
        .exit_code
        .map_or_else(|| "unknown".to_owned(), |code| code.to_string());
    let diagnostic = if !output.stderr.trim().is_empty() {
        output.stderr.trim()
    } else if !output.stdout.trim().is_empty() {
        output.stdout.trim()
    } else {
        "no diagnostic output"
    };
    format!("exit {exit}: {diagnostic}")
}

fn failed_report(name: &str, detail: &str) -> BackendReport {
    BackendReport {
        name: name.into(),
        status: BackendStatus::Failed,
        detail: detail.into(),
        finding: Some(Finding::error(
            FindingCode::BackendFailed,
            format!("{name}: {detail}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::licenses::{
        test_support::{FakeRepository, backend_policy},
        verify::Report,
    };

    #[derive(Default)]
    struct FakeBackend {
        deny: Option<CommandOutput>,
        generation: Option<GenerationOutput>,
    }

    impl BackendPort for FakeBackend {
        fn cargo_deny(&self, _config: &Path) -> Result<CommandOutput> {
            self.deny
                .clone()
                .ok_or_else(|| anyhow!("fake cargo-deny spawn failure"))
        }

        fn generate_licenses(&self, _script: &Path) -> Result<GenerationOutput> {
            self.generation
                .clone()
                .ok_or_else(|| anyhow!("fake generate-licenses spawn failure"))
        }
    }

    fn output(success: bool) -> CommandOutput {
        CommandOutput {
            success,
            exit_code: Some(if success { 0 } else { 1 }),
            stdout: String::new(),
            stderr: if success {
                String::new()
            } else {
                "backend diagnostic".into()
            },
        }
    }

    fn generation(success: bool, artifact: Option<&[u8]>) -> GenerationOutput {
        GenerationOutput {
            command: output(success),
            artifact: artifact.map(<[u8]>::to_vec),
        }
    }

    fn backend(deny: Option<CommandOutput>, generation: Option<GenerationOutput>) -> FakeBackend {
        FakeBackend { deny, generation }
    }

    fn verify(
        repository: &FakeRepository,
        backend: &FakeBackend,
        policy: &BackendPolicy,
    ) -> (Vec<BackendReport>, Vec<Finding>) {
        let reports = verify_backends(repository, backend, policy);
        let mut report = Report::default();
        report.push_backends(reports.clone());
        (reports, report.findings)
    }

    #[test]
    fn process_backend_preserves_successful_candidate() {
        let root = tempfile::tempdir().expect("root");
        fs::write(
            root.path().join("generate.sh"),
            "#!/usr/bin/env bash\nprintf 'generated\\n' > \"$1\"\n",
        )
        .expect("generator");

        let output = ProcessBackend::new(root.path().to_path_buf())
            .generate_licenses(Path::new("generate.sh"))
            .expect("generation");

        assert!(output.command.success);
        assert_eq!(output.artifact.as_deref(), Some(&b"generated\n"[..]));
        assert_eq!(
            fs::read(root.path().join("target/kask-license-candidate.md"))
                .expect("preserved candidate"),
            b"generated\n"
        );
    }

    #[test]
    fn process_backend_removes_stale_candidate_on_failure() {
        let root = tempfile::tempdir().expect("root");
        let preserved = root.path().join("target/kask-license-candidate.md");
        fs::create_dir_all(preserved.parent().expect("target")).expect("target");
        fs::write(&preserved, b"stale").expect("stale candidate");
        fs::write(
            root.path().join("generate.sh"),
            "#!/usr/bin/env bash\nexit 1\n",
        )
        .expect("generator");

        let output = ProcessBackend::new(root.path().to_path_buf())
            .generate_licenses(Path::new("generate.sh"))
            .expect("generation");

        assert!(!output.command.success);
        assert!(output.artifact.is_none());
        assert!(!preserved.exists());
    }

    #[test]
    fn one_backend_failure_does_not_mask_the_other() {
        let repository = FakeRepository::new().with_bytes("assets/licenses.md", b"new");
        let backend = backend(None, Some(generation(true, Some(b"new"))));
        let (reports, findings) = verify(&repository, &backend, &backend_policy());
        assert_eq!(reports.len(), 2);
        assert_eq!(reports[0].status, BackendStatus::Failed);
        assert_eq!(reports[1].status, BackendStatus::Passed);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, FindingCode::BackendFailed);
    }

    #[test]
    fn failed_generation_is_not_reported_as_stale() {
        let repository = FakeRepository::new().with_bytes("assets/licenses.md", b"old");
        let backend = backend(
            Some(output(true)),
            Some(generation(false, Some(b"partial"))),
        );
        let (reports, findings) = verify(&repository, &backend, &backend_policy());
        assert_eq!(reports[1].status, BackendStatus::Failed);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, FindingCode::BackendFailed);
    }

    #[test]
    fn absent_baseline_has_an_explicit_configurable_status() {
        for (severity, status) in [
            (Severity::Warning, BackendStatus::NotCompared),
            (Severity::Error, BackendStatus::Failed),
        ] {
            let backend = backend(Some(output(true)), Some(generation(true, Some(b"new"))));
            let mut policy = backend_policy();
            policy
                .generation
                .as_mut()
                .expect("generation policy")
                .missing_attribution = severity;
            let (reports, findings) = verify(&FakeRepository::new(), &backend, &policy);
            assert_eq!(reports[1].status, status);
            assert!(reports[1].detail.contains("not compared"));
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0].code, FindingCode::AttributionNotCompared);
            assert_eq!(findings[0].severity, severity);
        }
    }

    #[test]
    fn stale_attribution_uses_the_configured_severity() {
        for (severity, status) in [
            (Severity::Warning, BackendStatus::Warning),
            (Severity::Error, BackendStatus::Failed),
        ] {
            let repository = FakeRepository::new().with_bytes("assets/licenses.md", b"old");
            let backend = backend(Some(output(true)), Some(generation(true, Some(b"new"))));
            let mut policy = backend_policy();
            policy
                .generation
                .as_mut()
                .expect("generation policy")
                .stale_attribution = severity;
            let (reports, findings) = verify(&repository, &backend, &policy);
            assert_eq!(reports[1].status, status);
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0].code, FindingCode::StaleAttribution);
            assert_eq!(findings[0].severity, severity);
        }
    }

    #[test]
    fn backend_adoption_is_independent() {
        let backend = backend(Some(output(true)), Some(generation(true, Some(b"new"))));
        let policy = BackendPolicy {
            deny: None,
            generation: None,
        };
        assert!(verify_backends(&FakeRepository::new(), &backend, &policy).is_empty());

        let policy = BackendPolicy {
            deny: backend_policy().deny,
            generation: None,
        };
        let reports = verify_backends(&FakeRepository::new(), &backend, &policy);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].name, "cargo-deny");

        let policy = BackendPolicy {
            deny: None,
            generation: backend_policy().generation,
        };
        let reports = verify_backends(&FakeRepository::new(), &backend, &policy);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].name, "generate-licenses");
    }

    #[test]
    fn process_backend_enforces_limit_and_removes_invalid_candidate() {
        let root = tempfile::tempdir().expect("root");
        fs::write(
            root.path().join("generate.sh"),
            "#!/usr/bin/env bash\nprintf '12345' > \"$1\"\n",
        )
        .expect("generator");
        let preserved = root.path().join("target/kask-license-candidate.md");
        let error = ProcessBackend::new(root.path().to_path_buf())
            .generate_licenses_with_limit(Path::new("generate.sh"), 4)
            .expect_err("limit+1 accepted");
        assert!(error.to_string().contains("exceeds"), "{error}");
        assert!(!preserved.exists(), "invalid candidate was preserved");
    }

    #[cfg(unix)]
    #[test]
    fn process_backend_rejects_candidate_symlink() {
        let root = tempfile::tempdir().expect("root");
        fs::write(
            root.path().join("generate.sh"),
            "#!/usr/bin/env bash\nprintf 'outside\\n' > \"$1.target\"\nln -s \"$1.target\" \"$1\"\n",
        )
        .expect("generator");
        let preserved = root.path().join("target/kask-license-candidate.md");
        let error = ProcessBackend::new(root.path().to_path_buf())
            .generate_licenses_with_limit(Path::new("generate.sh"), 100)
            .expect_err("candidate symlink accepted");
        assert!(error.to_string().contains("regular file"), "{error}");
        assert!(!preserved.exists(), "symlink candidate was preserved");
    }

    #[cfg(unix)]
    #[test]
    fn process_backend_rejects_target_symlink() {
        let root = tempfile::tempdir().expect("root");
        let outside = tempfile::tempdir().expect("outside");
        std::os::unix::fs::symlink(outside.path(), root.path().join("target"))
            .expect("target symlink");
        fs::write(
            root.path().join("generate.sh"),
            "#!/usr/bin/env bash\nprintf 'generated\\n' > \"$1\"\n",
        )
        .expect("generator");
        let error = ProcessBackend::new(root.path().to_path_buf())
            .generate_licenses_with_limit(Path::new("generate.sh"), 100)
            .expect_err("target symlink accepted");
        assert!(error.to_string().contains("escapes"), "{error}");
        assert!(!outside.path().join("kask-license-candidate.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn process_backend_rejects_dangling_target_symlink_without_creating_it() {
        let root = tempfile::tempdir().expect("root");
        let outside = root.path().join("outside");
        std::os::unix::fs::symlink(&outside, root.path().join("target"))
            .expect("dangling target symlink");
        fs::write(
            root.path().join("generate.sh"),
            "#!/usr/bin/env bash\nprintf 'generated\\n' > \"$1\"\n",
        )
        .expect("generator");
        let error = ProcessBackend::new(root.path().to_path_buf())
            .generate_licenses_with_limit(Path::new("generate.sh"), 100)
            .expect_err("dangling target symlink accepted");
        assert!(error.to_string().contains("escapes"), "{error}");
        assert!(
            !outside.exists(),
            "target creation escaped through the symlink"
        );
    }
}
