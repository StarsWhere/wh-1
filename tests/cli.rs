use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tar::{Builder, Header};
fn wh(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wh"))
        .args(args)
        .output()
        .unwrap()
}
fn add(b: &mut Builder<Vec<u8>>, name: &str, bytes: &[u8]) {
    let mut header = Header::new_ustar();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o600);
    header.set_cksum();
    b.append_data(&mut header, name, bytes).unwrap();
}
const ID: &str = "11111111-1111-4111-8111-111111111111";
const WASM: &[u8] = b"\0asm\x01\0\0\0";
fn package(name: &str, bytes: &[u8], extra: bool) -> Vec<u8> {
    let mut b = Builder::new(Vec::new());
    let m = json!({"version":1,"resourceId":ID,"releaseId":ID,
 "files":[{"role":"main","path":"modules/0.wasm","bytes":WASM.len(),"sha256":format!("{:x}",Sha256::digest(WASM)),
 "name":name,"signedModuleId":"app.main","resourceVersionId":ID,"resourceVersionRevision":1}]});
    add(&mut b, "manifest.json", &serde_json::to_vec(&m).unwrap());
    add(&mut b, "modules/0.wasm", bytes);
    if extra {
        add(&mut b, "extra", b"ignored?");
    }
    b.into_inner().unwrap()
}
fn inspect(path: &Path, archive: &[u8]) -> Output {
    fs::write(path, archive).unwrap();
    wh(&["inspect", path.to_str().unwrap()])
}
#[test]
fn reads_core_wasm_without_executing_it() {
    let tmp = tempfile::tempdir().unwrap();
    let r = inspect(&tmp.path().join("r.tar"), &package("example", WASM, false));
    assert!(r.status.success(), "{:?}", r.stderr);
    assert!(String::from_utf8_lossy(&r.stdout).contains("main example"));
}
#[test]
fn rejects_wrong_digest_unexpected_entries_and_unsafe_names() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("r.tar");
    for bad in [
        package("example", b"12345678", false),
        package("example", WASM, true),
        package("../module", WASM, false),
        package("a\"b", WASM, false),
    ] {
        assert!(!inspect(&path, &bad).status.success());
    }
    let mut data = package("main", WASM, false);
    data.truncate(data.len() - 512);
    assert!(!inspect(&path, &data).status.success());
}
#[test]
fn private_key_creation_never_overwrites() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("device.pem");
    let args = ["keygen", file.to_str().unwrap()];
    let first = wh(&args);
    assert!(first.status.success());
    let s = String::from_utf8(first.stdout).unwrap();
    assert!(s.contains("PUBLIC KEY") && !s.contains("PRIVATE KEY"));
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
    let bytes = fs::read(&file).unwrap();
    assert!(!wh(&args).status.success());
    assert_eq!(bytes, fs::read(&file).unwrap());
}
#[test]
fn sources_are_incompatible_with_an_existing_archive() {
    let args = [
        "deploy",
        "target.json",
        "h.json",
        "release.tar",
        "--sources",
        "pin.json",
    ];
    assert_eq!(wh(&args).status.code(), Some(2));
}
