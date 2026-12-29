// Do not commit partial downloads as complete messages. Only plain inline text
// is eligible. No HTML, signed containers, forwarded messages or attachments.
use super::*;
use imap_proto::types::{BodyStructure, ContentEncoding, SectionPath};
fn part(b: &BodyStructure<'_>, path: Vec<u32>) -> Option<(Vec<u32>, String, u32)> {
    if path.len() > 8 {
        return None;
    }
    match b {
        BodyStructure::Multipart { common, bodies, .. }
            if common.disposition.is_none()
                && ["mixed", "alternative", "related"]
                    .iter()
                    .any(|k| common.ty.subtype.eq_ignore_ascii_case(k)) =>
        {
            bodies.iter().enumerate().find_map(|(i, b)| {
                let mut p = path.clone();
                p.push(i as u32 + 1);
                part(b, p)
            })
        }
        BodyStructure::Text { common, other, .. }
            if common.ty.subtype.eq_ignore_ascii_case("plain")
                && other.octets <= 1024 * 1024
                && common
                    .disposition
                    .as_ref()
                    .is_none_or(|d| d.ty.eq_ignore_ascii_case("inline") && d.params.is_none()) =>
        {
            let mut cs = "us-ascii";
            for (k, v) in common.ty.params.iter().flatten() {
                if k.eq_ignore_ascii_case("charset") {
                    cs = v
                } else if k.to_ascii_lowercase().starts_with("name") {
                    return None;
                }
            }
            if !cs
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            {
                return None;
            }
            let enc = match other.transfer_encoding {
                ContentEncoding::Base64 => "base64",
                ContentEncoding::QuotedPrintable => "quoted-printable",
                ContentEncoding::SevenBit => "7bit",
                ContentEncoding::EightBit => "8bit",
                _ => return None,
            };
            Some((if path.is_empty(){vec![1]}else{path},format!("Content-Type: text/plain; charset={cs}\r\nContent-Transfer-Encoding: {enc}\r\n\r\n"),other.octets))
        }
        _ => None,
    }
}
pub(super) fn fetch<S: std::io::Read + std::io::Write>(
    client: &mut imap::Session<S>,
    m: &Value,
) -> Result<Option<Vec<u8>>> {
    let uid = s(m, "uid").parse::<u32>()?;
    let meta = client.uid_fetch(uid.to_string(), "(UID BODYSTRUCTURE BODY.PEEK[HEADER])")?;
    let Some(f) = meta.iter().find(|f| f.uid == Some(uid)) else {
        return Ok(None);
    };
    let Some((path, header, len)) = f.bodystructure().and_then(|b| part(b, vec![])) else {
        return Ok(None);
    };
    let mid = s(m, "message_id");
    if mid.is_empty()
        || mid.contains(['\n', '\r'])
        || s(
            &mime::headers(f.header().unwrap_or_default())?,
            "message_id",
        )
        .trim()
            != mid.trim()
    {
        return Ok(None);
    }
    let number = path
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".");
    let data = client.uid_fetch(
        uid.to_string(),
        format!("(UID BODY.PEEK[{number}]<0.1048576>)"),
    )?;
    let Some(bytes) = data
        .iter()
        .find(|f| f.uid == Some(uid))
        .and_then(|f| f.section(&SectionPath::Part(path, None)))
    else {
        return Ok(None);
    };
    if bytes.len() != len as usize {
        return Ok(None);
    }
    let mut buf = format!("Message-ID: {mid}\r\n{header}").into_bytes();
    buf.extend_from_slice(bytes);
    Ok(Some(buf))
}

#[test]
fn text_wire18() -> Result<()> {
    use std::io::{Read, Write};
    struct Wire(std::collections::VecDeque<u8>, Vec<u8>);
    impl Read for Wire {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = out.len().min(self.0.len());
            for x in &mut out[..n] {
                *x = self.0.pop_front().unwrap()
            }
            Ok(n)
        }
    }
    impl Write for Wire {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.1.extend_from_slice(data);
            if self.1.ends_with(b"\r\n") {
                let line = String::from_utf8(std::mem::take(&mut self.1)).unwrap();
                let tag = line.split_whitespace().next().unwrap();
                let h = "Message-ID: <text@example.org>\r\n\r\n";
                let content = if line.contains("BODYSTRUCTURE") {
                    format!("* 1 FETCH (UID 42 BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 5 1)(\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" 500000) \"MIXED\") BODY[HEADER] {{{}}}\r\n{h})\r\n",h.len())
                } else if line.contains("UID FETCH") {
                    assert!(line.contains("BODY.PEEK[1]"));
                    String::from("* 1 FETCH (UID 42 BODY[1]<0> {5}\r\nHallo)\r\n")
                } else {
                    String::new()
                };
                self.0
                    .extend(format!("{content}{tag} OK completed\r\n").bytes())
            }
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut client = imap::Client::new(Wire(b"* OK test\r\n".to_vec().into(), vec![]));
    client.read_greeting()?;
    let mut session = client.login("test", "local").map_err(|e| e.0)?;
    let bytes = fetch(
        &mut session,
        &json!({"uid":"42","message_id":"<text@example.org>"}),
    )?
    .unwrap();
    assert_eq!(mailparse::parse_mail(&bytes)?.get_body()?, "Hallo");
    assert!(fetch(
        &mut session,
        &json!({"uid":"42","message_id":"<other@example.org>"})
    )?
    .is_none());
    Ok(())
}
