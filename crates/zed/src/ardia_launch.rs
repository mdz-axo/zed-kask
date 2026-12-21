//! Linux installed startup: the pinned engine loads the matching Zed host library.

use anyhow::{Context as _, Result, ensure};
use std::{ffi::OsString, path::Path, process::Command};

const ARGS_ENV: &str = "ZED_ARDIA_ARGS";

pub(crate) fn hosted_arguments() -> Result<Vec<OsString>> {
    decode_hosted_arguments(std::env::var_os(ARGS_ENV))
}

fn decode_hosted_arguments(value: Option<OsString>) -> Result<Vec<OsString>> {
    match value {
        Some(value) => {
            serde_json::from_str(value.to_str().context("invalid Ardia argument envelope")?)
                .context("decoding original Zed arguments")
        }
        // Direct engine invocation is retained for isolated host verification.
        None => Ok(vec![OsString::from("zed-kask")]),
    }
}

fn command(launcher: &Path, arguments: &[OsString], data_dir: &Path) -> Result<Command> {
    let prefix = launcher
        .parent()
        .and_then(Path::parent)
        .context("Zed launcher has no install prefix")?;
    let runtime = prefix.join("lib/zed-kask/ardia/current");
    ensure!(
        runtime.join("chrome").is_file() && runtime.join("libardia_app.so").is_file(),
        "Ardia runtime missing at {}; rebuild/install zed-kask with its zed_ardia_host library and pinned engine",
        runtime.display()
    );
    let mut profile_argument = OsString::from("--user-data-dir=");
    profile_argument.push(data_dir.join("ardia-browser/Chromium"));
    let mut command = Command::new(runtime.join("chrome"));
    command
        .args([
            "--no-sandbox",
            "--ozone-platform=x11",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-notifications",
        ])
        .arg(profile_argument)
        .env("WAYLAND_DISPLAY", "")
        .env(util::ARDIA_LAUNCHER_ENV, launcher)
        // OsString's Unix representation preserves bytes; JSON strings alone do not.
        .env(ARGS_ENV, serde_json::to_string(arguments)?);
    Ok(command)
}

pub(crate) fn exec(arguments: &[OsString], data_dir: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt as _;
    let launcher = std::env::current_exe().context("locating the installed Zed launcher")?;
    ensure!(
        std::env::var_os("DISPLAY").is_some_and(|value| !value.is_empty()),
        "Ardia hosting requires the tested X11/XWayland DISPLAY"
    );
    let error = command(&launcher, arguments, data_dir)?.exec();
    Err(error).context("starting the installed Ardia browser host")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt as _;

    #[test]
    fn installed_command_preserves_args_profile_and_launcher() {
        let root = tempfile::tempdir().unwrap();
        let launcher = root.path().join("bin/zed-kask");
        let runtime = root.path().join("lib/zed-kask/ardia/current");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::write(runtime.join("chrome"), []).unwrap();
        std::fs::write(runtime.join("libardia_app.so"), []).unwrap();
        let arguments = vec![
            launcher.clone().into_os_string(),
            OsString::from_vec(vec![b'f', 0xff]),
            "--user-data-dir".into(),
            "/tmp/custom profile".into(),
        ];
        let command = command(&launcher, &arguments, Path::new("/tmp/custom profile")).unwrap();
        assert_eq!(command.get_program(), runtime.join("chrome"));
        let env: std::collections::HashMap<_, _> = command.get_envs().collect();
        let decoded: Vec<OsString> = serde_json::from_str(
            env[std::ffi::OsStr::new(ARGS_ENV)]
                .unwrap()
                .to_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(decoded, arguments);
        assert_eq!(
            env[std::ffi::OsStr::new(util::ARDIA_LAUNCHER_ENV)],
            Some(launcher.as_os_str())
        );
        assert!(
            command
                .get_args()
                .any(|arg| arg == "--user-data-dir=/tmp/custom profile/ardia-browser/Chromium")
        );
        assert!(
            command
                .get_args()
                .any(|arg| arg == "--disable-notifications")
        );
    }

    #[test]
    fn malformed_handoff_is_not_ignored() {
        assert!(decode_hosted_arguments(Some("not JSON".into())).is_err());
        assert_eq!(
            decode_hosted_arguments(None).unwrap(),
            [OsString::from("zed-kask")]
        );
    }

    #[test]
    fn installed_command_executes_only_the_selected_fake_engine() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().unwrap();
        let runtime = root.path().join("lib/zed-kask/ardia/current");
        std::fs::create_dir_all(&runtime).unwrap();
        let engine = runtime.join("chrome");
        std::fs::write(
            &engine,
            b"#!/bin/sh\nprintf '%s\\n' \"$ZED_ARDIA_LAUNCHER\" \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(runtime.join("libardia_app.so"), []).unwrap();
        let launcher = root.path().join("bin/zed-kask");
        let mut command = smol::process::Command::from(
            command(&launcher, &["zed-kask".into()], root.path()).unwrap(),
        );
        let output = smol::block_on(command.output()).unwrap();
        assert!(output.status.success());
        let output = String::from_utf8(output.stdout).unwrap();
        assert!(
            output
                .lines()
                .any(|line| line == launcher.to_str().unwrap())
        );
        assert!(output.contains("--ozone-platform=x11"));
        assert!(output.contains("ardia-browser/Chromium"));
        assert!(output.contains("--disable-notifications"));
    }

    #[test]
    fn hosted_profile_is_prepared_before_storage() {
        if let Some(directory) = std::env::var_os("ZED_TEST_HOSTED_PROFILE") {
            let startup = crate::prepare_hosted_startup().unwrap();
            assert_eq!(
                paths::data_dir(),
                &std::path::PathBuf::from(&directory).canonicalize().unwrap()
            );
            assert!(startup.args.user_data_dir.is_some());
            println!("hosted-profile-prepared");
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let arguments: Vec<OsString> = vec![
            "zed-kask".into(),
            "--user-data-dir".into(),
            root.path().as_os_str().to_owned(),
        ];
        let mut command = smol::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "ardia_launch::tests::hosted_profile_is_prepared_before_storage",
                "--nocapture",
            ])
            .env("ZED_TEST_HOSTED_PROFILE", root.path())
            .env(ARGS_ENV, serde_json::to_string(&arguments).unwrap());
        let output = smol::block_on(command.output()).unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("hosted-profile-prepared"));
    }

    #[test]
    fn missing_runtime_is_not_a_standalone_fallback() {
        let root = tempfile::tempdir().unwrap();
        assert!(command(&root.path().join("bin/zed-kask"), &[], root.path()).is_err());
    }
}
