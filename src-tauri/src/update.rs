use crate::{
    history::Store,
    source::{self, Rules},
};
use anyhow::{ensure, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use std::{io::Read, time::Duration};

const KEY: &str = include_str!("../trusted-key.txt");
const LIMIT: u64 = 256 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    rules: String,
    signature: String,
}

pub fn bundled() -> Result<Rules> {
    let rules: Rules = serde_json::from_str(include_str!("../rules.json"))?;
    rules.validate()?;
    Ok(rules)
}
fn verify(raw: &str, key: &str, min: u32) -> Result<Rules> {
    ensure!(raw.len() <= LIMIT as usize, "Configuration too large");
    let env: Envelope = serde_json::from_str(raw)?;
    let data = B64.decode(env.rules)?;
    let public = VerifyingKey::try_from(B64.decode(key.trim())?.as_slice())?;
    public.verify_strict(&data, &Signature::from_slice(&B64.decode(env.signature)?)?)?;
    let rules: Rules = serde_json::from_slice(&data)?;
    rules.validate()?;
    ensure!(
        rules.version > min,
        "Rules must be newer than version {min}"
    );
    Ok(rules)
}
pub fn current(store: &Store) -> Result<Rules> {
    load_verified(store, KEY)
}
fn load_verified(store: &Store, public: &str) -> Result<Rules> {
    let mut best = bundled()?;
    for key in ["previous_rules", "active_rules"] {
        if let Some(raw) = store.get(key)? {
            if let Ok(valid) = verify(&raw, public, best.version) {
                best = valid
            }
        }
    }
    Ok(best)
}
pub fn read(input: impl Read) -> Result<String> {
    let mut raw = String::new();
    input.take(LIMIT + 1).read_to_string(&mut raw)?;
    ensure!(raw.len() <= LIMIT as usize, "Configuration too large");
    Ok(raw)
}
pub fn download() -> Result<String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let response = client.get("https://raw.githubusercontent.com/rajveer-nit/gstat-case-tracker/main/publication/rules.json").send()?;
    ensure!(
        response.status().is_success(),
        "Rules service returned {}",
        response.status()
    );
    read(response)
}
// The scheduler is the only writer. Saving the fallback precedes the atomic SQLite switch.
pub fn activate(store: &mut Store, raw: &str, client: &reqwest::blocking::Client) -> Result<Rules> {
    let old = current(store)?;
    let candidate = verify(raw, KEY, old.version)?;
    for id in ["principal", "delhi", "cuttack"] {
        let bench = candidate
            .benches
            .iter()
            .find(|b| b.id == id)
            .ok_or_else(|| anyhow::anyhow!("Missing trial bench {id}"))?;
        std::thread::sleep(Duration::from_secs(1));
        source::fetch(client, &candidate, bench)
            .map_err(|e| anyhow::anyhow!("Trial failed for {id}: {}", e.message))?;
    }
    if let Some(prev) = store.get("active_rules")? {
        if verify(&prev, KEY, 0).is_ok() {
            store.set("previous_rules", &prev)?;
        }
    }
    store.set("active_rules", raw)?;
    Ok(candidate)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_matches_bundle() {
        let raw = include_str!("../../publication/rules.json");
        let rules = verify(raw, KEY, 0).unwrap();
        assert_eq!(
            serde_json::to_value(&rules).unwrap(),
            serde_json::to_value(bundled().unwrap()).unwrap()
        );
        assert!(verify(raw, KEY, rules.version).is_err());
        let mut env: serde_json::Value = serde_json::from_str(raw).unwrap();
        env["rules"] = B64.encode(b"{}").into();
        assert!(verify(&env.to_string(), KEY, 0).is_err());
    }
    #[test]
    fn corrupt_cache_recovers_previous_then_bundled_offline() {
        use ed25519_dalek::{Signer, SigningKey};
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let key = SigningKey::from_bytes(&[3; 32]);
        let public = B64.encode(key.verifying_key().to_bytes());
        let mut rules = bundled().unwrap();
        let base = rules.version;
        for name in ["previous_rules", "active_rules"] {
            rules.version += 1;
            let bytes = serde_json::to_vec(&rules).unwrap();
            let envelope = serde_json::json!({
                "rules": B64.encode(&bytes),
                "signature": B64.encode(key.sign(&bytes).to_bytes())
            });
            db.set(name, &envelope.to_string()).unwrap();
        }
        assert_eq!(load_verified(&db, &public).unwrap().version, base + 2);
        db.set("active_rules", "invalid").unwrap();
        assert_eq!(load_verified(&db, &public).unwrap().version, base + 1);
        db.set("previous_rules", "{}").unwrap();
        assert_eq!(load_verified(&db, &public).unwrap().version, base);
        assert!(read(&vec![b'x'; LIMIT as usize + 1][..]).is_err());
    }
    #[test]
    fn signed_schema_and_path_still_checked() {
        use ed25519_dalek::{Signer, SigningKey};
        let key = SigningKey::from_bytes(&[7; 32]);
        let sign = |v: &serde_json::Value| {
            let bytes = serde_json::to_vec(v).unwrap();
            let raw = serde_json::json!({"rules":B64.encode(&bytes),"signature":B64.encode(key.sign(&bytes).to_bytes())});
            verify(
                &raw.to_string(),
                &B64.encode(key.verifying_key().to_bytes()),
                1,
            )
        };
        let mut v = serde_json::to_value(bundled().unwrap()).unwrap();
        v["version"] = (bundled().unwrap().version + 1).into();
        v["selectors"]["tile"] = ".newtile".into();
        assert!(sign(&v).is_ok());
        v["schema"] = 7.into();
        assert!(sign(&v).is_err());
        v["schema"] = 1.into();
        v["benches"][1]["path"] = "https://example.org/".into();
        assert!(sign(&v).is_err());
    }
}
