//! Write a new Unicode [MS-OXMSG] IPM.Note template. Do not copy the sender,
//! delivery state, Bcc, executable form metadata, receipt requests or mail IDs.
use super::{cfb::Node,writer,CHANGED};
use crate::{attachment_guard,compose,mime,security_providers,store::{n,s,Store}};
use anyhow::{ensure,Result};
use mailparse::{DispositionType,MailHeaderMap,ParsedMail};
use rusqlite::Connection;
use serde_json::{json,Value};
use std::path::Path;

const BAD:&str="Die Vorlage kann nicht als OFT gespeichert werden.";
#[derive(Default)]
struct Props { fields:Vec<(u32,u64)>, node:Node }
impl Props {
    fn number(&mut self,tag:u32,v:u32){self.fields.push((tag,u64::from(v)));}
    fn blob(&mut self,tag:u32,data:Vec<u8>)->Result<()> {
        // String property lengths include the omitted UTF-16 terminator.
        let len=data.len()+if tag&0xffff==0x001f {2}else{0};
        self.number(tag,u32::try_from(len)?);
        self.node.streams.insert(format!("__substg1.0_{tag:08X}"),data);
        Ok(())
    }
    fn text(&mut self,id:u16,text:&str)->Result<()> {
        if text.is_empty(){return Ok(())}
        ensure!(!text.contains('\0'),BAD);
        self.blob((u32::from(id)<<16)|0x1f,text.encode_utf16().flat_map(u16::to_le_bytes).collect())
    }
    fn finish(mut self,counts:Option<(u32,u32)>)->Node {
        let mut properties=vec![0;8];
        if let Some((r,a))=counts{
            for n in [r,a,r,a,0,0]{properties.extend_from_slice(&n.to_le_bytes());}
        }
        self.fields.sort_unstable_by_key(|(tag,_)|*tag);
        for (tag,value) in self.fields {
            properties.extend_from_slice(&tag.to_le_bytes());
            properties.extend_from_slice(&6u32.to_le_bytes());
            properties.extend_from_slice(&value.to_le_bytes());
        }
        self.node.streams.insert("__properties_version1.0".into(),properties);
        self.node
    }
}
struct Part {name:String,content_type:String,cid:String,bytes:Vec<u8>}
fn files(mail:&ParsedMail<'_>,ordinary_only:bool,parts:&mut Vec<Part>,depth:u8)->Result<()> {
    ensure!(depth<40,BAD);
    let disp=mail.get_content_disposition();
    let name=disp.params.get("filename").or_else(||mail.ctype.params.get("name"));
    let content_type=mail.ctype.mimetype.to_ascii_lowercase();
    if name.is_some() || disp.disposition==DispositionType::Attachment || (!content_type.starts_with("text/")&&!content_type.starts_with("multipart/")) {
        let cid=mail.headers.get_first_value("Content-ID").unwrap_or_default().trim_matches(['<','>']).to_owned();
        if ordinary_only && !cid.is_empty() && disp.disposition==DispositionType::Inline{return Ok(())}
        parts.push(Part{name:mime::clean_name(name.map(String::as_str).unwrap_or("Anhang")),content_type,cid,bytes:mail.get_body_raw()?});
    }else{
        for sub in &mail.subparts{files(sub,ordinary_only,parts,depth+1)?;}
    }
    Ok(())
}
fn build(form:&Value,parts:Vec<Part>,addresses:bool)->Result<Vec<u8>> {
    let mut msg=Props::default();
    msg.text(0x001a,"IPM.Note")?;
    let subject=s(form,"subject").replace(['\r','\n']," ");
    let body=s(form,"text").replace("\r\n","\n").replace('\n',"\r\n");
    let html=s(form,"html");
    ensure!(!subject.is_empty() || !body.is_empty() || !html.is_empty() || !parts.is_empty(),BAD);
    msg.text(0x0037,&subject)?;
    msg.text(0x0e1d,&subject)?;
    msg.text(0x1000,&body)?;
    if !html.is_empty(){msg.blob(0x10130102,html.as_bytes().to_owned())?;}
    msg.number(0x10160003,if html.is_empty(){1}else{3});
    msg.number(0x3fde0003,65001);
    msg.number(0x3ffd0003,65001);
    msg.number(0x340d0003,0x00040000);
    msg.number(0x0e070003,0x0009|if parts.is_empty(){0}else{0x10});
    msg.number(0x0e1b000b,u32::from(!parts.is_empty()));
    msg.number(0x00170003,match s(form,"importance"){"low"=>0,"high"=>2,_=>1});
    let mut nameid=Node::default();
    for stream in ["00020102","00030102","00040102"] {
        nameid.streams.insert(format!("__substg1.0_{stream}"),Vec::new());
    }
    msg.node.children.insert("__nameid_version1.0".into(),nameid);
    let mut recipients=0u32;
    if addresses {
        for (key,kind,display) in [("to",1,0x0e04),("cc",2,0x0e03)] {
            let mut shown=vec![];
            for address in compose::recipients(s(form,key))? {
                let mut r=Props::default();
                let email=address.email.to_string();
                let label=address.name.as_deref().unwrap_or(&email);
                r.text(0x5ff6,label)?;
                r.text(0x39ff,&email)?;
                r.number(0x30000003,recipients);r.number(0x0c150003,kind);
                r.number(0x0ffe0003,6);r.number(0x39000003,0);
                r.text(0x3001,label)?;r.text(0x3002,"SMTP")?;
                r.text(0x3003,&email)?;r.text(0x39fe,&email)?;
                r.blob(0x300b0102,format!("SMTP:{}\0",email.to_ascii_uppercase()).into_bytes())?;
                msg.node.children.insert(format!("__recip_version1.0_#{recipients:08X}"),r.finish(None));
                shown.push(label.to_owned());
                recipients+=1;
            }
            msg.text(display,&shown.join("; "))?;
        }
    }
    let count=u32::try_from(parts.len())?;
    for (i,p) in parts.into_iter().enumerate(){
        let mut a=Props::default();
        a.number(0x0e210003,i as u32);
        a.number(0x37050003,1);
        a.number(0x370b0003,u32::MAX);
        a.number(0x0e200003,u32::try_from(p.bytes.len())?);
        a.text(0x3707,&p.name)?;a.text(0x3704,&p.name)?;a.text(0x3001,&p.name)?;
        a.text(0x370e,&p.content_type)?;
        if !p.cid.is_empty(){
            a.text(0x3712,&p.cid)?;a.number(0x37140003,4);a.number(0x7ffe000b,1);
        }
        a.blob(0x37010102,p.bytes)?;
        msg.node.children.insert(format!("__attach_version1.0_#{i:08X}"),a.finish(None));
    }
    writer::write(msg.finish(Some((recipients,count))))
}
fn collect(db:&Connection,raw:&[u8],ordinary_only:bool,parts:&mut Vec<Part>)->Result<()> {
    if attachment_guard::enabled(db)?{
        let (verdict,_)=mime::inspect_forward(raw)?;
        ensure!(verdict==attachment_guard::Verdict::Clear,"{}",verdict.label());
    }
    files(&mailparse::parse_mail(raw)?,ordinary_only,parts,0)
}
pub(super) fn export(store:&Store,db:&Connection,a:&Value)->Result<Value>{
    let path=Path::new(s(a,"target"));
    ensure!(a["confirmed"]==true && path.extension().and_then(|v|v.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("oft")),
        "Bitte eine Datei mit der Endung .oft wählen.");
    let input=&a["form"];
    let mut form=json!({});
    for key in ["text","html","subject","inline_images","files","importance","to","cc"]{form[key]=input[key].clone();}
    let mut parts=Vec::new();
    if n(a,"id")>0 {
        let (_,digest,raw)=super::source(db,a)?;
        ensure!(s(a,"digest")==digest,CHANGED);
        let blocked:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)",[&digest],|r|r.get(0))?;
        ensure!(!blocked,"Vom Virenschutz gesperrt");
        collect(db,&raw,true,&mut parts)?;
    }
    // Normal draft assembly enforces existing file/inline checks. It only
    // formats bytes; it does not persist or enqueue a message.
    let account=json!({"name":"Sioni","email":"entwurf@localhost.invalid"});
    let raw=compose::build(store,db,&form,&account,true)?.0.formatted();
    collect(db,&raw,false,&mut parts)?;
    let bytes=build(&form,parts,a["recipients"]==true)?;
    security_providers::save_attachment(path,"Vorlage.oft",&bytes[..])?;
    Ok(json!(true))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn unicode_template_inert_and_no_hidden_recipients()->Result<()>{
        let form=json!({"subject":"Rechnung Ä🐱","text":"Preis 20 €","to":"to@example.test","cc":"cc@example.test","bcc":"hidden@example.test","html":"<b>Preis</b>"});
        for include in [true,false]{
            let bytes=build(&form,vec![Part{name:"Größe.txt".into(),content_type:"text/plain".into(),cid:"".into(),bytes:b"Size".to_vec()}],include)?;
            let raw=super::super::msg::convert(&bytes)?;
            let header=mime::headers(&raw)?;
            assert_eq!(header["subject"],form["subject"]);
            assert_eq!(header["recipient"],if include{"to@example.test"}else{""});
            assert_eq!(header["cc"],if include{"cc@example.test"}else{""});
            assert!(s(&header,"bcc").is_empty());
            let file=mime::private_file(&mailparse::parse_mail(&raw)?,0)?;
            assert_eq!(file,("Größe.txt".to_owned(),b"Size".to_vec()));
        }
        Ok(())
    }
}
