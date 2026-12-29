use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const ROOT: &[u8] = include_bytes!("../../assets/updates/root.json");
#[cfg(windows)]
pub(super) fn verify_embedded_root() -> Result<()> {
    let root: Value = serde_json::from_slice(ROOT)?;
    threshold(&root, &root, "root")
}
pub const META_LIMIT: usize = 4 * 1024 * 1024;
pub fn sha256(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

fn quote(value: &str) -> String { format!("\"{}\"", value.replace('\\',"\\\\").replace('"',"\\\"")) }
// The Update Center signs TUF canonical JSON (including unescaped control characters).
fn canonical(v: &Value) -> Result<String> {
    Ok(match v {
        Value::String(s) => quote(s),
        Value::Object(o) => {
            let mut keys: Vec<_> = o.keys().collect(); keys.sort_unstable();
            let pairs: Result<Vec<_>> = keys.into_iter().map(|k| Ok(format!("{}:{}",quote(k),canonical(&o[k])?))).collect();
            format!("{{{}}}",pairs?.join(","))
        }
        Value::Array(a) => format!("[{}]",a.iter().map(canonical).collect::<Result<Vec<_>>>()?.join(",")),
        Value::Number(n) if !n.is_i64() && !n.is_u64() => bail!("Ungültige Zahl in Update-Metadaten."),
        _ => v.to_string(),
    })
}
fn hex(s: &str, size: usize) -> Result<Vec<u8>> {
    ensure!(s.len()==size*2 && s.bytes().all(|c|c.is_ascii_hexdigit()),"Ungültiger Signaturschlüssel.");
    Ok(data_encoding::HEXLOWER.decode(s.to_ascii_lowercase().as_bytes())?)
}
fn valid(key: &[u8], sig: &[u8], payload: &[u8]) -> Result<bool> {
    let key: &[u8; 32] = key.try_into().context("Ungültiger Signaturschlüssel.")?;
    let Ok(public) = ed25519_dalek::VerifyingKey::from_bytes(key) else { return Ok(false) };
    let Ok(signature) = ed25519_dalek::Signature::from_slice(sig) else { return Ok(false) };
    Ok(public.verify_strict(payload, &signature).is_ok())
}

fn threshold(doc:&Value, root:&Value, role:&str)->Result<()> {
    ensure!(doc["signed"]["_type"]==role && doc["signed"]["spec_version"].as_str().is_some_and(|v|v.starts_with("1.")), "Unbekannte Update-Metadaten.");
    let policy=&root["signed"]["roles"][role];
    let min=policy["threshold"].as_u64().context("Signaturvorgabe fehlt.")?;
    let ids=policy["keyids"].as_array().context("Signaturschlüssel fehlen.")?;
    ensure!(min>0 && min<=ids.len() as u64,"Ungültige Signaturvorgabe.");
    let bytes=canonical(&doc["signed"])?;
    let mut verified=BTreeSet::new();
    for signature in doc["signatures"].as_array().context("Updatesignatur fehlt.")? {
        let Some(id)=signature["keyid"].as_str() else {continue};
        if !ids.iter().any(|k| k==id) || verified.contains(id) {continue}
        let key=&root["signed"]["keys"][id];
        if key["keytype"]!="ed25519" || key["scheme"]!="ed25519" {continue}
        let (Ok(k),Ok(s))=(hex(key["keyval"]["public"].as_str().unwrap_or(""),32),hex(signature["sig"].as_str().unwrap_or(""),64)) else {continue};
        if valid(&k,&s,bytes.as_bytes())? { verified.insert(id); }
        if verified.len() as u64>=min {return Ok(())}
    }
    bail!("Die Updatesignatur ist ungültig.")
}
fn version(doc:&Value)->Result<u64>{doc["signed"]["version"].as_u64().filter(|v|*v>0).context("Ungültige Metadatenversion.")}
fn fresh(doc:&Value,now:DateTime<Utc>)->Result<()> {
    let expiry=DateTime::parse_from_rfc3339(doc["signed"]["expires"].as_str().context("Ablaufdatum fehlt.")?)?;
    ensure!(expiry>now,"Die Update-Metadaten sind abgelaufen."); Ok(())
}
fn rotate(root:&Value,next:&Value)->Result<()>{
    ensure!(version(root)?.checked_add(1)==Some(version(next)?),"Ungültige Folge der Update-Schlüssel.");
    threshold(next,root,"root")?;threshold(next,next,"root")?;
    ensure!(next["signed"]["consistent_snapshot"]==false,"Unbekanntes Update-Repository."); Ok(())
}
pub fn bound(info:&Value,bytes:&[u8])->Result<()> {
    ensure!(info["length"].as_u64()==Some(bytes.len() as u64) && info["hashes"]["sha256"]==sha256(bytes),"Die Prüfsumme der Update-Daten stimmt nicht."); Ok(())
}
pub struct Verified { pub catalog:Value, pub targets:Value, pub history:Value }
pub fn refresh(previous:&Value,fetch:impl FnMut(&str)->Result<Option<Vec<u8>>>)->Result<Verified>{
    verify_chain(serde_json::from_slice(ROOT)?,previous,Utc::now(),fetch)
}
fn verify_chain(mut root:Value,previous:&Value,now:DateTime<Utc>,mut fetch:impl FnMut(&str)->Result<Option<Vec<u8>>>)->Result<Verified>{
    threshold(&root,&root,"root")?;
    let mut chain=previous["roots"].as_array().cloned().unwrap_or_default();
    for next in &chain {rotate(&root,next)?;root=next.clone();}
    let mut rotations=0;
    loop {
        let next=version(&root)?.checked_add(1).context("Ungültige Stammversion.")?;
        let Some(raw)=fetch(&format!("metadata/{next}.root.json"))? else {break};
        ensure!(rotations<32,"Zu viele neue Update-Schlüssel.");
        let doc=serde_json::from_slice(&raw)?;rotate(&root,&doc)?;
        root=doc.clone();chain.push(doc);rotations+=1;
    }
    fresh(&root,now)?;
    let mut history=json!({"roots":chain});
    let mut link=Value::Null;
    let mut targets=Value::Null;
    for (role,next_name) in [("timestamp","snapshot.json"),("snapshot","targets.json"),("targets","")] {
        let bytes=fetch(&format!("metadata/{role}.json"))?.context("Der Updatekatalog ist nicht verfügbar.")?;
        if !link.is_null(){bound(&link,&bytes)?;}
        let doc:Value=serde_json::from_slice(&bytes)?;
        threshold(&doc,&root,role)?;fresh(&doc,now)?;
        let ver=version(&doc)?;
        if !link.is_null(){ensure!(link["version"].as_u64()==Some(ver),"Die Metadatenversion stimmt nicht.");}
        let hash=sha256(canonical(&doc["signed"])?.as_bytes());
        if let Some(old)=previous[role]["version"].as_u64(){
            ensure!(ver>old || (ver==old && previous[role]["hash"]==hash),"Veraltete oder widersprüchliche Update-Metadaten.");
        }
        history[role]=json!({"version":ver,"hash":hash});
        if role=="targets"{targets=doc["signed"]["targets"].clone();}
        else {link=doc["signed"]["meta"][next_name].clone();ensure!(link.is_object(),"Verweis im Updatekatalog fehlt.");}
    }
    let bytes=fetch("targets/catalog.json")?.context("Der Updatekatalog fehlt.")?;
    bound(&targets["catalog.json"],&bytes)?;
    let catalog:Value=serde_json::from_slice(&bytes)?;
    ensure!(catalog["schema"]==1 && catalog["releases"].is_array(),"Unbekanntes Katalogformat.");
    Ok(Verified{catalog,targets,history})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rfc8032_empty_message_and_corrupt_signatures() {
        let key = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", 32).unwrap();
        let sig = hex(concat!("e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155",
                              "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"),64).unwrap();
        assert!(valid(&key, &sig, b"").unwrap());
        assert!(!valid(&key, &sig, b"modified").unwrap());
        assert!(!valid(&key, &sig[..63], b"").unwrap());
        let mut altered = sig; altered[0] ^= 1;
        assert!(!valid(&key, &altered, b"").unwrap());
    }
    #[test] fn production_root_is_authentic_on_this_platform() {
        let mut root:Value=serde_json::from_slice(ROOT).unwrap();
        threshold(&root,&root,"root").unwrap();
        root["signed"]["version"]=json!(999);
        assert!(threshold(&root,&root,"root").is_err());
    }
}
#[cfg(test)]
mod repository_tests{
    use super::*;
    fn fixture()->Value{serde_json::from_str(include_str!("../../tests/fixtures/update_repository.json")).unwrap()}
    fn load(f:&Value,h:&Value,year:i32)->Result<Verified>{
        let now=DateTime::parse_from_rfc3339(&format!("{year}-05-01T12:00:00Z"))?.with_timezone(&Utc);
        verify_chain(f["root"].clone(),h,now,|name|Ok(f["repository"][name].as_str().map(|s|s.as_bytes().to_vec())))
    }
    #[test] fn center_format_rotation_catalog_and_rollback(){
        let f=fixture();let v=load(&f,&Value::Null,2027).unwrap();
        assert_eq!(v.history["roots"].as_array().unwrap().len(),1);
        assert_eq!(super::super::candidate(&v,"installer",true,[10,0,22621,0]).unwrap().unwrap().version,"8.2");
        load(&f,&v.history,2027).unwrap();assert!(load(&f,&v.history,2036).is_err());
        for role in ["timestamp","snapshot","targets"]{
            let mut future=v.history.clone();future[role]["version"]=json!(5);
            assert!(load(&f,&future,2027).is_err());
        }
        for path in ["metadata/2.root.json","metadata/timestamp.json","metadata/snapshot.json","metadata/targets.json","targets/catalog.json"]{
            let mut broken=f.clone();let mut doc:Value=serde_json::from_str(broken["repository"][path].as_str().unwrap()).unwrap();
            if path.contains("root"){doc["signatures"].as_array_mut().unwrap().remove(0);}
            else if path.contains("catalog"){doc["releases"][0]["notes"]=json!("unverified");}
            else{doc["signed"]["version"]=json!(7);}
            broken["repository"][path]=Value::String(doc.to_string());assert!(load(&broken,&Value::Null,2027).is_err(),"{path}");
        }
    }
}
