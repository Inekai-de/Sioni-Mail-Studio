//! RFC 9078 reactions. Keep the original reply in the mailbox. Only augment
//! the original message in the reader, without fetching or marking mail read.
use crate::{mime,store::{self,n,s,Store}};
use anyhow::{ensure,Context,Result};
use mailparse::{MailHeader,MailHeaderMap};
use rusqlite::{params,Connection};
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet,HashSet};
use std::io::{BufRead,BufReader,Read};
use std::sync::{OnceLock,atomic::{AtomicBool, Ordering}};

const UNAVAILABLE:&str="Für diese Nachricht ist keine Reaktion möglich.";
const CHANGED:&str="Die Nachricht oder das Konto hat sich geändert. Bitte öffne die Nachricht erneut.";
const CONFIRM:&str="Wähle ein Emoji und bestätige den Versand.";
const PALETTE:[&str;10]=["👍","❤️","😀","😂","😮","🙏","🎉","😢","☹️","👎"];

fn one(headers:&[MailHeader<'_>], key:&str)->Option<String>{
    let vals=headers.get_all_values(key);
    let [v]=vals.as_slice() else { return None };
    Some(v.trim().to_owned())
}
fn mailbox(v:&str)->Option<String>{
    let parsed=mailparse::addrparse(v).ok()?;
    let [mailparse::MailAddr::Single(addr)] = parsed.as_slice() else {return None};
    (addr.addr.is_ascii() && store::valid_email(&addr.addr)).then(||addr.addr.to_ascii_lowercase())
}
fn direct(headers:&[MailHeader<'_>])->BTreeSet<String>{
    let mut recipients=BTreeSet::new();
    for key in ["To","Cc"]{
        if let Some(v)=one(headers,key).and_then(|v|mailparse::addrparse(&v).ok()){
            for addr in v.iter(){
                if let mailparse::MailAddr::Single(a)=addr {
                    if store::valid_email(&a.addr){recipients.insert(a.addr.to_ascii_lowercase());}
                }
            }
        }
    }
    recipients
}
fn mid(v:&str)->bool{
    v.starts_with('<') && v.ends_with('>') && v.is_ascii() && v.len()<=254 &&
        v.matches('@').count()==1 && mime::valid_message_id(v)
}
fn emoji(v:&str)->bool{
    // Use the application's bundled Unicode 15.1 repertoire, including ZWJ
    // sequences and skin tones. Do not accept arbitrary characters or HTML.
    static SYMBOLS:OnceLock<HashSet<&'static str>>=OnceLock::new();
    SYMBOLS.get_or_init(||include_str!("../ui/smiley-codes.js").lines()
        .filter_map(|line|line.trim_start().strip_prefix("[\"")?.split_once("\"").map(|v|v.0))
        .chain(["☹","❤"]).collect()).contains(v)
}
fn reaction(bytes:&[u8], parent:&str)->Option<BTreeSet<String>>{
    let mail=mailparse::parse_mail(bytes).ok()?;
    if !mid(parent) || one(&mail.headers,"In-Reply-To")?!=parent {return None}
    let part=if mail.ctype.mimetype.starts_with("multipart/"){mail.subparts.first()?}else{&mail};
    if !one(&part.headers,"Content-Disposition")?.eq_ignore_ascii_case("reaction") ||
        one(&part.headers,"Content-Type").is_none() || part.ctype.mimetype!="text/plain" ||
        !part.ctype.params.get("charset")?.eq_ignore_ascii_case("utf-8") {return None}
    let decoded=String::from_utf8(part.get_body_raw().ok()?).ok()?;
    // MIME decoders can consume the last line break with the multipart boundary.
    let line=decoded.strip_suffix("\r\n").or_else(||decoded.strip_suffix('\n')).unwrap_or(&decoded);
    let mut out=BTreeSet::new();
    for word in line.split([' ','\t']){
        if !emoji(word){return None}
        out.insert(word.to_owned());
    }
    Some(out)
}
fn allowed(headers:&[MailHeader<'_>])->bool{
    !headers.get_all_values("X-MS-Reactions").iter().any(|v|v.to_ascii_lowercase().contains("disallow"))
        && !headers.get_all_values("Auto-Submitted").iter().any(|v| !v.trim().eq_ignore_ascii_case("no"))
        && !headers.get_all_values("Content-Disposition").iter().any(|v|v.trim().eq_ignore_ascii_case("reaction"))
        && !headers.get_all_values("Precedence").iter().any(|v|matches!(v.to_ascii_lowercase().trim(),"bulk"|"list"|"junk"))
        && ["List-Id","List-Post","List-Unsubscribe","Mailing-List","Resent-From"].iter().all(|v|headers.get_first_value(v).is_none())
}
fn header(store:&Store,path:&str)->Result<Vec<u8>>{
    let mut reader=BufReader::new(std::fs::File::open(store.local_file(path,"raw")?)?.take(256*1024));
    let mut raw=Vec::new();
    loop {
        let start=raw.len();
        ensure!(reader.read_until(b'\n',&mut raw)?>0,UNAVAILABLE);
        if matches!(&raw[start..],b"\r\n"|b"\n"){return Ok(raw)}
    }
}

struct Original{
    own:String,
    sender:String,
    participants:BTreeSet<String>,
    mid:String,
    preview:Value,
}
fn original(store:&Store,db:&Connection,id:i64)->Result<Original>{
    let m=store::one(db,"SELECT m.id,m.account_id,m.raw_path,m.sender,m.message_id,m.subject,a.email,a.enabled,f.kind
        FROM messages m JOIN folders f ON m.folder_id=f.id JOIN accounts a ON m.account_id=a.id
        WHERE m.id=? AND f.account_id=m.account_id AND m.body_state='full' AND m.protected_parts=0
        AND f.trash_root IS NULL AND f.kind NOT IN ('trash','junk','drafts','outbox')
        AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)",[id])?;
    let raw=header(store,s(&m,"raw_path"))?;
    let (h,_)=mailparse::parse_headers(&raw)?;
    let own=s(&m,"email").to_ascii_lowercase();
    let sender=one(&h,"From").and_then(|x|mailbox(&x)).context(UNAVAILABLE)?;
    let sent=s(&m,"kind")=="sent";
    ensure!(allowed(&h) && store::valid_email(&own) && own.is_ascii() &&
        sender.eq_ignore_ascii_case(s(&m,"sender")) && sent==(sender==own),UNAVAILABLE);
    let participants=direct(&h);
    ensure!(sent || participants.contains(&own),UNAVAILABLE); // never expose a Bcc
    let mid=one(&h,"Message-ID").filter(|v|mid(v) && v==s(&m,"message_id").trim()).unwrap_or_default();
    let owner=n(&m,"account_id");
    let can_send=!sent && store::on(&m["enabled"]) &&
        ["Reply-To","Sender"].iter().all(|key|h.get_first_value(key).is_none() ||
            one(&h,key).and_then(|x|mailbox(&x)).as_ref()==Some(&sender)) &&
        crate::sender_identity::provider_outcome(db,id)?!="fail" &&
        crate::rules::sender_status(db,owner,&sender)?!=Some(true);
    let preview=json!({"id":id,"account_id":owner,"from":s(&m,"email"),"to":s(&m,"sender"),
        "original":mid,"subject":s(&m,"subject"),"can_send":can_send});
    Ok(Original{own,sender,participants,mid,preview})
}

// Candidate set is already indexed by account and parent. A References match
// alone is insufficient. Verify the raw envelope, MIME and exact In-Reply-To.
fn groups(store:&Store,db:&Connection,o:&Original,c:&AtomicBool)->Result<Vec<Value>>{
    if o.mid.is_empty(){return Ok(vec![])}
    let owner=n(&o.preview,"account_id");
    let candidates=store::rows(db,"SELECT m.id,m.sender,m.raw_path,f.kind FROM reply_links r
        JOIN messages m ON m.id=r.message_id JOIN folders f ON f.id=m.folder_id
        WHERE r.owner=?1 AND m.account_id=?1 AND f.account_id=?1 AND r.parent=?2
        AND m.body_state='full' AND f.trash_root IS NULL AND f.kind NOT IN ('trash','junk','drafts','outbox')
        AND m.id<>?3 AND NOT EXISTS (SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)",
        params![owner,o.mid,n(&o.preview,"id")])?;
    let mut result:BTreeMap<String,BTreeMap<String,bool>>=BTreeMap::new();
    for row in candidates {
        if c.load(Ordering::Relaxed){break;}
        let who=s(&row,"sender").to_ascii_lowercase();
        let own=who==o.own;
        if own!=(s(&row,"kind")=="sent") || (!own && who!=o.sender && !o.participants.contains(&who)){continue}
        let read=||->Option<BTreeSet<String>>{
            let path=store.local_file(s(&row,"raw_path"),"raw").ok()?;
            let mut raw=Vec::new();
            // Short protocol messages only. Large unrelated attachments and
            // all original messages remain intact and readable as ordinary mail.
            std::fs::File::open(path).ok()?.take(256*1024+1).read_to_end(&mut raw).ok()?;
            if raw.len()>256*1024{return None}
            let (h,_)=mailparse::parse_headers(&raw).ok()?;
            if mailbox(&one(&h,"From")?)?!=who || !direct(&h).contains(if own{&o.sender}else{&o.own}){return None}
            reaction(&raw,&o.mid)
        };
        let Some(symbols)=read() else {continue};
        let verdict=crate::sender_identity::provider_outcome(db,n(&row,"id"))?;
        if !own && (verdict=="fail" || crate::rules::sender_status(db,owner,&who)?==Some(true)){continue}
        for e in symbols{
            let entry=result.entry(e).or_default().entry(who.clone()).or_default();
            *entry |= own || verdict=="pass";
        }
    }
    Ok(result.into_iter().map(|(symbol,people)|json!({"emoji":symbol,"people":people})).collect())
}

// compose is also called outside the reaction command, so validate again just
// before serialising the message. There is never a Cc, Bcc, quote or signature.
pub(crate) fn validate(store:&Store,db:&Connection,form:&Value,account:&Value)->Result<()> {
    let source=&form["reaction_preview"];
    let o=original(store,db,n(source,"id"))?;
    ensure!(&o.preview==source && source["can_send"]==true && form["reaction_confirmed"]==true &&
        n(source,"account_id")==n(account,"id") && s(source,"from")==s(account,"email") &&
        s(form,"to")==s(source,"to") && s(form,"cc").is_empty() && s(form,"bcc").is_empty() &&
        s(form,"in_reply_to")==o.mid && s(form,"references")==o.mid &&
        (form["reaction_plain"]==true || !o.mid.is_empty()) && PALETTE.contains(&s(form,"text")),CHANGED);
    Ok(())
}
pub fn command(store:&Store,db:&mut Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    let id=n(a,"id");
    if s(a,"op")=="read"{
        let Ok(o)=original(store,db,id) else {return Ok(json!({"groups":[]}))};
        return Ok(json!({"preview":o.preview,"token":uuid::Uuid::new_v4().to_string(),
           "choices":PALETTE,"groups":groups(store,db,&o,c)?}));
    }
    ensure!(s(a,"op")=="queue" && a["confirmed"]==true && PALETTE.contains(&s(a,"emoji")) && a["plain"].is_boolean(),CONFIRM);
    let o=original(store,db,id)?;
    let p=&o.preview;
    ensure!(a["preview"]==*p && p["can_send"]==true && (!o.mid.is_empty() || a["plain"]==true),CHANGED);
    let subject=s(p,"subject").replace(['\r','\n']," ");
    let answer=if subject.to_ascii_lowercase().starts_with("re:"){subject}else{format!("Re: {subject}")};
    let form=json!({"account_id":p["account_id"],"token":a["token"],"to":p["to"],"subject":answer,
        "due":chrono::Utc::now().timestamp()+n(a,"delay").clamp(0,120),
        "mail_format":"plain","text":a["emoji"],"in_reply_to":o.mid,"references":o.mid,
        "reaction_preview":p,"reaction_confirmed":true,"reaction_plain":a["plain"]});
    ensure!(!c.load(Ordering::Relaxed),UNAVAILABLE);
    crate::outbox::enqueue(store,&form)
}

#[cfg(test)]
mod tests{
    use super::*;
    const MID:&str="<origin@here.test>";
    const LOCAL:&str="me@here.test";
    const PEER:&str="peer@other.test";
    const PART:&str="Content-Type: text/plain; charset=UTF-8\r\nContent-Disposition: reaction\r\n\r\n";
    fn profile()->Result<(tempfile::TempDir,Store,Connection,i64,i64)>{
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email) VALUES(81,'me@here.test'),(82,'other@here.test')")?;
        let inbox=store::folder(&db,Some(81),"Posteingang","inbox",None)?;
        let sent=store::folder(&db,Some(81),"Gesendet","sent",None)?;
        Ok((dir,store,db,inbox,sent))
    }
    fn source(from:&str,to:&str,mid:&str,extra:&str)->String{
        format!("From: {from}\r\nTo: {to}\r\nSubject: Topic\r\nMessage-ID: {mid}\r\n{extra}\r\nPrivate words\r\n")
    }
    #[test]
    fn primary_part_and_emoji_vocabulary(){
        let reply=format!("In-Reply-To: {MID}\r\n");
        let body=format!("{PART}👍🏾 ☹ ❤️ 👨‍👩‍👧‍👦\r\n");
        let valid=format!("{reply}{body}");
        assert_eq!(reaction(valid.as_bytes(),MID).unwrap().len(),4);
        let multipart=format!("{reply}Content-Type: multipart/mixed; boundary=part\r\n\r\n--part\r\n{body}\r\n--part\r\nContent-Type: text/plain\r\n\r\nHello\r\n--part--\r\n");
        assert!(reaction(multipart.as_bytes(),MID).is_some());
        for malformed in [valid.replace("In-Reply-To","References"),valid.replace("UTF-8","us-ascii"),
            valid.replace("text/plain","text/html"),valid.replace("reaction","inline"),
            valid.replace("👍🏾","text"),valid.replace("👍🏾","👍\r\n😢"),valid.replace("👍🏾","😀😀"),
            valid.replace(MID,&format!("{MID} <another@other.test>")),format!("{reply}{valid}"),
            multipart.replace("--part\r\nContent-Type: text/plain;","--part\r\nContent-Type: text/plain\r\n\r\nIntro\r\n--part\r\nContent-Type: text/plain;")
        ]{assert!(reaction(malformed.as_bytes(),MID).is_none(),"{malformed}");}
    }
    #[test]
    fn sender_requires_confirmation_and_delivers_one_utf8_part()->Result<()>{
        let (_dir,store,mut db,inbox,_)=profile()?;
        let id=mime::store_raw(&store,&db,source(PEER,LOCAL,MID,"Cc: third@other.test\r\n").as_bytes(),inbox,Some(81),None,None)?;
        let c=AtomicBool::new(false);
        let info=command(&store,&mut db,&json!({"op":"read","id":id}),&c)?;
        assert_eq!(info["preview"]["to"],PEER);
        let mut a=json!({"id":id,"op":"queue","token":info["token"],"preview":info["preview"],"emoji":"👍","plain":false});
        assert!(command(&store,&mut db,&a,&c).is_err());
        a["confirmed"]=true.into();
        a["preview"]["to"]="stranger@other.test".into();
        assert!(command(&store,&mut db,&a,&c).is_err());
        a["preview"]=info["preview"].clone();
        a["emoji"]="👍\r\nInjected".into();
        assert!(command(&store,&mut db,&a,&c).is_err());
        a["emoji"]="👍".into();
        assert!(command(&store,&mut db,&a,&AtomicBool::new(true)).is_err());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,0);
        for plain in [false,true]{
            a["plain"]=plain.into();
            a["token"]=uuid::Uuid::new_v4().to_string().into();
            let queued=command(&store,&mut db,&a,&c)?;
            assert_eq!(queued["id"],command(&store,&mut db,&a,&c)?["id"]);
            let raw=mime::bytes(&store,&store::message(&db,n(&queued,"id"))?)?;
            let mail=mailparse::parse_mail(&raw)?;
            assert_eq!(one(&mail.headers,"To").unwrap(),PEER);
            assert!(one(&mail.headers,"Cc").is_none() && one(&mail.headers,"Bcc").is_none());
            assert_eq!(one(&mail.headers,"In-Reply-To").unwrap(),MID);
            assert_eq!(mail.ctype.mimetype,"text/plain");
            assert_eq!(mail.get_body_raw()?,"👍\r\n".as_bytes());
            assert_eq!(reaction(&raw,MID).is_some(),!plain);
        }
        assert_eq!(db.query_row("SELECT COUNT(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,2);
        Ok(())
    }
    #[test]
    fn participants_are_grouped_once_and_bound_to_account_and_immediate_parent()->Result<()>{
        let (_dir,store,db,inbox,sent)=profile()?;
        let id=mime::store_raw(&store,&db,source(LOCAL,PEER,MID,"Cc: third@other.test\r\n").as_bytes(),sent,Some(81),None,None)?;
        let other=store::folder(&db,Some(82),"Posteingang","inbox",None)?;
        let trash=store::folder(&db,Some(81),"Papierkorb","trash",None)?;
        for (i,(from,to,folder,account,emoji,reply)) in [
            (PEER,LOCAL,inbox,81,"👍",MID),(PEER,LOCAL,inbox,81,"👍",MID),
            ("third@other.test",LOCAL,inbox,81,"👍 😮",MID),("stranger@other.test",LOCAL,inbox,81,"😢",MID),
            (PEER,LOCAL,other,82,"😂",MID),(PEER,LOCAL,trash,81,"😢",MID),
            (PEER,"wrong@here.test",inbox,81,"👎",MID),(PEER,LOCAL,inbox,81,"🎉","<next@other.test>"),
            (LOCAL,PEER,inbox,81,"😢",MID),
        ].into_iter().enumerate(){
            let raw=format!("From: {from}\r\nTo: {to}\r\nMessage-ID: <{i}@other.test>\r\nReferences: {MID}\r\nIn-Reply-To: {reply}\r\n{PART}{emoji}\r\n");
            mime::store_raw(&store,&db,raw.as_bytes(),folder,Some(account),None,None)?;
        }
        let o=original(&store,&db,id)?;
        assert_eq!(o.preview["can_send"],false);
        let g=groups(&store,&db,&o,&AtomicBool::new(false))?;
        assert_eq!(g.len(),2,"{g:?}");
        assert_eq!(g[0]["emoji"],"👍");
        assert_eq!(g[0]["people"].as_object().unwrap().len(),2);
        assert_eq!(g[1]["emoji"],"😮");
        Ok(())
    }
    #[test]
    fn no_reactions_to_private_or_disallowed_sources()->Result<()>{
        let (_dir,store,mut db,inbox,_)=profile()?;
        for (i,(to,extra)) in [
            (LOCAL,"X-MS-Reactions: allow\r\nx-ms-reactions: Disallow\r\n"),
            (LOCAL,"Reply-To: stranger@other.test\r\n"),(LOCAL,"List-Id: group\r\n"),
            (PEER,"Bcc: me@here.test\r\n"),(LOCAL,"From: duplicate@here.test\r\n"),
            (LOCAL,"Auto-Submitted: auto-replied\r\n")
        ].into_iter().enumerate(){
            let raw=source(PEER,to,&format!("<{i}@other.test>"),extra);
            let id=mime::store_raw(&store,&db,raw.as_bytes(),inbox,Some(81),None,None)?;
            let info=command(&store,&mut db,&json!({"op":"read","id":id}),&AtomicBool::new(false))?;
            assert_ne!(info["preview"]["can_send"],true,"{extra}");
        }
        Ok(())
    }
}
