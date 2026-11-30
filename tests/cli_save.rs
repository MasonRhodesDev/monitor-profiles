#![cfg(feature = "cli")]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const VALID: &str =
    "match = [\"desc:Test Panel\"]\n\n[[monitor]]\noutput = \"DP-1\"\nmode = \"1920x1080@60\"\n";

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-save-{tag}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn save(env: &[(&str, &Path)], args: &[&str], stdin: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_monitor-profiles"));
    cmd.arg("save")
        .args(args)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("HOME");
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(stdin.unwrap_or("").as_bytes()).unwrap();
    drop(pipe);
    child.wait_with_output().unwrap()
}

#[test]
fn saves_stdin_under_xdg_config_home() {
    let root = scratch("xdg");
    let out = save(&[("XDG_CONFIG_HOME", &root)], &["desk"], Some(VALID));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let target = root.join("hypr/profiles/desk.toml");
    assert_eq!(fs::read_to_string(&target).unwrap(), VALID);
    assert!(String::from_utf8_lossy(&out.stdout).contains(&target.display().to_string()));
}

#[test]
fn saves_file_argument_under_home_config() {
    let root = scratch("home");
    let src = root.join("input.toml");
    fs::write(&src, VALID).unwrap();
    let out = save(&[("HOME", &root)], &["desk", src.to_str().unwrap()], None);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        fs::read_to_string(root.join(".config/hypr/profiles/desk.toml")).unwrap(),
        VALID
    );
}

#[test]
fn invalid_input_leaves_existing_profile_untouched() {
    let root = scratch("invalid");
    assert!(
        save(&[("XDG_CONFIG_HOME", &root)], &["desk"], Some(VALID))
            .status
            .success()
    );
    let out = save(
        &[("XDG_CONFIG_HOME", &root)],
        &["desk"],
        Some("match = []\n"),
    );
    assert!(!out.status.success());
    let dir = root.join("hypr/profiles");
    assert_eq!(fs::read_to_string(dir.join("desk.toml")).unwrap(), VALID);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn fails_closed_without_an_absolute_config_location() {
    let root = scratch("closed");
    let out = save(
        &[("XDG_CONFIG_HOME", Path::new("relative"))],
        &["desk"],
        Some(VALID),
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot resolve"));
    assert!(!Path::new("relative").exists());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}
