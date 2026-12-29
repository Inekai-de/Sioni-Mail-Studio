//! Local lists. An address is a saved value, never a live foreign-key lookup.
//! Only category members and child lists are expanded at read time.
use crate::store::{self, n, rows, s};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[path="list_csv.rs"]
mod list_csv;

const MISSING: &str = "Kontaktliste fehlt.";
const COUNT: &str = "Bitte mindestens eine Adresse, Kategorie oder Kontaktliste wählen.";
const ADDRESS: &str = "Ungültige Adresse.";
const CHANGED: &str = "Die Zuordnung hat sich geändert. Bitte die Adressen erneut prüfen.";
const BAD_LIST: &str = "Bitte die Kontaktliste prüfen.";
const CYCLE: &str = "Eine Kontaktliste darf sich nicht selbst enthalten, auch nicht über andere Listen.";

type Emails = BTreeSet<String>;
type Lists = BTreeMap<i64, List>;

pub fn normalize(raw:&str) -> Result<String> {
    let raw = raw.trim();
    ensure!(!raw.chars().any(char::is_control), ADDRESS);
    let parsed = raw.parse::<lettre::message::Mailbox>()
        .map_err(|_|anyhow::anyhow!("„{}“ ist keine gültige E-Mail-Adresse.",raw))?;
    let email = parsed.email.to_string().to_lowercase();
    ensure!(!crate::protection::sensitive_text(&email),ADDRESS);
    let (local,domain) = email.rsplit_once('@').context(ADDRESS)?;
    let local = icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(local);
    let domain = if domain.starts_with('[') && domain.ends_with(']') {
        domain.to_owned()
    } else {
        idna::domain_to_ascii(domain).map_err(|_|anyhow::anyhow!(ADDRESS))?.to_ascii_lowercase()
    };
    let email = format!("{local}@{domain}");
    ensure!(store::valid_email(&email), ADDRESS);
    Ok(email)
}

fn normalized(input:&Value) -> Result<Emails> {
    input.as_array().context(BAD_LIST)?.iter()
        .map(|v|normalize(v.as_str().context(ADDRESS)?)).collect()
}

#[derive(Default)]
struct Person {
    name: String,
    primary: Option<String>,
    addresses: BTreeMap<String,String>, // canonical address -> stable vCard field
}
#[derive(Default)]
struct Directory {
    people: BTreeMap<i64,Person>,
    owners: BTreeMap<String,BTreeSet<i64>>,
    categories: BTreeMap<String,Emails>,
}

impl Directory {
    fn load(db:&Connection) -> Result<Self> {
        let mut data = Self::default();
        let tags = store::setting(db,"contact_labels",json!({}))?;
        let configured = store::setting(db,"categories",json!([]))?;
        for cat in configured.as_array().into_iter().flatten() {
            let name=cat.as_str().unwrap_or_else(||s(cat,"name")).trim();
            if !name.is_empty() {data.categories.entry(name.to_owned()).or_default();}
        }
        if data.categories.is_empty() {
            for name in ["Geschäftlich","Familie","Rechnungen","Projekte","Privat"] {
                data.categories.entry(name.to_owned()).or_default();
            }
        }
        // Stream vCards one at a time; attached contact photos can be large.
        let mut q=db.prepare("SELECT id,name,email,contact_details,
            CASE WHEN contact_details='' THEN raw_vcard ELSE '' END AS card FROM contacts")?;
        let mut records=q.query([])?;
        while let Some(row)=records.next()? {
            let id:i64=row.get(0)?;
            let primary=row.get_ref(2)?.as_str()?;
            let mut item=json!({"name":row.get_ref(1)?.as_str()?,"email":primary,
                "contact_details":row.get_ref(3)?.as_str()?,"raw_vcard":row.get_ref(4)?.as_str()?});
            crate::contact_details::expand(&mut item);
            let mut person=Person {name:s(&item,"name").to_owned(),..Default::default()};
            for (field,raw) in [("home",s(&item,"home_email")),("work",s(&item,"work_email"))].into_iter()
                .chain(item["other_emails"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|a|("other",a)))
                .chain(std::iter::once(("other",primary))) {
                if raw.is_empty() {continue;}
                let Ok(email)=normalize(raw) else {continue};
                data.owners.entry(email.clone()).or_default().insert(id);
                person.primary.get_or_insert_with(||email.clone());
                person.addresses.entry(email).or_insert_with(||field.to_owned());
            }
            if let Some(key)=normalize(primary).ok().filter(|v|person.addresses.contains_key(v)) {
                person.primary=Some(key);
            }
            for label in tags[id.to_string()]["categories"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                if label.trim().is_empty(){continue;}
                let members=data.categories.entry(label.trim().to_owned()).or_default();
                if let Some(address)=&person.primary {members.insert(address.clone());}
            }
            if !person.addresses.is_empty(){data.people.insert(id,person);}
        }
        Ok(data)
    }

    fn options(&self)->Value{
        let mut contacts=Vec::new();
        for (id,p) in &self.people {
            for (address,field) in &p.addresses {
                contacts.push(json!({"id":id,"name":p.name,"email":address,"field":field,
                    "primary":Some(address)==p.primary.as_ref()}));
            }
        }
        contacts.sort_by(|a,b|crate::mail_sort::compare(s(a,"name"),s(b,"name")));
        json!({"contacts":contacts,"categories":self.categories.keys().collect::<Vec<_>>()})
    }
}

#[derive(Clone,Default)]
struct List {
    id: i64,
    name: String,
    kind: String,
    category: String,
    direct: Emails,
    links: BTreeMap<String,(i64,String)>,
    children: BTreeSet<i64>,
    members: Emails,
    duplicates: usize,
}

impl List {
    fn output(&self)->Value{
        let links=self.links.iter().map(|(email,(id,slot))|
            json!({"email":email,"contact":id,"field":slot})).collect::<Vec<_>>();
        json!({"id":self.id,"name":self.name,"members":self.members,"direct":self.direct,
            "kind":self.kind,"category":self.category,"links":links,
            "children":self.children,"duplicates":self.duplicates})
    }
}

fn load(db:&Connection)->Result<Lists>{
    let mut all=Lists::new();
    for row in rows(db,"SELECT l.id,l.name,coalesce(o.kind,'neutral') AS kind,
        coalesce(o.category,'') AS category FROM contact_lists l LEFT JOIN contact_list_options o ON l.id=o.list_id",[])? {
        let id=n(&row,"id");
        all.insert(id,List{id,name:s(&row,"name").to_owned(),kind:s(&row,"kind").to_owned(),
            category:s(&row,"category").to_owned(),..Default::default()});
    }
    for row in rows(db,"SELECT m.list_id,m.email,l.contact,l.slot FROM contact_members m
        LEFT JOIN contact_list_links l ON l.list_id=m.list_id AND l.email=m.email",[])? {
        let list=all.get_mut(&n(&row,"list_id")).context(MISSING)?;
        // Old profiles may contain a valid historical address that the stricter
        // new parser rejects. Never silently remove or rewrite it on read.
        let raw=s(&row,"email");
        let email=normalize(raw).unwrap_or_else(|_|raw.to_owned());
        if !list.direct.insert(email.clone()){list.duplicates+=1;}
        if n(&row,"contact")>0 {
            list.links.insert(email,(n(&row,"contact"),s(&row,"slot").to_owned()));
        }
    }
    for row in rows(db,"SELECT list_id,child_id FROM contact_list_children",[])? {
        all.get_mut(&n(&row,"list_id")).context(MISSING)?.children.insert(n(&row,"child_id"));
    }
    Ok(all)
}

// Resolve the DAG from leaves to parents. This also catches an indirect cycle
// during an edit, without recursion or repeatedly traversing a diamond graph.
fn expand(all:&mut Lists, directory:Option<&Directory>)->Result<()> {
    let mut parents=BTreeMap::<i64,Vec<i64>>::new();
    let mut waiting=BTreeMap::new();
    let mut ready=Vec::new();
    for (&id,list) in all.iter_mut() {
        list.members=list.direct.clone();
        if let Some(category)=directory.and_then(|d|d.categories.get(&list.category)) {
            list.members.extend(category.iter().cloned());
            list.duplicates+=list.direct.len()+category.len()-list.members.len();
        }
        waiting.insert(id,list.children.len());
        if list.children.is_empty(){ready.push(id);}
        for &child in &list.children{ parents.entry(child).or_default().push(id); }
    }
    ensure!(parents.keys().all(|id|all.contains_key(id)),MISSING);
    let mut done=0usize;
    while let Some(id)=ready.pop(){
        done+=1;
        if let Some(users)=parents.get(&id){
            let members=all[&id].members.clone();
            for parent in users{
                let target=all.get_mut(parent).context(MISSING)?;
                let total=target.members.len()+members.len();
                target.members.extend(members.iter().cloned());
                target.duplicates+=total-target.members.len();
                let count=waiting.get_mut(parent).context(MISSING)?;
                *count-=1;
                if *count==0 {ready.push(*parent);}
            }
        }
    }
    ensure!(done==all.len(),CYCLE);
    Ok(())
}

pub fn lists(db:&Connection)->Result<Vec<Value>>{
    let mut all=load(db)?;
    let directory=all.values().any(|l|!l.category.is_empty()).then(||Directory::load(db)).transpose()?;
    expand(&mut all,directory.as_ref())?;
    let mut result=all.values().map(List::output).collect::<Vec<_>>();
    result.sort_by(|a,b|crate::mail_sort::compare(s(a,"name"),s(b,"name")));
    Ok(result)
}

fn draft(db:&Connection,v:&Value,preview:bool)->Result<List>{
    let mut all=load(db)?;
    let id=n(v,"id");
    ensure!(id>=0 && (id==0 || all.contains_key(&id)),MISSING);
    let old=all.remove(&id).unwrap_or_else(||List{kind:"neutral".into(),..Default::default()});
    let name=s(v,"name").trim().to_owned();
    ensure!((preview || !name.is_empty()) && name.chars().count()<=100,
        "Bitte einen Namen mit höchstens 100 Zeichen eingeben.");
    let mut list=List{id,name,kind:v["kind"].as_str().unwrap_or(&old.kind).to_owned(),
        category:v["category"].as_str().unwrap_or(&old.category).trim().to_owned(),..Default::default()};
    ensure!(matches!(list.kind.as_str(),"private"|"business"|"neutral"),BAD_LIST);
    if let Some(children)=v.get("children"){
        for child in children.as_array().context(BAD_LIST)?{
            let child=child.as_i64().context(BAD_LIST)?;
            ensure!(child!=id,CYCLE);
            ensure!(child>0 && all.contains_key(&child),MISSING);
            list.children.insert(child);
        }
    }else{list.children=old.children;}
    if let Some(members)=v.get("members"){
        list.direct=normalized(members)?;
        list.duplicates=members.as_array().unwrap().len()-list.direct.len();
    }else{list.direct=old.direct;}
    ensure!(preview||!list.direct.is_empty()||!list.category.is_empty()||!list.children.is_empty(),COUNT);
    let directory=(!list.category.is_empty()||all.values().any(|l|!l.category.is_empty())||
        v["links"].as_array().is_some_and(|links|!links.is_empty())).then(||Directory::load(db)).transpose()?;
    if let Some(links)=v.get("links"){
        for link in links.as_array().context(BAD_LIST)?{
            let email=normalize(s(link,"email"))?;
            let person=n(link,"contact");
            if !list.direct.contains(&email){continue;}
            // Never infer a contact from a plain address or a non-unique name.
            // Retain a selected stale link until its replacement is reviewed.
            let field=old.links.get(&email).filter(|(who,_)|*who==person).map(|(_,slot)|slot)
                .or_else(||directory.as_ref()?.people.get(&person)?.addresses.get(&email)).context(CHANGED)?;
            let previous=list.links.insert(email,(person,field.clone()));
            ensure!(previous.is_none_or(|(who,_)|who==person),CHANGED);
        }
    }else{
        list.links=old.links.into_iter().filter(|(k,_)| list.direct.contains(k)).collect();
    }
    all.insert(id,list);
    expand(&mut all,directory.as_ref())?;
    all.remove(&id).context(MISSING)
}

pub fn save_list(db:&Connection,v:&Value)->Result<i64>{
    let tx=db.unchecked_transaction()?;
    let list=draft(&tx,v,false)?;
    let id=if list.id==0 {
        tx.execute("INSERT INTO contact_lists(name) VALUES(?)",[&list.name])?;
        tx.last_insert_rowid()
    }else{
        ensure!(tx.execute("UPDATE contact_lists SET name=? WHERE id=?",params![list.name,list.id])?==1,MISSING);
        tx.execute("DELETE FROM contact_members WHERE list_id=?",[list.id])?;
        tx.execute("DELETE FROM contact_list_children WHERE list_id=?",[list.id])?;
        list.id
    };
    tx.execute("INSERT INTO contact_list_options(list_id,kind,category) VALUES(?,?,?)
        ON CONFLICT(list_id) DO UPDATE SET kind=excluded.kind,category=excluded.category",
        params![id,list.kind,list.category])?;
    for email in &list.direct {
        tx.execute("INSERT INTO contact_members(list_id,email) VALUES(?,?)",params![id,email])?;
        if let Some((person,slot))=list.links.get(email){
            tx.execute("INSERT INTO contact_list_links(list_id,email,contact,slot) VALUES(?,?,?,?)",
                params![id,email,person,slot])?;
        }
    }
    for child in list.children{
        tx.execute("INSERT INTO contact_list_children(list_id,child_id) VALUES(?,?)",params![id,child])?;
    }
    if let Some(pin)=v["favorite"].as_bool(){crate::sidebar_order::favorite_list(&tx,id,pin)?;}
    tx.commit()?;
    Ok(id)
}

pub fn delete_list(db:&Connection,id:i64)->Result<Value>{
    let tx=db.unchecked_transaction()?;
    ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM contact_list_children WHERE child_id=?)",[id],
        |r|r.get::<_,bool>(0))?,"Diese Liste ist in einer anderen Kontaktliste enthalten. Entferne sie dort zuerst.");
    ensure!(tx.execute("DELETE FROM contact_lists WHERE id=?",[id])?==1,MISSING);
    tx.commit()?;
    Ok(Value::Null)
}

// Never guess a replacement by display name, card order or an unrelated
// address. A stable slot on the same contact must have a unique new value.
// Reassigned old addresses and secondary aliases require manual resolution.
fn changes(db:&Connection)->Result<Vec<Value>>{
    let all=load(db)?;
    let dir=Directory::load(db)?;
    let mut result=Vec::new();
    for list in all.values() {
        for (old,(contact,slot)) in &list.links {
            if slot=="other" || dir.owners.contains_key(old){continue;}
            let Some(person)=dir.people.get(contact) else {continue};
            let Some((email,_))=person.addresses.iter().find(|(_,key)|*key==slot) else {continue};
            if list.direct.contains(email) || dir.owners.get(email).is_none_or(|owners|owners.len()!=1) {continue;}
            let same_slot=list.links.values().filter(|(who,key)|who==contact && key==slot).count();
            if same_slot!=1{continue;}
            result.push(json!({"list_id":list.id,"list_name":list.name,"contact":contact,
                "name":person.name,"field":slot,"old":old,"email":email}));
        }
    }
    Ok(result)
}

fn apply(db:&Connection,a:&Value)->Result<Value>{
    let selected=a["changes"].as_array().context(CHANGED)?;
    ensure!(a["confirmed"]==true && !selected.is_empty(),"Bitte die Adressänderungen bestätigen.");
    let tx=db.unchecked_transaction()?;
    let mut current=changes(&tx)?.into_iter().map(|row|
        ((n(&row,"list_id"),s(&row,"old").to_owned()),row)).collect::<BTreeMap<_,_>>();
    for row in selected{
        let id=n(row,"list_id");
        let (old,email)=(s(row,"old"),s(row,"email"));
        // Compare the entire reviewed entry, including the contact and role.
        ensure!(current.remove(&(id,old.to_owned())).as_ref()==Some(row),CHANGED);
        ensure!(tx.execute("DELETE FROM contact_members WHERE list_id=? AND email=?",params![id,old])?==1,CHANGED);
        tx.execute("INSERT INTO contact_members(list_id,email) VALUES(?,?)",params![id,email])?;
        tx.execute("INSERT INTO contact_list_links(list_id,email,contact,slot) VALUES(?,?,?,?)",
            params![id,email,n(row,"contact"),s(row,"field")])?;
    }
    tx.commit()?;
    Ok(json!({"count":selected.len()}))
}

pub fn list_tools(db:&Connection,a:&Value)->Result<Value>{
    match s(a,"op"){
        "options"=>Ok(Directory::load(db)?.options()),
        "preview"=>Ok(draft(db,&a["data"],true)?.output()),
        "review"=>Ok(json!({"changes":changes(db)?})),
        "apply"=>apply(db,a),
        "import"|"export"=>list_csv::run(a),
        _=>bail!("Unbekannte Aktion."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use tempfile::{tempdir,TempDir};

    fn db()->Result<(TempDir,Connection)>{
        let dir=tempdir()?;
        let db=Store::open(dir.path())?.db()?;
        Ok((dir,db))
    }
    fn item(db:&Connection,id:i64)->Value{
        lists(db).unwrap().into_iter().find(|r|n(r,"id")==id).unwrap()
    }
    fn one_person(db:&Connection,email:&str)->Result<()> {
        db.execute("INSERT INTO contacts(id,name,email) VALUES(1,'Jana',?)
                    ON CONFLICT(id) DO UPDATE SET email=excluded.email",[email])?;
        Ok(())
    }
    #[test]
    fn legacy_members_dynamic_category_diamond_favorites_and_cycles()->Result<()>{
        let (_dir,db)=db()?;
        db.execute("INSERT INTO contact_lists(id,name) VALUES(20,'Alt')",[])?;
        db.execute("INSERT INTO contact_members VALUES(20,'old@example.test')",[])?;
        assert_eq!(item(&db,20)["kind"],"neutral");
        assert_eq!(item(&db,20)["direct"],json!(["old@example.test"]));
        one_person(&db,"jana@example.test")?;
        store::set(&db,"contact_labels",&json!({"1":{"categories":["Nord"]}}))?;
        let d=save_list(&db,&json!({"name":"Büro","category":"Nord","kind":"business","children":[20]}))?;
        let e=save_list(&db,&json!({"name":"Privat","children":[20],"kind":"private","members":["Jana <JANA@example.test>"]}))?;
        let f=save_list(&db,&json!({"name":"Alles","children":[d,e],"favorite":true}))?;
        let before=item(&db,f);
        assert_eq!(before["members"],json!(["jana@example.test","old@example.test"]));
        assert_eq!(before["duplicates"],2);
        assert_eq!(item(&db,d)["kind"],"business");
        assert_eq!(crate::sidebar_order::favorite_lists(&db)?[0]["members"],2);
        assert!(save_list(&db,&json!({"name":"Alt","id":20,"children":[f]})).is_err());
        assert!(save_list(&db,&json!({"name":"Alt","id":20,"children":[20]})).is_err());
        assert!(save_list(&db,&json!({"name":"Alt","id":20,"children":[999]})).is_err());
        assert!(delete_list(&db,20).is_err());
        assert_eq!(before,item(&db,f));
        one_person(&db,"new@example.test")?;
        assert_eq!(item(&db,f)["members"].as_array().unwrap().len(),3);
        store::set(&db,"contact_labels",&json!({}))?;
        assert_eq!(item(&db,d)["members"],json!(["old@example.test"]));
        let p=list_tools(&db,&json!({"op":"preview","data":{"children":[e],"members":["OLD@example.test"]}}))?;
        assert_eq!(p["duplicates"],1);
        assert_eq!(lists(&db)?.len(),4);
        Ok(())
    }

    #[test]
    fn explicit_links_only_confirm_selected_reject_stale_or_ambiguous()->Result<()> {
        let (_dir,db)=db()?;
        one_person(&db,"old@example.test")?;
        let opts=list_tools(&db,&json!({"op":"options"}))?;
        assert_eq!(opts["contacts"][0]["field"],"home");
        assert!(save_list(&db,&json!({"name":"Wrong","members":["x@example.test"],
            "links":[{"contact":1,"email":"x@example.test"}]})).is_err());
        let plain=save_list(&db,&json!({"name":"Plain","members":["old@example.test"]}))?;
        for name in ["A","B"] {
            save_list(&db,&json!({"name":name,"members":["old@example.test"],
                "links":[{"contact":1,"email":"old@example.test"}]}))?;
        }
        one_person(&db,"new@example.test")?;
        let review=changes(&db)?;
        assert_eq!(review.len(),2);
        let id=n(&review[0],"list_id");
        assert_eq!(item(&db,id)["members"],json!(["old@example.test"]));
        assert!(apply(&db,&json!({"changes":review})).is_err());
        let mut tampered=review.clone();
        tampered[1]["email"]="different@example.test".into();
        assert!(apply(&db,&json!({"confirmed":true,"changes":tampered})).is_err());
        assert_eq!(changes(&db)?,review);
        db.execute("INSERT INTO contacts(id,name,email) VALUES(2,'Jana','new@example.test')",[])?;
        assert!(changes(&db)?.is_empty());
        assert!(apply(&db,&json!({"confirmed":true,"changes":review})).is_err());
        db.execute("UPDATE contacts SET email='old@example.test' WHERE id=2",[])?;
        assert!(changes(&db)?.is_empty());
        db.execute("DELETE FROM contacts WHERE id=2",[])?;
        assert_eq!(apply(&db,&json!({"confirmed":true,"changes":[review[0]]}))?["count"],1);
        assert_eq!(item(&db,id)["members"],json!(["new@example.test"]));
        assert_eq!(item(&db,plain)["members"],json!(["old@example.test"]));
        assert_eq!(changes(&db)?.len(),1);
        assert!(apply(&db,&json!({"confirmed":true,"changes":review})).is_err());
        db.execute("DELETE FROM contacts WHERE id=1",[])?;
        assert_eq!(item(&db,id)["links"],json!([]));
        assert_eq!(item(&db,id)["members"],json!(["new@example.test"]));
        Ok(())
    }

    #[test]
    fn csv_snapshot_over_500_formula_safe_and_reversible()->Result<()>{
        let (dir,db)=db()?;
        let members=(0..501).map(|id|format!("mail{id}@example.test")).collect::<Vec<_>>();
        let list=save_list(&db,&json!({"name":"Groß","members":members}))?;
        assert_eq!(item(&db,list)["members"].as_array().unwrap().len(),501);
        let path=dir.path().join("listen.csv");
        let extra=["+sum@example.test","=eva@example.test","-minus@example.test","'+literal@example.test",
            "A@bücher.example","a@xn--bcher-kva.example"];
        let combined=members.iter().map(String::as_str).chain(extra).collect::<Vec<_>>();
        let written=list_tools(&db,&json!({"op":"export","path":path,"members":combined}))?;
        assert_eq!(written["count"],506);
        let file=std::fs::read_to_string(&path)?;
        assert!(!file.contains("\"+sum") && !file.contains("\"=eva") && !file.contains("\"-minus"));
        let loaded=list_tools(&db,&json!({"op":"import","path":path}))?;
        assert_eq!(loaded["members"],json!(normalized(&json!(combined))?));
        let new_id=save_list(&db,&json!({"name":"Import","members":loaded["members"]}))?;
        assert_eq!(item(&db,new_id)["members"],loaded["members"]);
        std::fs::write(&path,"Name;E-Mail\r\nJana;JANA@EXAMPLE.TEST\r\nJana;jana@example.test\r\n")?;
        let read=list_tools(&db,&json!({"op":"import","path":path}))?;
        assert_eq!(read,json!({"members":["jana@example.test"],"duplicates":1}));
        std::fs::write(&path,"a@example.test\nb@example.test\n")?;
        assert_eq!(list_tools(&db,&json!({"op":"import","path":path}))?["members"].as_array().unwrap().len(),2);
        std::fs::write(&path,"Email,Name\na@example.test,Jana\nbad,Bob\n")?;
        assert!(list_tools(&db,&json!({"op":"import","path":path})).is_err());
        assert!(list_tools(&db,&json!({"op":"export","path":dir.path().join("notes.html"),"members":extra})).is_err());
        Ok(())
    }

    #[test]
    fn deep_chains_are_iterative_and_reject_cycles()->Result<()>{
        let mut all=Lists::new();
        for id in 1..=6000 {
            let mut list=List{id,..List::default()};
            if id>1 {list.children.insert(id-1);} else {list.direct.insert("one@example.test".into());}
            all.insert(id,list);
        }
        expand(&mut all,None)?;
        assert_eq!(all[&6000].members.len(),1);
        all.get_mut(&1).unwrap().children.insert(6000);
        assert!(expand(&mut all,None).is_err());
        Ok(())
    }
}
