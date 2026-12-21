use std::{
    fs,
    io::{Seek as _, Write as _},
    path::{Component, Path, PathBuf},
    process::{Command, Output, Stdio},
};

use anyhow::{Result, anyhow};
use cargo_metadata::Metadata;

use super::policy::FileMode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub manifest_path: PathBuf,
    pub license: Option<String>,
    pub license_file: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub mode: String,
    pub blob: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingModeBasis {
    Metadata,
    #[cfg(any(not(unix), test))]
    GitDiff,
    #[cfg(any(not(unix), test))]
    GitIndexBaseline,
    Unverified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInspection {
    pub mode: FileMode,
    pub index: Option<IndexEntry>,
    pub working_mode: Option<String>,
    pub working_mode_basis: WorkingModeBasis,
    pub working_blob: Option<String>,
    pub resolved_is_file: Option<bool>,
    pub link_target: Option<PathBuf>,
    pub canonical_path: Option<PathBuf>,
}

pub trait RepositoryPort {
    fn root(&self) -> &Path;
    fn canonical_root(&self) -> Result<PathBuf>;
    fn inspect(&self, path: &Path) -> Result<FileInspection>;
    fn read_bytes(&self, path: &Path) -> Result<Option<Vec<u8>>>;
}

pub struct GitRepository {
    root: PathBuf,
}

impl GitRepository {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.root).args(args);
        command
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let output = self
            .command(args)
            .output()
            .map_err(|error| anyhow!("repository operation failed: {error}"))?;
        git_output(args, output)
    }

    fn git_with_input(&self, args: &[&str], input: &[u8]) -> Result<String> {
        let mut input_file = tempfile::tempfile()
            .map_err(|error| anyhow!("repository operation failed: {error}"))?;
        input_file
            .write_all(input)
            .map_err(|error| anyhow!("repository operation failed: {error}"))?;
        input_file
            .rewind()
            .map_err(|error| anyhow!("repository operation failed: {error}"))?;
        let output = self
            .command(args)
            .stdin(Stdio::from(input_file))
            .output()
            .map_err(|error| anyhow!("repository operation failed: {error}"))?;
        git_output(args, output)
    }

    #[cfg(not(unix))]
    fn regular_working_mode(
        &self,
        _metadata: &fs::Metadata,
        path: &str,
        index: &Option<IndexEntry>,
    ) -> Result<(Option<String>, WorkingModeBasis)> {
        let diff = self.git(&["diff", "--raw", "--no-ext-diff", "--", path])?;
        Ok(git_mode_baseline(&diff, index))
    }
}

#[cfg(unix)]
fn regular_working_mode(metadata: &fs::Metadata) -> (Option<String>, WorkingModeBasis) {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = if metadata.permissions().mode() & 0o111 == 0 {
        "100644"
    } else {
        "100755"
    };
    (Some(mode.to_owned()), WorkingModeBasis::Metadata)
}

fn git_output(args: &[&str], output: Output) -> Result<String> {
    if !output.status.success() {
        return Err(anyhow!(
            "repository operation failed: git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|error| anyhow!("repository operation failed: git output was not UTF-8: {error}"))
}

#[cfg(any(not(unix), test))]
fn git_mode_baseline(diff: &str, index: &Option<IndexEntry>) -> (Option<String>, WorkingModeBasis) {
    if let Some(mode) = parse_raw_working_mode(diff) {
        return (Some(mode), WorkingModeBasis::GitDiff);
    }
    if let Some(index) = index {
        return (Some(index.mode.clone()), WorkingModeBasis::GitIndexBaseline);
    }
    (None, WorkingModeBasis::Unverified)
}

#[cfg(any(not(unix), test))]
fn parse_raw_working_mode(diff: &str) -> Option<String> {
    let line = diff.lines().next()?;
    let mut fields = line.split_whitespace();
    let old_mode = fields.next()?;
    if !old_mode.starts_with(':') {
        return None;
    }
    fields.next().map(str::to_owned)
}

pub fn workspace_packages(metadata: &Metadata) -> Vec<Package> {
    metadata
        .workspace_packages()
        .into_iter()
        .map(|package| Package {
            name: package.name.to_string(),
            manifest_path: package.manifest_path.as_std_path().to_path_buf(),
            license: package.license.clone(),
            license_file: package
                .license_file
                .as_ref()
                .map(|path| path.as_std_path().to_path_buf()),
        })
        .collect()
}

pub fn package_directory(root: &Path, package: &Package) -> Result<PathBuf> {
    let manifest = package.manifest_path.strip_prefix(root).map_err(|_| {
        anyhow!(
            "repository operation failed: package {} manifest {} is outside repository root {}",
            package.name,
            package.manifest_path.display(),
            root.display()
        )
    })?;
    let directory = manifest.parent().unwrap_or_else(|| Path::new(""));
    if directory
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(anyhow!(
            "repository operation failed: package {} has an unnormalized manifest path {}",
            package.name,
            package.manifest_path.display()
        ));
    }
    Ok(directory.to_path_buf())
}

impl RepositoryPort for GitRepository {
    fn root(&self) -> &Path {
        &self.root
    }

    fn canonical_root(&self) -> Result<PathBuf> {
        fs::canonicalize(&self.root)
            .map_err(|error| anyhow!("repository operation failed: {error}"))
    }

    fn inspect(&self, path: &Path) -> Result<FileInspection> {
        let absolute = self.root.join(path);
        let metadata = match fs::symlink_metadata(&absolute) {
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(anyhow!("repository operation failed: {error}")),
        };
        let mode = match &metadata {
            Some(metadata) if metadata.file_type().is_symlink() => FileMode::Symlink,
            Some(_) => FileMode::Regular,
            None => FileMode::Missing,
        };
        let (canonical_path, resolved_is_file) = if mode == FileMode::Missing {
            (None, None)
        } else {
            let canonical_path = match fs::canonicalize(&absolute) {
                Ok(path) => Some(path),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(anyhow!("repository operation failed: {error}")),
            };
            let resolved_is_file = match fs::metadata(&absolute) {
                Ok(metadata) => Some(metadata.is_file()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(anyhow!("repository operation failed: {error}")),
            };
            (canonical_path, resolved_is_file)
        };
        let path_text = path.to_str().ok_or_else(|| {
            anyhow!(
                "repository operation failed: path is not UTF-8: {}",
                path.display()
            )
        })?;
        let index_output = self.git(&["ls-files", "-s", "--", path_text])?;
        let index = index_output
            .lines()
            .next()
            .map(parse_index_entry)
            .transpose()?;
        let (working_mode, working_mode_basis) = match mode {
            FileMode::Missing => (None, WorkingModeBasis::Unverified),
            FileMode::Symlink => (Some("120000".to_owned()), WorkingModeBasis::Metadata),
            FileMode::Regular => {
                let metadata = metadata.as_ref().ok_or_else(|| {
                    anyhow!("repository operation failed: regular file metadata is missing")
                })?;
                #[cfg(unix)]
                {
                    regular_working_mode(metadata)
                }
                #[cfg(not(unix))]
                {
                    self.regular_working_mode(metadata, path_text, &index)?
                }
            }
        };
        let link_target = if mode == FileMode::Symlink {
            Some(
                fs::read_link(&absolute)
                    .map_err(|error| anyhow!("repository operation failed: {error}"))?,
            )
        } else {
            None
        };
        let working_blob = match mode {
            FileMode::Missing => None,
            FileMode::Regular if resolved_is_file == Some(true) => Some(
                self.git(&["hash-object", "--", path_text])?
                    .trim()
                    .to_owned(),
            ),
            FileMode::Regular => None,
            FileMode::Symlink => {
                let target = link_target.as_ref().ok_or_else(|| {
                    anyhow!(
                        "repository operation failed: symlink target is missing for {}",
                        path.display()
                    )
                })?;
                Some(
                    self.git_with_input(
                        &["hash-object", "--stdin"],
                        target.as_os_str().as_encoded_bytes(),
                    )?
                    .trim()
                    .to_owned(),
                )
            }
        };
        Ok(FileInspection {
            mode,
            index,
            working_mode,
            working_mode_basis,
            working_blob,
            resolved_is_file,
            link_target,
            canonical_path,
        })
    }

    fn read_bytes(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        match fs::read(self.root.join(path)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(anyhow!("repository operation failed: {error}")),
        }
    }
}

fn parse_index_entry(line: &str) -> Result<IndexEntry> {
    let (metadata, path) = line.split_once('\t').ok_or_else(|| {
        anyhow!("repository operation failed: cannot parse git index entry: {line}")
    })?;
    let mut fields = metadata.split_whitespace();
    let mode = fields.next().ok_or_else(|| {
        anyhow!("repository operation failed: missing mode in git index entry: {line}")
    })?;
    let blob = fields.next().ok_or_else(|| {
        anyhow!("repository operation failed: missing blob in git index entry: {line}")
    })?;
    let stage = fields.next().ok_or_else(|| {
        anyhow!("repository operation failed: missing stage in git index entry: {line}")
    })?;
    if stage != "0" || fields.next().is_some() || path.is_empty() {
        return Err(anyhow!(
            "repository operation failed: invalid git index entry: {line}"
        ));
    }
    Ok(IndexEntry {
        mode: mode.to_owned(),
        blob: blob.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_git_index_entry() {
        let entry = parse_index_entry(
            "100644 d645695673349e3947e8e5ae42332d0ac3164cd7 0\tcrates/gpui/LICENSE-APACHE",
        )
        .expect("parse index entry");
        assert_eq!(entry.mode, "100644");
        assert_eq!(entry.blob, "d645695673349e3947e8e5ae42332d0ac3164cd7");
    }

    #[test]
    fn rejects_malformed_index_entry() {
        assert!(parse_index_entry("not an index entry").is_err());
    }

    #[test]
    fn parses_raw_working_mode() {
        assert_eq!(
            parse_raw_working_mode(":100644 100755 abc def M\tLICENSE-GPL").as_deref(),
            Some("100755")
        );
        assert_eq!(parse_raw_working_mode(""), None);

        let index = Some(IndexEntry {
            mode: "100644".into(),
            blob: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        });
        assert_eq!(
            git_mode_baseline("", &index),
            (Some("100644".into()), WorkingModeBasis::GitIndexBaseline)
        );
        assert_eq!(
            git_mode_baseline("", &None),
            (None, WorkingModeBasis::Unverified)
        );
    }

    #[test]
    fn directory_license_path_is_not_hashed() {
        let temporary = tempfile::tempdir().expect("temporary repository");
        let repository = GitRepository::new(temporary.path().to_path_buf());
        repository.git(&["init", "--quiet"]).expect("git init");
        fs::create_dir(temporary.path().join("LICENSE-GPL")).expect("create license directory");
        let inspection = repository
            .inspect(Path::new("LICENSE-GPL"))
            .expect("inspect directory without hashing it");
        assert_eq!(inspection.mode, FileMode::Regular);
        assert_eq!(inspection.resolved_is_file, Some(false));
        assert_eq!(inspection.working_blob, None);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_blob_uses_link_text_and_broken_targets_remain_inspectable() {
        use std::os::unix::fs::symlink;

        let temporary = tempfile::tempdir().expect("temporary repository");
        let repository = GitRepository::new(temporary.path().to_path_buf());
        repository.git(&["init", "--quiet"]).expect("git init");
        fs::write(temporary.path().join("LICENSE-GPL"), "license\n").expect("write root license");
        fs::create_dir(temporary.path().join("crate")).expect("create crate directory");
        symlink("../LICENSE-GPL", temporary.path().join("crate/LICENSE-GPL"))
            .expect("create license symlink");
        repository
            .git(&["add", "--", "LICENSE-GPL", "crate/LICENSE-GPL"])
            .expect("stage license files");

        let inspection = repository
            .inspect(Path::new("crate/LICENSE-GPL"))
            .expect("inspect valid symlink");
        assert_eq!(inspection.mode, FileMode::Symlink);
        assert_eq!(inspection.working_mode.as_deref(), Some("120000"));
        assert_eq!(inspection.resolved_is_file, Some(true));
        assert_eq!(
            inspection.index.as_ref().map(|entry| &entry.blob),
            inspection.working_blob.as_ref()
        );
        assert!(inspection.canonical_path.is_some());

        fs::remove_file(temporary.path().join("LICENSE-GPL")).expect("break license symlink");
        let broken = repository
            .inspect(Path::new("crate/LICENSE-GPL"))
            .expect("inspect broken symlink");
        assert_eq!(broken.mode, FileMode::Symlink);
        assert_eq!(broken.resolved_is_file, None);
        assert_eq!(
            broken.index.as_ref().map(|entry| &entry.blob),
            broken.working_blob.as_ref()
        );
        assert!(broken.canonical_path.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn regular_working_mode_detects_unstaged_executable_drift() {
        use std::os::unix::fs::PermissionsExt as _;

        let temporary = tempfile::tempdir().expect("temporary repository");
        let repository = GitRepository::new(temporary.path().to_path_buf());
        repository.git(&["init", "--quiet"]).expect("git init");
        let license = temporary.path().join("LICENSE-APACHE");
        fs::write(&license, "license\n").expect("write license");
        repository
            .git(&["add", "--", "LICENSE-APACHE"])
            .expect("stage license");
        assert_eq!(
            repository
                .inspect(Path::new("LICENSE-APACHE"))
                .expect("inspect regular license")
                .working_mode
                .as_deref(),
            Some("100644")
        );

        let mut permissions = fs::metadata(&license)
            .expect("read license metadata")
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&license, permissions).expect("make license executable");
        let inspection = repository
            .inspect(Path::new("LICENSE-APACHE"))
            .expect("inspect executable license");
        assert_eq!(inspection.working_mode.as_deref(), Some("100755"));
        assert_eq!(inspection.index.expect("index entry").mode, "100644");
    }
}
