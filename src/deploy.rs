use crate::{bundle::Bundle, journal::Journal, network::Hub, schema::*, target::Target};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    io::{self, IsTerminal, Write},
    path::Path,
    process::{Command, Stdio},
};
use time::OffsetDateTime;

fn command(t: &Target, dir: &Path, mode: &str) -> Command {
    let mut c = Command::new(&t.deployer.path);
    c.current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .arg(mode)
        .arg(dir.join("bundle/deployment.xml"))
        .arg("--policy-root")
        .arg(&t.policy_root)
        .arg("--runtime")
        .arg(&t.runtime.path)
        .arg("--cosign")
        .arg(&t.cosign.path)
        .arg("--scratch-directory")
        .arg(dir.join("scratch"));
    c
}

#[derive(Deserialize)]
struct Audit {
    status: String,
    deployment_id: String,
    manifest_sha256: String,
    runtime_sha256: String,
    deployer_attestation_enforced: bool,
    security_warnings: Vec<serde_json::Value>,
    vms: Vec<Vm>,
}
#[derive(Deserialize)]
struct Vm {
    id: String,
    wasm_sha256: String,
    libraries_count: usize,
    permissions_count: usize,
    unassessed_count: usize,
    exit_code: i32,
    seccomp_enforced: bool,
}
fn audit(path: &Path, manifest: &str, b: &Bundle, target: &Target) -> Result<()> {
    let a: Audit = serde_json::from_slice(&read(path, 1024 * 1024)?)?;
    ensure!(
        a.status == "PASS"
            && a.deployment_id == "wh"
            && a.manifest_sha256 == manifest
            && a.runtime_sha256 == target.runtime.sha256
            && a.deployer_attestation_enforced
            && a.security_warnings.is_empty(),
        "unexpected deployment audit"
    );
    let [vm] = a.vms.as_slice() else {
        anyhow::bail!("expected one VM")
    };
    ensure!(
        vm.id == "guest"
            && vm.wasm_sha256 == b.manifest.files[0].sha256
            && vm.libraries_count == b.images.len() - 1
            && vm.permissions_count == 0
            && vm.unassessed_count == 0
            && vm.exit_code == 0
            && vm.seccomp_enforced,
        "unexpected VM result"
    );
    Ok(())
}

pub fn run(
    hub: &Hub,
    h: &Handoff,
    b: &Bundle,
    plan_only: bool,
    approval: Option<&str>,
) -> Result<()> {
    let t = hub.target;
    t.bind(h)?;
    h.check(OffsetDateTime::now_utc())?;
    b.manifest.bind(h)?;
    ensure!(
        format!("sha256:{}", b.sha256) == h.trace.bundle_digest,
        "handoff digest mismatch"
    );
    let xml = b.plan()?;
    let pin = hash(xml.as_bytes());
    if let Some(expected) = approval {
        ensure!(expected == pin, "approval does not match deployment XML");
    }
    t.check()?;
    let tmp = tempfile::Builder::new()
        .prefix(".stage-")
        .tempdir_in(&t.state_dir)?;
    let dir = tmp.path();
    std::fs::create_dir(dir.join("bundle"))?;
    b.stage(&dir.join("bundle"), &xml)?;
    std::fs::create_dir(dir.join("scratch"))?;
    let status = command(t, dir, "verify")
        .status()
        .context("start wros-deployer verify")?;
    ensure!(
        status.success(),
        "deployer rejected module signatures or plan"
    );
    println!("Target {}  attempt {}", t.target_id, h.trace.attempt_id);
    b.describe();
    println!("{xml}\nDeployment SHA256 {pin}");
    if plan_only {
        return Ok(());
    }
    if approval.is_none() {
        ensure!(
            io::stdin().is_terminal(),
            "review with plan, then supply --approve <deployment SHA256>"
        );
        print!("Enter the deployment SHA256 to authorize one local run: ");
        io::stdout().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        ensure!(answer.trim() == pin, "deployment cancelled");
    }
    // Hub checks the canonical handoff, registered target key and policy before execution.
    h.check(OffsetDateTime::now_utc())?;
    let mut log = Journal::create(hub, h)?;
    log.record("preparing", None)?;
    log.record("downloaded", None)?;
    let review = format!("sha256:{pin}");
    log.record("waiting_local_approval", Some(&review))?;
    t.check()?;
    h.check(OffsetDateTime::now_utc())?;
    log.record("deploying", Some(&review))?;
    let receipt = log.audit();
    let result = (|| -> Result<()> {
        h.check(OffsetDateTime::now_utc())?;
        let status = command(t, dir, "deploy")
            .arg("--confirm-manifest")
            .arg(format!("wh={pin}"))
            .arg("--audit-output")
            .arg(&receipt)
            .status()
            .context("start wros-deployer deploy")?;
        ensure!(
            status.success(),
            "deployment failed; inspect {}",
            receipt.display()
        );
        audit(&receipt, &pin, b, t)
    })();
    if let Err(e) = result {
        if let Err(post) = log.record("failed_needs_recovery", None) {
            eprintln!("{post:#}");
        }
        return Err(e);
    }
    log.record("stopped", None)?;
    println!("Completed, audit {}", receipt.display());
    Ok(())
}
