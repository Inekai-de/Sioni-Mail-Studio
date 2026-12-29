//! [MS-OXMSG] property streams -> ordinary MIME. Messages and read-only organizer items,
//! by-value attachments and nested messages are used. No Outlook automation.
use super::cfb::{self,Node};
use crate::mime;
use anyhow::{bail,ensure,Result};
use lettre::{Message,message::{Attachment, Mailbox, Mailboxes, MultiPart, SinglePart, header::ContentType}};
use mailparse::MailHeaderMap;
use std::time::{Duration,UNIX_EPOCH};

const INVALID:&str="Diese Outlook-Datei enthält keine unterstützte Nachricht.";
fn line(s:&str)->String {
    s.replace(char::is_control," ").split_whitespace().collect::<Vec<_>>().join(" ")
}
fn unicode(bytes:&[u8])->String {
    String::from_utf16_lossy(&bytes.chunks_exact(2)
        .map(|pair|u16::from_le_bytes([pair[0],pair[1]])).collect::<Vec<_>>())
        .trim_matches(['\0','\u{feff}']).to_owned()
}
pub(super) fn text(bytes:&[u8],page:u32)->String {
    if bytes.starts_with(&[0xff,0xfe]) || page==1200 {return unicode(bytes);}
    let encoding=match page {
        65001=>encoding_rs::UTF_8,
        932=>encoding_rs::SHIFT_JIS,
        936=>encoding_rs::GBK,
        950=>encoding_rs::BIG5,
        949=>encoding_rs::EUC_KR,
        28591=>encoding_rs::WINDOWS_1252,
        _ if bytes.starts_with(&[0xef,0xbb,0xbf]) || std::str::from_utf8(bytes).is_ok()=>encoding_rs::UTF_8,
        _=>encoding_rs::Encoding::for_label(format!("windows-{page}").as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252)
    };
    encoding.decode(bytes).0.trim_matches('\0').to_owned()
}
impl Node {
    // [MS-OXMSG] 2.2.3.2. Numeric named properties have file-specific tags.
    // Unknown property sets or incomplete maps do not invalidate the note.
    fn named_id(&self,set:u32,lid:u32)->Option<u16>{
        let map=&self.children.get("__nameid_version1.0")?.streams;
        let ids=map.get("__substg1.0_00020102")?;
        let entries=map.get("__substg1.0_00030102")?;
        let guid=uuid::Uuid::from_fields(set,0,0,&[192,0,0,0,0,0,0,70]).to_bytes_le();
        let data=entries.chunks_exact(8).find(|e|{
            let index=u16::from_le_bytes([e[4],e[5]]);
            if index&1!=0 || index<6 || e[..4]!=lid.to_le_bytes(){return false}
            let start=usize::from((index>>1)-3)*16;
            ids.get(start..start+16)==Some(&guid[..])
        })?;
        0x8000u16.checked_add(u16::from_le_bytes([data[6],data[7]]))
    }
    fn named_time(&self,offset:usize,set:u32,lid:u32)->Option<u64>{
        self.fixed(offset,(u32::from(self.named_id(set,lid)?)<<16)|0x40)
    }
    fn fixed(&self,header:usize,tag:u32)->Option<u64> {
        self.streams.get("__properties_version1.0")?.get(header..)?.chunks_exact(16)
            .find(|entry|entry[..4]==tag.to_le_bytes())
            .map(|entry|u64::from_le_bytes(entry[8..16].try_into().unwrap()))
    }
    fn string(&self,id:u16,page:u32)->String {
        if let Some(data)=self.streams.get(&format!("__substg1.0_{id:04x}001f")) {return unicode(data);}
        self.streams.get(&format!("__substg1.0_{id:04x}001e")).map(|d|text(d,page)).unwrap_or_default()
    }
    fn field(&self,ids:&[u16],page:u32)->String {
        ids.iter().map(|&id|line(&self.string(id,page))).find(|s|!s.is_empty()).unwrap_or_default()
    }
    fn mailbox(&self,display:u16,emails:&[u16],page:u32)->Option<Mailbox> {
        let name=self.field(&[display],page);
        let addr=emails.iter().find_map(|&id|self.field(&[id],page).parse::<lettre::Address>().ok())?;
        Some(Mailbox::new((!name.is_empty() && !name.eq_ignore_ascii_case(&addr.to_string())).then_some(name),addr))
    }
}
pub(super) fn convert(data:&[u8])->Result<Vec<u8>> {
    convert_node(cfb::read(data)?,0)
}
fn convert_node(mut root:Node,depth:usize)->Result<Vec<u8>> {
    ensure!(depth<=5,INVALID);
    let offset=if depth==0 {32} else {24};
    let page=root.fixed(offset,0x3ffd0003).unwrap_or(1252) as u32;
    let message_class=root.field(&[0x001a],page).to_ascii_lowercase();
    let family=|name:&str|message_class==name || message_class.strip_prefix(name).is_some_and(|suffix|suffix.starts_with('.'));
    let organizer=if message_class.is_empty() || family("ipm.note") || family("ipm.post") || family("report.ipm.note"){None}
        else if family("ipm.appointment") || family("ipm.schedule.meeting"){Some("Appointment")}
        else if family("ipm.contact"){Some("Contact")}
        else if family("ipm.stickynote"){Some("StickyNote")}
        else if family("ipm.task"){Some("Task")}else{bail!(INVALID)};
    let headers=root.string(0x007d,page);
    let transport=mailparse::parse_headers(headers.as_bytes()).ok();
    let header=|key:&str| transport.as_ref().and_then(|(h,_)|h.get_first_value(key)).map(|v|line(&v)).unwrap_or_default();
    let mut subject=root.field(&[0x0037,0x0e1d],page);
    if subject.is_empty() {subject=header("Subject");}
    let mut body=root.string(0x1000,page);
    let mut html=if let Some(bytes)=root.streams.remove("__substg1.0_10130102"){
        text(&bytes,root.fixed(offset,0x3fde0003).unwrap_or(page as u64) as u32)
    }else{root.string(0x1013,page)};
    if html.is_empty(){
        if let Some(data)=root.streams.remove("__substg1.0_10090102"){
            if body.is_empty(){body=super::rtf::decode(&data,page)?;}
            html=super::rtf::formatted(&data,page).unwrap_or_default();
        }
    }
    // Preserve visible contact/appointment fields as inert text. Never
    // transform a viewed Outlook item into a scheduled meeting or task.
    let html=if let Some(kind)=organizer {
        let mut lines=vec![];
        if kind=="Contact" {
            let display=root.field(&[0x3001],page);
            let name=if display.is_empty(){format!("{} {}",root.field(&[0x3a06],page),root.field(&[0x3a11],page)).trim().to_owned()}else{display};
            if subject.is_empty(){subject=name.clone();}
            lines.push(name);
            for tag in [0x3a16,0x3a17,0x3a08,0x3a1c,0x3a09,0x3003] {lines.push(root.field(&[tag],page));}
            for lid in [0x8083,0x8093,0x80a3]{
                if let Some(tag)=root.named_id(0x00062004,lid){
                    let address=root.field(&[tag],page);
                    if !lines.contains(&address){lines.push(address);}
                }
            }
        } else if kind=="Appointment" || kind=="Task" {
            let appointment=kind=="Appointment";
            let stamps=if appointment{
                if let Some(tag)=root.named_id(0x00062002,0x8208){lines.push(root.field(&[tag],page));}
                [root.named_time(offset,0x00062002,0x820d).or_else(||root.fixed(offset,0x00600040)),
                 root.named_time(offset,0x00062002,0x820e).or_else(||root.fixed(offset,0x00610040))]
            }else{
                [root.named_time(offset,0x00062003,0x8105),None]
            };
            for stamp in stamps.into_iter().flatten().filter(|x|*x!=0) {
                if let Some(d)=chrono::DateTime::from_timestamp(
                    (stamp/10_000_000) as i64-11_644_473_600,0){
                    lines.push(d.format(if appointment{"%Y-%m-%d %H:%M UTC"}else{"%Y-%m-%d"}).to_string());
                }
            }
        }
        let visible=lines.into_iter().filter(|x|!x.is_empty()).collect::<Vec<_>>().join("\n");
        if !visible.is_empty(){
            body=format!("{visible}\n\n{body}");
            if html.is_empty(){html}else{
                let escaped=visible.replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;");
                format!("<pre>{escaped}</pre>{html}")
            }
        }else{html}
    }else{html};
    ensure!(!subject.is_empty() || !body.is_empty() || !html.is_empty() ||
        root.children.keys().any(|k|k.starts_with("__attach_version1.0_")),INVALID);
    let from=root.mailbox(0x0c1a,&[0x5d01,0x0c1f],page)
        .or_else(||root.mailbox(0x0042,&[0x5d02,0x0065],page))
        .or_else(||header("From").parse().ok());
    let mut from_name=root.field(&[0x0c1a,0x0042],page);
    if from_name.is_empty(){from_name=header("From");}
    let from=from.unwrap_or_else(||Mailbox::new((!from_name.is_empty()).then_some(from_name),
        "unknown@outlook.invalid".parse().unwrap()));
    let mut message=Message::builder()
        .envelope(lettre::address::Envelope::new(None,vec![from.email.clone()])?)
        .from(from).keep_bcc().subject(subject);
    if let Some(kind)=organizer {
        use lettre::message::header::{HeaderName,HeaderValue};
        message=message.raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("X-Sioni-Outlook-Object"),kind.into()));
    }
    let mut mid=root.field(&[0x1035],page);
    if mid.is_empty(){mid=header("Message-ID");}
    if mime::valid_message_id(&mid) && mid.is_ascii(){message=message.message_id(Some(mid));}
    if let Ok(reply)=header("Reply-To").parse::<Mailbox>(){message=message.reply_to(reply);}
    let seconds=root.fixed(offset,0x00390040).or_else(||root.fixed(offset,0x0e060040))
        .and_then(|time|(time/10_000_000).checked_sub(11_644_473_600))
        .or_else(||mailparse::dateparse(&header("Date")).ok()?.try_into().ok());
    if let Some(secs)=seconds.filter(|s|*s<=253402300799) {
        if let Some(now)=UNIX_EPOCH.checked_add(Duration::from_secs(secs)){message=message.date(now);}
    }
    let mut recipients:[Vec<Mailbox>;3]=Default::default();
    let html_lower=html.to_ascii_lowercase();
    let mut related=MultiPart::related().singlepart(SinglePart::html(html));
    let mut files=vec![];
    for (name,mut n) in std::mem::take(&mut root.children) {
        if name.starts_with("__recip_version1.0_"){
            let kind=n.fixed(8,0x0c150003).unwrap_or(1) as u32;
            if let Some(address)=n.mailbox(0x3001,&[0x39fe,0x3003],page){
                if (1..=3).contains(&kind){recipients[kind as usize-1].push(address);}
            }
        } else if name.starts_with("__attach_version1.0_"){
            let mut filename=mime::clean_name(&n.field(&[0x3707,0x3704,0x3001],page));
            let (bytes,ty)=if let Some(data)=n.streams.remove("__substg1.0_37010102"){
                let media=n.field(&[0x370e],page).to_ascii_lowercase();
                let mime=if media.contains('/') && media.bytes().all(|c|c.is_ascii_alphanumeric() || b"/.+-_".contains(&c)) &&
                    !media.starts_with("multipart/") && !media.starts_with("message/") {media}
                else {mime_guess::from_path(&filename).first_or_octet_stream().to_string()};
                (data,ContentType::parse(&mime).unwrap_or(ContentType::parse("application/octet-stream")?))
            } else if let Some(child)=n.children.remove("__substg1.0_3701000d") {
                filename=mime::clean_name(&format!("{}.eml",filename.trim_end_matches(".msg")));
                (convert_node(child,depth+1)?,ContentType::parse("message/rfc822")?)
            } else {
                bail!("Ein verknüpfter oder eingebetteter OLE-Anhang kann nicht als Datei übernommen werden.");
            };
            let cid=n.field(&[0x3712],page);
            let cid=cid.trim_matches(['<','>']);
            if !html_lower.is_empty() && !cid.is_empty() && cid.len()<=250 &&
                cid.bytes().all(|c|c.is_ascii_alphanumeric()||b"._-+@".contains(&c)) &&
                crate::images::raster_type(&bytes).is_some() && html_lower.contains(&format!("cid:{}",cid.to_ascii_lowercase())) {
                related=related.singlepart(Attachment::new_inline_with_name(cid.into(),filename).body(bytes,ty));
            }else{
                files.push(Attachment::new(filename).body(bytes,ty));
            }
        }
    }
    for (index,(key,display)) in [("To",0x0e04),("Cc",0x0e03),("Bcc",0x0e02)].into_iter().enumerate(){
        if recipients[index].is_empty(){
            for field in [header(key),root.field(&[display],page).replace(';',",")] {
                if let Ok(items)=field.parse::<Mailboxes>() {
                    recipients[index].extend(items);
                    if !recipients[index].is_empty(){break;}
                }
            }
        }
        for item in recipients[index].drain(..) {
            message=match index {0=>message.to(item),1=>message.cc(item),_=>message.bcc(item)};
        }
    }
    let mut parts=if html_lower.is_empty(){
        MultiPart::mixed().singlepart(SinglePart::plain(body))
    }else{
        let alternatives=MultiPart::alternative().singlepart(SinglePart::plain(body)).multipart(related);
        MultiPart::mixed().multipart(alternatives)
    };
    for attachment in files {parts=parts.singlepart(attachment);}
    Ok(message.multipart(parts)?.formatted())
}
