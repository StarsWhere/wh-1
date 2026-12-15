//! User commands mediated by an explicitly paired browser.
use crate::{
    agent,
    schema::{read, uuid},
    target::save,
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};
use std::{
    io::{self, Read},
    path::PathBuf,
};

#[derive(Subcommand)]
pub enum Auth {
    /// Pair a browser tab with the local wh process. Never paste a password here.
    Login {
        /// HTTPS origin of your ROS Hub, without a trailing slash.
        #[arg(long)]
        hub: String,
        /// Print the pairing URL without launching the default browser.
        #[arg(long)]
        no_open: bool,
        /// Keep the agent in this terminal until disconnected.
        #[arg(long)]
        foreground: bool,
    },
    /// Check the active browser account and permissions.
    Status,
    /// Disconnect this computer's wh agent without logging out of the website.
    Logout {
        /// Also request sign-out of this ROS Hub browser session, after approval.
        #[arg(long)]
        web: bool,
    },
    /// Request an interactive, scope-specific verification on the website.
    Reauth {
        #[arg(long, value_enum)]
        scope: Scope,
        /// Project, organization or workspace UUID for that scope.
        #[arg(long)]
        id: Option<String>,
    },
}
#[derive(ValueEnum, Clone)]
pub enum Scope {
    AccountSecurity,
    ProjectAccess,
    OrganizationGovernance,
    WorkspaceGovernance,
    PlatformOperations,
}
impl Scope {
    fn body(self, id: Option<String>) -> Result<Value> {
        let mut body = json!({"purpose":self.to_possible_value().unwrap().get_name()});
        let key = match self {
            Self::ProjectAccess => "projectId",
            Self::OrganizationGovernance => "organizationId",
            Self::WorkspaceGovernance => "workspaceId",
            _ => {
                ensure!(id.is_none(), "this scope takes no --id");
                return Ok(body);
            }
        };
        let id = id.context("missing --id for this scope")?;
        uuid(&id)?;
        body[key] = json!(id);
        Ok(body)
    }
}
pub fn auth(cmd: Auth) -> Result<()> {
    let req = match cmd {
        Auth::Login {
            hub,
            no_open,
            foreground,
        } => return agent::login(&hub, no_open, foreground),
        Auth::Logout { web: false } => json!({"kind":"logout"}),
        Auth::Logout { web: true } => json!({"kind":"signout","write":true}),
        Auth::Status => json!({"kind":"status"}),
        Auth::Reauth { scope, id } => json!({"kind":"reauth","scope":scope.body(id)?}),
    };
    output(exchange(req)?, None)
}
#[derive(Args)]
pub struct Api {
    /// list [prefix], describe <endpoint>, or a Hub endpoint ID.
    #[arg(default_value = "list")]
    operation: String,
    name: Option<String>,
    /// A JSON object with params, query, headers, body. Use - for stdin.
    #[arg(long, short)]
    input: Option<PathBuf>,
    /// Raw request body for a binary endpoint.
    #[arg(long)]
    file: Option<PathBuf>,
    /// Save a result to a new private file. Required for binary results.
    #[arg(long, short)]
    output: Option<PathBuf>,
    /// Request a change. The signed-in user must also confirm on the website.
    #[arg(long)]
    write: bool,
}
const MAX: usize = 32 * 1024 * 1024;
fn input(path: Option<PathBuf>) -> Result<Value> {
    let Some(path) = path else {
        return Ok(json!({}));
    };
    let bytes = if path.as_os_str() == "-" {
        let mut data = Vec::new();
        io::stdin().take((MAX + 1) as u64).read_to_end(&mut data)?;
        ensure!(data.len() <= MAX, "input too large");
        data
    } else {
        read(&path, MAX)?
    };
    let data: Value = serde_json::from_slice(&bytes).context("expected a JSON request")?;
    ensure!(
        data.as_object().is_some_and(|v| v
            .keys()
            .all(|k| matches!(k.as_str(), "params" | "query" | "headers" | "body"))),
        "expected an object with params, query, headers or body"
    );
    Ok(data)
}
pub fn api(cmd: Api) -> Result<()> {
    if let Some(path) = &cmd.output {
        ensure!(!path.try_exists()?, "output file already exists")
    }
    let req = match cmd.operation.as_str() {
        "describe" | "list" => {
            ensure!(
                !cmd.write && cmd.file.is_none() && cmd.input.is_none(),
                "list and describe take no request input"
            );
            if cmd.operation == "describe" {
                ensure!(cmd.name.is_some(), "expected endpoint ID")
            }
            json!({"kind":cmd.operation,"operation":cmd.name.unwrap_or_default()})
        }
        op => {
            ensure!(cmd.name.is_none(), "use --input for parameters");
            let data = input(cmd.input)?;
            let mut req = json!({"kind":"call","operation":op,"input":data,"write":cmd.write,"download":cmd.output.is_some()});
            if let Some(path) = cmd.file {
                ensure!(
                    cmd.write && req["input"].get("body").is_none(),
                    "--file requires --write and replaces body"
                );
                req["binary"] = json!(STANDARD.encode(read(&path, MAX)?));
            }
            req
        }
    };
    output(exchange(req)?, cmd.output)
}
pub fn whoami() -> Result<()> {
    output(
        exchange(json!({"kind":"call","operation":"identity.self","input":{}}))?,
        None,
    )
}
pub fn exchange(req: Value) -> Result<Value> {
    if req["kind"] == "reauth" {
        eprintln!("Approve in ROS Hub, then follow the verification link in the approval tab.");
    } else if req["write"] == true {
        eprintln!("Review the request in the ROS Hub approval tab.");
    }
    let reply = agent::request(req)?;
    if reply.get("error").is_some() || !matches!(reply["status"].as_u64(), Some(200..=299)) {
        let op = if reply["operationId"].is_null() {
            String::new()
        } else {
            format!(" (operation ID {})", reply["operationId"])
        };
        bail!("Hub {}: {}{op}", reply["status"], reply["error"])
    }
    Ok(reply)
}
pub fn binary(reply: &Value) -> Result<Vec<u8>> {
    Ok(STANDARD.decode(
        reply["binary"]
            .as_str()
            .context("missing binary response")?,
    )?)
}
fn output(reply: Value, path: Option<PathBuf>) -> Result<()> {
    if !reply["operationId"].is_null() {
        eprintln!("Operation ID: {}", reply["operationId"])
    }
    if reply.get("binary").is_some() {
        return save(&path.context("use -o for binary data")?, &binary(&reply)?);
    }
    let mut value = reply["body"].clone();
    if value["connected"] == true && reply.get("hub").is_some() {
        value["hub"] = reply["hub"].clone();
        value["remainingSeconds"] = reply["remainingSeconds"].clone();
        value["idleTimeoutSeconds"] = reply["idleTimeoutSeconds"].clone();
    }
    let body = serde_json::to_string_pretty(&value)?;
    if let Some(path) = path {
        save(&path, body.as_bytes())?
    } else {
        println!("{body}")
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scopes_have_exact_targets() {
        let id = "b816e5b9-855b-4cce-96b7-6825273ceeeb";
        assert_eq!(
            Scope::ProjectAccess.body(Some(id.into())).unwrap(),
            json!({"purpose":"project-access","projectId":id})
        );
        assert!(Scope::AccountSecurity.body(Some(id.into())).is_err());
        assert!(Scope::WorkspaceGovernance.body(None).is_err());
        assert!(
            Scope::OrganizationGovernance
                .body(Some("not-a-uuid".into()))
                .is_err()
        );
    }
}
