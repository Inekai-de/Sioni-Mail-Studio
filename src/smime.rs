use crate::{compose, mime, openpgp, store::{self,n,s,Store}};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use lettre::Message;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json,Value};
use std::{fs,io::Write,path::Path};

#[cfg(windows)]
mod crypto {
    use super::*;
    use std::{ffi::c_void,ptr,slice};
    #[repr(C)] #[derive(Default)] struct Bytes { p:*mut u8, n:u32 }
    impl Bytes {
        fn copy(&self)->Vec<u8>{if self.p.is_null(){Vec::new()}else{unsafe{slice::from_raw_parts(self.p,self.n as usize).to_vec()}}}
    }
    impl Drop for Bytes {fn drop(&mut self){unsafe{sm_free(self.p.cast())}}}
    #[repr(C)] struct Input{p:*const u8,n:u32}
    extern "C" {
        fn sm_free(p:*mut c_void);
        fn sm_info(p:*const u8,n:u32,email:*mut u16,size:u32,flags:*mut u32)->u32;
        fn sm_list(cb:extern "C" fn(*const u8,u32,*mut c_void),ctx:*mut c_void)->u32;
        fn sm_import_own(path:*const u16)->u32;
        fn sm_sign(c:*const u8,cn:u32,p:*const u8,n:u32,out:*mut Bytes)->u32;
        fn sm_encrypt(c:*const Input,cn:u32,p:*const u8,n:u32,out:*mut Bytes)->u32;
        fn sm_decrypt(p:*const u8,n:u32,out:*mut Bytes)->u32;
        fn sm_verify(p:*const u8,n:u32,det:*const u8,dn:u32,out:*mut Bytes,cert:*mut Bytes,chain:*mut u32)->u32;
    }
    fn checked(rc:u32)->Result<()>{ensure!(rc==0,"Windows-Zertifikatsdienst meldet 0x{rc:08X}. {}",std::io::Error::from_raw_os_error(rc as i32));Ok(())}
    pub fn info(der:&[u8])->Result<Value>{
        let mut email=[0u16;1024];let mut flags=0;
        unsafe{checked(sm_info(der.as_ptr(),der.len() as u32,email.as_mut_ptr(),1024,&mut flags))?}
        let len=email.iter().position(|c|*c==0).unwrap_or(email.len());
        Ok(json!({"email":String::from_utf16_lossy(&email[..len]),"fingerprint":mime::digest(der),"sign":flags&1!=0,"encrypt":flags&2!=0}))
    }
    pub fn own()->Result<Vec<Vec<u8>>>{
        extern "C" fn add(p:*const u8,n:u32,ctx:*mut c_void){unsafe{(*(ctx as *mut Vec<Vec<u8>>)).push(slice::from_raw_parts(p,n as usize).to_vec())}}
        let mut all=Vec::new();unsafe{checked(sm_list(add,(&mut all as *mut Vec<Vec<u8>>).cast()))?;} Ok(all)
    }
    pub fn import(path:&Path)->Result<()>{
        use std::os::windows::ffi::OsStrExt;
        let wide:Vec<u16>=path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe{checked(sm_import_own(wide.as_ptr()))}
    }
    pub fn sign(c:&[u8],p:&[u8])->Result<Vec<u8>>{let mut out=Bytes::default();unsafe{checked(sm_sign(c.as_ptr(),c.len() as u32,p.as_ptr(),p.len() as u32,&mut out))?};Ok(out.copy())}
    pub fn encrypt(certs:&[Vec<u8>],p:&[u8])->Result<Vec<u8>>{
        let c:Vec<_>=certs.iter().map(|v|Input{p:v.as_ptr(),n:v.len() as u32}).collect();
        let mut out=Bytes::default();unsafe{checked(sm_encrypt(c.as_ptr(),c.len() as u32,p.as_ptr(),p.len() as u32,&mut out))?};Ok(out.copy())
    }
    pub fn decrypt(p:&[u8])->Result<Vec<u8>>{let mut out=Bytes::default();unsafe{checked(sm_decrypt(p.as_ptr(),p.len() as u32,&mut out))?};Ok(out.copy())}
    pub fn verify(p:&[u8],det:Option<&[u8]>)->Result<(Vec<u8>,Vec<u8>,bool)>{
        let mut out=Bytes::default();let mut cert=Bytes::default();let mut chain=0;
        unsafe {checked(sm_verify(p.as_ptr(),p.len() as u32,det.map_or(ptr::null(),|s|s.as_ptr()),det.map_or(0,|s|s.len() as u32),&mut out,&mut cert,&mut chain))?;}
        Ok((det.map_or_else(||out.copy(),|p|p.to_vec()),cert.copy(),chain!=0))
    }
}
#[cfg(not(windows))]
#[allow(unused_variables)]
mod crypto {
    use super::*;
    fn unavailable<T>()->Result<T>{bail!("S/MIME benötigt den Windows-Zertifikatsspeicher.")}
    pub fn own()->Result<Vec<Vec<u8>>>{unavailable()} pub fn info(c:&[u8])->Result<Value>{unavailable()}
    pub fn import(p:&Path)->Result<()>{unavailable()} pub fn sign(c:&[u8],p:&[u8])->Result<Vec<u8>>{unavailable()}
    pub fn encrypt(c:&[Vec<u8>],p:&[u8])->Result<Vec<u8>>{unavailable()} pub fn decrypt(p:&[u8])->Result<Vec<u8>>{unavailable()}
    pub fn verify(p:&[u8],d:Option<&[u8]>)->Result<(Vec<u8>,Vec<u8>,bool)>{unavailable()}
}
fn own_key(db:&Connection,a:&Value)->Result<Option<Vec<u8>>>{
    let pref=store::setting(db,&format!("smime_own_{}",n(a,"id")),Value::Null)?;
    let mut found=Vec::new();
    for der in crypto::own()?{
        let c=crypto::info(&der)?;
        if s(&c,"email").eq_ignore_ascii_case(s(a,"email")) && (c["sign"]==true||c["encrypt"]==true) && (pref.is_null()||pref==c["fingerprint"]){found.push(der);}
    }
    ensure!(found.len()<=1,"Mehrere passende Zertifikate gefunden. Wähle das eigene Zertifikat unter Einstellungen → S/MIME.");
    Ok(found.pop())
}
fn public_file(path:&Path)->Result<Vec<u8>>{
    ensure!(fs::metadata(path)?.len()<=1024*1024,"Die Zertifikatsdatei ist zu groß.");
    let bytes=fs::read(path)?;
    if bytes.starts_with(b"-----BEGIN CERTIFICATE-----"){
        let text=std::str::from_utf8(&bytes)?;
        let payload=text.trim().strip_prefix("-----BEGIN CERTIFICATE-----").and_then(|v|v.strip_suffix("-----END CERTIFICATE-----")).context("Unvollständiges PEM-Zertifikat.")?;
        return Ok(STANDARD.decode(payload.split_ascii_whitespace().collect::<String>())?);
    }
    Ok(bytes)
}
pub fn settings(db:&Connection,a:&Value,action:&str)->Result<Value>{
    let id=n(a,"account");let path=Path::new(s(a,"path"));
    match action{
        "smimeOwnImport"=>{ensure!(path.is_file(),"Zertifikatsdatei fehlt.");crypto::import(path)?;Ok(Value::Null)}
        "smimeCertInfo"|"smimeCertSave"=>{
            let der=public_file(path)?;let info=crypto::info(&der)?;
            ensure!(s(&info,"email").parse::<lettre::Address>().is_ok() && info["encrypt"]==true,"Kein gültiges Empfängerzertifikat für E-Mail-Verschlüsselung.");
            if action=="smimeCertSave"{
                ensure!(info["fingerprint"]==a["fingerprint"],"Die Zertifikatsdatei hat sich geändert.");
                db.execute("INSERT INTO smime_contacts(email,cert) VALUES(?,?) ON CONFLICT(email) DO UPDATE SET cert=excluded.cert",params![s(&info,"email"),der])?;
            }
            Ok(info)
        }
        "smimeForget"=>{db.execute("DELETE FROM smime_contacts WHERE email=? COLLATE NOCASE",[s(a,"email")])?;Ok(Value::Null)}
        "smimeBind"|"smimeKeys"=>{
            let account=if id>0 {store::account(db,id)?}else{Value::Null};
            let keys=crypto::own()?.iter().map(|der|crypto::info(der)).collect::<Result<Vec<_>>>()?;
            let valid:Vec<_>=keys.into_iter().filter(|v|s(v,"email").eq_ignore_ascii_case(s(&account,"email"))).collect();
            let key=format!("smime_own_{id}");
            if action=="smimeBind"{
                ensure!(id>0 && valid.iter().any(|v|v["fingerprint"]==a["fingerprint"]),"Dieses Zertifikat gehört nicht zum ausgewählten Postfach.");
                store::set(db,&key,&a["fingerprint"])?;
            }
            let mut q=db.prepare("SELECT cert FROM smime_contacts ORDER BY email")?;let mut rows=q.query([])?;let mut peers=vec![];
            while let Some(r)=rows.next()?{peers.push(crypto::info(r.get_ref(0)?.as_blob()?)?);}
            Ok(json!({"own":valid,"selected":store::setting(db,&key,Value::Null)?,"peers":peers}))
        }
        _=>bail!("Unbekannte Zertifikatsaktion.")
    }
}
pub fn kind(c:&mailparse::ParsedContentType)->&'static str{
    let t=c.mimetype.to_ascii_lowercase();
    match t.as_str(){
        "application/pkcs7-mime"|"application/x-pkcs7-mime"=>match c.params.get("smime-type").map(|s|s.to_ascii_lowercase()).as_deref(){Some("signed-data")=>"signed",Some("enveloped-data")|None=>"encrypted",_=>""},
        "multipart/signed" if c.params.get("protocol").is_some_and(|p|matches!(p.to_ascii_lowercase().as_str(),"application/pkcs7-signature"|"application/x-pkcs7-signature"))=>"detached",
        _=>""
    }
}
fn entity(typ:&str,der:&[u8])->Vec<u8>{
    let mut out=format!("Content-Type: application/pkcs7-mime; smime-type={typ}; name=\"smime.p7m\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"smime.p7m\"\r\n\r\n").into_bytes();
    for line in STANDARD.encode(der).as_bytes().chunks(76){out.extend_from_slice(line);out.extend_from_slice(b"\r\n");}
    out
}
pub fn outgoing(store:&Store,db:&Connection,mail:&Message,form:&Value,a:&Value,draft:bool)->Result<Vec<u8>>{
    let mode=s(form,"smime");
    if mode.is_empty(){return openpgp::outgoing(store,db,mail,form,a,draft);}
    ensure!(matches!(mode,"sign"|"encrypt"|"both") && s(form,"pgp").is_empty(),"Bitte eine Schutzart für diese Mail wählen.");
    let encrypt=mode!="sign";let sign=!draft && mode!="encrypt";
    let raw=mail.formatted(); if !sign && !encrypt {return Ok(raw);}
    let own=own_key(db,a)?.context("Für dieses Konto fehlt ein passendes eigenes Zertifikat mit privatem Schlüssel unter Einstellungen → S/MIME.")?;
    let (mut outer,mut inner)=openpgp::mail_parts(&raw)?;
    if sign {inner=entity("signed-data",&crypto::sign(&own,&inner)?);}
    if encrypt{
        ensure!(draft||s(form,"bcc").trim().is_empty(),"S/MIME kann weitere Empfänger im Umschlag erkennen lassen. Sende Blindkopien als eigene verschlüsselte Nachrichten.");
        let mut certs=vec![own];
        if !draft {for field in ["to","cc"]{for mb in compose::recipients(s(form,field))?{
            let addr=mb.email.to_string();if addr.eq_ignore_ascii_case(s(a,"email")){continue;}
            let der:Vec<u8>=db.query_row("SELECT cert FROM smime_contacts WHERE email=? COLLATE NOCASE",[&addr],|r|r.get(0)).optional()?.with_context(||format!("Für {addr} fehlt ein bestätigtes S/MIME-Zertifikat."))?;
            let c=crypto::info(&der)?;ensure!(c["encrypt"]==true && s(&c,"email").eq_ignore_ascii_case(&addr),"Das Zertifikat für {addr} ist für diese Nachricht ungültig.");
            if !certs.contains(&der){certs.push(der);}
        }}}
        inner=entity("enveloped-data",&crypto::encrypt(&certs,&inner)?);
    }
    outer.write_all(&inner)?;Ok(outer)
}
fn content(db:&Connection,m:&Value,raw:&[u8])->Result<(Vec<u8>,Value)>{
    use mailparse::MailHeaderMap;
    let outer=mailparse::parse_headers(raw)?.0;
    let senders=outer.get_all_values("From");
    let unambiguous=senders.len()==1 && mailparse::addrparse(&senders[0]).is_ok_and(|list|
        list.len()==1 && matches!(&list[0],mailparse::MailAddr::Single(addr) if addr.addr.eq_ignore_ascii_case(s(m,"sender"))));
    let mut payload=raw.to_vec();let mut signature=Value::Null;
    for _ in 0..4{
        let part=mailparse::parse_mail(&payload)?;
        match kind(&part.ctype){
            "encrypted"=>payload=crypto::decrypt(&part.get_body_raw()?).context("Entschlüsselung mit den eigenen Windows-Zertifikaten fehlgeschlagen")?,
            "signed"|"detached"=>{
                let (bytes,cert,trusted)=if kind(&part.ctype)=="detached"{
                    ensure!(part.subparts.len()==2,"Unvollständige S/MIME-Signatur.");
                    crypto::verify(&part.subparts[1].get_body_raw()?,Some(part.subparts[0].raw_bytes))
                        .or_else(|_|{let b=part.subparts[0].raw_bytes.strip_suffix(b"\r\n").unwrap_or(part.subparts[0].raw_bytes);crypto::verify(&part.subparts[1].get_body_raw()?,Some(b))})
                }else{crypto::verify(&part.get_body_raw()?,None)}.context("Die S/MIME-Signatur konnte nicht bestätigt werden")?;
                let c=crypto::info(&cert)?;
                let matched=trusted && unambiguous && !s(&c,"email").is_empty() && s(&c,"email").eq_ignore_ascii_case(s(m,"sender"));
                if matched && c["encrypt"]==true {db.execute("INSERT OR IGNORE INTO smime_contacts(email,cert) VALUES(?,?)",params![s(&c,"email"),cert])?;}
                signature=json!({"trusted":matched,"email":c["email"],"fingerprint":c["fingerprint"]});payload=bytes;
            }
            ""=>return Ok((payload,signature)),
            _=>unreachable!(),
        }
    }
    bail!("Zu viele verschachtelte S/MIME-Umschläge.")
}
pub fn read(store:&Store,db:&Connection,id:i64)->Result<Value>{
    let m=store::message(db,id)?;let raw=mime::bytes(store,&m)?;
    ensure!(!kind(&mailparse::parse_mail(&raw)?.ctype).is_empty(),"Diese Mail enthält keinen S/MIME-Umschlag.");
    let (bytes,sig)=content(db,&m,&raw)?;let mut v=mime::private_view(db,&mailparse::parse_mail(&bytes)?,id)?;
    v["smime_signature"]=sig;v["smime_opened"]=true.into();
    v["screening"]=crate::protection::private_screening(db,id,&m,&v)?;
    let policy=crate::images::content_policy(db,id)?;
    v["auto_images"]=(v["smime_signature"]["trusted"]==true && v["screening"]["warn"]!=true
        && policy["explicitly_trusted"]==true && policy["auto_images"]==true).into();
    Ok(v)
}
pub fn attachment(store:&Store,db:&Connection,m:&Value,raw:&[u8],index:i64)->Result<(String,Vec<u8>)>{
    let _=store;let (bytes,_)=content(db,m,raw)?;mime::private_file(&mailparse::parse_mail(&bytes)?,index)
}
