use super::*;
fn next(path: &str, link: &str) -> Result<String> {
    if link.is_empty() {
        return Ok(format!("{path}?$top=100"));
    }
    let u = url::Url::parse(link)?;
    let expected = url::Url::parse(&format!("https://graph.microsoft.com/v1.0/{path}"))?;
    ensure!(
        u.origin() == expected.origin()
            && u.username().is_empty()
            && u.password().is_none()
            && u.path() == expected.path()
            && u.fragment().is_none(),
        BAD
    );
    Ok(format!("{path}?{}", u.query().context(BAD)?))
}
fn text(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\n', "<br>")
}
pub(super) fn command17(
    store: &Store,
    db: &Connection,
    a: &Value,
    c: &AtomicBool,
) -> Result<Value> {
    let req = |feature: &str, method: &str, path: &str, body: Value| {
        work_graph::request(store, a, c, feature, method, path, &body)
    };
    let get = |feature: &str, path: &str| req(feature, "GET", path, Value::Null);
    let op = s(a, "op");
    match op {
        "step25"=>{
            let title=s(a,"title").trim();
            ensure!(a["confirmed"]==true && !title.is_empty() && title.chars().count()<=200 && !title.chars().any(char::is_control),"Schrittnamen prüfen.");
            let base=format!("me/todo/lists/{}/tasks/{}/checklistItems",segment(s(a,"list"))?,segment(s(a,"remote"))?);
            if a["add"]==true{return req("todo134","POST",&base,json!({"displayName":title}))}
            let path=format!("{base}/{}",segment(s(a,"step"))?);
            let current=get("todo134",&path)?;
            ensure!(current["displayName"]==a["name"] && current["isChecked"]==a["checked"],"Schritt wurde geändert. Bitte neu laden.");
            req("todo134","PATCH",&path,json!({"displayName":title}))?;
            get("todo134",&path)
        }
        "step24"=>{
            anyhow::ensure!(a["confirmed"]==true && a["checked"].is_boolean(),"Änderung bestätigen.");
            let path=format!("me/todo/lists/{}/tasks/{}/checklistItems/{}",segment(s(a,"list"))?,segment(s(a,"remote"))?,segment(s(a,"step"))?);
            let current=get("todo134",&path)?;
            anyhow::ensure!(current["isChecked"].is_boolean() && current["isChecked"]!=a["checked"] && current["displayName"]==a["name"],"Schritt wurde geändert. Bitte neu laden.");
            req("todo134","PATCH",&path,json!({"isChecked":a["checked"]}))?;
            get("todo134",&path)
        }
        "steps22" | "todoLists" | "todoTasks" => {
            let path = if op == "todoLists" {
                "me/todo/lists".to_string()
            } else if op=="steps22"{
                format!("me/todo/lists/{}/tasks/{}/checklistItems",segment(s(a,"list"))?,segment(s(a,"remote"))?)
            } else {
                format!("me/todo/lists/{}/tasks", segment(s(a, "list"))?)
            };
            get("todo134", &next(&path, s(a, "next"))?)
        }
        "away17" => {
            if a["confirmed"] == true {
                let mut v = json!({"status":"disabled"});
                if a["enabled"] == true {
                    let start = chrono::DateTime::parse_from_rfc3339(s(a, "start"))?;
                    let end = chrono::DateTime::parse_from_rfc3339(s(a, "end"))?;
                    ensure!(
                        end > start
                            && !s(a, "internal").trim().is_empty()
                            && s(a, "internal").len() + s(a, "external").len() < 32000,
                        BAD
                    );
                    let dt = |d: chrono::DateTime<chrono::FixedOffset>| json!({"dateTime":d.to_utc().format("%Y-%m-%dT%H:%M:%S").to_string(),"timeZone":"UTC"});
                    v = json!({"status":"scheduled","scheduledStartDateTime":dt(start),"scheduledEndDateTime":dt(end),"internalReplyMessage":text(s(a,"internal")),"externalReplyMessage":text(s(a,"external")),"externalAudience":if s(a,"external").trim().is_empty(){"none"}else{"all"}});
                }
                req(
                    "away17",
                    "PATCH",
                    "me/mailboxSettings",
                    json!({"automaticRepliesSetting":v}),
                )?;
            }
            get("away17", "me/mailboxSettings/automaticRepliesSetting")
        }
        "rooms18" => {
            if a["addresses"].is_null() {
                return get(
                    "rooms18",
                    &next("places/microsoft.graph.room", s(a, "next"))?,
                );
            }
            let addresses = a["addresses"].as_array().context(BAD)?;
            ensure!(
                (1..=20).contains(&addresses.len())
                    && addresses
                        .iter()
                        .all(|v| crate::store::valid_email(v.as_str().unwrap_or(""))),
                BAD
            );
            let parse = |k| chrono::DateTime::parse_from_rfc3339(s(a, k)).map(|d| d.to_utc());
            let (start, end) = (parse("start")?, parse("end")?);
            ensure!(start < end && end - start <= chrono::Duration::days(1), BAD);
            let fmt = "%Y-%m-%dT%H:%M:%S";
            req(
                "rooms18",
                "POST",
                "me/calendar/getSchedule",
                json!({"schedules":addresses,"startTime":{"dateTime":start.format(fmt).to_string(),"timeZone":"UTC"},"endTime":{"dateTime":end.format(fmt).to_string(),"timeZone":"UTC"},"availabilityViewInterval":5}),
            )
        }
        "edit18" => {
            ensure!(a["confirmed"] == true, BAD);
            let base = "me/mailFolders/inbox/messageRules";
            let id = s(a, "remote");
            let path = if id.is_empty() {
                base.to_string()
            } else {
                format!("{base}/{}", segment(id)?)
            };
            if !id.is_empty() {
                let before = get("edit18", &path)?;
                ensure!(
                    before == a["before"] && before["id"] == id && before["isReadOnly"] != true && simple22(&before),
                    "Regel geändert oder schreibgeschützt. Bitte neu laden."
                );
            }
            if let Some(seq)=a["sequence"].as_i64(){
                let all=get("edit18",base)?;
                ensure!(!id.is_empty()&&all["value"]==a["snapshot"]&&all["@odata.nextLink"].is_null()&&seq>0&&all["value"].as_array().is_some_and(|l|l.iter().any(|x|x["sequence"]==seq && x["isReadOnly"]!=true)),"Reihenfolge geändert. Neu laden.");
                req("edit18","PATCH",&path,json!({"sequence":seq}))?;
                let result=get("edit18",&path)?;
                ensure!(result["sequence"]==seq,"Reihenfolge nicht bestätigt.");return Ok(result)
            }
            let mut body = json!({"isEnabled":a["enabled"].as_bool().context(BAD)?});
            if a["toggle"] != true {
                let (name, sender, subject, dest) = (
                    s(a, "name").trim(),
                    s(a, "sender").trim(),
                    s(a, "subject").trim(),
                    s(a, "dest"),
                );
                ensure!(
                    !name.is_empty()
                        && name.len() <= 256
                        && (!subject.is_empty() || !sender.is_empty())
                        && matches!(
                            dest,
                            "inbox" | "archive" | "deleteditems" | "junkemail" | "drafts"
                        ),
                    "Regel prüfen."
                );
                body["displayName"] = name.into();
                body["exceptions"]=exceptions22(a)?;
                body["conditions"] = json!({});
                if !sender.is_empty() {
                    ensure!(crate::store::valid_email(sender), BAD);
                    body["conditions"]["fromAddresses"] =
                        json!([{"emailAddress":{"address":sender}}])
                }
                if !subject.is_empty() {
                    body["conditions"]["subjectContains"] = json!([subject])
                }
                let folder = get("edit18", &format!("me/mailFolders/{dest}?$select=id"))?;
                body["actions"] = json!({"moveToFolder":folder["id"].as_str().context(BAD)?,"stopProcessingRules":true});
                if id.is_empty() {
                    body["sequence"] = json!(1)
                }
            } else {
                ensure!(!id.is_empty(), BAD)
            }
            let expected=body.clone();
            let result = req(
                "edit18",
                if id.is_empty() { "POST" } else { "PATCH" },
                &path,
                body,
            )?;
            let key = if id.is_empty() {
                segment(s(&result, "id"))?
            } else {
                segment(id)?
            };
            let actual = get("edit18", &format!("{base}/{key}"))?;
            if a["toggle"]!=true{
                ensure!(simple22(&actual)&&actual["displayName"]==expected["displayName"]&&actual["actions"]["moveToFolder"]==expected["actions"]["moveToFolder"]&&actual["actions"]["stopProcessingRules"]==true,"Regel am Server prüfen.");
                for group in ["conditions","exceptions"]{
                    ensure!(predicates22(&actual[group])==predicates22(&expected[group]),"Bedingungen und Ausnahmen am Server prüfen.")
                }
            }
            ensure!(
                actual["isEnabled"] == a["enabled"],
                "Zustand am Server prüfen."
            );
            Ok(actual)
        }
        "rules17" => {
            let remote = get(
                "rules17",
                &next("me/mailFolders/inbox/messageRules", s(a, "next"))?,
            )?;
            let local = rows(
                db,
                "SELECT name,conditions,enabled FROM rules WHERE owner IN (-1,?)",
                [n(a, "account")],
            )?;
            Ok(json!({"remote":remote,"local":local}))
        }
        "recovery17" => {
            let base = "me/mailFolders/recoverableitemsdeletions/messages";
            if a["confirmed"] == true {
                let key = segment(s(a, "remote"))?;
                let current = get("recovery17", &format!("{base}/{key}?$select=id,changeKey"))?;
                ensure!(
                    current["id"] == a["remote"]
                        && current["changeKey"].is_string()
                        && current["changeKey"] == a["version"],
                    "Nachricht geändert."
                );
                let dest = match s(a, "dest") {
                    "" => "inbox",
                    folder @ ("archive" | "inbox" | "drafts" | "sentitems") => folder,
                    _ => bail!(BAD),
                };
                let moved = req(
                    "recovery17",
                    "POST",
                    &format!("{base}/{key}/move"),
                    json!({"destinationId":dest}),
                )?;
                ensure!(
                    moved["id"].is_string(),
                    "Nachricht vor erneutem Versuch im Eingang prüfen."
                );
                if !s(a, "dest").is_empty() {
                    let path = format!(
                        "me/mailFolders/{dest}/messages/{}?$select=id",
                        segment(s(&moved, "id"))?
                    );
                    ensure!(
                        get("recovery17", &path)?["id"] == moved["id"],
                        "Ziel prüfen."
                    );
                }
                return Ok(json!(true));
            }
            let mut path = next(base, s(a, "next"))?;
            if s(a, "next").is_empty() {
                path.push_str("&$select=id,subject,receivedDateTime,changeKey")
            }
            get("recovery17", &path)
        }
        _ => bail!(BAD),
    }
}
#[test]
fn validate_pages() {
    let p = "me/todo/lists";
    assert_eq!(
        next(
            p,
            "https://graph.microsoft.com/v1.0/me/todo/lists?$skiptoken=a%2Bb"
        )
        .unwrap(),
        "me/todo/lists?$skiptoken=a%2Bb"
    );
    for x in [
        "https://example.org/v1.0/me/todo/lists?skip=1",
        "https://graph.microsoft.com/v1.0/me/messages?skip=1",
    ] {
        assert!(next(p, x).is_err())
    }
}

fn simple22(v:&Value)->bool{
    if v["hasError"]==true||v["isReadOnly"]==true||!v["actions"]["moveToFolder"].is_string(){return false}
    for group in ["conditions","exceptions","actions"]{
        if v[group].is_null(){continue}
        let Some(obj)=v[group].as_object() else{return false};
        for (k,val) in obj{
            if val.is_null()||val==false||val.as_array().is_some_and(Vec::is_empty){continue}
            if group=="actions"{
                if !matches!(k.as_str(),"moveToFolder"|"stopProcessingRules"){return false}
            }else{
                let Some(values)=val.as_array() else{return false};
                if values.len()>if group=="conditions"{1}else{50}{return false}
                if !values.iter().all(|x|match k.as_str(){
                    "fromAddresses"=>crate::store::valid_email(s(&x["emailAddress"],"address")),
                    "subjectContains"=>x.as_str().is_some_and(|s|!s.trim().is_empty()&&!s.contains(';')),
                    _=>false
                }){return false}
            }
        }
    }
    true
}
fn exceptions22(a:&Value)->Result<Value>{
    let mut from=vec![];let mut terms=vec![];
    for addr in s(a,"except").split(';').map(str::trim).filter(|x|!x.is_empty()){
        ensure!(crate::store::valid_email(addr)&&from.len()<50,BAD);
        from.push(json!({"emailAddress":{"address":addr}}))
    }
    for text in s(a,"exceptSubject").split(';').map(str::trim).filter(|x|!x.is_empty()){
        ensure!(text.len()<=256&&!text.chars().any(char::is_control)&&terms.len()<50,BAD);
        terms.push(text)
    }
    Ok(json!({"fromAddresses":from,"subjectContains":terms}))
}
fn predicates22(v:&Value)->(Vec<String>,Vec<String>){
    let mut from:Vec<_>=v["fromAddresses"].as_array().into_iter().flatten().map(|x|s(&x["emailAddress"],"address").to_lowercase()).collect();
    let mut terms:Vec<_>=v["subjectContains"].as_array().into_iter().flatten().map(|x|x.to_string()).collect();
    from.sort();terms.sort();(from,terms)
}
#[test]
fn verify_rule22()->Result<()>{
    let ex=exceptions22(&json!({"except":"a@example.org; b@example.org","exceptSubject":"Termin;Rechnung"}))?;
    assert_eq!(predicates22(&ex).0.len(),2);
    let mut v=json!({"actions":{"moveToFolder":"ABC"},"exceptions":ex});
    assert!(simple22(&v));v["actions"]["delete"]=true.into();assert!(!simple22(&v));
    assert!(exceptions22(&json!({"except":"bad"})).is_err());Ok(())
}
