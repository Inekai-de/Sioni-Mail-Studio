// IANA Time Zone Database (tzdata 2026c, public domain). Generated from TZif by
// python scripts/invitation_zones.py on a machine with current /usr/share/zoneinfo.
// Independent of the reader's locale. Ambiguous and nonexistent civil times
// never authorize an outbound message.
use std::{collections::HashMap, sync::OnceLock};
use serde::Deserialize;
use crate::invitations::property;
use chrono::NaiveDateTime;

#[derive(Deserialize)]
struct Zones {
    start:i64,end:i64,
    names:HashMap<String,usize>,
    sets:Vec<Vec<(i64,i64)>>
}
pub(super) fn resolve(zone:&str,wall:i64)->Option<i64>{
    static TABLE:OnceLock<Option<Zones>>=OnceLock::new();
    let data=TABLE.get_or_init(||serde_json::from_str(include_str!("invite_zones.json")).ok()).as_ref()?;
    if wall<data.start || wall>=data.end {return None;}
    let rules=data.sets.get(*data.names.get(zone)?)?;
    let mut found=None;
    for (i,&(from,offset)) in rules.iter().enumerate(){
        let utc=wall-offset;
        if utc>=from && rules.get(i+1).is_none_or(|(until,_)|utc<*until){
            if found.is_some(){return None;}
            found=Some(utc);
        }
    }
    found
}
fn moment(lines:&[String],key:&str)->Option<(String,i64)>{
    let mut values=lines.iter().filter_map(|line|property(line))
        .filter(|(k,_)|k.split(';').next().is_some_and(|v|v.eq_ignore_ascii_case(key)));
    let (head,raw)=values.next()?;
    if values.next().is_some(){return None;}
    let mut zone=None;
    let mut datetime=false;
    for part in head.split(';').skip(1){
        let (name,val)=part.split_once('=')?;
        if name.eq_ignore_ascii_case("TZID") && zone.is_none(){
            let name=if val.starts_with('"'){val.strip_prefix('"')?.strip_suffix('"')?}else{val};
            if name.is_empty() || name.contains('"'){return None;}
            zone=Some(name);
        }else if name.eq_ignore_ascii_case("VALUE")&&val.eq_ignore_ascii_case("DATE-TIME")&&!datetime{
            datetime=true;
        }else{return None;}
    }
    if let Some(zone)=zone {
        if raw.len()!=15 || raw.ends_with('Z'){return None;}
        let wall=NaiveDateTime::parse_from_str(raw,"%Y%m%dT%H%M%S").ok()?.and_utc().timestamp();
        return Some((format!("tz:{zone}"),resolve(zone,wall)?));
    }
    Some((if raw.ends_with('Z'){"utc"}else{"floating"}.to_owned(),super::invitation_time(raw)?))
}
pub(super) fn interval(lines:&[String])->Option<(i64,i64)>{
    let (a,start)=moment(lines,"DTSTART")?;
    let (b,end)=moment(lines,"DTEND")?;
    (a==b && start<end).then_some((start,end))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn zones_reject_folds_gaps_unknown_and_mixed_fields(){
        let test=|zone:&str,day:&str|{
            interval(&[format!("DTSTART;TZID={zone}:{day}T023000"),format!("DTEND;TZID={zone}:{day}T033000")])
        };
        assert_eq!(test("Europe/Berlin","20900704"),test("\"W. Europe Standard Time\"","20900704"));
        assert_eq!(test("Europe/Berlin","20900704").unwrap().0,super::super::invitation_time("20900704T003000Z").unwrap());
        assert_eq!(test("Europe/Berlin","20260329"),None);
        assert_eq!(test("Europe/Berlin","20261025"),None);
        assert_eq!(test("Etc/Unrecognized","20261025"),None);
        assert_eq!(interval(&["DTSTART;TZID=UTC:20900704T140000Z".into(),"DTEND:20900704T150000Z".into()]),None);
        assert_eq!(interval(&["DTSTART;TZID=UTC:20900704T140000".into(),"DTEND:20900704T150000Z".into()]),None);
    }
}
