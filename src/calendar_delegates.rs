//! Delegated access to the signed-in user's primary calendar only.
use crate::{store::{self,n,s,Store},work_graph};
use anyhow::{ensure,Context,Result};
use rusqlite::Connection;
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{collections::HashSet,sync::{Mutex,atomic::AtomicBool}};

const BASE:&str="me/calendar/calendarPermissions";
const PRIVATE:&str="delegateWithPrivateEventAccess";
const DELEGATE:&str="delegateWithoutPrivateEventAccess";
const INVALID:&str="Die Kalenderberechtigung ist ungültig oder wird nicht unterstützt.";
const STALE:&str="Die Kalenderrechte haben sich geändert. Bitte neu laden und erneut prüfen.";
const UNCERTAIN:&str="Die Änderung ließ sich nicht bestätigen. Bitte zuerst die Kalenderrechte neu laden.";
const EXISTS:&str="Diese Adresse hat bereits einen Eintrag. Bitte die vorhandene Rolle bearbeiten.";
const TARGET:&str="Bitte eine einzelne gültige Adresse einer anderen Person angeben.";
static WRITE:Mutex<()>=Mutex::new(());
const ROLES:[&str;7]=["none","freeBusyRead","limitedRead","read","write",DELEGATE,PRIVATE];

fn valid_address(address:&str)->bool {
    address.len()<=254 && address.parse::<lettre::Address>().is_ok()
        && !address.chars().any(|c|c.is_control() || c.is_whitespace() || "<>,;".contains(c))
}
fn clean(raw:&Value)->Result<Value>{
    let id=s(raw,"id");
    ensure!(!id.is_empty() && id.len()<=4096 && !id.chars().any(char::is_control),INVALID);
    let addr=&raw["emailAddress"];
    let email=s(addr,"address").trim();
    let inside=raw["isInsideOrganization"].as_bool();
    let manageable=valid_address(email) && raw["isRemovable"]==true
        && id.bytes().all(|c|c.is_ascii_alphanumeric() || b"+/_=-".contains(&c));
    let roles:Vec<_>=ROLES.into_iter().filter(|r|manageable && raw["allowedRoles"].as_array()
        .is_some_and(|allowed|allowed.iter().any(|a|a.as_str()==Some(*r))) &&
        (!matches!(*r,PRIVATE|DELEGATE) || inside==Some(true))).collect();
    Ok(json!({"id":id,"email":email,"name":s(addr,"name"),"role":s(raw,"role"),
        "inside":inside,"removable":manageable,"allowed":roles}))
}
type Fetch<'a>=dyn FnMut(&str,&str,&Value)->Result<Value>+'a;

fn list(owner:&str,fetch:&mut Fetch<'_>)->Result<Value>{
    let mut path=BASE.to_string();
    let (mut seen,mut ids,mut items)=(HashSet::new(),HashSet::new(),Vec::new());
    loop {
        ensure!(seen.insert(path.clone()),INVALID);
        let data=fetch("GET",&path,&Value::Null)?;
        for row in data["value"].as_array().context(INVALID)?{
            let item=clean(row)?;
            ensure!(ids.insert(s(&item,"id").to_owned()),INVALID);
            items.push(item);
        }
        let Some(next)=data.get("@odata.nextLink").filter(|v|!v.is_null()) else {break};
        let query=next.as_str().and_then(|v|v.strip_prefix("https://graph.microsoft.com/v1.0/me/calendar/calendarPermissions?")).context(INVALID)?;
        ensure!(!query.is_empty() && !query.contains(['#','\r','\n']),INVALID);
        path=format!("{BASE}?{query}");
    }
    items.sort_by(|a,b|s(a,"id").cmp(s(b,"id")));
    let mut result=json!({"owner":owner,"items":items});
    result["revision"]=format!("{:x}",Sha256::digest(result.to_string().as_bytes())).into();
    Ok(result)
}
fn run(a:&Value,owner:&str,fetch:&mut Fetch<'_>)->Result<Value>{
    let op=s(a,"op");
    if op=="list" {return list(owner,fetch)}
    ensure!(matches!(op,"add"|"change"|"remove") && a["confirmed"]==true
        && s(a,"owner")==owner && !s(a,"revision").is_empty(),INVALID);
    let email=s(a,"email").trim();
    ensure!(valid_address(email) && !email.eq_ignore_ascii_case(owner),TARGET);
    let role=s(a,"role");
    if op!="remove" {
        ensure!(ROLES.contains(&role) && a["private"]==(role==PRIVATE),INVALID);
    }
    // Serialize writes and recheck all permissions, including allowedRoles and removability.
    let _guard=WRITE.lock().map_err(|_|anyhow::anyhow!(UNCERTAIN))?;
    let snapshot=list(owner,fetch)?;
    ensure!(a["revision"]==snapshot["revision"],STALE);
    let items=snapshot["items"].as_array().context(INVALID)?;
    let id=s(a,"id");
    let (method,path,body)=if op=="add" {
        ensure!(id.is_empty() && role!="none",INVALID);
        ensure!(!items.iter().any(|p|s(p,"email").eq_ignore_ascii_case(email)),EXISTS);
        ("POST",BASE.to_string(),json!({"emailAddress":{"address":email},"role":role}))
    }else{
        let item=items.iter().find(|p|s(p,"id")==id).context(STALE)?;
        ensure!(item["removable"]==true && s(item,"email")==email,INVALID);
        let encoded:String=url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let path=format!("{BASE}/{encoded}");
        if op=="remove" {
            ("DELETE",path,Value::Null)
        }else{
            ensure!(s(item,"role")!=role && item["allowed"].as_array().context(INVALID)?.contains(&a["role"]),INVALID);
            ("PATCH",path,json!({"role":role}))
        }
    };
    fetch(method,&path,&body)?;
    let after=list(owner,fetch).map_err(|_|anyhow::anyhow!(UNCERTAIN))?;
    let updated=after["items"].as_array().context(UNCERTAIN)?;
    let same=|p:&Value|s(p,"email").eq_ignore_ascii_case(email);
    if op=="remove" {
        ensure!(!updated.iter().any(|p|s(p,"id")==id || same(p)),UNCERTAIN);
    }else{
        ensure!(updated.iter().any(|p|same(p) && s(p,"role")==role && (op=="add" || s(p,"id")==id)),UNCERTAIN);
    }
    Ok(after)
}

pub fn command(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    let account=store::account(db,n(a,"account"))?;
    let owner=s(&account,"email").trim().to_ascii_lowercase();
    ensure!(!owner.is_empty(),INVALID);
    run(a,&owner,&mut |method,path,body|{
        let current=store::account(db,n(a,"account"))?;
        ensure!(s(&current,"email").trim().eq_ignore_ascii_case(&owner),STALE);
        work_graph::request(store,a,c,"delegates",method,path,body)
    })
}

#[cfg(test)]
mod tests{
    use super::*;
    const OWNER:&str="owner@example.test";
    const TARGET_EMAIL:&str="team@example.test";
    fn row(role:&str)->Value{
        json!({"id":"AQ+/==","role":role,"allowedRoles":["read","write",PRIVATE,DELEGATE],
            "emailAddress":{"name":"Team","address":TARGET_EMAIL},"isRemovable":true,"isInsideOrganization":true})
    }
    fn request(items:&[Value],op:&str,role:&str)->Result<Value>{
        let v=list(OWNER,&mut|method,_,_|{assert_eq!(method,"GET");Ok(json!({"value":items}))})?;
        Ok(json!({"op":op,"owner":OWNER,"revision":v["revision"],"id":if op=="add"{""}else{"AQ+/=="},
            "email":TARGET_EMAIL,"role":role,"confirmed":true,"private":role==PRIVATE}))
    }
    #[test]
    fn delegate_lifecycle_matches_verified_server_state()->Result<()>{
        let mut items=Vec::new();
        for (op,role,method) in [("add",DELEGATE,"POST"),("change",PRIVATE,"PATCH"),("change","read","PATCH"),("remove","","DELETE")]{
            let input=request(&items,op,role)?;
            let mut writes=0;
            let response=run(&input,OWNER,&mut |m,path,body|{
                if m=="GET"{assert_eq!(path,BASE);return Ok(json!({"value":items}));}
                writes+=1;
                assert_eq!(m,method);
                if m=="POST"{
                    assert_eq!(path,BASE);
                    assert_eq!(*body,json!({"emailAddress":{"address":TARGET_EMAIL},"role":role}));
                    items.push(row(role));
                }else{
                    assert_eq!(path,format!("{BASE}/AQ%2B%2F%3D%3D"));
                    if m=="DELETE"{assert!(body.is_null());items.clear();}
                    else{assert_eq!(*body,json!({"role":role}));items[0]["role"]=json!(role);}
                }
                Ok(Value::Null)
            })?;
            assert_eq!(writes,1);
            if op!="remove"{assert_eq!(response["items"][0]["role"],role);}
            else{assert_eq!(response["items"],json!([]));}
        }
        Ok(())
    }
    #[test]
    fn no_private_escalation_or_stale_writes()->Result<()>{
        let item=row("read");
        let input=request(&[item.clone()],"change",PRIVATE)?;
        let mut cases=Vec::new();
        for (key,value) in [("confirmed",json!(false)),("private",json!(false)),("owner",json!("different@test.invalid")),
            ("email",json!(OWNER)),("role",json!("custom")),("id",json!("../another")),("revision",json!("old"))]{
            let mut args=input.clone();args[key]=value;
            cases.push((args,item.clone()));
        }
        for (key,v,op) in [("isInsideOrganization",json!(false),"change"),("allowedRoles",json!(["write"]),"change"),("isRemovable",json!(false),"remove")]{
            let mut copy=item.clone();copy[key]=v;
            cases.push((request(&[copy.clone()],op,PRIVATE)?,copy));
        }
        cases.push((request(&[item.clone()],"add",PRIVATE)?,item.clone()));
        cases.push((input,row("write")));
        for (args,value) in cases{
            assert!(run(&args,OWNER,&mut |m,_,_|{assert_eq!(m,"GET");Ok(json!({"value":[value]}))}).is_err());
        }
        Ok(())
    }
    #[test]
    fn missing_permissions_unconfirmed_write_and_guarded_pages()->Result<()>{
        let mut count=0;
        let result=list(OWNER,&mut|_,path,_|{
            count+=1;
            if count==1{return Ok(json!({"value":[{"id":"default","emailAddress":{"name":"My Organization"},"role":"freeBusyRead","isRemovable":false}],
                "@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendar/calendarPermissions?$skip=1"}))}
            assert_eq!(path,"me/calendar/calendarPermissions?$skip=1");Ok(json!({"value":[row("read")]}))
        })?;
        assert_eq!(result["items"].as_array().unwrap().len(),2);
        assert!(result["items"].as_array().unwrap().iter().any(|e|e["removable"]==false && e["allowed"]==json!([])));
        assert!(list(OWNER,&mut|_,_,_|Ok(json!({"value":[],"@odata.nextLink":"https://invalid.test/x"}))).is_err());
        let add=request(&[],"add",DELEGATE)?;
        let denied=run(&add,OWNER,&mut |m,_,_|{assert_eq!(m,"GET");anyhow::bail!("403")}).unwrap_err();
        assert_eq!(denied.to_string(),"403");
        let uncertain=run(&add,OWNER,&mut|_,_,_|Ok(json!({"value":[]}))).unwrap_err();
        assert_eq!(uncertain.to_string(),UNCERTAIN);
        Ok(())
    }
}
