use crate::store::{n, Store};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{io::Read, path::Path};

const MEDIA_LIMIT: usize = 32 * 1024 * 1024;
const TEXT_LIMIT: usize = 512 * 1024;
// A WebP signature is the longest of the media headers we inspect.
const HEADER_LEN: usize = 12;

enum Format {
    Pdf,
    Image,
    Text(&'static str),
}

impl Format {
    fn identify(name: &str, media: &str, header: &[u8]) -> Result<Self> {
        ensure!(
            crate::protection::file_flags(name) == 0,
            "Für diesen Dateityp ist keine Vorschau verfügbar."
        );
        if header.starts_with(b"%PDF-") {
            return Ok(Self::Pdf);
        }
        if crate::images::raster_signature(header).is_some() {
            return Ok(Self::Image);
        }
        let ext = Path::new(name)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let label = match ext.as_str() {
            "html" | "htm" => "HTML-Quelltext",
            "txt" | "md" | "csv" | "log" | "json" | "xml" | "ics" | "vcf" => "Text",
            _ if media == "text/html" => "HTML-Quelltext",
            _ if matches!(
                media,
                "text/plain"
                    | "text/csv"
                    | "text/markdown"
                    | "application/json"
                    | "application/xml"
            ) =>
            {
                "Text"
            }
            _ => bail!("Diese Datei lässt sich nicht als Bild, PDF oder Text anzeigen."),
        };
        Ok(Self::Text(label))
    }

    fn length(&self, size: u64) -> Result<usize> {
        if matches!(self, Self::Text(_)) {
            return Ok(size.min(TEXT_LIMIT as u64) as usize);
        }
        ensure!(
            matches!(self, Self::Image) || size <= MEDIA_LIMIT as u64,
            "Die Datei ist für die Vorschau zu groß (maximal 32 MB)."
        );
        Ok(size as usize)
    }

    fn render(&self, bytes: &[u8], truncated: bool) -> Result<Value> {
        let mut result = match self {
            Self::Text(label) => {
                let text = decode_text(bytes, truncated)?;
                let mut result = json!({"kind":"text","label":label,"truncated":truncated});
                result["text"] = text.into_owned().into();
                return Ok(result);
            }
            Self::Pdf => json!({"kind":"pdf"}),
            Self::Image => {
                let format = crate::images::raster_type(bytes)
                    .context("Das Bild ist beschädigt oder hat ein unbekanntes Format.")?;
                json!({"kind":"image","mime":format!("image/{format}")})
            }
        };
        result["data"] = STANDARD.encode(bytes).into();
        Ok(result)
    }
}

fn decode_text(bytes: &[u8], truncated: bool) -> Result<std::borrow::Cow<'_, str>> {
    let text = if let Some((codec, bom)) = encoding_rs::Encoding::for_bom(bytes) {
        codec.decode_without_bom_handling(&bytes[bom..]).0
    } else {
        match std::str::from_utf8(bytes) {
            Ok(value) => std::borrow::Cow::Borrowed(value),
            Err(e) if truncated && e.error_len().is_none() => {
                std::borrow::Cow::Borrowed(std::str::from_utf8(&bytes[..e.valid_up_to()])?)
            }
            Err(_) => {
                encoding_rs::WINDOWS_1252
                    .decode_without_bom_handling(bytes)
                    .0
            }
        }
    };
    ensure!(
        !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\x0c')),
        "Diese Datei enthält Binärdaten und kann nicht als Text angezeigt werden."
    );
    Ok(text)
}

fn read_preview(name: &str, media: &str, mut reader: impl Read, size: u64) -> Result<Value> {
    let mut header = [0; HEADER_LEN];
    let prefix = size.min(HEADER_LEN as u64) as usize;
    reader.read_exact(&mut header[..prefix])?;
    let format = Format::identify(name, media, &header[..prefix])?;
    let len = format.length(size)?;
    let mut data = vec![0; len];
    data[..prefix].copy_from_slice(&header[..prefix]);
    reader
        .read_exact(&mut data[prefix..])
        .context("Die Anhangdatei konnte nicht vollständig gelesen werden.")?;
    let truncated = (len as u64) < size;
    if !truncated {
        let mut extra = [0];
        ensure!(
            reader.read(&mut extra)? == 0,
            "Der Anhang hat sich beim Lesen geändert. Bitte die Vorschau erneut öffnen."
        );
    }
    format.render(&data, truncated)
}

pub(crate) fn open(store: &Store, db: &Connection, args: &Value) -> Result<Value> {
    let id=n(args,"id");
    let (owner,name,media,data)=if let Some(part)=args.get("part") {
        let part=part.as_i64().filter(|p|*p>=0).context("Anhang fehlt.")?;
        let (name,data)=crate::openpgp::attachment(store,db,id,part)?;
        (id,name,String::new(),data)
    } else {
        let (name,path)=crate::mime::attach_path(store,db,id)?;
        let (owner,media):(i64,String)=db.query_row("SELECT a.message_id,a.content_type FROM attachments a JOIN messages m ON m.id=a.message_id WHERE a.id=? AND m.body_state='full'",[id],|r|Ok((r.get(0)?,r.get(1)?))).context("Der Anhang ist nicht lokal verfügbar.")?;
        (owner,name,media,crate::attachment_guard::read_file(&path)?)
    };
    let verdict=if args.get("part").is_some() {crate::attachment_guard::private_action(db,owner,&name,&data)?}
        else{crate::attachment_guard::for_action(db,owner,&name,&data)?};
    if verdict!=crate::attachment_guard::Verdict::Clear && args["reviewed"]!=true {
        return Ok(json!({"kind":"review","reason":verdict.label()}));
    }
    if matches!(name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str(),"docx"|"pptx"|"xlsx"){return Ok(json!({"kind":"office","xml":crate::studio16::xml(&data)?}));}
    let size=data.len() as u64;
    let media=media.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    read_preview(&name,&media,data.as_slice(),size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Seek};
    fn preview(name: &str, media: &str, data: &[u8]) -> Result<Value> {
        read_preview(name, media, data, data.len() as u64)
    }
    #[test]
    fn identifies_content_and_decodes_inert_text() -> Result<()> {
        let utf16 = [0xff, 0xfe, b'A', 0, 0xfc, 0];
        assert_eq!(preview("Notiz.txt", "", &utf16)?["text"], "Aü");
        assert_eq!(preview("Brief.txt", "", b"Gr\xfc\xdfe")?["text"], "Grüße");
        assert_eq!(
            preview("Beispiel.html", "", b"<title>Beispiel</title>")?["kind"],
            "text"
        );
        assert!(preview("kaputt.pdf", "application/pdf", b"kaputt").is_err());
        assert!(preview("falsch.txt", "text/plain", b"\0\x01").is_err());
        assert!(preview("Programm.exe", "text/plain", b"%PDF-1.7").is_err());
        Ok(())
    }
    #[test]
    fn reads_real_type_even_if_mime_or_suffix_says_text() -> Result<()> {
        let mut pdf = b"%PDF-1.7\n%".to_vec();
        pdf.resize(TEXT_LIMIT + 4096, b' ');
        let view = preview("Anhanganzeige.txt", "text/plain", &pdf)?;
        assert_eq!(view["kind"], "pdf");
        assert_eq!(STANDARD.decode(view["data"].as_str().unwrap())?, pdf);
        let mut header = Cursor::new(b"%PDF-1.7 abc");
        assert!(read_preview(
            "zu gross.txt",
            "text/plain",
            &mut header,
            (MEDIA_LIMIT + 1) as u64
        )
        .is_err());
        assert_eq!(header.stream_position()?, HEADER_LEN as u64);
        Ok(())
    }
    #[test]
    fn large_plain_text_reads_only_the_displayed_prefix() -> Result<()> {
        let data = vec![b'x'; TEXT_LIMIT + 100_000];
        let mut file = Cursor::new(&data);
        let value = read_preview(
            "Notiz.txt",
            "application/octet-stream",
            &mut file,
            data.len() as u64,
        )?;
        assert_eq!(value["text"].as_str().unwrap().len(), TEXT_LIMIT);
        assert_eq!(value["truncated"], true);
        assert_eq!(file.stream_position()?, TEXT_LIMIT as u64);
        Ok(())
    }
}
