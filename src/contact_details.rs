mod channels;
use channels::Channels;
use crate::{store::{self,n,s}, transfer::{prop,esc,unfolded}};
use anyhow::{ensure,Context,Result};
use rusqlite::{params,Connection};
use serde_json::{json,Value};
use std::collections::HashSet;

const EXTENDED:&[&str]=&["home_email","work_email","other_emails","other_phones","other_addresses","mobile","work_phone","job_title","department","office22","honorific",
    "home_street","home_extra","home_box","home_zip","home_city","home_region","home_country",
    "work_street","work_extra","work_box","work_zip","work_city","work_region","work_country"];
const ADDRESS:[&str;7]=["box","extra","street","city","region","zip","country"];
fn parts(raw:&str)->Vec<String>{
    let mut out=Vec::new();let mut field=String::new();let mut escaped=false;
    for c in raw.chars(){
        if escaped{field.push(if matches!(c,'n'|'N'){'\n'}else{c});escaped=false;}
        else if c=='\\'{escaped=true;}else if c==';'{out.push(std::mem::take(&mut field));}else{field.push(c);}
    }
    out.push(field);out
}
fn property(left:&str)->(String,HashSet<String>){
    let mut it=left.split(';');
    let key=it.next().unwrap_or("").rsplit('.').next().unwrap_or("").to_ascii_uppercase();
    let mut types=HashSet::new();
    for p in it {let up=p.to_ascii_uppercase();let part=if let Some(v)=up.strip_prefix("TYPE="){v}else if !up.contains('='){&up}else{continue};
        for t in part.trim_matches('"').split(','){types.insert(t.into());}
    }(key,types)
}
fn date(raw:&str)->Option<String>{
    if raw.trim().is_empty(){return Some(String::new());}
    for fmt in ["%Y-%m-%d","%Y%m%d","%d.%m.%Y","%m/%d/%Y"]{
        if let Ok(d)=chrono::NaiveDate::parse_from_str(raw,fmt){return Some(d.format("%Y-%m-%d").to_string());}
    }
    if let Some(md)=raw.strip_prefix("--"){
        let md=md.replace('-',"");
        if md.len()==4 && md.bytes().all(|c|c.is_ascii_digit()){
            let d=chrono::NaiveDate::parse_from_str(&format!("2000{md}"),"%Y%m%d").ok()?;
            return Some(format!("--{}",d.format("%m-%d")));
        }
    }None
}
pub(crate) fn addresses(v:&Value)->Vec<String>{
    let mut seen=HashSet::new();
    [s(v,"home_email"),s(v,"work_email")].into_iter().chain(v["other_emails"].as_array().into_iter().flatten().filter_map(Value::as_str))
        .map(str::trim).filter(|e|!e.is_empty() && seen.insert(e.to_lowercase())).map(str::to_owned).collect()
}
fn decode_property(left:&str,value:&str)->String{
    let mut charset=None;
    let mut encoded=false;
    for parameter in left.split(';').skip(1) {
        let Some((key,val))=parameter.split_once('=') else {continue};
        let val=val.trim_matches('"');
        if key.eq_ignore_ascii_case("CHARSET"){charset=encoding_rs::Encoding::for_label(val.as_bytes());}
        if key.eq_ignore_ascii_case("ENCODING") && val.eq_ignore_ascii_case("QUOTED-PRINTABLE"){encoded=true;}
    }
    if encoded {
        if let Ok(bytes)=quoted_printable::decode(value,quoted_printable::ParseMode::Robust){
            let encoding=charset.unwrap_or_else(||if std::str::from_utf8(&bytes).is_ok(){encoding_rs::UTF_8}else{encoding_rs::WINDOWS_1252});
            return encoding.decode_without_bom_handling(&bytes).0.replace("\r\n","\n");
        }
    }
    value.to_owned()
}
pub fn parse(raw:&str)->Value{
    let mut v=json!({"other_emails":[]});
    let mut emails=Vec::new();
    let lines=unfolded(raw);
    Channels::parse(&lines).project(&mut v,false);
    for line in lines{
        let Some((l,r))=line.split_once(':')else{continue};let (key,t)=property(l);if key=="PHOTO"{continue;}let raw_value=decode_property(l,r);let r=raw_value.as_str();let text=prop(r);
        match key.as_str(){
            "FN"=>v["name"]=text.into(),"NOTE"=>v["notes"]=text.into(),"TITLE"=>v["job_title"]=text.into(),
            "N"=>{let a=parts(r);if let Some(p)=a.get(3){v["honorific"]=p.clone().into();}
                if s(&v,"name").is_empty(){v["name"]=[a.get(1),a.first()].into_iter().flatten().filter(|s|!s.is_empty()).cloned().collect::<Vec<_>>().join(" ").into();}}
            "ORG"=>{let a=parts(r);v["company"]=a.first().cloned().unwrap_or_default().into();v["department"]=a.get(1).cloned().unwrap_or_default().into();}
            "BDAY"=>if let Some(d)=date(r){v["birthday"]=d.into();},
            "EMAIL"=>{let txt=text.trim();let value=txt.get(0..7).filter(|s|s.eq_ignore_ascii_case("mailto:")).map(|_|&txt[7..]).unwrap_or(txt);
                let slot=if t.contains("WORK"){"work_email"}else if t.contains("HOME"){"home_email"}else{""};
                emails.push((slot,value.to_owned()));}
            _=>()
        }
    }
    // Reserve explicitly typed primary addresses before placing untyped or additional ones.
    for (slot,e) in &emails{if !slot.is_empty() && s(&v,slot).is_empty(){v[*slot]=e.clone().into();}}
    let mut other=Vec::new();
    for (slot,e) in emails{if e.is_empty(){continue;}if slot.is_empty() && s(&v,"home_email").is_empty(){v["home_email"]=e.into();continue;}
        if ![s(&v,"home_email"),s(&v,"work_email")].iter().any(|s|s.eq_ignore_ascii_case(&e)) && !other.iter().any(|s:&String|s.eq_ignore_ascii_case(&e)){other.push(e);}}
    v["other_emails"]=json!(other);v["email"]=addresses(&v).first().cloned().unwrap_or_default().into();v
}
pub fn expand(v:&mut Value){
    let details=serde_json::from_str::<Value>(s(v,"contact_details")).ok();
    let legacy=details.is_none();
    let details=details.unwrap_or_else(||parse(s(v,"raw_vcard")));
    for &k in EXTENDED{v[k]=details.get(k).cloned().unwrap_or_else(||if k=="other_emails" || channels::ARRAYS.contains(&k){json!([])}else{json!("")});}
    if legacy {
        if !s(&details,"birthday").is_empty(){v["birthday"]=details["birthday"].clone();}
        if !s(v,"email").is_empty() && !addresses(v).iter().any(|a|a.eq_ignore_ascii_case(s(v,"email"))){v["home_email"]=v["email"].clone();}
        if !s(v,"phone").is_empty() && s(&details,"phone").is_empty() && [s(v,"mobile"),s(v,"work_phone")].contains(&s(v,"phone")){v["phone"]=json!("");}
        if !s(&details,"phone").is_empty(){v["phone"]=details["phone"].clone();}
    }
}
pub fn portable_channels(v: &Value, key: &str) -> Vec<Value> {
    v[key].as_array().into_iter().flatten().cloned().map(|mut row| {
        if let Some(fields) = row.as_object_mut() { fields.remove("source"); }
        row
    }).collect()
}
pub fn same_channels(a: &Value, b: &Value) -> bool {
    if ["home","work"].iter().any(|kind| ADDRESS.iter().any(|field| {
        let key=format!("{kind}_{field}");
        s(a,&key)!=s(b,&key)
    })) { return false; }
    channels::ARRAYS.iter().all(|key| {
        let sorted=|v:&Value| {
            let mut list:Vec<_>=portable_channels(v,key).into_iter().map(|r|r.to_string()).collect();
            list.sort(); list
        };
        sorted(a)==sorted(b)
    })
}
// Keep unedited properties as received, including extra typed numbers, labels, photos and CardDAV identifiers.
pub fn render(v:&Value,original:&str,uid:&str)->String{
    let prior=parse(original);
    let mut generated:Vec<(String,String)>=Vec::new();
    let mut push=|key:&str,name:&str,value:String|{if !value.is_empty(){generated.push((key.into(),format!("{name}:{value}")));}};
    let name=if s(v,"name").is_empty(){s(v,"email")}else{s(v,"name")};
    push("FN","FN",esc(name));
    let mut structured=unfolded(original).iter().find_map(|l|l.split_once(':').filter(|(k,_)|property(k).0=="N").map(|(_,r)|parts(r))).unwrap_or_default();
    structured.resize(5,String::new());if original.is_empty() || (s(&prior,"name")!=name && !name.is_empty()){structured[0]=name.into();structured[1].clear();structured[2].clear();}
    structured[3]=s(v,"honorific").into();push("N","N",structured.iter().map(|s|esc(s)).collect::<Vec<_>>().join(";"));
    push("EMAIL","EMAIL;TYPE=HOME",esc(s(v,"home_email")));push("EMAIL","EMAIL;TYPE=WORK",esc(s(v,"work_email")));
    for e in v["other_emails"].as_array().into_iter().flatten().filter_map(Value::as_str){push("EMAIL","EMAIL;TYPE=INTERNET",esc(e));}
    let company=esc(s(v,"company"));let dept=esc(s(v,"department"));
    push("ORG","ORG",if dept.is_empty(){company}else{format!("{company};{dept}")});push("TITLE","TITLE",esc(s(v,"job_title")));
    push("BDAY","BDAY",s(v,"birthday").to_owned());push("NOTE","NOTE",esc(s(v,"notes")));
    let mut kept=HashSet::new();let mut out=vec!["BEGIN:VCARD".to_string()];let mut version=false;let mut card_version="3.0".to_string();let mut id=false;
    let lines=unfolded(original);
    let mut edits=Channels::parse(&lines).edits(v,&lines);
    for line in lines{
        let Some((l,r))=line.split_once(':') else{continue};let (key,_)=property(l);
        if key=="PHOTO"{
            if v.get("photo_edit").is_none(){out.push(crate::contact_photo::fold(&line));}
            continue;
        }
        if matches!(key.as_str(),"TEL"|"ADR") {
            if let Some(Some(line))=edits.replacements.next(){out.push(line);}
            continue;
        }
        if edits.orphan(l){continue;}
        if key=="VERSION"{card_version=r.trim().to_owned();}
        let group=match key.as_str(){
            "EMAIL"=>"EMAIL","FN"=>"FN","N"=>"N","ORG"=>"ORG","TITLE"=>"TITLE","BDAY"=>"BDAY","NOTE"=>"NOTE",
            "BEGIN"|"END"=>continue,_=>""
        };
        if key=="VERSION"{version=true;}if key=="UID"{id=true;}
        if group.is_empty(){out.push(line);continue;}
        let unchanged=match group{
            "EMAIL"=>addresses(&prior)==addresses(v) && s(&prior,"home_email")==s(v,"home_email") && s(&prior,"work_email")==s(v,"work_email"),
            "FN"=>s(&prior,"name")==name,"N"=>s(&prior,"name")==name && s(&prior,"honorific")==s(v,"honorific"),
            "ORG"=>["company","department"].iter().all(|k|s(&prior,k)==s(v,k)),
            "TITLE"=>s(&prior,"job_title")==s(v,"job_title"),"NOTE"=>s(&prior,"notes")==s(v,"notes"),
            "BDAY"=>s(&prior,"birthday")==s(v,"birthday") && !r.is_empty(),
            k=>s(&prior,k)==s(v,k)
        };
        if unchanged{kept.insert(group.to_owned());out.push(line);}
    }
    out.extend(edits.append);
    if !version{out.insert(1,"VERSION:3.0".into());}
    if !id && !uid.is_empty(){out.push(format!("UID:{}",esc(uid)));}
    for (key,line) in generated{if !kept.contains(&key){out.push(line);}}
    if let Some(photo)=v.get("photo_edit").and_then(|edit|crate::contact_photo::edited_line(edit,&card_version)){out.push(photo);}
    out.push("END:VCARD".into());out.join("\r\n")+"\r\n"
}

pub fn prepare(db:&Connection,input:&Value)->Result<Value>{
    crate::contact_photo::validate_edit(input)?;
    let id=n(input,"id");
    let mut v=if id>0{store::one(db,"SELECT * FROM contacts WHERE id=?",[id])?}else{json!({})};
    expand(&mut v);
    let original=input["raw_vcard"].as_str().unwrap_or(s(&v,"raw_vcard")).to_owned();
    for (key,value) in input.as_object().context("Kontaktdaten fehlen.")?{v[key]=value.clone();}
    if input.get("home_email").is_none() && input.get("work_email").is_none() && input.get("other_emails").is_none() {
        if let Some(e)=input["email"].as_str(){
            if !addresses(&v).iter().any(|a|a.eq_ignore_ascii_case(e)){v["home_email"]=e.trim().into();}
        }
    }
    let others=v["other_emails"].as_array().context("Weitere Adressen sind ungültig.")?.clone();
    let mut list=Vec::new();let mut seen=HashSet::new();
    for key in ["home_email","work_email"]{let address=s(&v,key).trim().to_owned();if !address.is_empty(){seen.insert(address.to_lowercase());}v[key]=address.into();}
    for email in others{let email=email.as_str().context("E-Mail-Adresse fehlt.")?.trim();
        if !email.is_empty() && seen.insert(email.to_lowercase()){list.push(email.to_owned());}}
    v["other_emails"]=json!(list);
    v["email"]=addresses(&v).first().cloned().unwrap_or_default().into();
    ensure!(!s(&v,"name").trim().is_empty() || !s(&v,"email").is_empty(),"Bitte Name oder E-Mail-Adresse angeben.");
    v["birthday"]=date(s(&v,"birthday")).context("Bitte einen gültigen Geburtstag eingeben.")?.into();
    channels::validate(&v)?;
    let card=render(&v,&original,"");
    Channels::parse(&unfolded(&card)).project(&mut v,false);
    let mut details=json!({});for &k in EXTENDED{details[k]=v[k].clone();}
    v["contact_details"]=details.to_string().into();
    v["photo_key"]=crate::contact_photo::key(&card).into();
    v["raw_vcard"]=card.into();
    Ok(v)
}

pub fn migrate(db:&Connection)->Result<()>{
    for (key,ty) in [("contact_details","TEXT NOT NULL DEFAULT ''"),("birthday","TEXT NOT NULL DEFAULT ''")]{
        if !db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('contacts') WHERE name=?)",[key],|r|r.get::<_,bool>(0))?{
            db.execute_batch(&format!("ALTER TABLE contacts ADD COLUMN {key} {ty}"))?;
        }
    }
    db.execute_batch("CREATE INDEX IF NOT EXISTS contact_birthdays ON contacts(substr(birthday,-5)) WHERE birthday<>'';")?;
    if store::setting(db,"contact_details_migrated",json!(false))?!=true{
        for mut v in store::rows(db,"SELECT * FROM contacts WHERE raw_vcard<>'' AND contact_details=''",[])?{
            expand(&mut v);let mut details=json!({});for &k in EXTENDED{details[k]=v[k].clone();}
            db.execute("UPDATE contacts SET contact_details=?,birthday=?,phone=? WHERE id=?",params![details.to_string(),s(&v,"birthday"),s(&v,"phone"),n(&v,"id")])?;
        }
        store::set(db,"contact_details_migrated",&json!(true))?;
    }
    if store::setting(db,"contact_channels_migrated",json!(false))?!=true {
        // Read one original at a time. A handset card may also contain a large photo.
        let mut query=db.prepare("SELECT id,phone,contact_details,raw_vcard FROM contacts WHERE raw_vcard<>'' ORDER BY id")?;
        let mut cursor=query.query([])?;
        while let Some(row)=cursor.next()? {
            let id:i64=row.get(0)?;
            let original:String=row.get(3)?;
            let mut data:Value=serde_json::from_str(row.get_ref(2)?.as_str()?).unwrap_or_else(|_|json!({}));
            if !data.is_object() { data=json!({}); }
            data["phone"]=row.get::<_,String>(1)?.into();
            Channels::parse(&unfolded(&original)).project(&mut data,true);
            let phone=data.as_object_mut().unwrap().remove("phone").unwrap();
            db.execute("UPDATE contacts SET contact_details=?,phone=? WHERE id=?",params![data.to_string(),phone.as_str().unwrap_or(""),id])?;
        }
        store::set(db,"contact_channels_migrated",&json!(true))?;
    }
    Ok(())
}


pub(crate) fn merge26(db:&mut Connection,a:&Value)->Result<Value>{
    use rusqlite::params;
    let tx=db.transaction()?;
    let card=|id:i64|store::one(&tx,"SELECT * FROM contacts WHERE id=?",[id]);
    let links=|id:i64|store::rows(&tx,"SELECT * FROM contact_list_links WHERE contact=? ORDER BY list_id,email",[id]);
    let prior=tx.query_row("SELECT snapshot FROM merge_history26 ORDER BY id DESC LIMIT 1",[],|r|r.get::<_,String>(0)).ok();
    let local=|id:i64|->Result<bool>{Ok(tx.query_row("SELECT EXISTS(SELECT 1 FROM contacts WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='contacts' AND item=?1) AND NOT EXISTS(SELECT 1 FROM org_people WHERE contact=?1))",[id],|r|r.get(0))?)};
    match s(a,"merge26"){
        "preview"=>{
            let mut people=store::rows(&tx,"SELECT id,name,email,phone,contact_details,company,birthday,notes,raw_vcard,photo_key FROM contacts c WHERE NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='contacts' AND item=c.id) AND NOT EXISTS(SELECT 1 FROM org_people WHERE contact=c.id)",[])?;
            for v in &mut people{expand(v);v.as_object_mut().unwrap().remove("raw_vcard");v.as_object_mut().unwrap().remove("contact_details");}
            return Ok(json!({"people":people,"undo":prior.is_some(),"exceptions":store::rows(&tx,"SELECT a,b FROM distinct_contacts27",[])?,"count":tx.query_row("SELECT count(*) FROM merge_history26",[],|r|r.get::<_,i64>(0))?}))
        },
        "clear"=>{tx.execute("DELETE FROM merge_history26",[])?;},
        "ignore"|"restore"=>{
            let (i,j)=(n(a,"left"),n(a,"right"));
            ensure!(i!=j && local(i)? && local(j)?,"Nur lokale Kontakte.");
            tx.execute(if s(a,"merge26")=="ignore"{"INSERT OR IGNORE INTO distinct_contacts27 VALUES(?,?)"}else{"DELETE FROM distinct_contacts27 WHERE a=? AND b=?"},params![i.min(j),i.max(j)])?;
        },
        "undo"=>{
            let snap:Value=serde_json::from_str(&prior.context("Keine Zusammenführung.")?)?;
            let first=n(&snap["a"],"id");let second=n(&snap["b"],"id");
            ensure!(local(first)?&&card(first)?==snap["after"]&&json!(links(first)?)==snap["linked"],"Kontakt oder Listen wurden seither geändert.");
            for key in ["a","b"]{
                let v=&snap[key];
                let op=if key=="a"{"UPDATE contacts SET name=?1,email=?2,phone=?3,company=?4,notes=?5,contact_details=?6,birthday=?7,raw_vcard=?8,photo_key=?9,source_key=?10,metadata=?11 WHERE id=?12"}else{"INSERT INTO contacts(name,email,phone,company,notes,contact_details,birthday,raw_vcard,photo_key,source_key,metadata,id) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)"};
                tx.execute(op,params![s(v,"name"),s(v,"email"),s(v,"phone"),s(v,"company"),s(v,"notes"),s(v,"contact_details"),s(v,"birthday"),s(v,"raw_vcard"),s(v,"photo_key"),v["source_key"].as_str(),s(v,"metadata"),n(v,"id")])?;
            }
            for l in snap["old"].as_array().context("Listen fehlen")?{
                tx.execute("UPDATE contact_list_links SET contact=?,slot=? WHERE list_id=? AND email=?",params![n(l,"contact"),s(l,"slot"),n(l,"list_id"),s(l,"email")])?;
            }
            ensure!(second!=first,"Ungültige Kontakte");
            for item in snap["except"].as_array().into_iter().flatten(){
                tx.execute("INSERT OR IGNORE INTO distinct_contacts27 SELECT ?1,?2 WHERE EXISTS(SELECT 1 FROM contacts WHERE id=?1) AND EXISTS(SELECT 1 FROM contacts WHERE id=?2)",params![n(item,"a"),n(item,"b")])?;
            }
            tx.execute("DELETE FROM merge_history26 WHERE id=(SELECT max(id) FROM merge_history26)",[])?;
        },
        "apply"=>{
            let (i,j)=(n(a,"left"),n(a,"right"));
            ensure!(i!=j&&local(i)?&&local(j)?,"Nur zwei lokale Kontakte auswählen.");
            let (first,second)=(card(i)?,card(j)?);
            let mut left=first.clone();let mut right=second.clone();expand(&mut left);expand(&mut right);
            for (p,key) in [(&left,"a"),(&right,"b")]{
                ensure!(a[key].as_object().context("Vorschau fehlt")?.iter().all(|(k,v)|p.get(k)==Some(v)),"Kontakte geändert. Vorschau erneut öffnen.");
            }
            let mut emails=addresses(&left);emails.extend(addresses(&right));
            for p in [&left,&right]{if !s(p,"email").is_empty(){emails.push(s(p,"email").to_owned())}}
            let mut patch=json!({"id":i,"other_emails":emails});
            for key in ["name","company","birthday","notes","phone","mobile","work_phone","home_email","work_email","department","title","street","city","zip","country"]{
                let val=if a["choose"][key]==true{&right}else{&left};
                if val.get(key).is_some(){patch[key]=val[key].clone();}
            }
            if a["both27"]==true{
                let x=s(&left,"notes").trim();let y=s(&right,"notes").trim();
                patch["notes"]=if x==y||y.is_empty(){x.to_owned()}else if x.is_empty(){y.to_owned()}else{format!("{x}\n\n{y}")}.into();
            }
            let except=store::rows(&tx,"SELECT a,b FROM distinct_contacts27 WHERE a=?1 OR b=?1",[j])?;
            let mut old=links(i)?;old.extend(links(j)?);
            crate::organizer::save(&tx,"contacts",&patch)?;
            let photo=match s(a,"photo27"){"none"=>"","right"=>s(&second,"photo_key"),_=>s(&first,"photo_key")};
            tx.execute("UPDATE contacts SET photo_key=? WHERE id=?",params![photo,i])?;
            let after=card(i)?;let mut v=after.clone();expand(&mut v);
            let all=addresses(&v);
            for l in &old{
                let email=s(l,"email");
                ensure!(all.iter().any(|e|e.eq_ignore_ascii_case(email)),"Verknüpfte Adresse fehlt.");
                let slot=if s(&v,"home_email").eq_ignore_ascii_case(email){"home"}else if s(&v,"work_email").eq_ignore_ascii_case(email){"work"}else{"other"};
                tx.execute("UPDATE contact_list_links SET contact=?,slot=? WHERE list_id=? AND email=?",params![i,slot,n(l,"list_id"),email])?;
            }
            tx.execute("DELETE FROM contacts WHERE id=?",[j])?;
            tx.execute("INSERT INTO merge_history26(snapshot) VALUES(?)",[json!({"a":first,"b":second,"old":old,"after":after,"linked":links(i)?,"except":except}).to_string()])?;
            tx.execute("DELETE FROM merge_history26 WHERE id NOT IN(SELECT id FROM merge_history26 ORDER BY id DESC LIMIT 10)",[])?;
        },
        _=>anyhow::bail!("Ungültiger Vorgang"),
    }
    tx.commit()?;Ok(true.into())
}
