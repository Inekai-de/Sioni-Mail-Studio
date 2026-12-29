// Each contact is explicitly chosen. Never mirror a whole directory or send
// the local list to Graph while comparing. Only selected additions are looked up.
use super::*;
use rusqlite::params;
use std::collections::{BTreeMap, BTreeSet};

const TAKEN: &str = "Diese Adresse ist bereits im Adressbuch vorhanden.";
const MISSING: &str = "Der Firmenkontakt ist nicht eindeutig. Bitte die Adresse im Verzeichnis prüfen.";
const STALE: &str = "Die Vorschau ist nicht mehr aktuell. Bitte erneut abgleichen.";

fn identity(mail:&str, get:&mut impl FnMut(&str)->Result<Value>) -> Result<Value> {
    let v=get("me?$select=id,mail,userPrincipalName")?;
    let upn=s(&v,"userPrincipalName");
    ensure!(valid_mail(upn) && valid_mail(mail) &&
        (upn.eq_ignore_ascii_case(mail) || s(&v,"mail").eq_ignore_ascii_case(mail)),IDENTITY);
    Ok(json!({"actor":id(s(&v,"id"))?,"upn":upn}))
}
fn user(pid:&str,get:&mut impl FnMut(&str)->Result<Value>)->Result<Value>{
    let pid=id(pid)?;
    let source=get(&format!("users/{pid}?$select={USER}"))?;
    let mut v=entry(&source,"person")?;
    for (field,raw) in [("work_phone",source["businessPhones"][0].as_str().unwrap_or("")),("department",s(&source,"department")),("job_title",s(&source,"jobTitle")),("office22",s(&source,"officeLocation"))]{
        let text=raw.trim();
        if !text.is_empty()&&text.len()<=512&&!text.chars().any(char::is_control){v[field]=text.into()}
    }
    ensure!(v["id"]==pid && !s(&v,"email").is_empty(),MISSING);
    Ok(v)
}
fn unique_contact(db:&Connection,email:&str,current:i64)->Result<()> {
    ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM contacts WHERE id!=?1 AND
        (trim(email)=?2 COLLATE NOCASE OR json_extract(CASE WHEN json_valid(contact_details) THEN contact_details ELSE '{}' END,'$.work_email')=?2 COLLATE NOCASE
        OR json_extract(CASE WHEN json_valid(contact_details) THEN contact_details ELSE '{}' END,'$.home_email')=?2 COLLATE NOCASE
        OR EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(contact_details) THEN contact_details ELSE '{}' END,'$.other_emails') WHERE value=?2 COLLATE NOCASE)))",
        params![current,email],|r|r.get::<_,bool>(0))?,TAKEN);
    Ok(())
}
fn local(db:&Connection,account:i64,actor:&str)->Result<Vec<Value>>{
    let mut result=store::rows(db,"SELECT p.person,p.contact,c.name,c.contact_details,coalesce(json_extract(
        CASE WHEN json_valid(c.contact_details) THEN c.contact_details ELSE '{}' END,'$.work_email'),'') AS email
        FROM org_people p JOIN contacts c ON p.contact=c.id
        WHERE p.account=? AND p.actor=? ORDER BY p.contact",params![account,actor])?;
    for v in &mut result{
        let details=serde_json::from_str::<Value>(s(v,"contact_details")).unwrap_or_default();
        v.as_object_mut().unwrap().remove("contact_details");
        for key in ["work_phone","department","job_title","office22"]{v[key]=s(&details,key).into()}
    }
    Ok(result)
}
fn contacts(db:&Connection,root:&Path,mail:&str,a:&Value,
            mut get:impl FnMut(&str)->Result<Value>,check:impl Fn()->Result<()>)->Result<Value>{
    let account=n(a,"account");
    let apply=s(a,"op")=="syncApply";
    let saved=if apply {approval(root,a,None)?} else {Value::Null};
    let who=identity(mail,&mut get)?;
    let actor=s(&who,"actor");
    if s(a,"op")=="savePerson" {
        let v=user(s(a,"person"),&mut get)?;
        ensure!(s(a,"address").eq_ignore_ascii_case(s(&v,"email")) && a["name"]==v["name"],STALE);
        let tx=db.unchecked_transaction()?;
        ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM org_people WHERE account=? AND actor=? AND person=?)",
            params![account,actor,s(&v,"id")],|r|r.get::<_,bool>(0))?,TAKEN);
        unique_contact(&tx,s(&v,"email"),0)?;
        let key=crate::organizer::save(&tx,"contacts",&json!({"name":v["name"],"work_email":v["email"]}))?;
        tx.execute("INSERT INTO org_people(account,actor,person,contact) VALUES(?,?,?,?)",
            params![account,actor,s(&v,"id"),key])?;
        ensure!(s(&store::account(&tx,account)?,"email")==mail,STALE);
        check()?;
        tx.commit()?;
        return Ok(json!({"contact":key}))
    }
    let before=local(db,account,actor)?;
    let mut changes=vec![];
    for old in &before {
        let fresh=user(s(old,"person"),&mut get)?;
        if ["name","email","work_phone","department","job_title","office22"].iter().any(|&k|!s(&fresh,k).is_empty()&&old[k]!=fresh[k]) {
            changes.push(json!({"old":old,"new":fresh}));
        }
    }
    let mut preview=json!({"op":"sync","identity":who,"changes":changes,"count":before.len()});
    if !apply{
        if !changes.is_empty(){preview["ticket"]=approval(root,a,Some(preview.clone()))?;}
        return Ok(preview)
    }
    ensure!(saved==preview && !changes.is_empty(),STALE);
    let tx=db.unchecked_transaction()?;
    ensure!(local(&tx,account,actor)?==before && s(&store::account(&tx,account)?,"email")==mail,STALE);
    let mut updated=0;
    for change in &changes {
        if let Some(pick)=a["selected21"].as_array(){if !pick.contains(&change["old"]["contact"]){continue}}
        updated+=1;
        let key=n(&change["old"],"contact");
        let v=&change["new"];
        ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM dav_links WHERE kind='contacts' AND item=?)",
            [key],|r|r.get::<_,bool>(0))?,STALE);
        let mut patch=json!({"id":key});
        let pick=&a["fields22"][key.to_string()];
        for field in ["name","email","work_phone","department","job_title","office22"]{
            let chosen=match pick.as_array(){Some(keys)=>keys.iter().any(|k|k==field),None=>a.get("fields22").is_none()&&matches!(field,"email"|"name")};
            if !chosen||s(v,field).is_empty()||v[field]==change["old"][field]{continue}
            if field=="email"{unique_contact(&tx,s(v,"email"),key)?;patch["work_email"]=v[field].clone()}else{patch[field]=v[field].clone()}
        }
        ensure!(patch.as_object().unwrap().len()>1,STALE);
        crate::organizer::save(&tx,"contacts",&patch)?;
    }
    check()?;
    tx.commit()?;
    Ok(json!({"updated":updated}))
}

fn members(gid:&str,get:&mut impl FnMut(&str)->Result<Value>)->Result<(BTreeMap<String,Value>,usize)>{
    let mut q=json!({"op":"members","group":gid});
    let mut visited=BTreeSet::new();
    let mut rows=BTreeMap::<String,Value>::new();
    let mut hidden=0;
    loop {
        let path=query_path(&q)?;
        ensure!(visited.insert(path.clone()),CHANGED);
        let data=page(&q,get(&path)?)?;
        for member in data["rows"].as_array().context(CHANGED)? {
            let key=s(member,"email").to_lowercase();
            if key.is_empty(){hidden+=1; continue}
            if let Some(old)=rows.insert(key,member.clone()){ensure!(old==*member,CHANGED);}
        }
        if s(&data,"next").is_empty(){break;}
        q["next"]=data["next"].clone();
    }
    Ok((rows,hidden))
}
fn compare(group:&Value,list:&Value,get:&mut impl FnMut(&str)->Result<Value>)->Result<Value>{
    let(got,hidden)=members(s(group,"id"),get)?;
    let wanted=list["members"].as_array().context(STALE)?.iter()
        .map(|v|v.as_str().unwrap_or("").trim().to_lowercase()).collect::<BTreeSet<_>>();
    let mut diff=vec![];
    for email in &wanted{
        if !got.contains_key(email){
            diff.push(json!({"email":email,"action":"add","allowed":valid_mail(email)}))
        }
    }
    let same=wanted.len()-diff.len();
    for (email,p) in got{
        if !wanted.contains(&email){
            diff.push(json!({"email":email,"action":"remove","person":p["id"],"allowed":p["kind"]=="person"}))
        }
    }
    Ok(json!({"list":list["id"],"name":list["name"],"diff":diff,"same":same,"hidden":hidden}))
}
fn lookup(email:&str,get:&mut impl FnMut(&str)->Result<Value>)->Result<Value>{
    ensure!(valid_mail(email),MISSING);
    let expr=format!("mail eq '{}'",email.replace('\'',"''"));
    let enc=url::form_urlencoded::byte_serialize(expr.as_bytes()).collect::<String>().replace('+',"%20");
    let result=get(&format!("users?$select={USER}&$filter={enc}&$top=2"))?;
    let [one]=result["value"].as_array().context(MISSING)?.as_slice() else {bail!(MISSING)};
    ensure!(s(&result,"@odata.nextLink").is_empty(),MISSING);
    let p=entry(one,"person")?;
    ensure!(s(&p,"email").eq_ignore_ascii_case(email),MISSING);
    Ok(p)
}
fn groups(root:&Path,mail:&str,a:&Value,
          load:impl Fn(i64)->Result<Value>,mut get:impl FnMut(&str)->Result<Value>,
          mut ex:impl FnMut(&Value)->Result<Value>)->Result<Value>{
    let apply=s(a,"op")=="batchApply";
    let review=if apply {approval(root,a,None)?}else{Value::Null};
    let form=if apply {&review["source"]}else{a};
    let gid=id(s(form,"group"))?;
    let group=entry(&get(&format!("groups/{gid}?$select={GROUP}"))?,"group")?;
    ensure!(group["id"]==gid && group["distribution"]==true && !s(form,"email").is_empty()
        && s(&group,"email").eq_ignore_ascii_case(s(form,"email")),CHANGED);
    let list=load(n(form,"list"))?;
    let diff=compare(&group,&list,&mut get)?;
    if s(a,"op")=="compare" {return Ok(diff)}
    ensure!(group["cloud"]==true,DENIED);
    let mut req=identity(mail,&mut get)?;
    let selected=form["selected"].as_array().context(CHANGED)?;
    ensure!(!selected.is_empty(),CHANGED);
    let mut seen=BTreeSet::new();
    let mut persons=BTreeSet::new();
    let mut items=vec![];
    for want in selected{
        let email=s(want,"email").to_lowercase();
        let action=s(want,"action");
        ensure!(seen.insert(email.clone()),CHANGED);
        let row=diff["diff"].as_array().context(CHANGED)?.iter().find(|r|r["email"]==email).context(CHANGED)?;
        ensure!(row["allowed"]==true && row["action"]==action,CHANGED);
        let p=match action{
            "add"=>lookup(&email,&mut get)?,
            "remove"=>user(s(row,"person"),&mut get)?,
            _=>bail!(DENIED)
        };
        ensure!(s(&p,"email").eq_ignore_ascii_case(&email) && persons.insert(s(&p,"id").to_owned()),CHANGED);
        items.push(json!({"person":p,"action":action}));
    }
    req["action"]="batch".into();
    req["tenant"]=id(s(form,"tenant"))?.into();
    req["group"]=group;
    req["items"]=json!(items);
    req["source"]=json!({"list":list["id"],"name":list["name"],"group":gid,
        "email":form["email"],"tenant":req["tenant"],"selected":items.iter()
           .map(|q|json!({"email":s(&q["person"],"email").to_lowercase(),"action":q["action"]})).collect::<Vec<_>>()});
    if !apply{
        req["ticket"]=approval(root,a,Some(req.clone()))?;
        return Ok(req)
    }
    ensure!(req==review,CHANGED);
    let result=ex(&req)?;
    ensure!(result["tenant"]==req["tenant"] && result["actor"]==req["actor"] && result["group"]==gid,UNVERIFIED);
    let done=result["done"].as_array().context(UNVERIFIED)?;
    ensure!(done.len()<=items.len(),UNVERIFIED);
    for (row,item) in done.iter().zip(&items){
        ensure!(row["person"]==item["person"]["id"] && row["present"]==(item["action"]=="add") &&
            row["authorized"]==true,UNVERIFIED);
    }
    Ok(json!({"verified":done.len(),"total":items.len(),"items":items}))
}
pub(super) fn handle(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    let check=||{
        ensure!(!store.access.status().locked && !c.load(Ordering::Relaxed),"Abgebrochen.");
        crate::inbox_focus::require_online(db)
    };
    check()?;
    let account=store::account(db,n(a,"account"))?;
    let mail=s(&account,"email");
    let get=|path:&str|crate::work_graph::request(store,a,c,"directory","GET",path,&Value::Null);
    match s(a,"op"){
        "savePerson"|"syncReview"|"syncApply"=>contacts(db,&store.root,mail,a,get,check),
        _=>groups(&store.root,mail,a,|key|crate::productivity::lists(db)?.into_iter()
            .find(|l|n(l,"id")==key).context(STALE),get,|data|{
                check()?;
                ensure!(s(&store::account(db,n(a,"account"))?,"email")==mail,IDENTITY);
                exchange(data,c,store)
            })
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    const ME:&str="me@example.test";
    const MEID:&str="10000000-1000-1000-1000-100000000021";
    const G:&str="20000000-2000-2000-2000-200000000022";
    const A:&str="30000000-3000-3000-3000-300000000023";
    const B:&str="40000000-4000-4000-4000-400000000024";
    const TENANT:&str="50000000-5000-5000-5000-500000000025";
    const ROOT:&str="/test-directory-org-129";
    fn graph(path:&str)->Result<Value>{
        Ok(if path=="me?$select=id,mail,userPrincipalName"{
            json!({"id":MEID,"mail":ME,"userPrincipalName":ME})
        } else if path==format!("users/{A}?$select={USER}"){
            json!({"id":A,"displayName":"Anna","mail":"anna@example.test"})
        } else if path==format!("users/{B}?$select={USER}"){
            json!({"id":B,"displayName":"Ben","mail":"ben@example.test"})
        } else if path.starts_with("users?$select="){
            assert!(path.contains("%27anna%40example.test%27"));
            json!({"value":[{"id":A,"displayName":"Anna","mail":"anna@example.test"}]})
        } else if path==format!("groups/{G}?$select={GROUP}"){
            json!({"id":G,"mail":"team@example.test","displayName":"Team",
                "mailEnabled":true,"securityEnabled":false,"onPremisesSyncEnabled":false,"groupTypes":[]})
        } else if path.starts_with(&format!("groups/{G}/members?")){
            if path.contains("$skiptoken=next"){
                json!({"value":[{"id":MEID,"mail":ME}]})
            }else{
                json!({"value":[{"id":B,"mail":"ben@example.test","@odata.type":"#microsoft.graph.user"},
                    {"id":TENANT}],"@odata.nextLink":format!("https://graph.microsoft.com/v1.0/groups/{G}/members?$skiptoken=next")})
            }
        }else{panic!("Unexpected path {path}")})
    }
    fn changed(path:&str)->Result<Value>{
        let mut v=graph(path)?;
        if v["id"]==A {v["mail"]="new@example.test".into();v["displayName"]="Anna Müller".into();}
        Ok(v)
    }
    #[test]
    fn offline_reopen_review_preserve_notes_and_reject_stale()->Result<()>{
        let d=tempfile::tempdir()?;
        let root=d.path();
        let db=Store::open(root)?.db()?;
        db.execute("INSERT INTO accounts(id,email) VALUES(51,?)",[ME])?;
        // Untyped imported contacts with empty details must not break duplicate detection.
        db.execute("INSERT INTO contacts(name,email) VALUES('Old','old@example.test')",[])?;
        let add=json!({"op":"savePerson","account":51,"person":A,"address":"anna@example.test","name":"Anna"});
        assert!(contacts(&db,root,ME,&add,graph,||bail!("cancelled")).is_err());
        assert!(local(&db,51,MEID)?.is_empty());
        let key=n(&contacts(&db,root,ME,&add,graph,||Ok(()))?,"contact");
        assert!(contacts(&db,root,ME,&add,graph,||Ok(())).is_err());
        assert!(local(&db,52,MEID)?.is_empty());
        assert!(local(&db,51,B)?.is_empty());
        let ask=json!({"op":"syncReview","account":51});
        assert!(contacts(&db,root,ME,&ask,graph,||Ok(()))?["ticket"].is_null());
        drop(db);
        let db=Store::open(root)?.db()?;
        let cards=crate::organizer::contact_cards(&db)?;
        assert!(cards.iter().any(|r|r["work_email"]=="anna@example.test"));
        db.execute("UPDATE contacts SET notes='private' WHERE id=?",[key])?;
        let review=||->Result<Value>{
            let v=contacts(&db,root,ME,&ask,changed,||Ok(()))?;
            assert_eq!(v["changes"][0]["new"]["email"],"new@example.test");
            Ok(json!({"op":"syncApply","account":51,"ticket":v["ticket"],"confirmed":true}))
        };
        let request=review()?;
        assert!(contacts(&db,root,ME,&request,graph,||Ok(())).is_err());
        assert!(contacts(&db,root,ME,&request,changed,||Ok(())).is_err());
        let stale=review()?;
        db.execute("UPDATE contacts SET name='My name' WHERE id=?",[key])?;
        assert!(contacts(&db,root,ME,&stale,changed,||Ok(())).is_err());
        let mut request=review()?;
        request["confirmed"]=false.into();
        assert!(contacts(&db,root,ME,&request,changed,||Ok(())).is_err());
        request["confirmed"]=true.into();
        assert_eq!(contacts(&db,root,ME,&request,changed,||Ok(()))?["updated"],1);
        let card=store::one(&db,"SELECT name,email,notes,raw_vcard FROM contacts WHERE id=?",[key])?;
        assert_eq!(card["name"],"Anna Müller");
        assert_eq!(card["notes"],"private");
        assert_eq!(card["email"],"new@example.test");
        assert!(!s(&card,"raw_vcard").contains("anna@example.test"));
        let extras=|path:&str|->Result<Value>{
            let mut v=changed(path)?;
            if v["id"]==A{v["businessPhones"]=json!(["+49 123"]);v["jobTitle"]="Analyst".into();v["officeLocation"]="EG".into()}
            Ok(v)
        };
        crate::organizer::save(&db,"contacts",&json!({"id":key,"department":"lokal","home_email":"private@example.test"}))?;
        let p=contacts(&db,root,ME,&ask,extras,||Ok(()))?;
        let mut a=json!({"op":"syncApply","account":51,"ticket":p["ticket"],"confirmed":true,"selected21":[key],"fields22":{}});
        a["fields22"][key.to_string()]=json!(["work_phone","office22","department"]);
        contacts(&db,root,ME,&a,extras,||Ok(()))?;
        let card=crate::organizer::contact_cards(&db)?.into_iter().find(|x|x["id"]==key).unwrap();
        assert_eq!(card["office22"],"EG");assert_eq!(card["department"],"lokal");
        assert_eq!(card["home_email"],"private@example.test");assert_eq!(card["work_phone"],"+49 123");
        assert_eq!(card["job_title"],"");
        db.execute("DELETE FROM contacts WHERE id=?",[key])?;
        assert!(local(&db,51,MEID)?.is_empty());
        Ok(())
    }
    fn lists(key:i64)->Result<Value>{
        assert_eq!(key,7);
        Ok(json!({"id":7,"name":"Staff","members":["ANNA@example.test",ME]}))
    }
    fn start()->Value{
        json!({"op":"batchReview","account":51,"group":G,"email":"team@example.test","list":7,"tenant":TENANT,
            "selected":[{"email":"anna@example.test","action":"add"},{"email":"ben@example.test","action":"remove"}]})
    }
    fn stop(_: &Value)->Result<Value>{panic!("No write allowed")}
    fn apply()->Result<Value>{
        let review=groups(Path::new(ROOT),ME,&start(),lists,graph,stop)?;
        assert_eq!(review["items"][0]["person"]["id"],A);
        assert_eq!(review["items"][1]["person"]["id"],B);
        Ok(json!({"op":"batchApply","ticket":review["ticket"],"account":51,"confirmed":true}))
    }
    #[test]
    fn compare_all_pages_without_disclosing_contacts_or_guessing_hidden_addresses()->Result<()>{
        let root=Path::new(ROOT);
        let mut q=start();q["op"]="compare".into();
        let d=groups(root,ME,&q,lists,|path|{
            assert!(!path.starts_with("users"));graph(path)
        },stop)?;
        assert_eq!(d["hidden"],1);assert_eq!(d["same"],1);
        assert_eq!(d["diff"].as_array().unwrap().len(),2);
        let mut dup=start();
        dup["selected"][1]=dup["selected"][0].clone();
        assert!(groups(root,ME,&dup,lists,graph,stop).is_err());
        assert!(groups(root,ME,&apply()?,|_|Ok(json!({"id":7,"name":"Staff","members":[ME]})),graph,stop).is_err());
        assert!(groups(root,ME,&apply()?,lists,|path|{
            let mut r=graph(path)?;
            if r["id"]==G {r["securityEnabled"]=true.into();}
            Ok(r)
        },stop).is_err());
        Ok(())
    }
    #[test]
    fn batch_approval_bound_to_account_and_members_stops_on_partial_result()->Result<()>{
        let root=Path::new(ROOT);
        let mut q=apply()?;
        q["account"]=52.into();
        assert!(groups(root,ME,&q,lists,graph,stop).is_err());
        for len in 0..=2{
            let mut q=apply()?;
            q["confirmed"]=false.into();
            assert!(groups(root,ME,&q,lists,graph,stop).is_err());
            q["confirmed"]=true.into();
            let result=groups(root,ME,&q,lists,graph,|request|{
                assert_eq!(request["action"],"batch");
                assert_eq!(request["actor"],MEID);
                let mut done=vec![json!({"person":A,"present":true,"authorized":true}),json!({"person":B,"present":false,"authorized":true})];
                done.truncate(len);
                Ok(json!({"actor":MEID,"tenant":TENANT,"group":G,"done":done}))
            })?;
            assert_eq!(result["verified"],len);
            assert_eq!(result["total"],2);
            assert!(groups(root,ME,&q,lists,graph,stop).is_err());
        }
        assert!(groups(root,ME,&apply()?,lists,graph,|_|Ok(json!({"actor":MEID,"tenant":TENANT,"group":G,
            "done":[{"person":B,"present":false,"authorized":true}]}))).is_err());
        Ok(())
    }
}
