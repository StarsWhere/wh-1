//! Published requests are upper bounds. Lower only operations that the native
//! profile can enforce without broadening their scope.
use crate::{bundle::Bundle, schema::Handoff};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use wasmparser::{Parser,Payload};

pub const WASI: &str = "wasi_snapshot_preview1";

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    schema: String,
    module: String,
    interfaces: Vec<Interface>,
}
#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Interface {
    interface: String,
    availability: String,
    operations: Vec<Operation>,
}
#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Operation {
    operation: String,
    resources: Vec<Value>,
}

impl Request {
    pub fn matches(&self, name: &str) -> bool {
        self.schema == "wros.module-permissions.v1" && self.module == name
    }
    fn calls(&self) -> Result<BTreeSet<String>> {
        let mut seen = BTreeSet::new();
        let mut fields = BTreeSet::new();
        for api in &self.interfaces {
            ensure!(seen.insert(&api.interface), "duplicate interface declaration for {}", self.module);
            if api.availability == "unavailable" && api.operations.is_empty() { continue }
            ensure!(api.interface == "wasi" && api.availability == "callable" && !api.operations.is_empty(),
                "unsupported or ambiguous permission for module {}", self.module);
            for op in &api.operations {
                ensure!(op.resources.is_empty(), "resource limits cannot be enforced by this profile");
                ensure!(fields.insert(op.operation.clone()), "duplicate WASI operation");
            }
        }
        Ok(fields)
    }
}

#[derive(Default,Debug)]
pub struct Decisions(BTreeMap<String,bool>);

fn grant(name: &str) -> Result<&'static str> {
    Ok(match name {
        "sched_yield" => "sched-yield",
        "args_get" | "args_sizes_get" => "args",
        "environ_get" | "environ_sizes_get" => "environ",
        "random_get" => "random",
        "proc_exit" => "proc-exit",
        _ => bail!("unsupported WASI operation"),
    })
}

impl Decisions {
    pub fn review(b: &Bundle, h: &Handoff, allowed: &[String]) -> Result<Self> {
        let requests=h.permission_requests.as_deref().unwrap_or_default();
        ensure!(requests.len()==b.images.len() && requests.len()==b.manifest.files.len(),
            "each signed module needs its own permission declaration");
        let mut rights=Self::default();
        for (index,((file, bytes),row)) in b.manifest.files.iter().zip(&b.images).zip(requests).enumerate() {
            ensure!(row.matches(&file.name), "permission order or module mismatch");
            let calls=row.calls()?;
            let mut actual=BTreeSet::new();
            for part in Parser::new(0).parse_all(bytes) {
                if let Payload::ImportSection(imports)=part? {
                    for f in imports.into_imports() {
                        let f=f?;
                        if f.module==WASI { actual.insert(f.name.to_owned()); }
                    }
                }
            }
            ensure!(actual==calls,"WASI imports and declaration differ for {}",file.name);
            ensure!(index==0 || calls.is_empty(), "host grants cannot be shared with a preload");
            println!("Module {}: declared WASI operations {:?}",file.name,calls);
            for op in calls {
                let key = grant(&op)?;
                let yes=allowed.contains(&op);
                rights.0.insert(format!("wasip1.startup.{op}"),yes);
                rights.0.entry(format!("wasip1.grant.{key}")).and_modify(|v| *v |= yes).or_insert(yes);
            }
        }
        Ok(rights)
    }
    pub fn xml(&self)->String {
        let mut out=String::from("<recommendations>");
        for (key,allow) in &self.0 {
            let decision=if *allow {"allow"} else {"deny"};
            if let Some(name)=key.strip_prefix("wasip1.startup.") {
                out+=&format!(r#"<wasip1-startup name="{name}" expose="{decision}"/>"#);
            }else if let Some(name)=key.strip_prefix("wasip1.grant.") {
                out+=&format!(r#"<wasip1-grant name="{name}" access="{decision}"/>"#);
            }
        }
        out+"</recommendations>"
    }
    pub fn len(&self)->usize { self.0.len() }
    pub fn proposed(&self)->Value {
        json!(self.0.iter().map(|(name,allowed)| json!({"vm":"guest","name":name,"allowed":allowed,"previousAllowed":null})).collect::<Vec<_>>())
    }
    pub fn effective(&self)->Value {
        json!(self.0.iter().filter(|(_,v)| **v).map(|(name,_)|name).collect::<Vec<_>>())
    }
}
