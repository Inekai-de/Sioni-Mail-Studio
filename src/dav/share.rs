//! CardDAV address books and direct WebDAV ACL grants (RFC 6352 / 3744).
//! ACL replaces the complete editable ACL. Never reconstruct it from UI rows.
use super::*;
use quick_xml::{name::ResolveResult, escape::escape, NsReader};
use sha2::{Digest,Sha256};

const UNSUPPORTED:&str="Dieser Server erlaubt keine sichere Bearbeitung der Adressbuchrechte.";
const STALE:&str="Die Freigaben haben sich geändert. Bitte neu laden.";
const VERIFY:&str="Die Änderung ist nicht bestätigt. Bitte die Freigaben neu laden.";
const BAD:&str="Ungültige CardDAV-Antwort.";
const PERSON:&str="Bitte die persönliche DAV-Adresse auf demselben Server prüfen.";
const CREATION:&str="Das neue Adressbuch wurde nicht bestätigt. Bitte die Serveradresse prüfen.";
const STATUS:&str="Die Adressbuchrechte konnten nicht abgerufen werden.";
const CHECK:&str="Bitte die Angaben prüfen und die Änderung bestätigen.";
const DOCUMENT:&str=r#"<?xml version="1.0" encoding="utf-8"?>"#;
const CARD:&str="urn:ietf:params:xml:ns:carddav";

#[derive(Clone,Debug,Default,PartialEq)]
struct Node {
    name:String,
    text:String,
    nested:Vec<Node>,
    custom:bool,
}
impl Node {
    fn get(&self, name:&str)->Option<&Self> {
        let mut found=self.nested.iter().filter(|n| n.name==name);
        let first=found.next()?;
        found.next().is_none().then_some(first)
    }
    fn has(&self,name:&str)->bool { self.nested.iter().any(|n| n.name==name) }
    fn href(&self)->Option<&str>{
        let h=self.get("href")?;
        (h.nested.is_empty()&&!h.text.is_empty()).then_some(h.text.as_str())
    }
    // Render only DAV elements without extensions. Unknown attributes, namespaces
    // or mixed content disable rewriting instead of silently dropping a rule.
    fn xml(&self)->Result<String>{
        ensure!(!self.custom && (self.text.is_empty()||self.nested.is_empty())
            && self.name.bytes().all(|c|c.is_ascii_alphanumeric()||b"_.-".contains(&c)),UNSUPPORTED);
        let mut value=format!("<D:{}>",self.name);
        value.push_str(&escape(&self.text));
        for n in &self.nested{value.push_str(&n.xml()?);}
        Ok(format!("{value}</D:{}>",self.name))
    }
}
fn parse(xml:&str)->Result<Node>{
    let mut reader=NsReader::from_str(xml);
    reader.config_mut().expand_empty_elements=true;
    let mut stack=vec![Node::default()];
    let mut count=0;
    loop{
        let (ns,event)=reader.read_resolved_event()?;
        match event {
            Event::Start(e)=>{
                count+=1;
                ensure!(count<=25000 && stack.len()<=36,BAD);
                let mut name=std::str::from_utf8(e.local_name().as_ref())?.to_owned();
                match ns{
                    ResolveResult::Bound(n) if n.as_ref()==b"DAV:"=>{},
                    ResolveResult::Bound(n) if n.as_ref()==CARD.as_bytes()=>name.insert_str(0,"C:"),
                    _=>name.insert_str(0,"?:")
                }
                let mut custom=false;
                for a in e.attributes(){
                    let a=a?;
                    let key=a.key.as_ref();
                    custom|=key!=b"xmlns"&&!key.starts_with(b"xmlns:");
                }
                stack.push(Node{name,custom,..Node::default()});
            }
            Event::End(_)=>{
                ensure!(stack.len()>1,BAD);
                let mut n=stack.pop().unwrap();
                n.text=n.text.trim().to_owned();
                stack.last_mut().unwrap().nested.push(n);
            }
            Event::Text(e)=>stack.last_mut().unwrap().text.push_str(&e.decode()?),
            Event::CData(e)=>stack.last_mut().unwrap().text.push_str(&e.decode()?),
            Event::GeneralRef(e)=>stack.last_mut().unwrap().text.push_str(&quick_xml::escape::unescape(&format!("&{};",e.decode()?))?),
            Event::Eof=>break,
            Event::Comment(_)|Event::Decl(_)=>(),
            _=>bail!(BAD),
        }
    }
    let mut root=stack.pop().context(BAD)?;
    ensure!(stack.is_empty()&&root.nested.len()==1&&root.text.trim().is_empty(),BAD);
    Ok(root.nested.remove(0))
}
fn principal(base:&Url, raw:&str)->Result<String>{
    ensure!((raw.starts_with('/')&&!raw.starts_with("//")||raw.contains("://"))
        && !raw.contains('\\')&&raw.len()<=2048&&!raw.chars().any(|c|c.is_control()||c.is_whitespace()),PERSON);
    let u=base.join(raw).map_err(|_|anyhow::anyhow!(PERSON))?;
    ensure!(u.origin()==base.origin()&&u.query().is_none()&&u.fragment().is_none()
        &&u.username().is_empty()&&u.password().is_none()&&u.path()!="/"&&!u.path().starts_with("//"),PERSON);
    Ok(u.path().to_owned())
}
fn properties(base:&Url,xml:&str)->Result<Node>{
    let root=parse(xml)?;
    ensure!(root.name=="multistatus",BAD);
    let r=root.get("response").context(BAD)?;
    let target=base.join(r.href().context(BAD)?)?;
    ensure!(target.origin()==base.origin() && target.path().trim_end_matches('/')==base.path().trim_end_matches('/')
        &&target.query().is_none()&&target.fragment().is_none(),BAD);
    let mut props=Node::default();
    for part in r.nested.iter().filter(|n|n.name=="propstat"){
        if part.get("status").context(BAD)?.text.split_whitespace().nth(1)==Some("200"){
            props.nested.extend(part.get("prop").context(BAD)?.nested.iter().cloned());
        }
    }
    Ok(props)
}
fn query(client:&Client,target:&Url,more:&str)->Result<Node>{
    ensure!(target.origin()==client.base.origin()&&target.username().is_empty()&&target.password().is_none(),PERSON);
    let xml=format!(r#"{DOCUMENT}<D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/>{more}</D:prop></D:propfind>"#);
    let result=client.request("PROPFIND",target).set("Depth","0").set("Content-Type","application/xml; charset=utf-8")
        .send_string(&xml).map_err(|_|anyhow::anyhow!(STATUS))?;
    ensure!(result.status()==207,STATUS);
    properties(target,&text(result,2*1024*1024)?)
}
struct Book {
    owner:String, revision:String, etag:Option<String>, entries:Vec<Grant>,
    writable:bool,
}
struct Grant {
    who:String, role:&'static str, fixed:bool, xml:Option<String>,
}
fn role(ace:&Node)->&'static str{
    if ace.nested.len()!=2 || ace.get("principal").is_none_or(|p|p.nested.len()!=1){return "custom";}
    let Some(grant)=ace.get("grant") else{return "custom"};
    let mut found=Vec::new();
    for p in &grant.nested{
        if p.name!="privilege"||p.nested.len()!=1||!p.nested[0].nested.is_empty(){return "custom";}
        found.push(p.nested[0].name.as_str());
    }
    found.sort_unstable();
    match found.as_slice(){["read"]=>"read",["read","write"]=>"edit",_=>"custom"}
}
fn same(a:&str,b:&str)->bool{a.trim_end_matches('/')==b.trim_end_matches('/')}
impl Book {
    fn load(client:&Client)->Result<Book>{
        Self::from(&client.base,query(client,&client.base,"<D:owner/><D:current-user-principal/><D:current-user-privilege-set/><D:getetag/><D:acl/>")?)
    }
    fn from(url:&Url,props:Node)->Result<Book>{
        ensure!(props.get("resourcetype").is_some_and(|t|t.has("C:addressbook")),UNSUPPORTED);
        let owner=principal(url,props.get("owner").and_then(Node::href).context(UNSUPPORTED)?)?;
        let current=props.get("current-user-principal").and_then(Node::href).and_then(|u|principal(url,u).ok());
        let acl=props.get("acl").context(UNSUPPORTED)?;
        let can_write=props.get("current-user-privilege-set").is_none_or(|v|v.nested.iter().any(|p| p.name=="privilege"&&(p.has("write-acl")||p.has("all"))));
        let mut writable=can_write&&current.as_deref()==Some(owner.as_str())&&!acl.custom&&acl.text.is_empty();
        let etag=props.get("getetag").map(|v| v.text.clone()).filter(|t|t.len()>2 && t.starts_with('"')&&t.ends_with('"')
            &&t.as_bytes()[1..t.len()-1].iter().all(|&b|b.is_ascii_graphic()&&b!=b'"'));
        let revision=format!("{:x}",Sha256::digest(format!("{url}|{owner}|{acl:?}|{etag:?}")));
        let mut entries=Vec::new();
        for ace in &acl.nested{
            ensure!(ace.name=="ace",UNSUPPORTED);
            let fixed=ace.has("protected")||ace.has("inherited");
            let xml=if fixed{None}else{ace.xml().ok()};
            let who=ace.get("principal").and_then(Node::href).and_then(|u|principal(url,u).ok()).unwrap_or_default();
            if !fixed && xml.is_none(){writable=false;}
            entries.push(Grant{who,role:role(ace),fixed,xml});
        }
        Ok(Book{owner,revision,etag,entries,writable})
    }
    fn editable(&self,e:&Grant)->bool{
        self.writable&&!e.fixed&&!e.who.is_empty()&&e.role!="custom"&&!same(&e.who,&self.owner)
            &&self.entries.iter().filter(|other|same(&e.who,&other.who)).count()==1
    }
    fn view(&self)->Value{
        let rows:Vec<_>=self.entries.iter().map(|e|json!({"principal":e.who,"role":e.role,"editable":self.editable(e)})).collect();
        json!({"revision":self.revision,"owner":self.owner,"items":rows,"writable":self.writable})
    }
    fn change(&self,who:&str,a:&Value)->Result<Vec<String>>{
        ensure!(self.writable&&!same(who,&self.owner),UNSUPPORTED);
        ensure!(a["confirmed"]==true&&s(a,"revision")==self.revision,STALE);
        let op=s(a,"op");
        let add=op=="add";
        let new=match (op,s(a,"role")){
            ("remove","")=>None,
            ("change"|"add",role@("read"|"edit"))=>{
                let write=if role=="edit"{"<D:privilege><D:write></D:write></D:privilege>"}else{""};
                // Same representation as Node::xml for verification after ACL.
                Some(format!("<D:ace><D:principal><D:href>{}</D:href></D:principal><D:grant><D:privilege><D:read></D:read></D:privilege>{}</D:grant></D:ace>",escape(who),write))
            },
            _=>bail!(CHECK)
        };
        let mut body=Vec::new();
        let mut found=false;
        for row in &self.entries{
            if same(&row.who,who){
                ensure!(!add&&self.editable(row)&&row.who==who&&!found&&row.role!=s(a,"role"),CHECK);
                found=true;
                body.extend(new.iter().cloned());
            }else if !row.fixed{
                body.push(row.xml.clone().context(UNSUPPORTED)?);
            }
        }
        ensure!(found!=add,STALE);
        if add{body.extend(new);}
        Ok(body)
    }
}

fn active(cancel:&AtomicBool)->Result<()> {
    ensure!(!cancel.load(Ordering::Acquire),"Abgebrochen.");
    Ok(())
}
const XML:&str="application/xml; charset=utf-8";
// RFC 3744 §8.1. Use a short exclusive lock around the fresh read, change
// and verification. A server without LOCK needs a strong collection ETag.
fn lock(client:&Client,book:&Book)->Result<Option<String>>{
    let response=client.request("LOCK",&client.base)
        .set("Depth","0").set("Timeout","Second-120").set("If-Match","*").set("Content-Type",XML)
        .send_string(r#"<D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>"#);
    match response {
        Ok(r) if r.status()==200=>{
            let token=r.header("Lock-Token").context(UNSUPPORTED)?;
            let raw=token.strip_prefix('<').and_then(|v|v.strip_suffix('>')).context(UNSUPPORTED)?;
            ensure!(raw.len()<=1024&&raw.contains(':')&&raw.bytes().all(|b|b.is_ascii_graphic()&&!b"<>()".contains(&b)),UNSUPPORTED);
            Ok(Some(token.to_owned()))
        },
        Err(ureq::Error::Status(405|501,_)) if book.etag.is_some()=>Ok(None),
        _=>bail!(UNSUPPORTED)
    }
}
fn apply(client:&Client,a:&Value,c:&AtomicBool)->Result<Value>{
    let op=s(a,"op");
    ensure!(op=="list"||matches!(op,"add"|"change"|"remove")&&a["confirmed"]==true,CHECK);
    active(c)?;
    let snapshot=Book::load(client)?;
    if op=="list"{return Ok(snapshot.view());}
    let who=principal(&client.base,s(a,"principal"))?;
    snapshot.change(&who,a)?;
    active(c)?;
    if op=="add"{
        let user=client.base.join(&who)?;
        ensure!(query(client,&user,"")?.get("resourcetype").is_some_and(|p|p.has("principal")),PERSON);
    }
    active(c)?;
    let token=lock(client,&snapshot)?;
    let result=(||->Result<Value>{
        active(c)?;
        let current=Book::load(client)?;
        let body=current.change(&who,a)?;
        let mut req=client.request("ACL",&client.base).set("Content-Type",XML);
        if let Some(t)=&token{req=req.set("If",&format!("({t})"));}
        else{req=req.set("If-Match",current.etag.as_deref().context(UNSUPPORTED)?);}
        let payload=format!(r#"{DOCUMENT}<D:acl xmlns:D="DAV:">{}</D:acl>"#,body.concat());
        active(c)?;
        match req.send_string(&payload){
            Ok(resp) if matches!(resp.status(),200|204)=>(),
            Err(ureq::Error::Status(412|423,_))=>bail!(STALE),
            _=>bail!(VERIFY)
        }
        let after=Book::load(client).context(VERIFY)?;
        let actual:Vec<_>=after.entries.iter().filter(|e|!e.fixed).map(|e|e.xml.as_deref().unwrap_or("")).collect();
        ensure!(current.owner==after.owner&&actual==body,VERIFY);
        Ok(after.view())
    })();
    if let Some(token)=token{
        let released=client.request("UNLOCK",&client.base).set("Lock-Token",&token).call();
        if result.is_ok() && !released.is_ok_and(|r|r.status()==204){
            bail!("Freigabe bestätigt. Die Serversperre konnte nicht aufgehoben werden. Bitte kurz warten und neu laden.");
        }
    }
    result
}
fn create(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    let name=s(a,"name").trim();
    let user=s(a,"username").trim();
    ensure!(a["confirmed"]==true&&!name.is_empty()&&name.chars().count()<=160&&
        !name.chars().any(char::is_control)&&!user.is_empty()&&!user.contains(':')&&!user.chars().any(char::is_control),CHECK);
    let url=base_url(s(a,"url"))?;
    ensure!(url.path()!="/"&&!db.query_row("SELECT EXISTS(SELECT 1 FROM dav_sources WHERE url=?)",[url.as_str()],|r|r.get::<_,bool>(0))?,CREATION);
    let v=json!({"name":name,"username":user,"url":url.as_str(),"kind":"contacts","password":s(a,"password")});
    let client=Client::new(&v,s(a,"password"))?;
    let payload=format!(r#"{DOCUMENT}<D:mkcol xmlns:D="DAV:" xmlns:C="{CARD}"><D:set><D:prop><D:resourcetype><D:collection/><C:addressbook/></D:resourcetype><D:displayname>{}</D:displayname></D:prop></D:set></D:mkcol>"#,escape(name));
    active(c)?;
    let response=client.request("MKCOL",&url).set("Content-Type",XML).set("If-None-Match","*").send_string(&payload).map_err(|_|anyhow::anyhow!(CREATION))?;
    ensure!(response.status()==201,CREATION);
    let id=save_source_locked(store,&v).context("Das Adressbuch wurde erstellt. Bitte die vorhandene Sammlung mit derselben Adresse verbinden.")?;
    Ok(json!({"id":id}))
}
pub(crate) fn command(store:&Store,a:&Value,c:&AtomicBool)->Result<Value>{
    let _guard=DAV_IO.lock().unwrap_or_else(|e|e.into_inner());
    let db=store.db()?;
    ensure!(!crate::inbox_focus::offline(&db)?&&!store::on(&store::setting(&db,"demo_mode",json!(false))?), "Bitte ein echtes Konto im Onlinemodus verwenden.");
    if s(a,"op")=="create"{return create(store,&db,a,c);}
    let (src,client)=client(store,&db,n(a,"id"))?;
    ensure!(s(&src,"kind")=="contacts"&&s(&src,"url")==s(a,"url"),STALE);
    apply(&client,a,c)
}

#[cfg(test)]
mod tests {
    use super::*;
    const HEADER:&str=r#"<multistatus xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav"><response><href>/book/</href><propstat><status>HTTP/1.1 200 OK</status><prop>
<resourcetype><collection/><C:addressbook/></resourcetype><owner><href>/users/me/</href></owner><current-user-principal><href>/users/me/</href></current-user-principal>
<getetag>&quot;v7&quot;</getetag><acl><ace><principal><href>/users/me/</href></principal><grant><privilege><all/></privilege></grant><protected/></ace><ace><principal><href>/users/other/</href></principal><grant><privilege><read/></privilege></grant><inherited><href>/books/</href></inherited></ace>"#;
    const GUEST:&str="<ace><principal><href>/users/guest/</href></principal><grant><privilege><read/></privilege></grant></ace>";
    const END:&str="</acl></prop></propstat></response></multistatus>";
    fn book(raw:&str)->Result<Book>{
        let url=Url::parse("https://example.test/book/")?;
        Book::from(&url,properties(&url,raw)?)
    }
    #[test]
    fn protected_and_inherited_entries_are_not_resubmitted()->Result<()>{
        let record=book(&format!("{HEADER}{GUEST}{END}"))?;
        assert_eq!(record.etag.as_deref(),Some("\"v7\""));
        let add=json!({"op":"add","role":"edit","confirmed":true,"revision":record.revision});
        let body=record.change("/users/new/",&add)?.concat();
        assert!(body.contains("/users/guest/")&&body.contains("/users/new/")&&body.contains("D:write"));
        assert!(!body.contains("users/me")&&!body.contains("users/other"));
        let mut del=json!({"op":"remove","confirmed":true,"revision":record.revision});
        assert!(record.change("/users/other/",&del).is_err());
        assert!(record.change("/users/me/",&del).is_err());
        assert!(record.change("/users/guest/",&del)?.is_empty());
        del["confirmed"]=false.into();
        assert!(record.change("/users/guest/",&del).is_err());
        del["confirmed"]=true.into();
        del["revision"]="stale".into();
        assert!(record.change("/users/guest/",&del).is_err());
        Ok(())
    }
    #[test]
    fn reject_ambiguous_acl_and_unknown_namespaces()->Result<()>{
        let xml=format!("{HEADER}{GUEST}{END}");
        assert!(book(&xml.replace("urn:ietf:params:xml:ns:carddav","urn:unknown")).is_err());
        assert!(book(&xml.replace("HTTP/1.1 200","HTTP/1.1 403")).is_err());
        assert!(book(&xml.replace("/book/","/else/")).is_err());
        assert!(book(&format!("<!DOCTYPE x>{xml}")).is_err());
        assert!(!book(&xml.replace("<current-user-principal><href>/users/me/","<current-user-principal><href>/users/other/"))?.writable);
        assert!(!book(&xml.replace("<read/>","<C:unknown/>"))?.writable);
        let twice=book(&format!("{HEADER}{GUEST}{GUEST}{END}"))?;
        assert!(!twice.editable(&twice.entries[2]));
        Ok(())
    }
    #[test]
    fn credential_origin_and_paths_are_bounded()->Result<()>{
        let url=Url::parse("https://example.test/book/")?;
        assert_eq!(principal(&url,"https://example.test/users/alex/")?,"/users/alex/");
        for raw in ["/","https://example.test//evil.test/p","/a/..//evil.test/p","alex@example.test","https://other.example.test/users/","//example.test/a","https://example.test:444/a","https://abc@example.test/a","/abc?secret","/user#path","/\\evil","/user\nname"]{
            assert!(principal(&url,raw).is_err(),"{raw}");
        }
        Ok(())
    }
}
