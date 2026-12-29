//! Read-only LDAPv3 over implicit TLS. No referral chasing, server-defined
//! filters, credential persistence, or remote directory writes.
use crate::store::{self, s};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap, io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::atomic::{AtomicBool, Ordering}, time::{Duration, Instant}
};
use zeroize::Zeroizing;

const SETTING: &str = "ldaps_address_book";
const BAD: &str = "Ungültige LDAP-Antwort.";
const OFF: &str = "LDAP-Suche abgebrochen.";
const BIND: &str = "LDAP-Anmeldung abgelehnt. Bitte Zugangsdaten prüfen.";
const TLS: &str = "Keine sichere LDAP-Verbindung. Bitte Servername und Zertifikat prüfen.";
const REQUEST: &str = "LDAP-Suche fehlgeschlagen. Bitte Suchbasis und Leserechte prüfen.";
const SERVER: &str = "Bitte einen Servernamen ohne Pfad und einen gültigen Port eingeben.";
const MAX_RESULTS: usize = 200;

fn config(a: &Value) -> Result<Value> {
    let host = s(a,"host").trim();
    let port = a["port"].as_u64().unwrap_or(0);
    ensure!((1..=65535).contains(&port) && !host.is_empty() && host.len()<=253
        && host.split('.').all(|label| !label.is_empty() && label.len()<=63 &&
            !label.starts_with('-') && !label.ends_with('-') &&
            label.bytes().all(|c|c.is_ascii_alphanumeric() || c==b'-')), SERVER);
    let base=s(a,"base").trim();
    let user=s(a,"user").trim();
    ensure!([base,user].iter().all(|v|v.len()<=2048 && !v.chars().any(char::is_control)),REQUEST);
    Ok(json!({"host":host,"port":port,"base":base,"user":user}))
}

pub fn command(db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    match s(a,"op") {
        "settings" => return store::setting(db,SETTING,json!({})),
        "remove" => {
            db.execute("DELETE FROM settings WHERE key=?",[SETTING])?;
            return Ok(Value::Null)
        }
        "search" => {}
        _ => bail!(REQUEST),
    }
    crate::inbox_focus::require_online(db)?;
    ensure!(!store::on(&store::setting(db,"demo_mode",json!(false))?),"Demoprofil ist offline.");
    let cfg=config(a)?;
    let term=s(a,"query").trim();
    ensure!((2..=128).contains(&term.chars().count()) && !term.chars().any(char::is_control),
        "Bitte 2 bis 128 Zeichen für die LDAP-Suche eingeben.");
    let user=s(&cfg,"user");
    let password=s(a,"password");
    ensure!(user.is_empty()==password.is_empty() && password.len()<=4096,
        "Anmeldename und Passwort zusammen eingeben oder beide leer lassen.");
    ensure!(!c.load(Ordering::Relaxed),OFF);
    let host=s(&cfg,"host");
    let addr=(host,cfg["port"].as_u64().unwrap() as u16);
    let start=Instant::now();
    let stream=addr.to_socket_addrs().context(SERVER)?.take(12)
        .take_while(|_|start.elapsed()<Duration::from_secs(12))
        .find_map(|addr|TcpStream::connect_timeout(&addr,Duration::from_secs(5)).ok())
        .context("LDAP-Server nicht erreichbar.")?;
    stream.set_read_timeout(Some(Duration::from_secs(12)))?;
    stream.set_write_timeout(Some(Duration::from_secs(12)))?;
    let connector=native_tls::TlsConnector::builder().min_protocol_version(Some(native_tls::Protocol::Tlsv12))
        .build().context(TLS)?;
    let mut tls=connector.connect(host,stream).map_err(|_|anyhow::anyhow!(TLS))?;
    let result=lookup(&mut tls, user,password,s(&cfg,"base"),term,c)?;
    if a["remember"]==true { store::set(db,SETTING,&cfg)?; }
    Ok(result)
}

// Restricted BER encoding for Bind, Search and Unbind (RFC 4511 sections 4.2–4.5).
fn header(tag:u8,n:usize)->Vec<u8>{
    if n<128 {vec![tag,n as u8]}
    else if n<256 {vec![tag,0x81,n as u8]}
    else {vec![tag,0x82,(n>>8) as u8,n as u8]}
}
fn tlv(tag:u8,v:&[u8])->Vec<u8>{
    let mut p=header(tag,v.len());p.extend_from_slice(v);p
}
fn octets(text:&str)->Vec<u8>{tlv(4,text.as_bytes())}
fn bind(user:&str,pass:&str)->Zeroizing<Vec<u8>>{
    // Do not create additional unprotected copies of the password.
    let fields=[vec![2,1,3],octets(user),header(0x80,pass.len())].concat();
    let bind_header=header(0x60,fields.len()+pass.len());
    let mut p=Zeroizing::new(header(0x30,3+bind_header.len()+fields.len()+pass.len()));
    p.reserve(3+bind_header.len()+fields.len()+pass.len());
    p.extend_from_slice(&[2,1,1]);p.extend(bind_header);p.extend(fields);p.extend_from_slice(pass.as_bytes());
    p
}
fn search(base:&str,term:&str)->Vec<u8>{
    // Substring values are literal octets, never an interpolated LDAP filter.
    let mut any=Vec::new();
    for field in ["cn","displayName","givenName","sn","mail"] {
        let substr=tlv(0x30,&tlv(0x81,term.as_bytes()));
        any.extend(tlv(0xa4,&[octets(field),substr].concat()));
    }
    let filter=tlv(0xa0,&[tlv(0x87,b"mail"),tlv(0xa1,&any)].concat());
    let attrs=tlv(0x30,&[octets("cn"),octets("displayName"),octets("mail")].concat());
    let body=[octets(base),vec![10,1,2,10,1,0,2,2,0,MAX_RESULTS as u8,2,1,12,1,1,0],filter,attrs].concat();
    tlv(0x30,&[vec![2,1,2],tlv(0x63,&body)].concat())
}
fn byte(r:&mut impl Read)->Result<u8>{
    let mut b=[0];r.read_exact(&mut b).context(BAD)?;Ok(b[0])
}
fn length(r:&mut impl Read)->Result<usize>{
    let b=byte(r)?;
    if b<128{return Ok(b as usize)}
    ensure!((129..=132).contains(&b),BAD);
    let mut n=0usize;
    for _ in 0..b-128 {n=(n<<8)|byte(r)? as usize;}
    Ok(n)
}
fn take<'a>(input:&mut &'a [u8],tag:u8)->Result<&'a[u8]>{
    ensure!(byte(input)?==tag,BAD);
    let n=length(input)?;
    ensure!(n<=input.len(),BAD);
    let (a,b)=input.split_at(n);*input=b;Ok(a)
}
fn response(r:&mut impl Read,id:u8)->Result<Vec<u8>>{
    ensure!(byte(r)?==0x30,BAD);
    let n=length(r)?;
    ensure!((5..=1024*1024).contains(&n),BAD);
    let mut bytes=vec![0;n];r.read_exact(&mut bytes).context(BAD)?;
    let mut slice=bytes.as_slice();
    ensure!(take(&mut slice,2)?==[id] && !slice.is_empty(),BAD);
    Ok(slice.to_vec())
}
fn status(mut bytes:&[u8])->Result<u8>{
    let code=take(&mut bytes,10)?;
    ensure!(code.len()==1,BAD);
    take(&mut bytes,4)?;take(&mut bytes,4)?;
    Ok(code[0])
}
fn entry(mut data:&[u8],rows:&mut BTreeMap<String,String>)->Result<bool>{
    take(&mut data,4)?;
    let mut fields=take(&mut data,0x30)?;
    let mut name=String::new();
    let mut addresses=Vec::new();
    while !fields.is_empty(){
        let mut pair=take(&mut fields,0x30)?;
        let key=take(&mut pair,4)?;
        let mut values=take(&mut pair,0x31)?;
        while !values.is_empty(){
            let Ok(value)=std::str::from_utf8(take(&mut values,4)?) else {continue};
            let v=value.trim();
            if v.is_empty() || v.len()>512 || v.chars().any(char::is_control){continue}
            if key.eq_ignore_ascii_case(b"displayName") || (name.is_empty() && key.eq_ignore_ascii_case(b"cn")) {
                name=v.to_owned()
            } else if key.eq_ignore_ascii_case(b"mail") && store::valid_email(v) && v.parse::<lettre::Address>().is_ok(){
                addresses.push(v.to_lowercase());
                if addresses.len()>MAX_RESULTS{break}
            }
        }
    }
    for addr in addresses {
        if rows.len()==MAX_RESULTS && !rows.contains_key(&addr){return Ok(true)}
        rows.entry(addr).or_insert_with(||name.clone());
    }
    Ok(false)
}
fn lookup(stream:&mut (impl Read+Write), user:&str, password:&str, base:&str, term:&str,c:&AtomicBool)->Result<Value>{
    stream.write_all(&bind(user,password)).context(BIND)?;
    let msg=response(stream,1)?;
    ensure!(status(take(&mut msg.as_slice(),0x61)?)?==0,BIND);
    stream.write_all(&search(base,term)).context(REQUEST)?;
    let start=Instant::now();
    let mut rows=BTreeMap::new();
    let mut partial=false;
    for _ in 0..=MAX_RESULTS+32 {
        ensure!(!c.load(Ordering::Relaxed),OFF);
        ensure!(start.elapsed()<Duration::from_secs(25),REQUEST);
        let wire=response(stream,2)?;
        let mut data=wire.as_slice();
        match data[0] {
            0x64 => {partial|=entry(take(&mut data,0x64)?,&mut rows)?;}
            0x73 => {take(&mut data,0x73)?;partial=true;} // No credentials sent to referrals.
            0x65 => {
                match status(take(&mut data,0x65)?)? {
                    0=>{}, 3|4|11=>partial=true, _=>bail!(REQUEST)
                }
                let _=stream.write_all(&[0x30,5,2,1,3,0x42,0]);
                let results=rows.into_iter().map(|(email,name)|json!({"email":email,"name":name})).collect::<Vec<_>>();
                return Ok(json!({"results":results,"partial":partial}));
            }
            _=>bail!(BAD)
        }
    }
    bail!(REQUEST)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn ber_checks_lengths_tags_and_ids()->Result<()>{
        for n in [0,127,128,255,256,512,8192]{
            let block=tlv(4,&vec![0;n]);
            assert_eq!(take(&mut block.as_slice(),4)?.len(),n);
        }
        for b in [&[48,128][..],&[48,0x84,255,255,255,255],&[48,5,2,1,2,0,0],&[48,5,2,1,1]]{
            assert!(response(&mut &b[..],1).is_err());
        }
        let bytes=bind("user",&"x".repeat(256));
        let mut buf=take(&mut bytes.as_slice(),0x30)?;
        assert_eq!(take(&mut buf,2)?,[1]);
        let mut b=take(&mut buf,0x60)?;
        assert_eq!(take(&mut b,2)?,[3]);
        assert_eq!(take(&mut b,4)?,b"user");
        assert_eq!(take(&mut b,128)?.len(),256);
        Ok(())
    }
    #[test]
    fn endpoint_rejects_credentials_paths_and_ambiguous_hosts(){
        for name in ["ldaps://corp","host:636","alice@domain","host/path","a b","a..b","-x","..",""]{
            assert!(config(&json!({"host":name,"port":636})).is_err());
        }
        let cfg=config(&json!({"host":"directory.example","port":636,"user":"me","password":"private"})).unwrap();
        assert_eq!(cfg.get("password"),None);
        assert!(config(&json!({"host":"localhost","port":0})).is_err());
    }
    #[test]
    fn ldap_literals_and_display_addresses()->Result<()>{
        let term="Müller (*)";
        let bytes=search("dc=example",term);
        assert_eq!(bytes.windows(term.len()).filter(|b|*b==term.as_bytes()).count(),5);
        let attr=|k:&str,v:&str|tlv(0x30,&[octets(k),tlv(0x31,&octets(v))].concat());
        let attrs=tlv(0x30,&[attr("cn","Sample"),attr("displayName","Test User"),attr("mail","user@example.net"),
            attr("MAIL","USER@example.net"),attr("mail","bad\nname@example.net")].concat());
        let mut rows=BTreeMap::new();
        entry(&[octets("cn=1"),attrs].concat(),&mut rows)?;
        assert_eq!(rows.len(),1);assert_eq!(rows["user@example.net"],"Test User");
        Ok(())
    }
}
