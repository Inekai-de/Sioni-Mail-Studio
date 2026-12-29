import ICAL from "./ical.min.js";

function parseTime(value) {
  const full = value.length === 16 ? value + ":00" : value;
  return ICAL.Time.fromString(full);
}
function day(d) {
  return [
    d.getFullYear(),
    String(d.getMonth() + 1).padStart(2, "0"),
    String(d.getDate()).padStart(2, "0"),
  ].join("-");
}
function availability(row,comp) {
  if(row.invitation_declined) return "free";
  if(["free","busy","tentative","oof","workingElsewhere"].includes(row.show_as))return row.show_as;
  const property=k=>String(comp?.getFirstPropertyValue(k)||"").toUpperCase();
  const status=property("x-microsoft-cdo-busystatus");
  if(status==="WORKINGELSEWHERE")return "workingElsewhere";
  if(status==="FREE"||property("transp")==="TRANSPARENT")return "free";
  if(status==="OOF")return "oof";
  if(status==="TENTATIVE"||property("status")==="TENTATIVE")return "tentative";
  return "busy";
}
const occupied=status=>status!=="free" && status!=="workingElsewhere";
function isPrivate(row,comp) {
  return row.calendar_private==null
    ? ["PRIVATE","CONFIDENTIAL"].includes(String(comp?.getFirstPropertyValue("class")||"").trim().toUpperCase())
    : !!row.calendar_private;
}
function presentation(row,comp) {
  const showAs=availability(row,comp);
  const busy=occupied(showAs);
  if(row.shared)return {showAs:busy?"busy":"free",busy,inPerson:false,participants:""};
  const participants=[row.meeting_addresses,row.meeting_organizer,row.invitation_organizer,
    JSON.parse(row.metadata||"{}").participant_search];
  for(const name of ["organizer","attendee"])for(const p of comp.getAllProperties(name)) {
    participants.push(p.getParameter("cn"),String(p.getFirstValue()||"").replace(/^mailto:/i,""));
  }
  const inPerson= row.in_person==null
    ? String(comp.getFirstPropertyValue("x-sioni-in-person")||"").toUpperCase()==="TRUE"
    : !!row.in_person;
  const meetingType=row.meeting_type||String(comp.getFirstPropertyValue("x-sioni-meeting-type")||"").toLowerCase();
  return {showAs,busy,inPerson,meetingType,calendarPrivate:isPrivate(row,comp),declined:!!row.invitation_declined,participants:participants.filter(Boolean).join(" ")};
}
function component(row, calendar) {
  const comp = row.ical_raw
    ? ICAL.Component.fromString(row.ical_raw)
    : new ICAL.Component("vevent");
  calendar.addSubcomponent(comp);
  if (row.meeting_cancelled)
    comp.updatePropertyWithValue("status", "CANCELLED");
  comp.updatePropertyWithValue("uid", row.uid || "local-" + row.id);
  comp.updatePropertyWithValue("summary", row.title);
  for (const [name, val] of [
    ["dtstart", row.start],
    ["dtend", row.end],
  ]) {
    if (!val) {
      comp.removeAllProperties(name);
      continue;
    }
    const old = comp.getFirstPropertyValue(name);
    const normalized = val.length === 16 ? val + ":00" : val;
    if (!old || old.toString() !== normalized) {
      const t = parseTime(val);
      if (old && !t.isDate && !val.endsWith("Z")) t.zone = old.zone;
      comp.updatePropertyWithValue(name, t);
    }
  }
  if (row.end) comp.removeAllProperties("duration");
  comp.removeAllProperties("rrule");
  if (row.recurrence)
    comp.addPropertyWithValue(
      "rrule",
      ICAL.Recur.fromString(row.recurrence.replace(/^RRULE:/i, "")),
    );
  return comp;
}
function alarms(row, comp, begin, finish) {
  const start = begin.toJSDate().getTime(),
    end = finish.toJSDate().getTime();
  if (row.reminder_minutes !== null && row.reminder_minutes !== undefined) {
    const local = row.reminder_minutes < 0 ? [] : [{ due: start - row.reminder_minutes * 60000, slot: start + ":local" }];
    return withSecond(local);
  }
  function withSecond(items) {
    if (Number.isInteger(row.second_minutes) && row.second_minutes >= 0) {
      const due = start - row.second_minutes * 60000;
      if (!items.some(item => item.due === due)) items.push({due, slot: start + ":second:" + row.second_minutes});
    }
    return items;
  }
  const result = [];
  for (const [index, alarm] of comp.getAllSubcomponents("valarm").entries()) {
    if (
      (alarm.getFirstPropertyValue("action") || "").toUpperCase() !== "DISPLAY"
    )
      continue;
    const property = alarm.getFirstProperty("trigger"),
      trigger = property?.getFirstValue();
    if (!trigger) continue;
    const relative = property.type === "duration";
    const due = relative
      ? ((property.getParameter("related") || "START").toUpperCase() === "END"
          ? end
          : start) +
        trigger.toSeconds() * 1000
      : trigger.toJSDate().getTime();
    if (!Number.isFinite(due)) continue;
    const key = (relative ? start : "absolute") + ":" + index + ":" + due;
    const occurrence = relative
      ? start
      : comp.getFirstPropertyValue("dtstart").toJSDate().getTime();
    result.push({ due, slot: key, begin: occurrence });
    const repeats = Number(alarm.getFirstPropertyValue("repeat") || 0),
      duration = alarm.getFirstPropertyValue("duration")?.toSeconds?.() * 1000;
    if (repeats > 0 && repeats <= 20 && duration > 0)
      for (let n = 1; n <= repeats; n++)
        result.push({
          due: due + n * duration,
          slot: key + ":" + n,
          begin: occurrence,
        });
  }
  return withSecond(result);
}
const zoneFormats = new Map();
function instant(value, row) {
  if (value.isDate || !row.shared || !row.timezone || value.zone?.tzid !== "floating")
    return value.toJSDate();
  // Treat a floating appointment as wall time at the owner's location.
  let format = zoneFormats.get(row.timezone);
  if (!format) {
    format = new Intl.DateTimeFormat("en-GB", {timeZone:row.timezone,year:"numeric",month:"2-digit",
      day:"2-digit",hour:"2-digit",minute:"2-digit",second:"2-digit",hourCycle:"h23"});
    if (zoneFormats.size >= 128) zoneFormats.clear();
    zoneFormats.set(row.timezone,format);
  }
  const wanted = Date.UTC(value.year,value.month-1,value.day,value.hour,value.minute,value.second);
  let t = wanted;
  for (let i=0;i<4;i++) {
    const fields = Object.fromEntries(format.formatToParts(t).map(p=>[p.type,p.value]));
    const shown=Date.UTC(+fields.year,+fields.month-1,+fields.day,+fields.hour,+fields.minute,+fields.second);
    if (shown===wanted) break;
    t += wanted-shown;
  }
  return new Date(t);
}
// All-day events occupy the owner's civil day, including DST changes.
const dayFormats = new Map();
function ownerMidnight(value, zone) {
  if (!zone) throw Error("Zeitzone fehlt.");
  let format = dayFormats.get(zone);
  if (!format) {
    format = new Intl.DateTimeFormat("en-CA", {timeZone:zone,year:"numeric",month:"2-digit",day:"2-digit"});
    if (dayFormats.size >= 128) dayFormats.clear();
    dayFormats.set(zone,format);
  }
  const date = Date.UTC(value.year,value.month-1,value.day);
  let lo=date-15*3600000, hi=date+15*3600000;
  const target=value.year*10000+value.month*100+value.day;
  while (hi-lo>1) {
    const mid=Math.floor((lo+hi)/2);
    const fields=Object.fromEntries(format.formatToParts(mid).map(f=>[f.type,f.value]));
    if (+fields.year*10000 + +fields.month*100 + +fields.day < target) lo=mid;
    else hi=mid;
  }
  return hi;
}
function planningBounds(row, begin, finish) {
  if (!row.shared || !begin.isDate) return [instant(begin,row),instant(finish,row)];
  if (row.legacy_dates || !row.timezone) {
    // The old bounded projection did not carry the sender's zone.
    const utc=v=>Date.UTC(v.year,v.month-1,v.day);
    return [new Date(utc(begin)-14*3600000),new Date(utc(finish)+12*3600000)];
  }
  return [new Date(ownerMidnight(begin,row.timezone)),new Date(ownerMidnight(finish,row.timezone))];
}
function projection(records, spec, zone) {
  const ids = new Map();
  const allowed = new Set(["dtstart","dtend","duration","recurrence-id","rdate","exdate","transp","status"]);
  const zoneParts = new Set(["tzid","dtstart","tzoffsetfrom","tzoffsetto","rrule","rdate"]);
  function safeComponent(comp, fields, zoneTree = false) {
    const copy = new ICAL.Component(comp.name);
    for (const p of comp.getAllProperties()) {
      if (!fields.has(p.name)) continue;
      const prop = new ICAL.Property(JSON.parse(JSON.stringify(p.toJSON())));
      for (const k of Object.keys(prop.toJSON()[1] || {}))
        if (!["tzid","value","range"].includes(k)) prop.removeParameter(k);
      copy.addProperty(prop);
    }
    if (zoneTree) for (const child of comp.getAllSubcomponents())
      if (["standard","daylight"].includes(child.name)) copy.addSubcomponent(ICAL.Component.fromString(safeComponent(child,fields)));
    return copy.toString();
  }
  const series=row=>JSON.stringify([row.series_origin ?? row.local_calendar ?? 0,row.invitation_account,row.invitation_organizer,row.uid || "local-"+row.id]);
  const classified=records.map(row=>{
    const comp=row.ical_raw ? ICAL.Component.fromString(row.ical_raw) : null;
    const privateEvent=isPrivate(row,comp);
    return {row,comp,privateEvent,identity:series(row)};
  });
  const privateSeries=new Set(classified.filter(x=>x.privateEvent && !x.comp?.hasProperty("recurrence-id")).map(x=>x.identity));
  const mapped=classified.map(({row,comp,privateEvent,identity},i)=>{
    const confidential=privateEvent || privateSeries.has(identity);
    if (!ids.has(identity)) ids.set(identity,"serie-"+ids.size);
    const zones=(JSON.parse(row.metadata || "{}").timezones || []).map(z=>safeComponent(ICAL.Component.fromString(z),zoneParts,true));
    // A share carries the occupied interval only. Preserve local availability
    // edits even when the imported iCalendar still says TRANSP:OPAQUE.
    const busy=occupied(availability(row,comp));
    if(comp)comp.updatePropertyWithValue("transp",busy?"OPAQUE":"TRANSPARENT");
    return {id:i+1,uid:ids.get(identity),title:confidential?"Gebucht":row.title || "Termin",
      start:row.start,end:row.end || "",location:confidential?"":row.location || "",
      recurrence:row.recurrence || "",meeting_cancelled:row.meeting_cancelled || 0,
      ical_raw:comp?safeComponent(comp,allowed):busy?"":"BEGIN:VEVENT\r\nTRANSP:TRANSPARENT\r\nEND:VEVENT",
      metadata:JSON.stringify({timezones:zones}),
      timezone:zone,reminder_minutes:-1};
  });
  if (spec.period === "laufend") return mapped;
  const {items,issues}=expand(mapped,spec.from,spec.until);
  if (issues.length) throw Error(issues.join(" "));
  const lo=+new Date(spec.from+"T00:00:00"),hi=+new Date(spec.until+"T00:00:00");
  const stamp=(ts,allDay)=>allDay?day(new Date(ts)):new Date(ts).toISOString().replace(/\.\d{3}Z$/,"Z");
  return items.map((row,i)=>({uid:"termin-"+i,title:row.title,location:row.location,
    start:stamp(Math.max(lo,row.begin),row.allDay),end:stamp(Math.min(hi,row.end),row.allDay),
    ical_raw:row.busy?"":"BEGIN:VEVENT\r\nTRANSP:TRANSPARENT\r\nEND:VEVENT",
    timezone:zone,reminder_minutes:-1}));
}

function expand(records, from, to, planning = false) {
  const start = new Date(from + "T00:00:00"),
    end = new Date(to + "T00:00:00");
  const groups = new Map(),
    values = [],
    issues = new Set();
  for (const row of records) {
    const key = JSON.stringify([
      row.dav_source || 0, row.local_calendar || 0, row.series_origin ?? row.local_calendar ?? 0,
      row.invitation_account ?? null,
      row.invitation_organizer ?? "",
      row.uid || "local-" + row.id,
    ]);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(row);
  }
  for (const group of groups.values()) {
    try {
      const cal = new ICAL.Component("vcalendar"),
        tz = new Set();
      for (const row of group) {
        for (const zone of JSON.parse(row.metadata || "{}").timezones || []) {
          if (tz.has(zone)) continue;
          tz.add(zone);
          cal.addSubcomponent(ICAL.Component.fromString(zone));
        }
      }
      if (
        group.some(
          (row) =>
            row.meeting_cancelled &&
            !/(?:^|\n)RECURRENCE-ID[;:]/i.test(row.ical_raw || ""),
        )
      )
        continue;
      const map = new Map();
      for (const row of group) map.set(component(row, cal), row);
      const display=new Map();
      const masters = [...map].filter(([comp])=>!comp.hasProperty("recurrence-id"));
      const masterId = masters.length===1 ? masters[0][1].id : null;
      const privateMaster=masters.some(([comp,row])=>!row.shared && isPrivate(row,comp));
      const seen = new Set();
      function put(comp, begin, finish) {
        const row = map.get(comp);
        if (
          !row ||
          comp.getFirstPropertyValue("status")?.toUpperCase() === "CANCELLED"
        )
          return;
        const [a,b] = planning ? planningBounds(row,begin,finish) : [instant(begin,row),instant(finish,row)],
          key = row.id + ":" + a.getTime();
        if (seen.has(key) || a >= end || (b <= start && a < start)) return;
        seen.add(key);
        if (values.length >= 6000) {
          issues.add(
            "Der gewählte Zeitraum enthält mehr als 6000 Termine. Bitte einen kürzeren Zeitraum wählen.",
          );
          return;
        }
        if(!display.has(comp))display.set(comp,presentation(row,comp));
        values.push({
          id: row.id,
          // An exception keeps its original slot even after it has moved.
          // Preserve civil, floating and UTC values without a Date round trip.
          masterId,
          seriesRule: !!(masterId && masters[0][1].recurrence),
          occurrence: (comp.getFirstPropertyValue("recurrence-id") || begin).toString(),
          actualStart: begin.toString(),
          actualEnd: finish.toString(),
          title: row.title,
          color: row.color,
          category: row.shared ? "" : row.category || "",
          organizedByMe: !row.shared && !!row.meeting_organizer,
          priority: row.shared ? 0 : row.priority,
          begin: a.getTime(),
          end: b.getTime(),
          day: day(a),
          allDay: begin.isDate,
          location: row.location,
          source: row.dav_name || "Auf diesem Gerät",
          sourceId: row.dav_source || 0,
          ...(!row.shared&&!row.dav_source&&!begin.isDate ? {
            followup_minutes:row.followup_minutes||0,travel_before:row.travel_before||0,travel_after:row.travel_after||0,preparation:row.preparation||0
          }:{}),
          ...(!row.shared&&!row.dav_source&&!row.recurrence?{localStart221:row.start,localEnd221:row.end||""}:{}),
          localCalendar: row.local_calendar || 0,
          series: !!(row.recurrence || comp.hasProperty("recurrence-id") || comp.hasProperty("rdate") || comp.hasProperty("rrule")),
          shared: !!row.shared,
          reminders: alarms(row, comp, begin, finish),
          ...display.get(comp),
          calendarPrivate:privateMaster||!!display.get(comp).calendarPrivate,
        });
      }
      for (const [comp, row] of map) {
        const event = new ICAL.Event(comp);
        if (event.isRecurrenceException()) {
          put(comp, event.startDate, event.endDate);
          continue;
        }
        if (!event.isRecurring()) {
          put(comp, event.startDate, event.endDate);
          continue;
        }
        const iter = event.iterator();
        let occurrence,
          steps = 0;
        while ((occurrence = iter.next())) {
          if (++steps > 100000) {
            issues.add(
              "Eine sehr dichte Terminserie konnte für diesen Zeitraum nicht vollständig aufgelöst werden.",
            );
            break;
          }
          if (instant(occurrence,row) >= end) break;
          if (values.length >= 6000) {
            issues.add("Der gewählte Zeitraum enthält mehr als 6000 Termine. Bitte einen kürzeren Zeitraum wählen.");
            break;
          }
          const detail = event.getOccurrenceDetails(occurrence);
          put(detail.item.component, detail.startDate, detail.endDate);
        }
      }
    } catch (e) {
      issues.add(
        "Ein Kalendereintrag enthält ungültige Datums- oder Seriendaten.",
      );
    }
  }
  return {
    items: values.sort((a, b) => a.begin - b.begin || a.id - b.id),
    issues: [...issues],
  };
}
self.onmessage = ({ data }) => {
  try {
    if (data.spec) {
      const spec=data.spec;
      const extent=spec.period==="laufend" ? null : [+new Date(spec.from+"T00:00:00"),+new Date(spec.until+"T00:00:00")];
      self.postMessage({id:data.id,records:projection(data.records,spec,data.zone),extent});return;
    }
    self.postMessage({
      id: data.id,
      ...expand(data.records, data.from, data.to, data.planning),
    });
  } catch (e) {
    self.postMessage({ id: data.id, error: e.message });
  }
};
