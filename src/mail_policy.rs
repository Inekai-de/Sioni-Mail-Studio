//! Local mail classification and release checks. No transport tags, no
//! external directory lookups. The SMTP envelope is the authority for Bcc.
use crate::{compose,store::{self,n,s}};
use anyhow::{ensure,bail,Context,Result};
use lettre::address::Envelope;
use rusqlite::{Connection,OptionalExtension,params};
use serde_json::{Value,json};
use sha2::{Digest,Sha256};
use std::collections::{BTreeMap,BTreeSet};

const PICK:&str="Bitte unter „Versandoptionen“ eine Vertraulichkeitsstufe wählen.";
const INVALID:&str="Die Vertraulichkeitsstufe wurde geändert oder entfernt. Bitte neu auswählen.";
const BAD:&str="Die Versandrichtlinie ist ungültig. Bitte die Einstellungen prüfen.";
const CHANGED:&str="Empfänger, Liste oder Versandregeln haben sich geändert. Bitte den Versand zurücknehmen und den Entwurf prüfen.";
const REVIEW:&str="Bitte die Empfänger im Entwurf prüfen und den Versand bestätigen.";
const DOMAINS:&str="Bitte vollständige Domains ohne Platzhalter angeben.";
const BLOCKED:&str="Eine Empfängerdomain ist für dieses Absenderkonto gesperrt.";
const FILES:&str="Diese vertraulichen Anhänge dürfen mit der aktuellen Versandrichtlinie nicht versendet werden.";
const LEVELS:[(&str,&str,&str);4]=[
    ("public","Öffentlich","#43885a"),("internal","Intern","#387cc0"),
    ("confidential","Vertraulich","#cf8321"),("strict","Streng vertraulich","#ce4751")];
type Addresses=BTreeSet<String>;

fn digest(data:&Value)->String {format!("{:x}",Sha256::digest(data.to_string().as_bytes()))}
fn domain(raw:&str)->Result<String>{
    let d=raw.trim().trim_start_matches('@').trim_end_matches('.').to_lowercase();
    ensure!(!d.contains(['*','@','/','\\',':','%','#','?']), DOMAINS);
    let url::Host::Domain(d)=url::Host::parse(&d).map_err(|_|anyhow::anyhow!(DOMAINS))? else{bail!(DOMAINS)};
    ensure!(d.contains('.') && d.len()<=253 && d.split('.').all(|part|
        (1..=63).contains(&part.len()) && !part.starts_with('-') && !part.ends_with('-') &&
        part.bytes().all(|c|c.is_ascii_alphanumeric() || c==b'-')),DOMAINS);
    Ok(d)
}
fn email_domain(addr:&str)->String{
    let raw=addr.rsplit_once('@').map(|(_,d)|d).unwrap_or_default();
    domain(raw).unwrap_or_else(|_|raw.to_lowercase())
}
fn clean(c:&Value)->Result<Value>{
    ensure!(c.is_object(),BAD);
    let mut result=json!({});
    for k in ["required","warn_external","check_lists"]{
        ensure!(c[k].is_null()||c[k].is_boolean(),BAD);
        result[k]=json!(c[k]==true);
    }
    let file=if c["files"].is_null(){"off"}else{s(c,"files")};
    ensure!(matches!(file,"off"|"external"|"all"),BAD);
    result["files"]=json!(file);
    for k in ["internal","blocked"]{
        let mut set=BTreeSet::new();
        if !c[k].is_null(){
            for value in c[k].as_array().context(DOMAINS)? {set.insert(domain(value.as_str().context(DOMAINS)?)?);}
        }
        result[k]=json!(set);
    }
    let mut items=Vec::new();
    let mut names:BTreeSet<_>=LEVELS.iter().map(|(_,name,_)|name.to_lowercase()).collect();
    let mut ids=BTreeSet::new();
    if !c["custom"].is_null(){
        for raw in c["custom"].as_array().context(BAD)?{
            let name=s(raw,"name").trim();
            let id=uuid::Uuid::parse_str(s(raw,"id")).context(BAD)?.to_string();
            let color=s(raw,"color");let rank=raw["rank"].as_u64().context(BAD)?;
            ensure!(!name.is_empty() && name.chars().count()<=80 && !name.chars().any(char::is_control) &&
                    !crate::protection::sensitive_text(name) && rank<4 &&
                    color.len()==7 && color.starts_with('#') && color[1..].bytes().all(|b|b.is_ascii_hexdigit()) &&
                    ids.insert(id.clone()) && names.insert(name.to_lowercase()),BAD);
            items.push(json!({"name":name,"id":id,"color":color,"rank":rank}));
        }
    }
    result["custom"]=Value::Array(items);
    Ok(result)
}
fn config(db:&Connection,account:i64)->Result<Value>{
    let saved:Option<String>=db.query_row("SELECT config FROM mail_policies WHERE account=?",[account],|r|r.get(0)).optional()?;
    match saved {Some(cfg)=>clean(&serde_json::from_str(&cfg).context(BAD)?),None=>clean(&json!({}))}
}
fn levels(c:&Value)->Vec<Value>{
    let mut levels:Vec<_>=LEVELS.iter().enumerate().map(|(i,(id,name,color))|
        json!({"id":id,"name":name,"color":color,"rank":i})).collect();
    levels.extend(c["custom"].as_array().into_iter().flatten().cloned());
    levels
}
fn addresses(value:&Value)->Result<Addresses>{
    let mut result=Addresses::new();
    for field in ["to","cc","bcc"]{
        let problem=match field {
            "to"=>"Bitte prüfe die Adressen im Feld „An“.",
            "cc"=>"Bitte prüfe die Adressen im Feld „Cc“.",
            _=>"Bitte prüfe die Adressen im Feld „Bcc“.",
        };
        for mb in compose::recipients(s(value,field)).map_err(|_|anyhow::anyhow!(problem))? {
            result.insert(mb.email.to_string().to_lowercase());
        }
    }
    Ok(result)
}
fn folded(items:&Value)->Result<Addresses>{
    items.as_array().context(CHANGED)?.iter().map(|x|Ok(x.as_str().context(CHANGED)?.to_lowercase())).collect()
}
fn contains(items:&Value,key:&str)->bool{
    items.as_array().is_some_and(|rows|rows.iter().any(|d|d==key))
}
fn compare_lists(db:&Connection,tracked:&Value,targets:&Addresses)->Result<(Vec<String>,Value)>{
    if tracked.is_null() || tracked.as_array().is_some_and(Vec::is_empty){return Ok((vec![],Value::Null));}
    let lists:BTreeMap<_,_>=crate::productivity::lists(db)?.into_iter().map(|v|(n(&v,"id"),v)).collect();
    let mut changes=Vec::new();
    let mut current=Vec::new();
    for row in tracked.as_array().context(CHANGED)? {
        let id=n(row,"id");
        ensure!(id>0,CHANGED);
        let selected=folded(&row["selected"])?;
        if targets.is_disjoint(&selected){continue;}
        let Some(now)=lists.get(&id) else{
            current.push(json!([id,null]));
            changes.push(s(row,"name").to_owned());
            continue;
        };
        let members=folded(&now["members"])?;
        if members!=folded(&row["baseline"])? || s(now,"name")!=s(row,"name") || s(now,"kind")!=s(row,"kind"){
            changes.push(s(row,"name").to_owned());
        }
        current.push(json!([id,now["name"],now["kind"],members]));
    }
    Ok((changes,Value::Array(current)))
}
fn inspect(db:&Connection,account:&Value,form:&Value,targets:&Addresses,attached:bool)->Result<Value>{
    let aid=n(account,"id");
    let cfg=config(db,aid)?;
    let choice=&form["classification"];
    let rank=if choice.is_null(){
        ensure!(cfg["required"]!=true,PICK);
        0
    }else{
        ensure!(levels(&cfg).contains(choice),INVALID);
        n(choice,"rank")
    };
    let own=email_domain(s(account,"email"));
    let mut external=Vec::new();
    for addr in targets{
        let d=email_domain(addr);
        ensure!(!contains(&cfg["blocked"],&d),BLOCKED);
        if d!=own && !contains(&cfg["internal"],&d){external.push(addr.clone());}
    }
    if rank>=2 && attached{
        ensure!(!matches!(s(&cfg,"files"),"all") &&
            (s(&cfg,"files")!="external" || external.is_empty()),FILES);
    }
    if cfg["warn_external"]!=true || rank==0 {external.clear();}
    let (changed,now)=if cfg["check_lists"]==true{
        compare_lists(db,&form["policy_lists"],targets)?
    } else {(vec![],Value::Null)};
    let warning=!changed.is_empty() || !external.is_empty();
    let stamp=digest(&json!([aid,s(account,"email"),cfg,targets,choice,attached,external,changed,now]));
    Ok(json!({"changed":changed,"external":external,"warning":warning,"stamp":stamp,
              "check":cfg["check_lists"],"attached":attached}))
}
fn enforce(check:&Value,approval:&str)->Result<Value>{
    ensure!(check["warning"]!=true || s(check,"stamp")==approval,REVIEW);
    Ok(json!({"stamp":check["stamp"],"attached":check["attached"],"check":check["check"]}))
}
pub(crate) fn validate(db:&Connection,account:&Value,form:&Value,envelope:&Envelope)->Result<Value>{
    let targets=envelope.to().iter().map(|v|v.to_string().to_lowercase()).collect();
    let check=inspect(db,account,form,&targets,form["files"].as_array().is_some_and(|files|!files.is_empty()))?;
    enforce(&check,s(form,"policy_approval"))
}
pub(crate) fn queued(db:&Connection,account:&Value,message:&Value,envelope:&Envelope)->Result<()>{
    let extra=store::setting(db,&format!("draft_extra_{}",n(message,"id")),json!({}))?;
    let policy=&extra["policy"];
    let attached=policy["attached"].as_bool().unwrap_or_else(||message["attachments"].as_array().is_some_and(|v|!v.is_empty()));
    let targets=envelope.to().iter().map(|v|v.to_string().to_lowercase()).collect();
    let check=inspect(db,account,&extra,&targets,attached)?;
    if check["warning"]==true || (check["check"]==true && (!policy.is_null() || extra["policy_lists"].is_array())){
        ensure!(s(policy,"stamp")==s(&check,"stamp"),CHANGED);
    }
    Ok(())
}
pub fn command(db:&Connection,a:&Value)->Result<Value>{
    let id=n(a,"account");
    let account=store::account(db,id)?;
    match s(a,"op"){
        "read"=>{
            let cfg=config(db,id)?;
            Ok(json!({"levels":levels(&cfg),"config":cfg,"revision":digest(&cfg),"sender":account["email"]}))
        }
        "save"=>{
            let next=clean(&a["config"])?;
            let tx=db.unchecked_transaction()?;
            ensure!(a["confirmed"]==true && s(a,"sender")==s(&account,"email") &&
                    s(a,"revision")==digest(&config(&tx,id)?),"Die Einstellungen haben sich geändert. Bitte erneut öffnen.");
            tx.execute("INSERT INTO mail_policies(account,config) VALUES(?,?) ON CONFLICT(account) DO UPDATE SET config=excluded.config",params![id,next.to_string()])?;
            tx.commit()?;
            Ok(json!(true))
        }
        "check"=>inspect(db,&account,a,&addresses(a)?,a["attached"]==true),
        _=>bail!(BAD)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::{outbox,productivity,store::Store};
    fn setup(root:&std::path::Path)->Result<(Store,Connection)>{
        let profile=Store::open(root)?;
        let db=profile.db()?;
        db.execute_batch("INSERT INTO accounts(id,email) VALUES(1,'qa@work.test'),(2,'other@work.test')")?;
        Ok((profile,db))
    }
    fn configure(db:&Connection,c:Value)->Result<()>{
        let old=command(db,&json!({"op":"read","account":1}))?;
        let args=json!({"op":"save","account":1,"sender":old["sender"],"revision":old["revision"],"confirmed":true,"config":c});
        command(db,&args)?;
        Ok(())
    }
    fn pending()->Value{
        json!({"account_id":1,"token":uuid::Uuid::new_v4().to_string(),"to":"A <a@work.test>","text":"Test","subject":"Policy",
               "due":chrono::Utc::now().timestamp()})
    }
    #[test]
    fn disabled_by_default_per_account_and_matches_exact_host()->Result<()>{
        let root=tempfile::tempdir()?;
        let (_,db)=setup(root.path())?;
        let mut a=json!({"op":"check","account":1,"to":"a@work.test","bcc":"b@vendor.test"});
        assert_eq!(command(&db,&a)?["warning"],false);
        let old=command(&db,&json!({"op":"read","account":1}))?;
        configure(&db,json!({"required":true,"warn_external":true,"blocked":["bad.test"],"internal":["@Vendor.Test"]}))?;
        assert!(command(&db,&json!({"op":"save","account":1,"sender":old["sender"],"revision":old["revision"],"confirmed":true,"config":{}})).is_err());
        assert_eq!(command(&db,&a).unwrap_err().to_string(),PICK);
        a["account"]=json!(2);
        assert_eq!(command(&db,&a)?["warning"],false);
        a["account"]=json!(1);
        for i in 0..4 {
            a["classification"]=old["levels"][i].clone();
            a["bcc"]=json!("b@vendor.test");
            assert_eq!(command(&db,&a)?["warning"],false);
            a["bcc"]=json!("b@sub.vendor.test");
            assert_eq!(command(&db,&a)?["warning"],i>0);
            a["cc"]=json!("blocked@BAD.test");
            assert_eq!(command(&db,&a).unwrap_err().to_string(),BLOCKED);
            a["cc"]=json!("");
        }
        Ok(())
    }
    #[test]
    fn custom_levels_inherit_attachment_rules_and_stay_local()->Result<()>{
        let root=tempfile::tempdir()?;
        let (profile,db)=setup(root.path())?;
        let label=json!({"name":"Sonderfreigabe","rank":2,"id":uuid::Uuid::new_v4().to_string(),"color":"#fedcba"});
        configure(&db,json!({"custom":[label],"files":"external"}))?;
        let mut check=json!({"op":"check","account":1,"classification":label,"attached":true,"to":"qa@work.test"});
        assert!(!command(&db,&check)?["warning"].as_bool().unwrap());
        check["bcc"]=json!("out@outside.test");
        assert_eq!(command(&db,&check).unwrap_err().to_string(),FILES);
        check["classification"]["rank"]=json!(0);
        assert_eq!(command(&db,&check).unwrap_err().to_string(),INVALID);
        let mut f=pending(); f["classification"]=label.clone();
        let draft=compose::deliver(&profile,&f,true)?;
        let msg=store::message(&db,n(&draft,"id"))?;
        assert_eq!(msg["extra"]["classification"],label);
        let raw=crate::mime::bytes(&profile,&msg)?;
        assert!(!String::from_utf8_lossy(&raw).contains("Sonderfreigabe"));
        assert!(clean(&json!({"blocked":["*.test"]})).is_err());
        assert!(clean(&json!({"custom":[label,label]})).is_err());
        Ok(())
    }
    #[test]
    fn approval_bound_to_blind_recipient_and_current_policy()->Result<()>{
        let root=tempfile::tempdir()?;
        let (profile,db)=setup(root.path())?;
        configure(&db,json!({"required":true,"warn_external":true}))?;
        let mut f=pending();
        f["classification"]=levels(&config(&db,1)?)[1].clone();
        f["bcc"]=json!("blind@external.test");
        assert_eq!(outbox::enqueue(&profile,&f).unwrap_err().to_string(),REVIEW);
        f["op"]=json!("check");f["account"]=json!(1);
        f["policy_approval"]=command(&db,&f)?["stamp"].clone();
        f["bcc"]=json!("other@external.test");
        assert!(outbox::enqueue(&profile,&f).is_err());
        f["bcc"]=json!("blind@external.test");
        let item=outbox::enqueue(&profile,&f)?;
        configure(&db,json!({"blocked":["external.test"]}))?;
        let stopped=outbox::dispatch_with_credentials(&profile,|_|panic!("credentials must not be read"))?;
        assert_eq!(stopped["id"],item["id"]);
        assert_eq!(stopped["error"],BLOCKED);
        Ok(())
    }
    #[test]
    fn list_review_keeps_selection_and_rechecks_at_actual_submission()->Result<()>{
        let root=tempfile::tempdir()?;
        let (profile,db)=setup(root.path())?;
        configure(&db,json!({"check_lists":true}))?;
        let group=productivity::save_list(&db,&json!({"name":"Familie","members":["a@work.test","b@work.test"]}))?;
        let mut f=pending();
        f["policy_lists"]=json!([{"id":group,"name":"Familie","kind":"neutral","baseline":["a@work.test","b@work.test"],"selected":["a@work.test"]}]);
        f["op"]=json!("check");f["account"]=json!(1);
        assert_eq!(command(&db,&f)?["warning"],false);
        productivity::save_list(&db,&json!({"id":group,"name":"Familie","members":["a@work.test","c@work.test"]}))?;
        let check=command(&db,&f)?;
        assert_eq!(check["changed"],json!(["Familie"]));
        assert!(outbox::enqueue(&profile,&f).is_err());
        f["policy_approval"]=check["stamp"].clone();
        let queued=outbox::enqueue(&profile,&f)?;
        let id=n(&queued,"id");
        let envelope:String=db.query_row("SELECT envelope FROM scheduled_mail WHERE message_id=?",[id],|r|r.get(0))?;
        assert_eq!(serde_json::from_str::<Value>(&envelope)?,json!(["a@work.test"]));
        productivity::save_list(&db,&json!({"id":group,"name":"Familie","members":["new@work.test"]}))?;
        let held=outbox::dispatch_with_credentials(&profile,|_|panic!("must not attempt SMTP"))?;
        assert_eq!(held["error"],CHANGED);
        let state:String=db.query_row("SELECT state FROM scheduled_mail WHERE message_id=?",[id],|r|r.get(0))?;
        assert_eq!(state,"error");
        outbox::change(&db,id,"cancel",0)?;
        assert_eq!(store::message(&db,id)?["folder_kind"],"drafts");
        Ok(())
    }
}
