// Local collision evidence only. Incoming recurring requests still need a
// manual answer. Unknown recurrence syntax never becomes a reason to decline.
use super::*;
use chrono::{Datelike,Days,NaiveDate};
use std::collections::{BTreeMap,HashSet};

#[derive(Clone,PartialEq)]
enum Zone { Local, Fixed(i32), Named(String) }
impl Zone {
    fn stamp(&self,t:NaiveDateTime)->Option<i64>{
        match self {
            Self::Local=>Local.from_local_datetime(&t).single().map(|d|d.timestamp()),
            Self::Fixed(offset)=>Some(t.and_utc().timestamp()-i64::from(*offset)),
            Self::Named(name)=>zones::resolve(name,t.and_utc().timestamp()),
        }
    }
}

fn props<'a>(lines:&'a [String],key:&str)->Vec<(&'a str,&'a str)>{
    lines.iter().filter_map(|line|invitations::property(line))
        .filter(|(k,_)|k.split(';').next().is_some_and(|x|x.eq_ignore_ascii_case(key))).collect()
}
fn zone(head:&str,day:bool,default:&Zone)->Option<Zone>{
    let mut name=None;
    let mut typed=false;
    for field in head.split(';').skip(1){
        let (k,v)=field.split_once('=')?;
        if !typed && k.eq_ignore_ascii_case("VALUE") && v.eq_ignore_ascii_case(if day{"DATE"}else{"DATE-TIME"}){
            typed=true;
        }else if !day && k.eq_ignore_ascii_case("TZID") && name.is_none(){
            let v=if v.starts_with('"'){v.strip_prefix('"')?.strip_suffix('"')?}else{v};
            if v.is_empty() || v.contains('"'){return None;}
            name=Some(Zone::Named(v.to_owned()));
        }else{return None;} // Includes RANGE=THISANDFUTURE.
    }
    Some(name.unwrap_or_else(||default.clone()))
}
fn midnight(d:NaiveDate)->Option<NaiveDateTime>{d.and_hms_opt(0,0,0)}
fn compact(raw:&str,day:bool)->Option<NaiveDateTime>{
    if day && raw.len()==8 {return midnight(NaiveDate::parse_from_str(raw,"%Y%m%d").ok()?);}
    if day || raw.len()!=15 {return None;}
    NaiveDateTime::parse_from_str(raw,"%Y%m%dT%H%M%S").ok()
}
fn slot(head:&str,raw:&str,day:bool,base:&Zone)->Option<i64>{
    let z=zone(head,day,base)?;
    if let Some(utc)=raw.strip_suffix('Z'){
        if day || head.to_ascii_uppercase().contains(";TZID="){return None;}
        return Zone::Fixed(0).stamp(compact(utc,false)?);
    }
    z.stamp(compact(raw,day)?)
}
struct Span {
    start:NaiveDateTime, end:NaiveDateTime, zone:Zone, day:bool,
}
impl Span{
    fn read(row:&Value,lines:&[String])->Option<Self>{
        let day=on(&row["all_day"]);
        let parse=|key:&str,raw:&str|->Option<(NaiveDateTime,Zone)>{
            let z=match props(lines,key).as_slice(){
                []=>Zone::Local,
                [(head,original)]=>{
                    let z=zone(head,day,&Zone::Local)?;
                    if z!=Zone::Local && transfer::idate(original)!=raw{return None;}
                    z
                },
                _=>return None,
            };
            if day{return Some((midnight(NaiveDate::parse_from_str(raw,"%Y-%m-%d").ok()?)?,z));}
            if let Ok(t)=DateTime::parse_from_rfc3339(raw){
                if z!=Zone::Local{return None;}
                return Some((t.naive_local(),Zone::Fixed(t.offset().local_minus_utc())));
            }
            let t=NaiveDateTime::parse_from_str(raw,"%Y-%m-%dT%H:%M:%S")
                .or_else(|_|NaiveDateTime::parse_from_str(raw,"%Y-%m-%dT%H:%M")).ok()?;
            Some((t,z))
        };
        let (start,zone)=parse("DTSTART",s(row,"start"))?;
        let end=if day && s(row,"end").is_empty() && props(lines,"DURATION").is_empty(){
            start.checked_add_days(Days::new(1))?
        }else{
            let (end,z)=parse("DTEND",s(row,"end"))?;
            if z!=zone{return None;}
            end
        };
        (start<end).then_some(Self{start,end,zone,day})
    }
    fn interval(&self,t:NaiveDateTime)->Option<(i64,i64)>{
        let a=self.zone.stamp(t)?;
        let b=self.zone.stamp(t.checked_add_signed(self.end-self.start)?)?;
        (a<b).then_some((a,b))
    }
}
#[derive(Clone,Copy,PartialEq)]
enum Frequency { Daily, Weekly, Monthly, Yearly }
struct Rule {
    freq:Frequency,step:i64,count:Option<u32>,until:Option<i64>,week_start:i64,
    weekdays:Vec<(i32,i64)>,monthdays:Vec<i32>,months:Vec<i32>,positions:Vec<i32>,
}
fn weekday(v:&str)->Option<i64>{
    ["MO","TU","WE","TH","FR","SA","SU"].iter().position(|x|*x==v).map(|d|d as i64)
}
fn dow(d:NaiveDate)->i64{i64::from(d.weekday().num_days_from_monday())}
fn numbers(raw:Option<&str>,min:i32,max:i32)->Option<Vec<i32>>{
    let Some(raw)=raw else{return Some(vec![]);};
    raw.split(',').map(|x|x.parse::<i32>().ok().filter(|v|*v!=0 && (min..=max).contains(v))).collect()
}
impl Rule{
    fn parse(raw:&str,span:&Span)->Option<Self>{
        let raw=raw.to_ascii_uppercase();
        let mut fields=BTreeMap::new();
        for p in raw.strip_prefix("RRULE:").unwrap_or(&raw).split(';'){
            let (key,value)=p.split_once('=')?;
            if value.is_empty() || fields.insert(key,value).is_some(){return None;}
        }
        let freq=match fields.remove("FREQ")?{
            "DAILY"=>Frequency::Daily,"WEEKLY"=>Frequency::Weekly,
            "MONTHLY"=>Frequency::Monthly,"YEARLY"=>Frequency::Yearly,_=>return None,
        };
        let step=fields.remove("INTERVAL").unwrap_or("1").parse::<i64>().ok()?;
        let count=fields.remove("COUNT").map(str::parse::<u32>).transpose().ok()?;
        let until=if let Some(limit)=fields.remove("UNTIL"){
            if count.is_some(){return None;}
            Some(slot("UNTIL",limit,span.day,&span.zone)?)
        }else{None};
        let week_start=weekday(fields.remove("WKST").unwrap_or("MO"))?;
        let months=numbers(fields.remove("BYMONTH"),1,12)?;
        let monthdays=numbers(fields.remove("BYMONTHDAY"),-31,31)?;
        let positions=numbers(fields.remove("BYSETPOS"),-31,31)?;
        let mut weekdays=Vec::new();
        if let Some(days)=fields.remove("BYDAY"){
            for part in days.split(','){
                if !part.is_ascii() || part.len()<2{return None;}
                let (n,d)=part.split_at(part.len()-2);
                let ord=if n.is_empty(){0}else{
                    if freq!=Frequency::Monthly && !(freq==Frequency::Yearly && !months.is_empty()){return None;}
                    n.parse::<i32>().ok().filter(|x|*x!=0 && (-5..=5).contains(x))?
                };
                weekdays.push((ord,weekday(d)?));
            }
        }
        if !fields.is_empty() || step<=0 || count==Some(0) ||
            freq==Frequency::Weekly && !monthdays.is_empty() ||
            !positions.is_empty() && (freq!=Frequency::Monthly || weekdays.is_empty() && monthdays.is_empty()) ||
            freq==Frequency::Yearly && months.is_empty() && (!weekdays.is_empty() || !monthdays.is_empty()){
            return None;
        }
        Some(Self{freq,step,count,until,week_start,weekdays,monthdays,months,positions})
    }
    fn filter(&self,d:NaiveDate,last:i32)->bool{
        let day=d.day() as i32;
        (self.monthdays.is_empty() || self.monthdays.contains(&day) || self.monthdays.contains(&(day-last-1)))
        && (self.weekdays.is_empty() || self.weekdays.iter().any(|&(n,w)|w==dow(d) &&
            (n==0 || n==(day-1)/7+1 || n==-((last-day)/7+1))))
    }
    fn matches(&self,d:NaiveDate,base:NaiveDate)->bool{
        let days=(d-base).num_days();
        let years=i64::from(d.year()-base.year());
        let index=match self.freq{
            Frequency::Daily=>days,
            Frequency::Weekly=>(days+(dow(base)-self.week_start).rem_euclid(7))/7,
            Frequency::Monthly=>years*12+i64::from(d.month())-i64::from(base.month()),
            Frequency::Yearly=>years,
        };
        if index%self.step!=0 || !self.months.is_empty() && !self.months.contains(&(d.month() as i32))
            || self.freq==Frequency::Yearly && self.months.is_empty() && d.month()!=base.month(){return false;}
        if self.weekdays.is_empty() && self.monthdays.is_empty(){
            return match self.freq{
                Frequency::Daily=>true,Frequency::Weekly=>dow(d)==dow(base),
                _=>d.day()==base.day(),
            };
        }
        let last=(28..=31).rev().find(|&n|d.with_day(n).is_some()).unwrap_or(28);
        if !self.filter(d,last as i32){return false;}
        if self.positions.is_empty(){return true;}
        let dates=(1..=last).filter_map(|n|d.with_day(n)).filter(|&t|self.filter(t,last as i32)).collect::<Vec<_>>();
        let rank=dates.iter().position(|&t|t==d).unwrap_or_default() as i32;
        self.positions.contains(&(rank+1)) || self.positions.contains(&(rank-dates.len() as i32))
    }
}

// Do not inspect reminder subcomponents for DTSTART, STATUS or other fields.
// A cancellation of one occurrence can legitimately omit its new DTSTART.
fn component(row:&Value)->Option<Vec<String>>{
    let raw=s(row,"ical_raw");
    if raw.is_empty(){return Some(vec![]);}
    let mut lines=Vec::new();
    let mut part=false;
    let mut complete=false;
    let mut depth=0u32;
    for line in transfer::unfolded(raw){
        let Some((head,val))=invitations::property(&line) else{continue;};
        if head.eq_ignore_ascii_case("BEGIN") && val.eq_ignore_ascii_case("VEVENT"){
            if part || complete{return None;}
            part=true;continue;
        }
        if !part{continue;}
        if head.eq_ignore_ascii_case("BEGIN"){depth+=1;}
        else if head.eq_ignore_ascii_case("END"){
            if val.eq_ignore_ascii_case("VEVENT"){
                if depth!=0{return None;}
                part=false;complete=true;
            }else{depth=depth.checked_sub(1)?;}
        }else if depth==0{lines.push(line);}
    }
    if !complete || ["RRULE","UID","RECURRENCE-ID","STATUS","TRANSP","X-MICROSOFT-CDO-BUSYSTATUS",
        "DTSTART","DTEND"].iter().any(|key|props(&lines,key).len()>1){return None;}
    Some(lines)
}
fn occupied(row:&Value,lines:&[String],rules:&conflict_rules::Rules)->bool{
    if on(&row["inactive"]) || !matches!(value(lines,"STATUS").to_ascii_uppercase().as_str(),""|"CONFIRMED"){return false;}
    let status=match s(row,"show_as"){
        "busy"=>"BUSY".to_owned(),"oof"=>"OOF".to_owned(),
        "" if !value(lines,"TRANSP").eq_ignore_ascii_case("TRANSPARENT")=>
            value(lines,"X-MICROSOFT-CDO-BUSYSTATUS").to_ascii_uppercase(),
        _=>return false,
    };
    // Birthdays and unmarked whole-day notes do not authorize a decline.
    status=="OOF" || !rules.absence_only && (status=="BUSY" || status.is_empty() && !on(&row["all_day"]))
}
fn family(events:&[Value],start:i64,end:i64,rules:&conflict_rules::Rules)->Option<bool>{
    let mut head=None;
    let mut detached=Vec::new();
    for row in events{
        let lines=component(row)?;
        if props(&lines,"RECURRENCE-ID").is_empty(){
            if head.replace((row,lines)).is_some(){return None;}
        }else{detached.push((row,lines));}
    }
    let (row,lines)=head?;
    if on(&row["inactive"]) || value(&lines,"STATUS").eq_ignore_ascii_case("CANCELLED"){return Some(false);}
    let raw=s(row,"recurrence");
    let single=raw.is_empty() && detached.is_empty() && props(&lines,"RDATE").is_empty() &&
        props(&lines,"EXDATE").is_empty();
    if raw.is_empty() && !props(&lines,"RRULE").is_empty(){return None;}
    if !single && events.iter().any(|e|on(&e["invited"])){return None;}
    let busy=occupied(row,&lines,rules);
    let span=Span::read(row,&lines)?;
    let hit=|(a,b):(i64,i64)|a<end && b>start;
    if single{return Some(busy && hit(span.interval(span.start)?));}
    let mut excluded=HashSet::new();
    for (name,list) in props(&lines,"EXDATE"){
        for date in list.split(','){excluded.insert(slot(name,date,span.day,&span.zone)?);}
    }
    // A replacement always suppresses the old slot, even if it is now free,
    // moved outside the search window or cancelled. Match its original ID
    // against the pre-exclusion series, never against its new display date.
    let mut overrides=BTreeMap::new();
    for (child,fields) in detached{
        let (name,rid)=*props(&fields,"RECURRENCE-ID").first()?;
        let original=slot(name,rid,span.day,&span.zone)?;
        let replacement=if occupied(child,&fields,rules){
            let moved=Span::read(child,&fields)?;
            hit(moved.interval(moved.start)?)
        }else{false};
        if overrides.insert(original,replacement).is_some(){return None;}
    }
    let mut additional=Vec::new();
    for (name,list) in props(&lines,"RDATE"){
        for date in list.split(','){
            let t=compact(date.trim_end_matches('Z'),span.day)?;
            if slot(name,date,span.day,&span.zone)?!=span.zone.stamp(t)?{return None;}
            additional.push(t);
        }
    }
    let conflicts=|t:NaiveDateTime|->Option<bool>{
        let id=span.zone.stamp(t)?;
        if excluded.contains(&id){return Some(false);}
        if let Some(replacement)=overrides.get(&id){return Some(*replacement);}
        Some(busy && hit(span.interval(t)?))
    };
    let rule=if raw.is_empty(){None}else{Some(Rule::parse(raw,&span)?)};
    if let Some(r)=&rule{
        if !r.matches(span.start.date(),span.start.date()) || r.until.is_some_and(|stop|
            span.zone.stamp(span.start).is_none_or(|first|first>stop)){return None;}
    }
    for t in additional{if conflicts(t)?{return Some(true);}}
    let Some(r)=rule else{return conflicts(span.start);};
    // COUNT includes cancelled and moved slots. Without COUNT, jump straight
    // to the dates that could meet the requested interval (plus moved slots).
    let duration=(span.end-span.start).num_seconds();
    let mut first=start-duration;
    let mut last=end;
    for (&id,&replacement) in &overrides{
        if replacement {first=first.min(id);last=last.max(id);}
    }
    let date=|ts|DateTime::from_timestamp(ts,0).map(|d|d.date_naive());
    let base=span.start.date();
    let mut d=if r.count.is_some(){base}else{base.max(date(first-86400)?)};
    let limit=date(last+86400)?;
    let mut count=0u32;
    // Very large imported ranges, inconsistent dates or an unknown time zone
    // are not reliable evidence. Leave these cases for a manual decision.
    if (limit-d).num_days()>100000{return None;}
    while d<=limit{
        if r.matches(d,base){
            let t=d.and_time(span.start.time());
            if let Some(stop)=r.until{if span.zone.stamp(t)?>stop{break;}}
            if conflicts(t)?{return Some(true);}
            count+=1;
            if r.count==Some(count){break;}
        }
        d=d.succ_opt()?;
    }
    Some(false)
}

pub(super) fn collision(db:&Connection,start:i64,end:i64,rules:&conflict_rules::Rules)->Result<bool>{
    // Match the calendar worker's family key so a copied/imported series in a
    // different book cannot suppress an instance in the original calendar.
    let rows=store::rows(db,"SELECT e.id,e.uid,e.start,e.end,e.recurrence,e.show_as,e.all_day,e.ical_raw,e.local_calendar,
        coalesce(e.series_origin,e.local_calendar,0) AS origin,i.account,i.organizer,
        (i.account IS NOT NULL OR h.account IS NOT NULL) AS invited,
        (coalesce(i.cancelled,0) OR coalesce(h.cancelled,0)
         OR EXISTS(SELECT 1 FROM declined_invites d WHERE d.event=e.id)
         OR EXISTS(SELECT 1 FROM followed_invites d WHERE d.event=e.id)) AS inactive
        FROM events e LEFT JOIN meeting_inbox i ON i.event=e.id LEFT JOIN meeting_hosts h ON h.event=e.id
        WHERE NOT EXISTS(SELECT 1 FROM dav_links d WHERE d.item=e.id AND d.kind='events')",[])?;
    let mut groups=BTreeMap::new();
    for row in rows{
        let uid=s(&row,"uid");
        let key=(n(&row,"local_calendar"),n(&row,"origin"),n(&row,"account"),
            s(&row,"organizer").to_owned(),uid.to_owned(),if uid.is_empty(){n(&row,"id")}else{0});
        groups.entry(key).or_insert_with(Vec::new).push(row);
    }
    // Expand the tested window by the opposite side of the appointment buffer.
    // Half-open bounds allow adjacent meetings even across a DST transition.
    let from=start-i64::from(rules.after)*60;
    let until=end+i64::from(rules.before)*60;
    Ok(groups.values().any(|group|family(group,from,until,rules)==Some(true)))
}
