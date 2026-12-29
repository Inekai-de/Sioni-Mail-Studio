//! CSV is a snapshot of addresses. Do not copy contact IDs, category rules,
//! child-list links or private notes into a file meant for other applications.
use super::*;
use std::path::Path;

const BAD: &str = "Bitte die E-Mail-Spalte und die Adressen in der CSV-Datei prüfen.";
const EMPTY: &str = "Keine E-Mail-Adressen vorhanden.";
const HEADER: [&str;2] = ["E-Mail-Adresse","Sioni-Escape"];

fn prefixed(address:&str)->bool{
    address.trim_start_matches(|c:char| c.is_control() || c.is_whitespace() || c=='\u{feff}')
        .starts_with(['=','+','-','@','＝','＋','－','＠'])
}

fn write(path:&Path,members:&Emails)->Result<Value>{
    ensure!(!members.is_empty(),EMPTY);
    let mut bytes=vec![0xef,0xbb,0xbf];
    {
        let mut writer=csv::WriterBuilder::new().delimiter(b';').terminator(csv::Terminator::CRLF)
            .quote_style(csv::QuoteStyle::Always).from_writer(&mut bytes);
        writer.write_record(HEADER)?;
        for address in members {
            // The marker avoids stripping a real apostrophe in an address
            // such as '+example@... when reading our own export back in.
            if prefixed(address) {
                writer.write_record([format!("'{address}").as_str(),"1"])?;
            }else{
                writer.write_record([address.as_str(),"0"])?;
            }
        }
        writer.flush()?;
    }
    crate::openpgp::write_file(path,&bytes)?;
    Ok(json!({"count":members.len()}))
}

fn header(key:&str)->bool{
    let key=key.trim().to_lowercase().replace(['-',' ','_','‑'],"");
    matches!(key.as_str(),"email"|"mail"|"emailadresse"|"emailaddress"|"emailadresse1"|
        "email1address"|"email1value"|"correoelectrónico"|"direccióndecorreoelectrónico"|
        "adressemail"|"adresseemail"|"courriel"|"indirizzoemail"|"endereçodeemail")
}

fn delimiter(line:&str)->u8{
    let mut quoted=false;
    for b in line.bytes() {
        match b {
            b'"'=>quoted=!quoted,
            b';'|b','|b'\t' if !quoted=>return b,
            _=>()
        }
    }
    b';'
}

fn read(path:&Path)->Result<Value>{
    let bytes=std::fs::read(path)?;
    let text=if bytes.starts_with(&[0xff,0xfe]) || bytes.starts_with(&[0xfe,0xff]){
        let (decoded,_,invalid)=encoding_rs::UTF_8.decode(&bytes);
        ensure!(!invalid,BAD);
        decoded
    }else{
        let (decoded,_,invalid)=encoding_rs::UTF_8.decode(&bytes);
        if invalid {
            let (fallback,_,invalid)=encoding_rs::WINDOWS_1252.decode(&bytes);
            ensure!(!invalid,BAD);
            fallback
        }else{decoded}
    };
    let mut text=text.trim_start_matches('\u{feff}').trim_start();
    let first=text.lines().next().context(EMPTY)?;
    let delim=if matches!(first,"sep=;"|"sep=,"|"sep=\t"){
        text=text.split_once('\n').context(EMPTY)?.1;
        first.as_bytes()[4]
    }else{delimiter(first)};
    let mut reader=csv::ReaderBuilder::new().has_headers(false).delimiter(delim)
        .trim(csv::Trim::All).from_reader(text.as_bytes());
    let mut members=Emails::new();
    let mut duplicate=0;
    let mut index=0;
    let mut escaped=false;
    for (i,row) in reader.records().enumerate() {
        let row=row.context(BAD)?;
        if i==0 {
            let cols=row.iter().enumerate().filter(|(_,key)|header(key)).map(|(i,_)|i).collect::<Vec<_>>();
            ensure!(cols.len()<=1,BAD);
            if let Some(&j)=cols.first(){
                index=j;
                escaped=row.iter().eq(HEADER);
                continue;
            }
            ensure!(row.len()==1,BAD);
        }
        let mut value=row.get(index).context(BAD)?;
        if value.is_empty(){continue;}
        if escaped {
            match row.get(1){
                Some("1")=>{
                    value=value.strip_prefix('\'').context(BAD)?;
                    ensure!(prefixed(value),BAD);
                }
                Some("0")=>{},
                _=>bail!(BAD),
            }
        }
        let address=normalize(value).context(BAD)?;
        if !members.insert(address){duplicate+=1;}
    }
    ensure!(!members.is_empty(),EMPTY);
    Ok(json!({"members":members,"duplicates":duplicate}))
}

pub(super) fn run(a:&Value)->Result<Value>{
    let path=Path::new(s(a,"path"));
    ensure!(path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("csv")),"Bitte eine CSV-Datei wählen.");
    if s(a,"op")=="import"{read(path)}else{write(path,&normalized(&a["members"])?)}
}
