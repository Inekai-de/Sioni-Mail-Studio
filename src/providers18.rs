use super::*;
use std::io::Read;
fn connection() -> Result<ureq::Agent> {
    Ok(ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(native_tls::TlsConnector::new()?))
        .redirects(0)
        .timeout(std::time::Duration::from_secs(90))
        .build())
}
fn response(r: ureq::Response) -> Result<Value> {
    ensure!(
        (200..300).contains(&r.status()),
        "Anbieter hat die Anfrage abgelehnt."
    );
    Ok(serde_json::from_reader(
        r.into_reader().take(4 * 1024 * 1024),
    )?)
}
fn masked(a: &Value) -> Result<Value> {
    const CAP: &str = "https://www.fastmail.com/dev/maskedemail";
    let agent = connection()?;
    let token = zeroize::Zeroizing::new(format!("Bearer {}", s(a, "token").trim()));
    let session = response(
        agent
            .get("https://api.fastmail.com/jmap/session")
            .set("Authorization", &token)
            .call()
            .map_err(|_| anyhow::anyhow!("Fastmail-Anmeldung fehlgeschlagen."))?,
    )?;
    let endpoint = url::Url::parse(s(&session, "apiUrl"))?;
    ensure!(
        endpoint.scheme() == "https"
            && endpoint.host_str() == Some("api.fastmail.com")
            && endpoint.username().is_empty()
            && endpoint.password().is_none()
            && endpoint.port().is_none(),
        BAD
    );
    let owner = session["primaryAccounts"][CAP]
        .as_str()
        .context("Kein Zugriff auf maskierte Adressen.")?;
    let mut payload = json!({"accountId":owner});
    let action = s(a, "action");
    let method = match action {
        "list" => "MaskedEmail/get",
        "new" => {
            ensure!(
                a["confirmed"] == true && !s(a, "label").trim().is_empty(),
                BAD
            );
            payload["create"] = json!({"m":{"state":"enabled","description":s(a,"label")}});
            "MaskedEmail/set"
        }
        "rename21"=>{
            let id=s(a,"remote");let label=s(a,"label").trim();
            ensure!(a["confirmed"]==true&&!id.is_empty()&&s(a,"owner")==owner&&!label.is_empty()&&label.len()<=512,BAD);
            payload["update"]=json!({(id):{"description":label}});
            "MaskedEmail/set"
        }
        "off" | "on" => {
            let id = s(a, "remote");
            ensure!(
                a["confirmed"] == true && !id.is_empty() && s(a, "owner") == owner,
                BAD
            );
            payload["update"] = json!({(id):{"state":if action=="on"{"enabled"}else{"disabled"}}});
            "MaskedEmail/set"
        }
        _ => bail!(BAD),
    };
    let reply=response(agent.post(endpoint.as_str()).set("Authorization",&token).send_json(json!({"using":["urn:ietf:params:jmap:core",CAP],"methodCalls":[[method,payload,"x"]]})).map_err(|_|anyhow::anyhow!("Fastmail-Anfrage fehlgeschlagen."))?)?;
    let r = &reply["methodResponses"][0];
    ensure!(
        r[0] == method
            && r[1]["accountId"] == owner
            && r[1]["notCreated"].is_null()
            && r[1]["notUpdated"].is_null(),
        "Fastmail hat den Vorgang nicht bestätigt."
    );
    Ok(r[1].clone())
}
pub(super) fn run(st: &Store, db: &Connection, a: &Value, c: &AtomicBool) -> Result<Value> {
    let op = s(a, "op");
    if op == "rwz18" {
        let path = std::path::Path::new(s(a, "path"));
        ensure!(
            path.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("rwz"))
                && path.is_file()
                && path.metadata()?.len() <= 8388608,
            BAD
        );
        return inspect_rwz(&std::fs::read(path)?);
    }
    work_graph::ensure_online(st, db, c)?;
    if op == "mask18" {
        return masked(a);
    }
    ensure!(a["confirmed"] == true, BAD);
    if op=="linkStatus19"{
      let id=segment(s(a,"item"))?;
      let perm=segment(s(a,"permission"))?;
      let page=work_graph::request(st,a,c,"files","GET",&format!("me/drive/items/{id}/permissions"),&Value::Null)?;
      let list=page["value"].as_array().context(BAD)?;
      if let Some(v)=list.iter().find(|x|x["id"]==perm){return Ok(json!({"present":true,"expires":v["expirationDateTime"]}))}
      ensure!(page["@odata.nextLink"].is_null(),"Status unbekannt.");return Ok(json!({"present":false}))
    }
    if op == "revoke18" {
        let id = segment(s(a, "item"))?;
        let perm = segment(s(a, "permission"))?;
        return work_graph::request(
            st,
            a,
            c,
            "files",
            "DELETE",
            &format!("me/drive/items/{id}/permissions/{perm}"),
            &Value::Null,
        );
    }
    let path = std::path::Path::new(s(a, "path"));
    ensure!(path.is_file() && path.is_absolute(), BAD);
    let name = path.file_name().and_then(|x| x.to_str()).context(BAD)?;
    let bytes = crate::attachment_guard::read_file(path)?;
    ensure!(!bytes.is_empty() && bytes.len() <= 64 * 1024 * 1024, BAD);
    ensure!(
        crate::attachment_guard::inspect(name, &bytes) == crate::attachment_guard::Verdict::Clear,
        "Anhang konnte nicht sicher freigegeben werden."
    );
    let days = n(a, "days");
    ensure!((1..=30).contains(&days), BAD);
    let token = work_graph::authenticated(st, n(a, "account"), "files", "PUT", c)?;
    let dest = format!(
        "https://graph.microsoft.com/v1.0/me/drive/root:/{}-{}:/content",
        uuid::Uuid::new_v4(),
        segment(name)?
    );
    let item = response(
        connection()?
            .put(&dest)
            .set("Authorization", &format!("Bearer {}", token.as_str()))
            .set("Content-Type", "application/octet-stream")
            .send_bytes(&bytes)
            .map_err(|_| anyhow::anyhow!("Upload nicht bestätigt. OneDrive prüfen."))?,
    )?;
    let id = segment(s(&item, "id"))?;
    let expiry = (chrono::Utc::now() + chrono::Duration::days(days)).to_rfc3339();
    let permission = work_graph::request(
        st,
        a,
        c,
        "files",
        "POST",
        &format!("me/drive/items/{id}/createLink"),
        &json!({"type":"view","scope":"organization","expirationDateTime":expiry}),
    )
    .context("Datei in OneDrive. Link nicht bestätigt, Datei dort prüfen.")?;
    let link = &permission["link"];
    ensure!(
        link["scope"] == "organization"
            && link["type"] == "view"
            && s(link, "webUrl").starts_with("https://")
            && permission["id"].is_string(),
        "Freigabe direkt in OneDrive prüfen."
    );
    Ok(
        json!({"url":link["webUrl"],"expires":permission["expirationDateTime"],"item":item["id"],"permission":permission["id"]}),
    )
}
// A text fragment is never enough to infer an action or enable a rule.
fn inspect_rwz(data: &[u8]) -> Result<Value> {
    ensure!(
        data.len() >= 8 && !data.starts_with(b"MZ"),
        "Ungültige Regeldatei."
    );
    let mut addresses = std::collections::BTreeSet::new();
    for shift in 0..=2 {
        let plain = if shift == 2 {
            String::from_utf8_lossy(data).into_owned()
        } else {
            String::from_utf16_lossy(
                &data[shift..]
                    .chunks_exact(2)
                    .map(|p| u16::from_le_bytes([p[0], p[1]]))
                    .collect::<Vec<_>>(),
            )
        };
        for word in plain.split(|c: char| !c.is_ascii_alphanumeric() && !"-+_@.".contains(c)) {
            if word.contains('@') && word.len() <= 254 && crate::store::valid_email(word) {
                addresses.insert(word.to_string());
                if addresses.len() >= 100 {
                    break;
                }
            }
        }
    }
    Ok(json!({"addresses":addresses,"bytes":data.len()}))
}
#[test]
fn no_rwz_actions18() {
    let p = inspect_rwz(b"\x00\x01test@example.org\0delete\0").unwrap();
    assert_eq!(p["addresses"][0], "test@example.org");
    assert!(p["actions"].is_null());
    assert!(inspect_rwz(b"MZ00000000").is_err())
}
