//! File cards are local UI. Only explicit inspection and invitation actions reach Graph.
use crate::store::{s, valid_email, Store};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{atomic::AtomicBool, LazyLock, Mutex};
use std::time::{Duration, Instant};
use url::Url;

fn cloud_host(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    let host = url.domain()?;
    let allowed = matches!(host, "1drv.ms" | "onedrive.live.com" | "onedrive.com" | "sharepoint.com")
        || host.ends_with(".sharepoint.com")
        || host.ends_with(".onedrive.com")
        || host.ends_with(".1drv.ms");
    (allowed && url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && !raw.contains('\\')
        && !raw.chars().any(|c| c.is_control() || c.is_whitespace())
        && !crate::protection::sensitive_text(raw))
    .then(|| host.to_string())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_!".contains(&b))
}

const BAD_FILE: &str = "Microsoft hat keine eindeutige Datei zurückgegeben.";

fn target(item: &Value) -> Result<Value> {
    // Do not share an entire folder on the strength of a guessed filename.
    ensure!(item["file"].is_object() && !item["folder"].is_object(), "Nur einzelne Dateien können freigegeben werden.");
    let drive = s(&item["parentReference"], "driveId");
    let id = s(item, "id");
    let name = s(item, "name");
    let host = cloud_host(s(item, "webUrl")).context(BAD_FILE)?;
    ensure!(
        valid_id(drive) && valid_id(id) && !name.trim().is_empty()
        && !name.chars().any(char::is_control) && !crate::protection::sensitive_text(name), BAD_FILE
    );
    Ok(json!({"drive":drive,"item":id,"name":name,"host":host}))
}

// Do not pass Graph capability URLs, share IDs or tokens through to the editor.
fn permissions(data: &Value) -> Result<Vec<Value>> {
    let mut list = Vec::new();
    for grant in data["value"].as_array().context("Die Freigaben konnten nicht gelesen werden.")? {
        let roles = grant["roles"].as_array().into_iter().flatten();
        let role = ["owner", "write", "read"].into_iter()
            .find(|key| roles.clone().any(|r| r.as_str() == Some(*key))).unwrap_or("other");
        let mut add = |name:&str, email:&str, scope:&str| {
            list.push(json!({"role":role, "name":name, "email":email, "scope":scope,
                "expires":s(grant, "expirationDateTime")}));
        };
        let scope = s(&grant["link"], "scope");
        if !scope.is_empty() && scope != "users" {
            add("", "", scope);
            continue;
        }
        let mut found = false;
        // Fall back to the original identities only for older OneDrive responses.
        for key in ["grantedToV2", "grantedToIdentitiesV2", "grantedTo", "grantedToIdentities"] {
            let entries = &grant[key];
            for entry in entries.as_array().map(Vec::as_slice).unwrap_or(std::slice::from_ref(entries)) {
                let mut name = "";
                let mut email = "";
                for kind in ["user", "siteUser", "group", "siteGroup", "application"] {
                    if name.is_empty() { name = s(&entry[kind], "displayName"); }
                    if email.is_empty() { email = s(&entry[kind], "email"); }
                }
                if !name.is_empty() || !email.is_empty() {
                    add(name, email, scope);
                    found = true;
                }
            }
            if found { break }
        }
        if !found { add("",s(&grant["invitation"], "email"), scope); }
    }
    Ok(list)
}

// Short-lived and one-shot. Store no addresses, filenames or sharing URLs in the cache.
struct Inspection {
    fingerprint: [u8; 32],
    expires: Instant,
}
static CHECKS: LazyLock<Mutex<HashMap<String, Inspection>>> = LazyLock::new(Default::default);
const RECHECK: &str = "Bitte die Dateifreigaben erneut prüfen.";

fn fingerprint(profile: &Path, a: &Value, file: &Value) -> [u8; 32] {
    let identity = json!([profile.to_string_lossy(), a["account"], a["url"], file]);
    Sha256::digest(identity.to_string().as_bytes()).into()
}

fn run(profile: &Path, a: &Value, mut request: impl FnMut(&str,&str,&Value)->Result<Value>) -> Result<Value> {
    let url = s(a, "url");
    ensure!(cloud_host(url).is_some(), "Bitte einen sicheren OneDrive- oder SharePoint-Link auswählen.");
    let role = s(a, "role");
    let email = s(a, "email");
    let expires = match s(a,"op") {
        "inspect" => None,
        "invite" => {
            ensure!(a["confirmed"] == true && matches!(role, "read"|"write")
                && a["target"].is_object(), "Bitte die Freigabe ausdrücklich bestätigen.");
            ensure!(valid_email(email) && !email.chars().any(char::is_whitespace)
                && !crate::protection::sensitive_text(email), "Bitte eine gültige E-Mail-Adresse eingeben.");
            // Consume before any network call. A repeated IPC command cannot retry an invite.
            let check = CHECKS.lock().map_err(|_| anyhow::anyhow!(RECHECK))?
                .remove(s(a,"check")).context(RECHECK)?;
            ensure!(check.expires > Instant::now()
                && check.fingerprint == fingerprint(profile,a,&a["target"]), RECHECK);
            Some(check.expires)
        }
        _ => bail!("Unbekannte Aktion."),
    };

    let encoded = URL_SAFE_NO_PAD.encode(url.as_bytes());
    let resolved = request("GET", &format!("shares/u!{encoded}/driveItem?$select=id,name,webUrl,parentReference,file,folder"), &Value::Null)?;
    let file = target(&resolved)?;
    let path = format!("drives/{}/items/{}",s(&file,"drive"),s(&file,"item"));
    let Some(deadline) = expires else {
        let data = request("GET",&format!("{path}/permissions"), &Value::Null)?;
        let grants = permissions(&data)?;
        let token = uuid::Uuid::new_v4().to_string();
        let now = Instant::now();
        let mut checks = CHECKS.lock().map_err(|_| anyhow::anyhow!(RECHECK))?;
        checks.retain(|_,check| check.expires > now);
        checks.insert(token.clone(), Inspection {
            fingerprint: fingerprint(profile,a,&file),
            expires: now + Duration::from_secs(5*60),
        });
        return Ok(json!({"target":file,"check":token,"grants":grants,"more":!s(&data,"@odata.nextLink").is_empty()}));
    };
    ensure!(deadline > Instant::now(), RECHECK);
    // A link may have changed since inspection. Never trust a client-supplied drive path.
    ensure!(file == a["target"], "Das Linkziel hat sich geändert. Bitte die Freigaben erneut prüfen.");
    let response = request("POST", &format!("{path}/invite"), &json!({
        "recipients":[{"email":email}], "roles":[role], "requireSignIn":true,
        "sendInvitation":true, "retainInheritedPermissions":true
    }))?;
    // A 207 Multi-Status can contain an individual failure even for a single recipient.
    let verified = response["value"].as_array().is_some_and(|values| {
        if values.len() != 1 { return false; }
        let grant = &values[0];
        let recipient = s(&grant["invitation"], "email");
        grant["error"].is_null()
            && grant["roles"] == json!([role])
            && (recipient.is_empty() || recipient.eq_ignore_ascii_case(email))
    });
    ensure!(verified && response["error"].is_null(),
        "Microsoft hat die Einladung nicht bestätigt. Bitte vor einem neuen Versuch die Freigaben prüfen.");
    Ok(json!({"invited":true}))
}

pub fn command(store:&Store, _db:&Connection, a:&Value, c:&AtomicBool) -> Result<Value> {
    run(&store.root,a,|method,path,body| crate::work_graph::request(store,a,c,"files",method,path,body))
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "https://sioni.sharepoint.com/:x:/s/Budget.xlsx?e=AA_1";
    fn item() -> Value {
        json!({"file":{},"id":"01ABC","name":"Budget.xlsx","parentReference":{"driveId":"b!-ab_1"},"webUrl":URL})
    }
    fn invitation() -> Value {
        let request = json!({"url":URL,"op":"inspect","account":1});
        let answer = run(Path::new("qa"),&request,|_,path,_| {
            Ok(if path.ends_with("/permissions") {json!({"value":[]})} else {item()})
        }).unwrap();
        json!({"url":URL,"op":"invite","account":1,"check":answer["check"],"target":answer["target"],
            "email":"qa@example.test","confirmed":true,"role":"read"})
    }
    #[test]
    fn inspect_does_not_change_permissions_or_return_secrets() -> Result<()> {
        let mut calls = Vec::new();
        let answer=run(Path::new("qa"),&json!({"op":"inspect","url":URL}),|verb,path,body| {
            assert_eq!(verb,"GET"); assert_eq!(body,&Value::Null); calls.push(path.to_owned());
            if calls.len()==1 {return Ok(item());}
            Ok(json!({"value":[
                {"roles":["read"],"link":{"scope":"anonymous","webUrl":"secret"}},
                {"roles":["write"],"grantedToV2":{"user":{"displayName":"Alex"},"siteUser":{"email":"alex@example.test"}}},
                {"roles":["read"],"grantedToIdentities":[{"user":{"displayName":"Flo"}},{"group":{"displayName":"QA"}}]},
                {"roles":["owner"],"invitation":{"email":"qa@example.test"}}
            ],"@odata.nextLink":"secret"}))
        })?;
        let encoded=calls[0].strip_prefix("shares/u!").unwrap().split('/').next().unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(encoded)?, URL.as_bytes());
        assert_eq!(calls[1],"drives/b!-ab_1/items/01ABC/permissions");
        assert_eq!(answer["grants"].as_array().unwrap().len(),5);
        assert_eq!(answer["grants"][1]["email"],"alex@example.test");
        assert_eq!(answer["more"],true);
        assert!(!answer.to_string().contains("secret"));
        Ok(())
    }
    #[test]
    fn rejects_bad_targets_or_unconfirmed_sharing() {
        for url in ["https://sharepoint.com.example.test/t", "http://1drv.ms/ok", "https://user@1drv.ms/u", "https://1drv.ms:444/x","https://sharepoint.com@evil.example/"] {
            assert!(cloud_host(url).is_none());
        }
        for (k,v) in [("role", json!("owner")),("email",json!("a@b,evil@bad.test")),("confirmed",json!(false)),("op",json!("delete")),("account",json!(2)),("check",json!("missing"))]{
            let mut a=invitation(); a[k]=v;
            assert!(run(Path::new("qa"),&a, |_,_,_| panic!("No network")).is_err());
        }
        for (key,value) in [("id",json!("../other")),("name",json!("Other")),("folder",json!({})),("file",Value::Null)] {
            let mut wrong=item(); wrong[key]=value;
            assert!(run(Path::new("qa"),&invitation(),|verb,_,_|{assert_eq!(verb,"GET"); Ok(wrong.clone())}).is_err());
        }
    }
    #[test]
    fn invite_one_recipient_and_check_partial_failure() {
        for role in ["read","write"] {
            for (success, reply) in [
                (true, json!({"value":[{"roles":[role]}]})),
                (false, json!({"value":[{"error":{"code":"denied"}}]})),
                (false, json!({"value":[{"roles":[role]},{"error":{"code":"denied"}}]})),
                (false, json!({"value":[{"roles":[role],"invitation":{"email":"other@example.test"}}]})),
                (false, json!({"value":[]})),
            ] {
                let mut a=invitation(); a["role"]=json!(role);
                let mut posts=0;
                let result = run(Path::new("qa"),&a,|verb,path,body|{
                    if verb=="GET" {return Ok(item());}
                    posts+=1;
                    assert_eq!(verb,"POST");
                    assert_eq!(path,"drives/b!-ab_1/items/01ABC/invite");
                    assert_eq!(*body,json!({"recipients":[{"email":"qa@example.test"}],"roles":[role],"requireSignIn":true,"sendInvitation":true,"retainInheritedPermissions":true}));
                    Ok(reply.clone())
                });
                assert_eq!(result.is_ok(),success);
                assert_eq!(posts,1);
                assert!(run(Path::new("qa"),&a,|_,_,_|panic!("replay")).is_err());
            }
        }
    }
}
