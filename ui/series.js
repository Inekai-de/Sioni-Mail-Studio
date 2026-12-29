"use strict";
const Series = (() => {
  const localOnly=()=>tr("Einzelne Vorkommen lassen sich nur in lokalen Terminserien ohne Einladungen bearbeiten.");
  const invalid=()=>Error(tr("Bitte die Daten der Terminserie prüfen."));
  const stale=()=>Error(tr("Die Kalenderdaten haben sich geändert. Bitte öffne den Dialog erneut."));
  const compact=value=>value.replace(/[-:]/g,"");
  const normalize=value=>value.length===16 ? value+":00" : value;
  const zoneOf = comp => comp.getFirstProperty("dtstart")?.getParameter("tzid");
  function component(ICAL,record) {
    return record.ical_raw ? ICAL.Component.fromString(record.ical_raw) : new ICAL.Component("vevent");
  }
  function time(ICAL,v) {
    return ICAL.Time.fromString(normalize(v));
  }
  function property(ICAL,comp,name,value,zone) {
    const p=new ICAL.Property(name);
    p.setValue(value);
    if(zone && !value.isDate && !value.toString().endsWith("Z")) p.setParameter("tzid",zone);
    comp.addProperty(p);
  }
  function dates(ICAL,comp) {
    return comp.getAllProperties("exdate").flatMap(p=>p.getValues().map(v=>v.toString()));
  }
  // Serialize a complete VEVENT, preserving nested alarms, privacy flags,
  // timezone definitions and custom properties from the original component.
  function write(ctx,data,source,uid,rid,excluded=[]) {
    const {ICAL,master,masterComp}=ctx;
    const c=component(ICAL,source), zone=zoneOf(c)||zoneOf(masterComp);
    const meta=JSON.parse(source.metadata||"{}");
    for(const k of ["uid","dtstart","dtend","duration","rrule","recurrence-id","exdate"])
      c.removeAllProperties(k);
    c.updatePropertyWithValue("uid",uid);
    if(!c.hasProperty("dtstamp")) c.addPropertyWithValue("dtstamp",ICAL.Time.fromJSDate(new Date(),true));
    for(const [k,v] of [["summary",data.title],["description",data.description],["location",data.location]]) {
      if(v) c.updatePropertyWithValue(k,v); else c.removeAllProperties(k);
    }
    property(ICAL,c,"dtstart",time(ICAL,data.start),zone);
    if(data.end) property(ICAL,c,"dtend",time(ICAL,data.end),zone);
    else if(source.ical_raw && !rid) {
      const duration=component(ICAL,source).getFirstPropertyValue("duration");
      if(duration) c.addPropertyWithValue("duration",duration);
    }
    if(rid) {
      property(ICAL,c,"recurrence-id",time(ICAL,rid),zoneOf(masterComp));
      c.removeAllProperties("rdate");
    } else {
      c.addPropertyWithValue("rrule",ICAL.Recur.fromString(data.recurrence.replace(/^RRULE:/i,"")));
      for(const date of new Set(excluded)) property(ICAL,c,"exdate",time(ICAL,date),zone);
    }
    meta.recurrence_id=rid?compact(rid):"";
    return {...data,uid,ical_raw:c.toString()+"\r\n",metadata:JSON.stringify(meta),
      local_calendar:master.local_calendar,series_origin:master.series_origin};
  }

  // Count original RRULE slots, including deleted dates. Counting only the
  // visible dates would incorrectly lengthen a COUNT-bounded series.
  function indexes(ICAL,rule,start,targets) {
    const iter=rule.iterator(time(ICAL,start)), found=new Map(), wanted=new Set(targets);
    for(let i=0;wanted.size && i<100000;i++) {
      const t=iter.next();
      if(!t) break;
      const key=t.toString();
      if(wanted.delete(key)) found.set(key,i);
    }
    if(wanted.size) throw invalid();
    return found;
  }
  function slots(ICAL,rule,start,indices) {
    const iter=rule.iterator(time(ICAL,start)), result=new Map(), wanted=new Set(indices);
    for(let i=0;wanted.size && i<100000;i++) {
      const t=iter.next();
      if(!t) break;
      if(wanted.delete(i)) result.set(i,t.toString());
    }
    if(wanted.size) throw Error(tr("Die neue Wiederholung würde vorhandene Ausnahmen verlieren."));
    return result;
  }

  function split(ctx,data) {
    const {ICAL,master,uid,slot,exceptions,excluded}=ctx;
    const rule=ICAL.Recur.fromString(master.recurrence.replace(/^RRULE:/i,""));
    const old=indexes(ICAL,rule,master.start,[slot,...excluded,...exceptions.keys()]);
    const pivot=old.get(slot);
    const nextUid=pivot?crypto.randomUUID()+"@sioni":uid;
    const parts=[];
    if(pivot) {
      const previous=ICAL.Recur.fromString(rule.toString());
      previous.count=pivot;
      previous.until=null;
      parts.push(write(ctx,{...master,recurrence:previous.toString()},master,uid,"",
        excluded.filter(k=>old.get(k)<pivot)));
    }
    const newRule=ICAL.Recur.fromString(data.recurrence.replace(/^RRULE:/i,""));
    if(!newRule.freq || newRule.count!==null && newRule.count<=0) throw invalid();
    // Avoid the recurrence library silently skipping the new DTSTART, e.g.
    // after moving an explicit BYDAY=MO pattern to a Tuesday.
    const targets=[...excluded,...exceptions.keys()].filter(k=>old.get(k)>pivot);
    const next=slots(ICAL,newRule,data.start,[0,...targets.map(k=>old.get(k)-pivot)]);
    if(next.get(0)!==normalize(data.start)) throw Error(tr("Das Startdatum passt nicht zum Wiederholungsmuster."));
    const moved=k=>next.get(old.get(k)-pivot);
    const header={...data,id:pivot?0:master.id,recurrence:newRule.toString()};
    parts.push(write(ctx,header,master,nextUid,"",excluded.filter(k=>old.get(k)>pivot).map(moved)));
    for(const [rid,row] of exceptions) {
      if(old.get(rid)<pivot) continue;
      if(rid===slot){
        // Keep the pivot's independent event ID. Its private review belongs to
        // this occurrence, never to the whole new series or to the old master.
        parts.push(write(ctx,{...data,id:row.id,recurrence:""},row,nextUid,normalize(data.start)));
        continue;
      }
      // Preserve the override's own time and text, and remap only the slot
      // which it supersedes on the other side of the split.
      parts.push(write(ctx,row,row,nextUid,moved(rid)));
    }
    return parts;
  }

  async function save(ctx,data) {
    const {master,uid,slot,exceptions,excluded,op}=ctx;
    const zone=zoneOf(ctx.masterComp);
    if(op==="one"&&zone&&data.start.includes("T"))await call("studio16",{op:"zone21",zone,start:data.start,end:data.end});
    const existing=exceptions.get(slot);
    let parts;
    if(op==="removeAll")parts=[];
    else if(op==="truncate"){
      const {ICAL}=ctx;
      const previous=ICAL.Recur.fromString(master.recurrence.replace(/^RRULE:/i,""));
      const previousSlots=indexes(ICAL,previous,master.start,[slot,...excluded,...exceptions.keys()]);
      const count=previousSlots.get(slot);
      if(!count)return save({...ctx,op:"removeAll"});
      previous.count=count;previous.until=null;
      parts=[write(ctx,{...master,recurrence:previous.toString()},master,uid,"",
        excluded.filter(k=>previousSlots.get(k)<count))];
    }
    else if(op==="future") parts=split(ctx,data);
    else {
      const dates=excluded.filter(v=>v!==slot);
      if(op==="remove") dates.push(slot);
      parts=[write(ctx,master,master,uid,"",dates)];
      if(op==="one") {
        parts.push(write(ctx,{...data,id:existing?.id||0,recurrence:""},existing||master,uid,slot));
      }
    }
    const result=await call("seriesEdit",{op,id:master.id,slot:compact(slot),revision:ctx.revision,parts});
    CalendarActions.remember({before:result.before,after:result.after});
    return result.id;
  }

  function dragDate(stamp,original) {
    const date=new Date(stamp);
    if(original.endsWith("Z")) return date.toISOString().replace(/\.\d{3}Z$/,"Z");
    const day=Planner.iso(date);
    return original.length===10 ? day : day+"T"+date.toTimeString().slice(0,8);
  }
  async function open(row,move=null,deleting=false) {
    if(row.shared || !row.masterId || !row.seriesRule || row.sourceId) {
      if(move || row.shared) throw Error(localOnly());
      return Forms.item("events",row.id,{seriesReadonly:true});
    }
    const revision=state.calendarRevision;
    const [records,{default:ICAL}]=await Promise.all([
      call("seriesEdit",{op:"read",id:row.masterId,revision}).catch(error=>{
        if(!move && error.message===localOnly()) return null;
        throw error;
      }),
      import("./ical.min.js")
    ]);
    if(!records) return Forms.item("events",row.id,{seriesReadonly:true});
    const master=records.find(r=>r.id===row.masterId), item=records.find(r=>r.id===row.id);
    if(!master || !item || !row.occurrence) throw stale();
    const masterComp=component(ICAL,master);
    // RANGE, RDATE and EXRULE need a different split model and must not be
    // flattened into an ordinary sequence of RRULE slots.
    if(["rdate","exrule"].some(k=>masterComp.hasProperty(k)) ||
       records.some(r=>/RECURRENCE-ID[;:][^\n]*RANGE=/i.test(r.ical_raw||"")) ||
       (move && zoneOf(masterComp) && !row.actualStart.includes("T"))) {
      const note=tr("Diese Terminserie lässt sich nur im ursprünglichen Kalender bearbeiten.");
      if(move) throw Error(note);
      return Forms.item("events",row.id,{seriesReadonly:true,seriesNote:note});
    }
    const exceptions=new Map();
    for(const record of records) if(record!==master) {
      const rid=component(ICAL,record).getFirstPropertyValue("recurrence-id")?.toString();
      if(!rid || exceptions.has(rid)) throw invalid();
      exceptions.set(rid,record);
    }
    const slot=row.occurrence;
    if((exceptions.get(slot)||master).id!==row.id) throw stale();
    const uid=master.uid || "event-"+master.id+"@sioni";
    const ctx={master,masterComp,ICAL,exceptions,slot,uid,revision,excluded:dates(ICAL,masterComp)};
    const zone=zoneOf(masterComp);
    const local21=(stamp,original)=>{
      if(!zone)return dragDate(stamp,original);
      const parts=Object.fromEntries(new Intl.DateTimeFormat("en-GB",{timeZone:zone,year:"numeric",month:"2-digit",day:"2-digit",hour:"2-digit",minute:"2-digit",second:"2-digit",hourCycle:"h23"}).formatToParts(new Date(stamp)).map(x=>[x.type,x.value]));
      return parts.year+"-"+parts.month+"-"+parts.day+"T"+parts.hour+":"+parts.minute+":"+parts.second
    };
    const scope=(op)=>{
      const start=move ? local21(move.begin,row.actualStart) : row.actualStart;
      const end=move ? local21(move.end,row.actualEnd) : row.actualEnd;
      let recurrence="";
      if(op==="future") {
        const rule=ICAL.Recur.fromString(master.recurrence.replace(/^RRULE:/i,""));
        // Show the exact number of remaining slots in the editable rule.
        if(rule.count) rule.count-=indexes(ICAL,rule,master.start,[slot]).get(slot);
        recurrence=rule.toString();
      }
      const data={...item,start,end,recurrence};
      return Forms.item("events",item.id,{seriesContext:{...ctx,op},seriesItem:data});
    };
    const actions=deleting?[]:[
      [tr("Nur diesen Termin"),"calendar",()=>scope("one")],
      [tr("Diesen und alle folgenden Termine"),"calendar",()=>scope("future")]
    ];
    if(move&&zone)actions.splice(1);
    if(!move && !deleting)actions.push([tr("Gesamte Serie"),"calendar",()=>Forms.item("events",master.id)]);
    if(!move){
      for(const [op,label] of [["remove",tr("Nur diesen Termin löschen")],["truncate",tr("Diesen und alle folgenden Termine löschen")],["removeAll",tr("Gesamte Serie löschen")]]){
        actions.push([label,"trash",()=>confirmBox(label,
          op==="removeAll"?master.title:row.title+" · "+new Date(row.begin).toLocaleString(I18n.locale),
          async()=>{
            if(AppLock.locked)return false;
            await save({...ctx,op});
            await snap();
            if(state.page!=="mail" && mode==="main") await Forms.section(state.page); else day();
          },tr("Löschen")),"event-delete"]);
      }
    }
    menu(tr("Terminserie"),actions);
  }
  function reviewItem(ctx,item){
    // A virtual slot has no database row. Reusing the master ID here would
    // display another occurrence's records and save against the wrong start.
    const stored=ctx.exceptions.get(ctx.slot);
    return stored || {...item,id:0};
  }
  function bind(body,ctx) {
    const target=body.querySelector("#i-book");
    if(target) target.disabled=true;
    const rule=body.querySelector("#i-recurrence");
    if(ctx.op==="one") rule.closest("label").hidden=true;
    else rule.required=true;
    const note=document.createElement("p");
    note.className="dialog-detail";
    note.textContent=ctx.op==="one"?tr("Nur diesen Termin"):tr("Diesen und alle folgenden Termine");
    if(ctx.op==="one"&&zoneOf(ctx.masterComp)){
      const start=body.querySelector("#i-start"),end=body.querySelector("#i-end"),zone=zoneOf(ctx.masterComp);
      const show=()=>{note.textContent="Nur diesen Termin · "+zone+" · "+ctx.slot+" → "+start?.value+" – "+end?.value};
      if(start&&end){start.addEventListener("input",show);end.addEventListener("input",show);show()}
    }
    if(!ctx.exceptions.has(ctx.slot) && MeetingExtras.past({...ctx.master,start:ctx.slot,end:ctx.slot})){
      const hint=document.createElement("p");hint.className="dialog-detail review-series-hint";
      hint.textContent=tr("Für einen eigenen Rückblick speichere „Nur diesen Termin“ und öffne ihn erneut.");
      body.prepend(note,hint);
    }else body.prepend(note);
  }
  return {open,save,bind,reviewItem};
})();
