//! Security utilities for path sanitization and access control
//!
//! Prevents path traversal attacks in storage operations.
use hkask_types::InfrastructureError;
use std::path::{Component, Path, PathBuf};
/// Sanitize a user-provided path to prevent path traversal attacks.
///
/// Returns an error if the path contains `..` components or escapes the base directory.
/// Sanitize a user-supplied path against directory traversal.
///
/// expect: "The system enforces OCAP boundaries on storage access"
/// \[P4\] Motivating: Clear Boundaries — prevent directory traversal
/// \[P1\] Constraining: User Sovereignty — user paths stay within base directory
/// pre:  base is a valid directory, input is a relative path
/// post: returns Ok(PathBuf) if path is safe (no traversal, no null bytes)
/// post: returns Err if path contains traversal or null bytes
pub fn sanitize_path(base: &Path, input: &str) -> Result<PathBuf, InfrastructureError> {
    if input.contains('\0') {
        return Err(InfrastructureError::Io(
            "Null byte detected in path".to_string(),
        ));
    }
    let canonical_base = base.canonicalize().map_err(|_| {
        InfrastructureError::Io(format!("Cannot resolve base directory: {}", base.display()))
    })?;
    let input_path = Path::new(input);
    if input_path.is_absolute() {
        return Err(InfrastructureError::Io(format!(
            "Path traversal or absolute path detected: {}",
            input
        )));
    }
    // Fold only `Component::Normal` segments onto `canonical_base` so trailing
    // slashes and `/.` cannot bypass `symlink_metadata` (POSIX `lstat` follows
    // a trailing `/` on symlinks).
    let mut joined = canonical_base.clone();
    for component in input_path.components() {
        match component {
            Component::Normal(seg) => joined.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(InfrastructureError::Io(format!(
                    "Path traversal or absolute path detected: {}",
                    input
                )));
            }
        }
    }
    // Reject symlinks on `joined` or any existing ancestor inside `base`.
    let mut probe = joined.as_path();
    while probe != canonical_base.as_path() {
        if let Ok(meta) = std::fs::symlink_metadata(probe)
            && meta.file_type().is_symlink()
        {
            return Err(InfrastructureError::Io(format!(
                "Symlink escape refused: {}",
                input
            )));
        }
        match probe.parent() {
            Some(p) => probe = p,
            None => break,
        }
    }
    // Verify the nearest existing ancestor (or `joined` itself) stays inside `canonical_base`.
    let mut check = joined.as_path();
    let canonical_existing = loop {
        if let Ok(c) = check.canonicalize() {
            break c;
        }
        match check.parent() {
            Some(p) => check = p,
            None => {
                return Err(InfrastructureError::Io(format!(
                    "Cannot verify path containment: {}",
                    input
                )));
            }
        }
    };
    if !canonical_existing.starts_with(&canonical_base) {
        return Err(InfrastructureError::Io(format!(
            "Path escapes base directory: {}",
            input
        )));
    }
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_path_rejects_absolute_null_bytes_traversal_and_symlinks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path();

        assert!(sanitize_path(base, "/etc/passwd").is_err());
        assert!(sanitize_path(base, "/nonexistent/outside").is_err());
        assert!(sanitize_path(base, "foo\0bar").is_err());
        assert!(sanitize_path(base, "../escape").is_err());
        assert!(sanitize_path(base, "sub/ok.db").is_ok());
        assert!(sanitize_path(&base.join("nonexistent_base"), "ok.db").is_err());

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().expect("outside tempdir");
            let secret = outside.path().join("secret.txt");
            std::fs::write(&secret, b"secret").expect("write");

            // Direct symlink to outside file
            let link = base.join("evil_link");
            std::os::unix::fs::symlink(&secret, &link).expect("symlink");
            assert!(sanitize_path(base, "evil_link").is_err());

            // Intermediate symlink directory
            let dir_link = base.join("evil_dir");
            std::os::unix::fs::symlink(outside.path(), &dir_link).expect("dir symlink");
            assert!(sanitize_path(base, "evil_dir/child.db").is_err());

            // Dangling symlink with trailing slash and `/.`
            let dangling = base.join("dangling");
            std::os::unix::fs::symlink(outside.path().join("nonexistent"), &dangling)
                .expect("dangling symlink");
            assert!(sanitize_path(base, "dangling").is_err());
            assert!(sanitize_path(base, "dangling/").is_err());
            assert!(sanitize_path(base, "dangling/.").is_err());
        }
    }
}
