use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
};
use tempfile::TempDir;

fn cli(dir: &TempDir) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_wh"));
    cmd.env("WH_RUNTIME_DIR", dir.path());
    cmd
}
fn private() -> TempDir {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    tmp
}
#[test]
fn cannot_grant_access_without_pairing() {
    let tmp = private();
    for args in [
        &["whoami"][..],
        &["api", "list"],
        &["auth", "status"],
        &["auth", "reauth", "--scope", "project-access"],
    ] {
        assert!(!cli(&tmp).args(args).output().unwrap().status.success());
    }
}
#[test]
fn refuses_shared_runtime_directory() {
    let tmp = private();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let res = cli(&tmp)
        .args([
            "auth",
            "login",
            "--foreground",
            "--no-open",
            "--hub",
            "https://hub.example",
        ])
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(String::from_utf8_lossy(&res.stderr).contains("private"));
}
#[test]
fn can_cancel_pending_browser_pairing() {
    let tmp = private();
    let mut agent = cli(&tmp)
        .args([
            "auth",
            "login",
            "--foreground",
            "--no-open",
            "--hub",
            "https://hub.example",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(agent.stdout.take().unwrap()).lines();
    let url = lines.next().unwrap().unwrap();
    let line = lines.next().unwrap().unwrap();
    let code = line.strip_prefix("Pairing code: ").unwrap();
    assert!(url.starts_with("Open https://hub.example/auth/login#wh="));
    assert!(!url.contains(code));
    assert_eq!(code.len(), 12);
    let path = tmp.path().join("client.sock");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let read = cli(&tmp).arg("whoami").output().unwrap();
    assert!(!read.status.success());
    assert!(String::from_utf8_lossy(&read.stderr).contains("409"));
    assert!(
        cli(&tmp)
            .args(["auth", "logout"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!agent.wait().unwrap().success());
    assert!(!path.exists());
}
