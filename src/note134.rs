use crate::{
    mime,
    store::{s, Store},
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use html5ever::{
    tendril::StrTendril,
    tokenizer::{BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer},
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::cell::RefCell;
#[derive(Default)]
struct Content {
    hidden: usize,
    html: String,
    images: Vec<(String, String)>,
}
#[derive(Default)]
struct Note(RefCell<Content>);
fn escape(t: &str) -> String {
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
impl TokenSink for Note {
    type Handle = ();
    fn process_token(&self, t: Token, _: u64) -> TokenSinkResult<()> {
        let mut v = self.0.borrow_mut();
        match t {
            Token::TagToken(t) => {
                let name = t.name.as_ref();
                let start = t.kind == TagKind::StartTag;
                if matches!(
                    name,
                    "head"
                        | "style"
                        | "script"
                        | "title"
                        | "noscript"
                        | "iframe"
                        | "svg"
                        | "object"
                ) {
                    if start {
                        v.hidden += 1
                    } else {
                        v.hidden = v.hidden.saturating_sub(1)
                    }
                } else if v.hidden == 0 {
                    if matches!(
                        name,
                        "b" | "strong"
                            | "u"
                            | "em"
                            | "i"
                            | "ul"
                            | "ol"
                            | "li"
                            | "p"
                            | "div"
                            | "br"
                            | "h1"
                            | "h2"
                            | "h3"
                            | "blockquote"
                            | "table"
                            | "tr"
                            | "td"
                    ) {
                        v.html += &format!("<{}{name}>", if start { "" } else { "/" });
                    } else if name == "img" && start {
                        if let Some(src) = t.attrs.iter().find(|a| a.name.local.as_ref() == "src") {
                            let cid = src.value.to_lowercase();
                            if let Some(k) = cid.strip_prefix("cid:") {
                                if let Some(index) = v.images.iter().position(|(id, _)| id == k) {
                                    v.html += &format!("<img src=\"name:img{index}\" />");
                                }
                            }
                        }
                    }
                }
            }
            Token::CharacterTokens(t) if v.hidden == 0 => v.html += &escape(&t),
            _ => (),
        }
        TokenSinkResult::Continue
    }
}
pub fn prepare(store: &Store, db: &Connection, id: i64, v: &mut Value) -> Result<Value> {
    let mail = mime::details(store, db, id)?;
    let raw = s(&mail, "body_html");
    ensure!(
        !raw.is_empty() && raw.len() <= 2_000_000,
        "Keine passende HTML-Nachricht. Bitte die Textübertragung verwenden."
    );
    let sink = Note::default();
    if let Some(cids) = mail["cids"].as_object() {
        for (k, u) in cids {
            let uri = u.as_str().unwrap_or("");
            if ["png", "jpeg", "gif"]
                .iter()
                .any(|t| uri.starts_with(&format!("data:image/{t};base64,")))
            {
                sink.0.borrow_mut().images.push((k.clone(), uri.to_owned()));
            }
        }
    }
    let q = BufferQueue::default();
    q.push_back(StrTendril::from_slice(raw));
    let parser = Tokenizer::new(sink, Default::default());
    let _ = parser.feed(&q);
    parser.end();
    let content = parser.sink.0.into_inner();
    let mut images = vec![];
    let mut size = 0;
    for (i, (_, uri)) in content.images.iter().enumerate() {
        if content.html.contains(&format!("src=\"name:img{i}\"")) {
            size += uri.len();
            ensure!(
                size <= 12000000,
                "Zu viele Bilddaten für eine OneNote-Seite."
            );
            images.push(json!({"name":format!("img{i}"),"uri":uri}));
        }
    }
    let data = json!({"html":format!("<!DOCTYPE html><html><head><title>{}</title></head><body>{}</body></html>",escape(s(v,"title")),content.html),"images":images});
    v["pictureCount"] = json!(images.len());
    v["richPreview"] = json!(content.html);
    v["revision"] = mime::digest(data.to_string().as_bytes()).into();
    Ok(data)
}
pub fn multipart(data: &Value) -> Result<(String, Vec<u8>)> {
    let boundary = uuid::Uuid::new_v4().simple().to_string();
    let mut bytes=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"Presentation\"\r\nContent-Type: text/html; charset=utf-8\r\n\r\n{}\r\n",s(data,"html")).into_bytes();
    for image in data["images"].as_array().context("Bilddaten")? {
        let (mime, encoded) = s(image, "uri")
            .strip_prefix("data:")
            .and_then(|u| u.split_once(";base64,"))
            .context("Bildformat")?;
        ensure!(
            matches!(mime, "image/png" | "image/jpeg" | "image/gif"),
            "Bildformat"
        );
        bytes.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\nContent-Type: {mime}\r\n\r\n",s(image,"name")).as_bytes());
        bytes.extend(STANDARD.decode(encoded)?);
        bytes.extend(b"\r\n");
    }
    bytes.extend(format!("--{boundary}--\r\n").as_bytes());
    Ok((boundary, bytes))
}
#[test]
fn inert_note134() {
    let q = BufferQueue::default();
    q.push_back(StrTendril::from_slice(
        "<b onclick='x'>A</b><script>hidden</script><img src='https://invalid'><img src='cid:a'>",
    ));
    let sink = Note::default();
    sink.0.borrow_mut().images.push(("a".into(), "".into()));
    let parser = Tokenizer::new(sink, Default::default());
    let _ = parser.feed(&q);
    parser.end();
    assert_eq!(
        parser.sink.0.into_inner().html,
        "<b>A</b><img src=\"name:img0\" />"
    );
    let (boundary, b) = multipart(
        &json!({"html":"<p>X</p>","images":[{"name":"img0","uri":"data:image/png;base64,QUJD"}]}),
    )
    .unwrap();
    assert!(String::from_utf8(b)
        .unwrap()
        .ends_with(&format!("ABC\r\n--{boundary}--\r\n")));
}
