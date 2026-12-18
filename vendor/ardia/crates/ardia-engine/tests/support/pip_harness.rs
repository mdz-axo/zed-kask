use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub fn build_and_run(name: &str, test_source: &str, env: &[(&str, &str)]) -> Output {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let headers = std::env::var_os("ARDIACORE_HEADER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.join("../../engine/ardiacore/src/ardia/core/public"));
    let pip = manifest.join("src/macos/pip");
    let mut sources: Vec<_> = std::fs::read_dir(&pip)
        .expect("pip sources")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "mm"))
        .collect();
    sources.sort();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let scratch = std::env::temp_dir().join(format!("ardia-{name}-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&scratch).expect("scratch directory");
    let executable = scratch.join(name);
    let built = Command::new("c++")
        .args([
            "-std=c++20",
            "-fobjc-arc",
            "-fobjc-exceptions",
            "-Wall",
            "-Wextra",
            "-Wno-unused-parameter",
            "-Wno-objc-protocol-method-implementation",
            "-Wno-incomplete-implementation",
            "-Werror",
            "-isystem",
        ])
        .arg(&headers)
        .arg("-I")
        .arg(&pip)
        .args(&sources)
        .arg(manifest.join("tests").join(test_source))
        .args([
            "-framework",
            "AppKit",
            "-framework",
            "QuartzCore",
            "-framework",
            "ApplicationServices",
            "-o",
        ])
        .arg(&executable)
        .output()
        .expect("c++ runs");
    let ran = built.status.success().then(|| {
        let mut command = Command::new(&executable);
        command.env_remove("ARDIA_BACKGROUND");
        for (key, value) in env {
            command.env(key, value);
        }
        command.output()
    });
    std::fs::remove_dir_all(scratch).expect("remove scratch directory");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = ran.expect("compiled test").expect("test runs");
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    ran
}
