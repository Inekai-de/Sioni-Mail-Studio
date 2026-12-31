"use strict";
const CalendarActions = (() => {
  const history=[],selected=new Map(),eventRows=new WeakMap();
  let context=null, clipboard=null, cursorSlot=null, working=false, cancelDrag=null;
  const local=b=>b && !b.readOnly && !b.share && !b.dav;
  const books=()=>CalendarBooks.all().filter(local);
  const own=r=>!r.shared&&!r.sourceId&&!r.dav_source;
  const bookKey=r=>r.local_calendar?"local:"+r.local_calendar:"main";
  function reset(){
    cancelDrag?.();history.length=0;selected.clear();clipboard=cursorSlot=context=null;
  }
  function remember({before,after}){
    if(AppLock.locked || !(before?.length || after?.length))return;
    if([...before,...after].some(x=>x.dav_source || x.shared))return;
    const audiences={};
    for (const row of before) audiences[bookKey(row)]=CalendarBooks.audience(bookKey(row));
    history.push({before,after,audiences});
    if(history.length>25)history.shift();
    display();
  }
  async function saved(previous,id){
    const row=await call("eventById",{id:id});
    if(!row)return;
    remember({before:previous?.id?[previous]:[],after:[row]});
  }
  async function refresh(){
    selected.clear();cursorSlot=null;
    await snap();
    if(state.page==="events")await Forms.section("events");
    else day();
  }
  async function undo(){
    if(!history.length || working)return;
    const change=history.at(-1);
    working=true;
    try{
      await call("calendarUndo",change);
      history.pop();clipboard=null;
      await refresh(); notify(tr("Terminänderung rückgängig gemacht."));
    }finally{working=false;}
  }
  function display(){
    const view=document.querySelector(".calendar-page");if(!view)return;
    for(const node of view.querySelectorAll("[data-event-id]")){
      node.classList.toggle("cal-selected",eventRows.has(node)&&own(eventRows.get(node))&&selected.has(+node.dataset.eventId));
      node.classList.toggle("cal-cut",eventRows.has(node)&&own(eventRows.get(node))&&!!clipboard?.cut&&clipboard.rows.some(r=>r.id===+node.dataset.eventId));
    }
    const actions=view.querySelector(".calendar-selection");
    if(actions){
      actions.hidden=!selected.size;
      actions.querySelector(".txt").textContent=String(selected.size)+" · "+tr("Auswahl");
    }
    const back=view.querySelector(".calendar-undo");if(back)back.disabled=!history.length;
  }
  const time=m=>[Math.floor(m/60),m%60].map(n=>String(n).padStart(2,"0")).join(":");
  function prefs(){
    const p=state.prefs.planner_grid||{};
    const days=Array.from({length:7},(_,i)=>p.days?.[i]||{active:i<5,start:"08:00",end:"17:00"});
    return {days,step:[5,10,15,30,60].includes(p.step)?p.step:15,breaks:p.breaks||0,long22:p.long22??p.breaks??0,late22:!!p.late22,
      plan133:p.plan133||{},rules:Array.isArray(p.rules)?p.rules:[]};
  }
  const weekIndex=d=>(d.getDay()+6)%7;
  const hours=d=>prefs().days[weekIndex(d)];
  function workplace(day) {
    const plan=hours(day);
    return plan.active && typeof plan.place==="string" ? plan.place.trim() : "";
  }
  const min=t=>Number(t.slice(0,2))*60+Number(t.slice(3,5));
  function settings(){
    const p=prefs(), panel=document.createElement("div");
    panel.className="work-options";
    function select(label,key,values,current){
      const field=document.createElement("label"), choice=document.createElement("select");
      field.className="field";field.textContent=label;choice.id=key;
      for(const value of values)choice.add(new Option(value===0?tr("Aus"):EventEditor.spanText(value),value));
      field.append(choice);panel.append(field);choice.value=current;return choice;
    }
    const step=select(tr("Zeitraster"),"grid-step",[5,10,15,30,60],p.step);
    const breaks=select(tr("Pause bei neuen Terminen unter 60 Minuten"),"grid-pause",[0,5,10,15],p.breaks);
    const longer=select("Pause ab 60 Minuten","pause-long22",[0,5,10,15],p.long22);
    const late=document.createElement("input"),label=document.createElement("label");late.type="checkbox";late.checked=p.late22;label.className="check";label.append(late,"Später beginnen statt früher enden");panel.append(label);
    const list=document.createElement("fieldset");
    const title=document.createElement("legend");title.textContent=tr("Arbeitszeiten");list.append(title);panel.append(list);
    const places=document.createElement("datalist");places.id="work-places";
    for(const place of [tr("Büro"),tr("Homeoffice"),tr("Unterwegs")])places.append(new Option(place,place));
    panel.append(places);
    const rows=p.days.map((d,i)=>{
      const row=document.createElement("div"),name=new Date(2026,0,5+i).toLocaleDateString(I18n.locale,{weekday:"long"});
      const label=document.createElement("label"),active=document.createElement("input");
      active.type="checkbox";active.checked=d.active;label.append(active,document.createTextNode(name));row.append(label);
      const inputs=["start","end"].map(key=>{const el=document.createElement("input");el.type="time";
        el.value=d[key];el.required=true;el.setAttribute("aria-label",name+" · "+tr(key==="start"?"Beginn":"Ende"));row.append(el);return el;});
      const place=document.createElement("input");place.className="work-place";place.maxLength=80;
      place.setAttribute("list",places.id);place.setAttribute("aria-label",name+" · "+tr("Arbeitsort"));
      place.placeholder=tr("Arbeitsort");place.value=d.place||"";row.append(place);
      active.onchange=()=>[...inputs,place].forEach(el=>el.disabled=!active.checked);active.onchange();list.append(row);
      const split=TimeBuffers.split(row,d,name,active);
      return ()=>({active:active.checked,start:inputs[0].value||"08:00",end:inputs[1].value||"17:00",place:place.value.trim(),...split()});
    });
    const collect=Planning133.settings(panel,p.plan133);
    modal(tr("Kalenderoptionen"),panel,async()=>{
      const days=rows.map(get=>get());
      if(!days.some(d=>d.active)||days.some(d=>d.active&&d.end<=d.start))throw Error(tr("Wähle mindestens einen Arbeitstag und prüfe die Arbeitszeiten."));
      if(days.some(d=>d.start2 && (d.start2<d.end || d.end2<=d.start2)))throw Error(tr("Der zweite Zeitraum muss nach dem ersten beginnen und ein gültiges Ende haben."));
      const value={step:+step.value,breaks:+breaks.value,long22:+longer.value,late22:late.checked,days,rules:p.rules,plan133:collect()};
      await call("setting",{key:"planner_grid",value});state.prefs.planner_grid=value;
      await Forms.section("events");
    });
  }
  function formatRules() {
    const panel=document.createElement("div"), rows=document.createElement("div");
    panel.className="calendar-formats";
    const hint=document.createElement("p");hint.className="dialog-detail";
    hint.textContent=tr("Die erste passende Regel bestimmt die Farbe. Kategorien und Terminfarben bleiben gespeichert.");
    panel.append(hint,rows);
    const fields=[["title",tr("Betreff")],["participants",tr("Teilnehmer")],["meetingType",tr("Terminart")],["location",tr("Ort")],["priority",tr("Priorität")]];
    function add(initial={}) {
      const row=document.createElement("div"), field=document.createElement("select"), term=document.createElement("input");
      const priority=document.createElement("select"), color=document.createElement("input");
      row.className="calendar-format";
      field.setAttribute("aria-label",tr("Feld"));
      for(const [key,title] of fields)field.add(new Option(title,key));
      field.value=initial.field||"title";
      term.type="text";term.maxLength=160;term.placeholder=tr("Enthält");term.setAttribute("aria-label",term.placeholder);
      priority.setAttribute("aria-label",tr("Priorität"));
      for(const level of EventEditor.levels)priority.add(new Option(level.label,level.style));
      if(field.value==="priority")priority.value=initial.match;
      else term.value=field.value==="meetingType"?tr(({online:"Online",onsite:"Vor Ort",hybrid:"Hybrid"})[initial.match]||initial.match):initial.match||"";
      color.type="color";color.setAttribute("aria-label",tr("Terminfarbe"));color.value=initial.color||"#4f94ff";
      field.onchange=()=>{
        term.placeholder=field.value==="meetingType"?[tr("Vor Ort"),tr("Online"),tr("Hybrid")].join(" / "):tr("Enthält");
        term.hidden=field.value==="priority";
        term.required=!term.hidden;
        priority.hidden=!term.hidden;
      };
      field.onchange();
      const up=button("↑","",()=>{if(row.previousElementSibling)rows.insertBefore(row,row.previousElementSibling);});
      const down=button("↓","",()=>{if(row.nextElementSibling)rows.insertBefore(row.nextElementSibling,row);});
      up.title=tr("Nach oben");down.title=tr("Nach unten");
      up.setAttribute("aria-label",up.title);down.setAttribute("aria-label",down.title);
      row.append(field,term,priority,color,up,down,ib(tr("Regel entfernen"),"trash",()=>row.remove()));
      row.read=()=>({field:field.value,match:term.hidden?priority.value:field.value==="meetingType"?Planning133.type(term.value):term.value.trim(),color:color.value});
      rows.append(row);
      return field;
    }
    const p=prefs();
    for(const rule of p.rules)add(rule);
    panel.append(button(tr("Regel hinzufügen"),"plus",()=>add().focus()));
    modal(tr("Bedingte Formatierung im Kalender"),panel,async()=>{
      const rules=Array.from(rows.children,row=>row.read());
      const value={...p,rules};
      await call("setting",{key:"planner_grid",value});
      state.prefs.planner_grid=value;
      await Forms.section("events");
    });
  }
  const keyOf=row=>row.calendarKey||CalendarBooks.keyFor(row);
  const instant=(date,minute)=>{const d=new Date(date+"T00:00");d.setMinutes(minute);return +d;};
  const dayOf=stamp=>Planner.iso(new Date(stamp));
  const minuteOf=stamp=>{const d=new Date(stamp);return d.getHours()*60+d.getMinutes();};
  function stamp(ms,source){
    const d=new Date(ms);
    if(source.allDay)return dayOf(ms);
    if(source.actualStart?.endsWith("Z"))return d.toISOString().replace(".000Z","Z");
    return dayOf(ms)+"T"+time(minuteOf(ms))+(d.getSeconds()?":"+String(d.getSeconds()).padStart(2,"0"):"");
  }
  function conflict(start,end,ignore=[]) {
    return (context?.reserved||context?.items)?.some(r=>{
      if(r.busy===false || ignore.includes(r))return false;
      const [a,b]=TimeBuffers.bounds(r);
      return start<b && end>a;
    });
  }
  function clashLabel(start,end,ignore=[],before=0,after=0){
    const original=tr("Überschneidung");
    if(!context || end<=start || end-start>86400000)return original;
    const cache=context.slotCache;
    if(!cache || cache.ignore.length!==ignore.length || ignore.some((row,i)=>row!==cache.ignore[i])){
      const busy=(context.reserved||context.items).filter(r=>r.busy!==false&&!ignore.includes(r))
        .map(TimeBuffers.bounds).filter(([a,b])=>b>a).sort((a,b)=>a[0]-b[0]);
      context.slotCache={ignore:[...ignore],busy};
    }
    const option=TimeBuffers.nextToday(context.slotCache.busy,start,end,before,after);
    return option?original+" · "+tr("Alternative")+" "+option:original;
  }
  const stale=()=>Error(tr("Die Kalenderdaten haben sich geändert. Bitte öffne den Dialog erneut."));
  function edit(row){
    if(row.series&&!row.shared)return Series.open(row);
    return Forms.item("events",row.id);
  }
  function toggle(row){
    if(!own(row)||row.series) return notify(tr("Bitte diesen Serientermin einzeln bearbeiten."));
    if(selected.has(row.id))selected.delete(row.id);else selected.set(row.id,row);
    display();
  }
  function copy(rows,cut){
    if(!rows.length)return;
    clipboard={rows,cut,revision:state.calendarRevision};
    display();
    notify(cut?tr("Ausgeschnitten. Wähle die Zielzeit und füge mit Strg+V ein."):tr("Kopiert. Wähle die Zielzeit und füge mit Strg+V ein."));
  }
  async function apply(changes,confirm=true){
    if(working || !changes.length || AppLock.locked)return;
    if(context.revision!==state.calendarRevision)throw stale();
    const shared=changes.some(c=>c.audience.length && (c.copy || c.to!==c.from));
    if(shared && confirm)return confirmBox(tr("Termin verschieben"),
      tr("Der Zielkalender ist freigegeben. Seine Empfänger können die übernommenen Termine sehen."),
      ()=>apply(changes,false),tr("Weiter"));
    working=true;
    try{
      const history=await call("calendarBatch",{revision:context.revision,changes});
      remember(history);if(clipboard?.cut)clipboard=null;
      if(clipboard)clipboard.revision=state.calendarRevision+changes.length;
      await refresh();
      if(clipboard)clipboard.revision=state.calendarRevision;
    }finally{working=false;}
  }
  function patch(row,key){
    const dest=books().find(b=>b.key===key);if(!dest)throw Error(tr("Bitte einen lokalen Kalender wählen."));
    return {id:row.id,from:keyOf(row),to:key,local_calendar:dest.local||null,audience:CalendarBooks.audience(key)};
  }
  function reposition(rows,first,where,duplicate){
    const from=new Date(first.begin), target=new Date(where.begin);
    const delta=Date.UTC(target.getFullYear(),target.getMonth(),target.getDate(),target.getHours(),target.getMinutes())-
      Date.UTC(from.getFullYear(),from.getMonth(),from.getDate(),from.getHours(),from.getMinutes());
    return rows.map(row=>{
      const shifted=new Date(row.begin);
      if(row.allDay){
        const date=new Date(row.begin);date.setDate(date.getDate()+Math.round((instant(dayOf(where.begin),0)-instant(dayOf(first.begin),0))/86400000));
        shifted.setTime(+date);
      }else shifted.setMinutes(shifted.getMinutes()+delta/60000);
      const begin=row===first&&!row.allDay?where.begin:+shifted;
      const end=row===first&&!row.allDay?where.end:begin+(row.end-row.begin);
      const result={...patch(row,where.key||keyOf(row)),copy:duplicate,start:stamp(begin,row),end:stamp(end,row)};
      if(row.allDay) {
        const finish=new Date(row.end);finish.setDate(finish.getDate()+Math.round((begin-row.begin)/86400000));
        result.end=dayOf(finish);
      }
      return result;
    });
  }
  function paste(at){
    if(!clipboard)return;
    if(clipboard.revision!==state.calendarRevision){clipboard=null;display();throw stale();}
    const {rows,cut}=clipboard,first=rows[0];
    const slot=at||{date:Planner.selectedDate(),minute:minuteOf(first.begin)};
    const begin=instant(slot.date,slot.minute??minuteOf(first.begin));
    return apply(reposition(rows,first,{begin,end:begin+first.end-first.begin,key:slot.key},!cut));
  }
  function bulk(rows){
    const panel=document.createElement("div");
    function pick(name,values,id){
      const label=document.createElement("label"),el=document.createElement("select");
      label.className="field";label.textContent=name;el.id=id;
      el.add(new Option(tr("Unverändert"),""));
      for(const [v,t] of values)el.add(new Option(t,v));
      label.append(el);panel.append(label);return el;
    }
    const dest=pick(tr("Zielkalender"),books().map(b=>[b.key,b.name]),"bulk-calendar");
    const cat=pick(tr("Kategorie"),[["-1",tr("Keine Kategorie")],...EventEditor.categories().map(c=>["+"+c.name,c.name])],"bulk-category");
    const priority=pick(tr("Priorität"),EventEditor.levels.map(l=>[l.value,l.label]),"bulk-priority");
    const hint=document.createElement("p");hint.className="dialog-detail";panel.append(hint);
    const begin=document.createElement("input"),finish=document.createElement("input"),preview=document.createElement("small");
    for(const [label,field] of [["Beginn",begin],["Ende",finish]]){
      const l=document.createElement("label");l.className="field";field.type="time";l.append(tr(label),field);panel.append(l)
    }
    panel.append(preview);
    function times(row){
      if(!begin.value&&!finish.value)return {};
      if(!begin.value||!finish.value||begin.value===finish.value)throw Error("Bitte zwei unterschiedliche Uhrzeiten wählen.");
      if(!own(row)||row.series||row.organizedByMe)throw Error("Nur lokale Einzeltermine ohne Gäste.");
      const d=new Date(row.begin),date=dayOf(+d);
      if(finish.value<begin.value)d.setDate(d.getDate()+1);
      const start=date+"T"+begin.value,end=dayOf(+d)+"T"+finish.value;
      for(const value of [start,end]){
        const local=new Date(value);
        if(dayOf(+local)+"T"+time(minuteOf(+local))!==value)throw Error("Uhrzeit entfällt bei der Zeitumstellung.")
      }
      return {start,end,clock29:true}
    }
    begin.oninput=finish.oninput=()=>{
      try{preview.textContent=begin.value||finish.value?rows.map(r=>{const t=times(r);return r.title+" · "+t.start.replace("T"," ")+" – "+t.end.replace("T"," ")}).join(" / "):""}catch(e){preview.textContent=e.message}
    };
    dest.onchange=()=>CalendarBooks.moveHint(hint,dest.value,!!dest.value);
    modal(tr("Termine bearbeiten")+" · "+rows.length,panel,async()=>{
      if(!cat.value&&!priority.value&&!dest.value&&!begin.value&&!finish.value)return;
      await apply(rows.map(row=>{
        const item=patch(row,dest.value||keyOf(row));
        Object.assign(item,times(row));if(cat.value)item.category=cat.value==="-1"?"":cat.value.slice(1);
        if(priority.value)item.priority=+priority.value;
        return item;
      }),false);
    });
  }
  function confirmRemoval(rows,revision){
    if(!rows.length || working || AppLock.locked)return;
    const many=rows.length>1;
    const title=many?tr("{count} Termine löschen",{count:rows.length}):tr("Termin löschen");
    const panel=document.createElement("div"),list=document.createElement("ul");
    list.className="event-delete-preview";
    for(const row of rows){
      const entry=document.createElement("li");
      const date=row.begin==null ? row.start : new Date(row.begin).toISOString();
      entry.textContent=row.title+" · "+dateTime(date);
      list.append(entry);
    }
    const note=document.createElement("p");
    note.className="dialog-detail";
    note.textContent=tr("Nur aus dem eigenen Kalender entfernen. Es werden keine Absagen verschickt. Mit Strg+Z kannst du die Löschung rückgängig machen.");
    panel.append(list,note);
    modal(title,panel,async()=>{
      if(working || AppLock.locked)return false;
      working=true;
      try{
        const result=await call("calendarDelete",{revision,ids:rows.map(r=>r.id)});
        remember(result);clipboard=null;
        await refresh();
      }finally{working=false;}
    },tr("Löschen"));
  }
  async function remote(row,revision){
    const x=row.dav_source?row:await call("eventById",{id:row.id});
    if(!x || !x.dav_source || revision!==state.calendarRevision)throw stale();
    if(!remoteWritable(x))return Forms.item("events",row.id);
    confirmBox(tr("Termin löschen"),tr("„{title}“ auch aus „{collection}“ auf dem Server löschen?",{title:x.title,collection:x.dav_name}),async()=>{
      if(working||AppLock.locked)return false;
      working=true;
      try{
        await call("deleteItem",{table:"events",id:x.id,dav_etag:x.dav_etag});
        await refresh();
      }finally{working=false;}
    },tr("Löschen"));
  }
  function remoteWritable(x){
    const source=(state.davSources||[]).find(s=>s.id===x.dav_source);
    let meta={};try{meta=JSON.parse(x.metadata||"{}");}catch{return false;}
    return !!source && !!x.dav_etag && source.ms_editable!==0 && !meta?.ms_readonly &&
      !x.recurrence && !/(?:^|\n)(?:RRULE|RDATE|RECURRENCE-ID)[;:]/i.test(x.ical_raw||"");
  }
  function editor(body,x){
    if(!x.id||x.shared||x.recurrence||/(?:^|\n)(?:RRULE|RDATE|RECURRENCE-ID)[;:]/i.test(x.ical_raw||""))return;
    if(x.dav_source){
      const source=(state.davSources||[]).find(s=>s.id===x.dav_source);
      if(source?.ms_calendar || !remoteWritable(x))return;
    }
    // Organizers use the existing cancellation composer. Never delete an
    // invitation behind the backs of its attendees.
    if(x.meeting_organizer)return;
    const title=body.querySelector("#i-title")?.closest("label");
    if(!title)return;
    const line=document.createElement("div"),revision=state.calendarRevision;
    line.className="event-edit-title";title.before(line);
    const remove=ib(tr("Termin löschen"),"trash",()=>x.dav_source?remote(x,revision):confirmRemoval([x],revision));
    remove.classList.add("event-delete");
    line.append(title,remove);
  }
  async function remove(rows){
    if(working || !rows.length || AppLock.locked)return;
    if(!context || context.revision!==state.calendarRevision)throw stale();
    if(rows.some(row=>row.organizedByMe)){
      if(rows.length>1)throw Error(tr("Bitte die organisierte Besprechung öffnen und absagen."));
      // Bring the existing cancellation action into view. Neither Delete nor
      // an ordinary context menu command may send a cancellation on its own.
      await edit(rows[0]);
      const cancel=[...document.querySelectorAll("#dialog-body button")].find(b=>b.ariaLabel===tr("Besprechung absagen …"));
      cancel?.focus();
      return;
    }
    if(rows.length===1 && rows[0].series)return Series.open(rows[0],null,true);
    if(rows.length===1 && rows[0].sourceId)return remote(rows[0],context.revision);
    if(rows.every(own))confirmRemoval(rows,context.revision);
  }
  async function duplicate(rows){
    await apply(rows.map(row=>({...patch(row,keyOf(row)),copy:true})));
  }
  function quickColor(rows){
    if(!rows.length)return;
    const panel=document.createElement("div"),swatches=document.createElement("div");
    swatches.className="event-swatches";
    const choices=EventEditor.categories(rows.length===1?rows[0].category:"");
    const categories=document.createElement("div");
    categories.className="event-swatches";
    function option(box,label,value,kind,color){
      const b=button(label,"",async()=>{
        formDone();
        await apply(rows.map(row=>{
          const change={...patch(row,keyOf(row)),category:kind==="category"?value:""};
          if(kind==="color")change.color=value;
          return change;
        }));
      },"event-chip");
      b.dataset.kind=kind;b.dataset.value=value;
      b.setAttribute("aria-pressed",String(rows.every(row=>kind==="category"?
        (row.category||"")===value:!row.category&&(row.color||"#3985ff")===value)));
      if(color)b.style.setProperty("--chip-color",color);
      box.append(b);
    }
    for(const {name,color} of choices)option(categories,cats()===marks&&marks.includes(name)?tr(name):name,name,"category",color);
    option(categories,tr("Keine Kategorie"),"","category","");
    for(const [color,label] of Planner.palette)option(swatches,label,color==="#3985ff"?"#4f94ff":color,"color",color==="#3985ff"?"#4f94ff":color);
    option(swatches,tr("Kalenderfarbe verwenden"),"#3985ff","color","");
    const hint=document.createElement("p");hint.className="dialog-detail";
    hint.textContent=tr("Eine direkte Farbwahl entfernt die Kategorie. Regeln zur bedingten Formatierung haben Vorrang.");
    panel.append(tr("Kategorie"),categories,tr("Terminfarbe"),swatches,hint);
    modal(tr("Farbe und Kategorie"),panel);
  }
  function past(id){
    return EventHistory.open(id,async changed=>{
      // Successful restores and permanent deletions consume their old undo
      // snapshots. Do not lose unrelated calendar actions.
      for(let i=history.length-1;i>=0;i--)
        if([...history[i].before,...history[i].after].some(x=>x.id===changed))history.splice(i,1);
      clipboard=null;
      await refresh();
    });
  }
  function actions(rows){
    return [
      ...(rows.length===1&&!rows[0].series?[[tr("Folgetermin erstellen …"),"calendar",()=>Follow221.open(rows[0])]]:[]),
      [tr("Duplizieren"),"copy",()=>duplicate(rows)],
      ...(rows.length===1 && !rows[0].organizedByMe && !rows[0].series
        ? [[tr("Änderungsverlauf"),"clock",()=>past(rows[0].id)]]:[]),
      [tr("Farbe und Kategorie"),"marker",()=>quickColor(rows)],
      [tr("Kopieren")+"   Ctrl+C","copy",()=>copy(rows,false)],
      [tr("Ausschneiden")+"   Ctrl+X","folder_move",()=>copy(rows,true)],
      [tr("Termine bearbeiten")+" …","edit",()=>bulk(rows)],
      [tr("Auswahl aufheben"),"close",()=>{selected.clear();display();}],
      [rows.length>1?tr("{count} Termine löschen",{count:rows.length}):rows[0]?.organizedByMe?tr("Besprechung absagen …"):tr("Termin löschen"),"trash",()=>remove(rows),"event-delete"]
    ];
  }
  function more(){
    const items=[
      [tr("Kalenderoptionen"),"settings",settings],
      [tr("Kalenderpapierkorb"),"trash",()=>past(0)],
      [tr("Bedingte Formatierung …"),"flag",formatRules],
      [tr("Feiertage importieren …"),"calendar",()=>Holidays.open()],
      [tr("Kalender drucken"),"print",context.print]
    ];
    if(history.length)items.unshift([tr("Rückgängig")+"   Ctrl+Z","undo",undo]);
    if(clipboard)items.unshift([tr("Einfügen")+"   Ctrl+V","copy",()=>paste(cursorSlot)]);
    if(selected.size)items.unshift(...actions([...selected.values()]));
    menu(tr("Kalenderaktionen"),items);
  }
  function attach(ctx){
    if(context?.revision!==state.calendarRevision)selected.clear();
    // Never let Delete act on hidden appointments after changing the visible
    // period or hiding a calendar while a selection is still active.
    if(selected.size){
      const onScreen=new Set(ctx.items.filter(own).map(r=>r.id));
      for(const id of selected.keys())if(!onScreen.has(id))selected.delete(id);
    }
    context={...ctx,revision:state.calendarRevision};
    cancelDrag?.();cursorSlot=null;
    const nav=ctx.nav;
    const back=ib(tr("Rückgängig"),"undo",undo);
    back.classList.add("calendar-undo");
    const group=button(tr("Auswahl"),"check",()=>menu(tr("Termine bearbeiten"),actions([...selected.values()])),"calendar-selection");
    nav.append(group,back,ib(tr("Kalender drucken"),"print",ctx.print),ib(tr("Kalenderaktionen"),"more",more));
    display();
  }
  function column(col,day,book){
    const h=hours(day),p=prefs(), date=Planner.iso(day);
    col.dataset.date=date;
    col.style.setProperty("--cal-minute-step","calc(var(--hour-height) * "+p.step+" / 60)");
    col.style.setProperty("--work-from",h.active?min(h.start)/14.4+"%":"0%");
    col.style.setProperty("--work-until",h.active?min(h.end2||h.end)/14.4+"%":"0%");
    TimeBuffers.outside(col,day);
    if(!local(book))return;
    const slot=e=>({date,key:col.closest("[data-book]")?.dataset.book||book.key,minute:Math.min(1440-p.step,point(col,e.clientY))});
    col.addEventListener("pointermove",e=>{if(e.target===col&&!e.buttons)cursorSlot=slot(e);});
    col.addEventListener("contextmenu",e=>{
      if(e.target!==col)return;e.preventDefault();
      const at=slot(e);cursorSlot=at;
      menu(at.date+" · "+time(at.minute),[
        [tr("Neuer Termin"),"calendar",()=>Forms.item("events",0,{...CalendarBooks.target(book),start:date+"T"+time(at.minute)})],
        ...(clipboard?[[tr("Einfügen"),"copy",()=>paste(at)]]:[]),
        [tr("Kalenderoptionen"),"settings",settings]
      ]);
    });
  }
  function point(col,y){
    const bounds=col.getBoundingClientRect(),step=prefs().step;
    return Math.max(0,Math.min(1440,Math.round((y-bounds.top)*1440/bounds.height/step)*step));
  }
  function booksRemoteWritable(row){
    return (state.davSources||[]).some(s=>s.id===row.sourceId && s.ms_editable!==0);
  }
  function bind(node,row){
    eventRows.set(node,row);
    if(!own(row)){
      if(!row.shared && !row.series && row.sourceId && booksRemoteWritable(row)){
        // Group changes need the existing editor and its explicit Save action.
        // Leave local batch moves and all other remote calendars unchanged.
        if(node.classList.contains("time-event") && !row.allDay && MsGroupEdit.writable(row)){
          let moved=false;
          node.addEventListener("click",e=>{
            if(moved){e.preventDefault();e.stopImmediatePropagation();moved=false;}
          },true);
          node.addEventListener("pointerdown",e=>{
            if(e.button!==0||!e.isPrimary||e.pointerType==="touch"||e.ctrlKey||e.metaKey)return;
            moved=false;
            startDrag(e,node,row,()=>{moved=true;setTimeout(()=>{moved=false;},400);},true);
          });
        }
        node.addEventListener("contextmenu",wrap(async e=>{
          const x=await call("eventById",{id:row.id});
          if(!x||!node.isConnected)return;
          const items=[[tr("Bearbeiten"),"edit",()=>edit(row)]];
          if(remoteWritable(x))items.push([tr("Termin löschen"),"trash",()=>remove([row]),"event-delete"]);
          menu(row.title,items);
        }));
        node.addEventListener("contextmenu",e=>{e.preventDefault();e.stopPropagation();});
      }
      return;
    }
    node.dataset.eventId=row.id;
    let suppress=false;
    node.addEventListener("click",event=>{
      if(suppress||event.ctrlKey||event.metaKey||event.shiftKey){
        event.preventDefault();event.stopImmediatePropagation();
        if(!suppress)toggle(row);suppress=false;
      }
    },true);
    node.addEventListener("contextmenu",e=>{
      e.stopPropagation();e.preventDefault();
      if(row.series)return wrap(()=>edit(row))();
      const rows=selected.has(row.id)?[...selected.values()]:[row];
      menu(row.title,[[tr("Bearbeiten"),"edit",()=>edit(row)],
        [selected.has(row.id)?tr("Auswahl aufheben"):tr("Auswählen"),"check",()=>toggle(row)],...actions(rows)]);
    });
    if(node.classList.contains("time-event")){
      for(const side of ["top","bottom"]){
        const handle=document.createElement("span");handle.className="cal-grip "+side;handle.dataset.edge=side;
        handle.setAttribute("aria-hidden","true");node.append(handle);
      }
    }
    node.addEventListener("pointerdown",e=>{
      if(e.button!==0||!e.isPrimary||e.pointerType==="touch")return;
      suppress=false;
      startDrag(e,node,row,()=>{suppress=true;setTimeout(()=>{suppress=false;},400);});
    });
  }
  function pickPaste(date,minute,book){
    if(!clipboard||!local(book))return false;
    cursorSlot={date,minute,key:book.key};
    notify(date+" · "+time(minute)+" · "+tr("Einfügen")+" Ctrl+V");
    return true;
  }
  function startDrag(ev,node,row,suppress,group=false){
    if(working||AppLock.locked)return;
    cancelDrag?.();
    const scope=new AbortController(),opt={signal:scope.signal,capture:true};
    const edge=ev.target.dataset.edge,step=prefs().step;
    const source=node.closest(".schedule-col"),startDay=source?.dataset.date;
    const offset=source?point(source,ev.clientY)-Math.round(minuteOf(row.begin)/step)*step:0;
    const rows=!edge&&selected.has(row.id)?[...selected.values()]:[row];
    let active=false,where,frame,board,last;
    const hint=document.createElement("div"),mark=document.createElement("div");
    hint.className="time-hint";hint.setAttribute("role","status");mark.className="time-mark";
    function clear(){
      scope.abort();cancelAnimationFrame(frame);
      mark.remove();hint.remove();node.classList.remove("cal-dragging");
      if(active)suppress();
      if(node.hasPointerCapture(ev.pointerId))node.releasePointerCapture(ev.pointerId);
      cancelDrag=null;
    }
    cancelDrag=clear;
    function preview(e){
      where=null;board=null;
      const hit=document.elementFromPoint(e.clientX,e.clientY);
      const target=hit?.closest(".schedule-col,.schedule-day,.schedule-allcol,.calday,.book-chip");
      mark.remove();hint.hidden=true;
      if(!target||!target.closest(".calendar-page"))return;
      const date=target.dataset.date||dayOf(row.begin), key=target.dataset.bookKey||target.closest("[data-book]")?.dataset.book;
      if(group){
        if(!target.classList.contains("schedule-col") || (key&&key!==keyOf(row)) || e.ctrlKey || e.metaKey)return;
      }else if(key&&!books().some(b=>b.key===key))return;
      const col=target.classList.contains("schedule-col")?target:null;
      const duplicate=!edge&&(ev.ctrlKey||e.ctrlKey||ev.metaKey||e.metaKey);
      if(row.series&&(duplicate||key&&key!==keyOf(row)))return;
      let begin=row.begin,end=row.end;
      board=col?.closest(".schedule");
      if(edge){
        if(!col)return;
        const t=instant(date,point(col,e.clientY));
        if(edge==="top")begin=t;else end=t;
        if(end<=begin)return;
      }else{
        let at=minuteOf(row.begin);
        if(col&&!row.allDay)at=Math.min(1440-step,Math.max(0,point(col,e.clientY)-(startDay===dayOf(row.begin)?offset:0)));
        begin=instant(date,at);
        if(minuteOf(begin)!==at){hint.hidden=false;hint.textContent=tr("Diese Uhrzeit entfällt durch die Zeitumstellung. Bitte wähle eine andere Uhrzeit.");return;}
        end=begin+(row.end-row.begin);
        if(row.allDay){const d=new Date(row.end);d.setDate(d.getDate()+Math.round((begin-row.begin)/86400000));end=+d;}
      }
      where={begin,end,key,duplicate};
      const [from,to]=TimeBuffers.bounds({...row,begin,end});
      const clashes=conflict(from,to,duplicate?[]:rows);
      mark.classList.toggle("conflict",clashes);hint.classList.toggle("conflict",clashes);
      if(col&&!row.allDay){
        const a=dayOf(begin)<date?0:minuteOf(begin),b=dayOf(end)>date?1440:minuteOf(end);
        mark.style.top=a/14.4+"%";mark.style.height=Math.max(1,b-a)/14.4+"%";col.append(mark);
      }
      hint.textContent=[duplicate?tr("Kopieren"):"",dayOf(begin),row.allDay?tr("Ganztägig"):time(minuteOf(begin))+" – "+time(minuteOf(end)),
        row.allDay?"":EventEditor.spanText(Math.round((end-begin)/60000)),key?books().find(b=>b.key===key)?.name:"",clashes?(row.allDay?tr("Überschneidung"):clashLabel(begin,end,duplicate?[]:rows,(begin-from)/60000,(to-end)/60000)):""].filter(Boolean).join(" · ");
      hint.hidden=false;
      hint.style.left=Math.max(4,Math.min(innerWidth-hint.offsetWidth-5,e.clientX+10))+"px";
      hint.style.top=Math.max(4,Math.min(innerHeight-hint.offsetHeight-6,e.clientY+18))+"px";
    }
    function scroll(){
      if(!node.isConnected||AppLock.locked)return clear();
      if(board){
        const min=board.querySelector(".schedule-cap").getBoundingClientRect().bottom+16;
        const max=Math.min(innerHeight,board.getBoundingClientRect().bottom)-16;
        const delta=Math.min(0,last.clientY-min)+Math.max(0,last.clientY-max);
        const before=board.scrollTop;
        if(delta)board.scrollTop+=Math.sign(delta)*Math.min(12,Math.ceil(Math.abs(delta)/3));
        if(before!==board.scrollTop)preview(last);
      }
      frame=requestAnimationFrame(scroll);
    }
    window.addEventListener("pointermove",e=>{
      if(e.pointerId!==ev.pointerId)return;
      if(!active){
        if(Math.hypot(e.clientX-ev.clientX,e.clientY-ev.clientY)<4)return;
        if(!node.isConnected)return clear();
        active=true;node.setPointerCapture(ev.pointerId);document.body.append(hint);
        node.classList.add("cal-dragging");frame=requestAnimationFrame(scroll);
      }
      e.preventDefault();last=e;preview(e);
    },opt);
    window.addEventListener("pointerup",e=>{
      if(e.pointerId!==ev.pointerId)return;
      if(active)preview(e);
      clear();
      if(!active||!where||!node.isConnected||state.page!=="events"||document.querySelector("dialog[open]"))return;
      e.preventDefault();e.stopPropagation();
      if(!where.duplicate&&where.begin===row.begin&&where.end===row.end&&(!where.key||where.key===keyOf(row)))return;
      if(group)return wrap(()=>MsGroupEdit.move(row,where))();
      wrap(()=>row.series?Series.open(row,where):apply(reposition(rows,row,where,where.duplicate)))();
    },opt);
    node.addEventListener("lostpointercapture",clear,opt);
    window.addEventListener("pointercancel",clear,opt);window.addEventListener("blur",clear,opt);
    window.addEventListener("keydown",e=>{if(e.key==="Escape"){e.preventDefault();e.stopImmediatePropagation();clear();}},opt);
  }
  document.addEventListener("keydown",e=>{
    if(typeof state==="undefined"||mode!=="main"||state.page!=="events"||AppLock.locked||!context?.nav.isConnected||
      e.target.isContentEditable||e.target.closest("input,textarea,select")||document.querySelector("dialog[open]")||cancelDrag)return;
    if(e.key==="Escape"){selected.clear();clipboard=null;display();return;}
    if(e.key==="Delete"&&!e.ctrlKey&&!e.metaKey&&!e.altKey&&!e.shiftKey&&!e.repeat){
      const focused=eventRows.get(e.target.closest("[data-event-id]"));
      const target=selected.size?[...selected.values()]:focused&&!focused.shared?[focused]:[];
      if(target.length){
        e.preventDefault();e.stopImmediatePropagation();wrap(()=>remove(target))();
      }
      return;
    }
    if(!(e.ctrlKey||e.metaKey)||e.altKey||e.shiftKey||e.repeat)return;
    const key=e.key.toLowerCase(),row=eventRows.get(e.target.closest("[data-event-id]"));
    const rows=selected.size?[...selected.values()]:row&&own(row)&&!row.series?[row]:[];
    const run=key==="z"&&history.length?undo:key==="p"?context.print:
      key==="d"&&rows.length?()=>duplicate(rows):
      key==="v"&&clipboard?()=>paste(cursorSlot):
      (key==="x"||key==="c")&&rows.length?()=>copy(rows,key==="x"):
      key==="a"?()=>{for(const r of context.items)if(own(r)&&!r.series)selected.set(r.id,r);display();}:null;
    if(run){e.preventDefault();e.stopImmediatePropagation();wrap(run)();}
  },true);
  function pause22(a,b,p){
    const minutes=b-a>=60?p.long22:p.breaks;
    return !minutes||b-a<minutes+5?[a,b]:p.late22?[a+minutes,b]:[a,b-minutes]
  }
  return {refresh221:refresh,pause22,saved,remember,editor,reset,prefs,hours,workplace,settings,bind,attach,display,column,conflict,clashLabel,edit,pickPaste};
})();

// A follow-up is an independent local event. Never turn it into a recurring master.
const Follow221=(()=>{
  const el=(tag,text="")=>{const e=document.createElement(tag);e.textContent=text;return e};
  const day=d=>Planner.iso(d), noon=s=>new Date(s+"T12:00:00");
  const clock=d=>String(d.getHours()).padStart(2,"0")+":"+String(d.getMinutes()).padStart(2,"0");
  const pretty=s=>noon(s).toLocaleDateString("de-DE",{weekday:"short",day:"2-digit",month:"2-digit",year:"numeric"});
  const sourceDay=x=>x.all_day?x.start.slice(0,10):day(new Date(x.start));
  function move(x,date){
    const original=sourceDay(x);
    if(date===original)throw Error(tr("Bitte einen anderen Tag als den Ausgangstermin wählen."));
    if(x.all_day){
      const offset=x.end?Math.round((noon(x.end.slice(0,10))-noon(original))/86400000):0;
      const end=noon(date);end.setDate(end.getDate()+offset);
      return {start:date,end:x.end?day(end):""};
    }
    const a=new Date(x.start),b=new Date(x.end||x.start),t=noon(date);
    t.setHours(a.getHours(),a.getMinutes(),a.getSeconds(),a.getMilliseconds());
    if(day(t)!==date||clock(t)!==clock(a))throw Error(pretty(date)+" · "+tr("Diese Uhrzeit entfällt durch die Zeitumstellung."));
    const end=new Date(+t+(b-a));
    function stamp(d){
      if(x.start.endsWith("Z"))return d.toISOString().replace(/\.000Z$/,"Z");
      const value=day(d)+"T"+clock(d)+(d.getSeconds()||d.getMilliseconds()?":"+d.toISOString().slice(17,23).replace(/\.000$/,""):"");
      if(+new Date(value)!==+d)throw Error(tr("Die Endzeit ist bei der Zeitumstellung nicht eindeutig."));
      return value;
    }
    return {start:stamp(t),end:x.end?stamp(end):""};
  }
  function picker(box,x,revision,editor=null){
    const override=new Map(),resources=new Map(),completed=new Set();
    function current24(){
      if(!editor)return x;
      const field=k=>editor.querySelector("#i-"+k);
      const all=field("all_day").checked,end=field("end").value;
      let finish=end;
      if(all&&end){const d=noon(end);d.setDate(d.getDate()+1);finish=day(d)}

      return {...x,title:field("title")?.value||"",location:field("location")?.value||"",start:field("start")?.value||x.start,end:finish,all_day:field("all_day")?.checked??x.all_day}
    }
    function entry24(data,date){
      const base=move(data,date),change=override.get(date);
      if(!change)return base;
      if(change.place!==undefined)base.location=change.place;
      if(change.time&&!data.all_day){
        const at=new Date(date+"T"+change.time),duration=Date.parse(base.end||base.start)-Date.parse(base.start);
        if(!Number.isFinite(+at)||clock(at)!==change.time)throw Error("Uhrzeit prüfen · "+date);
        const stamp=d=>day(d)+"T"+clock(d);
        base.start=stamp(at);if(base.end)base.end=stamp(new Date(+at+duration))
      }
      return base
    }
    async function check24(date,output){
      const token=String(1+Number(output.dataset.check28||0));output.dataset.check28=token;
      try{
        const data=current24(),v=entry24(data,date),a=new Date(v.start+(data.all_day?"T00:00":"")),b=new Date((v.end||v.start)+(data.all_day?"T00:00":""));
        if(data.all_day&&!v.end)b.setDate(b.getDate()+1);
        const until=new Date(b);until.setDate(until.getDate()+1);
        const data24=await Planner.occurrences(day(a),day(until),true);
        if(!output.isConnected||state.locked||output.dataset.check28!==token)return;
        const names=new Set();
        for(const row of data24.items){
          if(row.busy===false)continue;
          const [start,end]=TimeBuffers.bounds(row);
          if(start<Math.max(+b,+a+60000)&&end>+a)names.add((CalendarBooks.all(true).find(book=>book.key===CalendarBooks.keyFor(row))?.name||"Kalender")+" · "+(row.allDay?"ganztägig":clock(new Date(row.begin))))
        }
        output.textContent=names.size?"Überschneidung · "+[...names].join(", "):data24.issues?.length?"Belegung unvollständig":"Keine Überschneidung";
      }catch{output.textContent="Belegung nicht prüfbar."}
    }
    const chosen=new Set(),base=sourceDay(x),month=noon(base);
    month.setDate(1);month.setMonth(month.getMonth()+1);
    const head=el("div"),title=el("strong"),grid=el("div"),summary=el("div"),note=el("div"),guests=el("input");
    head.style.cssText="display:grid;grid-template-columns:auto 1fr auto;align-items:center;margin-block:6px";title.style.textAlign="center";
    grid.style.cssText="display:grid;grid-template-columns:repeat(7,minmax(0,1fr));gap:3px;text-align:center";
    summary.style.cssText="display:flex;flex-wrap:wrap;gap:4px;margin-block:6px";
    const next=step=>{month.setMonth(month.getMonth()+step);draw()};
    head.append(ib(tr("Vorheriger Monat"),"chevron_left",()=>next(-1)),title,ib(tr("Nächster Monat"),"chevron_right",()=>next(1)));
    const more=button(tr("Weitere Termine hinzufügen"),"plus",()=>next(1));
    const info=el("small",tr("Einen oder mehrere Tage anklicken. Erneut klicken entfernt die Auswahl."));
    info.className="dialog-detail";
    box.append(head,grid,info,summary,more,note);
    const submit=$("#dialog .submit");
    const poll=button("Erst abstimmen …","calendar",()=>{
      const data=current24();
      if(data.all_day||chosen.size<2)return notify("Mindestens zwei Tage mit Uhrzeit wählen.");
      const dates=[...chosen].sort().map(date=>entry24(data,date));
      const places25=dates.map(v=>v.location??data.location??"");
      const local=d=>day(d)+"T"+clock(d);
      MailPolls.create(true,{title:data.title,places25,minutes:Math.max(1,Math.round((Date.parse(data.end||data.start)-Date.parse(data.start))/60000)),dates:dates.map(v=>local(new Date(v.start))),guests:guests.checked?preview.map(g=>g.address):[]})
    });
    box.append(poll);
    function draw(){
      poll.hidden=chosen.size<2||!!current24().all_day;
      title.textContent=month.toLocaleDateString("de-DE",{month:"long",year:"numeric"});
      grid.replaceChildren();
      for(const d of ["Mo","Di","Mi","Do","Fr","Sa","So"])grid.append(el("small",d));
      const d=new Date(month);
      for(let i=0;i<(d.getDay()+6)%7;i++)grid.append(el("span"));
      while(d.getMonth()===month.getMonth()){
        const date=day(d),b=button(String(d.getDate()),null,()=>{
          if(chosen.has(date)){chosen.delete(date);override.delete(date)}else chosen.add(date);
          draw();grid.querySelector('[data-date="'+date+'"]')?.focus({preventScroll:true});
        });
        b.dataset.date=date;b.title=pretty(date);b.setAttribute("aria-label",b.title);
        b.disabled=date===base;b.setAttribute("aria-pressed",String(chosen.has(date)));
        b.style.cssText="min-width:0;justify-content:center;padding:4px 0";
        if(chosen.has(date))b.style.cssText+=";background:var(--selected,#203f62);outline:1px solid var(--focus-ring,#5c9cdd)";
        grid.append(b);d.setDate(d.getDate()+1);
      }
      summary.replaceChildren();
      for(const date of [...chosen].sort()){
        const tag=button(pretty(date)+" ×",null,()=>{chosen.delete(date);override.delete(date);draw()});
        const output=el("small","Belegung prüfen …"),line=el("div"),place=el("input"),time=el("input");
        line.className="toolrow";line.style.width="100%";time.type="time";
        const data=current24(),change=override.get(date)||{};
        time.value=change.time||(!data.all_day?clock(new Date(data.start)):"");time.hidden=!!data.all_day;
        place.value=change.place??data.location??"";place.placeholder="Ort";place.ariaLabel="Ort · "+date;time.ariaLabel="Uhrzeit · "+date;
        time.onchange=()=>{change.time=time.value;override.set(date,change);check24(date,output)};
        place.oninput=()=>{change.place=place.value;override.set(date,change)};
        tag.style.background="var(--selected,#203f62)";line.append(tag,time,place,output);summary.append(line);
        if(completed.has(date)){output.textContent="Übertragen";time.disabled=place.disabled=true}else check24(date,output);
      }
      more.hidden=!chosen.size;
      const total=chosen.size+(x.id?0:1);
      submit.textContent=total>1?total+" "+tr("Termine erstellen"):tr("Termin erstellen");
    }
    box.refreshTime28=draw;
    draw();
    let preview=[];
    const original=document.createElement("input");original.type="checkbox";
    if(editor&&x.id&&!x.dav_source){
       const l=el("label");l.className="check";l.append(original," Auch Zeit und Ort des ursprünglichen Termins ändern");box.append(l)
    }
    guests.type="checkbox";
    if(x.id&&!x.dav_source)call("meetingDetails",{id:x.id}).then(result=>{
      if(!box.isConnected||!$("#dialog").open)return;
      preview=(result.host?result.members:result.drafts221||[]).map(({address,optional})=>({address,optional}));
      if(preview.length){
        const label=el("label");label.className="check";
        label.append(guests,tr("Teilnehmer für Einladungen vormerken")+" ("+preview.length+")");
        const detail=el("small",preview.map(g=>g.address).join(", ")+" · "+tr("Kein automatischer Versand."));
        detail.style.overflowWrap="anywhere";note.append(label,detail);
      }
    }).catch(()=>{note.textContent=tr("Teilnehmer nicht verfügbar.")});
    const key=x.local_calendar?"local:"+x.local_calendar:"main",audience=x.dav_source?[]:CalendarBooks.audience(key);
    if(audience.length)box.append(el("p",tr("Die neuen Termine sind im freigegebenen Kalender sichtbar.")));
    let committed=false;
    return async data=>{
      if(committed)return;
      if(!chosen.size)throw Error(tr("Bitte mindestens einen weiteren Tag wählen."));
      if(data.dav_source){
        const source=state.davSources.find(s=>s.id===Number(data.dav_source));
        if(!source||!data.dav_etag||source.ms_calendar||source.ms_editable===0||data.meeting_organizer||data.invitation_organizer||data.invite16||data.recurrence||data.ical_raw?.match(/^(ATTENDEE|ORGANIZER|RRULE)[;:]/mi)||MailFocus.offline())throw Error("Nur eigene beschreibbare CalDAV-Einzeltermine ohne Einladung im Onlinemodus.");
        const failed=[];
        for(const date of [...chosen].sort()){
          if(completed.has(date))continue;
          if(state.locked)throw Error("Kalender gesperrt.");
          if(!resources.has(date))resources.set(date,crypto.randomUUID());
          const v=entry24(data,date);
          try{
            await call("saveItem",{table:"events",data:{title:data.title,location:v.location??data.location,description:data.description||"",all_day:!!data.all_day,...v,dav_source:source.id,resource_token:resources.get(date),follow24:true,recurrence:"",reminder_minutes:data.reminder_minutes??null}});
            completed.add(date)
          }catch{failed.push(pretty(date))}
        }
        if(failed.length){draw();throw Error("Nicht bestätigt · "+failed.join(", ")+". Kalender prüfen. Erneut versuchen sendet nur offene Termine.")}
        committed=true;await CalendarActions.refresh221();notify(completed.size+" Termine übertragen");return
      }
      if(data.local_calendar!=x.local_calendar)throw Error(tr("Bitte nach dem Kalenderwechsel die Tage erneut auswählen."));
      const dates221=[...chosen].sort().map(date=>entry24(data,date));
      if(!x.id)dates221.unshift({start:data.start,end:data.end});
      const result=await call("calendarBatch",{revision,original29:original.checked,source221:x.id||0,draft221:x.id?null:data,timing28:x.id&&editor?{all_day:!!data.all_day,start:data.start,end:data.end,location:data.location}:null,dates221,guests221:guests.checked,preview221:preview,audience});
      committed=true;CalendarActions.remember(result);
      await CalendarActions.refresh221();
      if(original.checked)notify("Termin geändert und Folgetermine erstellt.");else notify(result.after.length+" "+tr(result.after.length===1?"Termin erstellt":"Termine erstellt"));
    };
  }
  async function open(row){
    const revision=state.calendarRevision;
    if(!row.localStart221||row.shared||row.sourceId||row.series||AppLock.locked)throw Error(tr("Bitte den Termin erneut öffnen."));
    const x={id:row.id,title:row.title,location:row.location,start:row.localStart221,end:row.localEnd221,all_day:row.allDay,local_calendar:row.localCalendar||null};
    const p=el("div"),name=el("strong",x.title),detail=el("p",[x.location,x.all_day?tr("Ganztägig"):clock(new Date(x.start))+(x.end?" – "+clock(new Date(x.end)):"")].filter(Boolean).join(" · "));
    p.style.overflowWrap="anywhere";detail.className="dialog-detail";p.append(name,detail);
    modal(tr("Folgetermin erstellen"),p,()=>save(x),tr("Termin erstellen"));
    $("#dialog .cancel").textContent=tr("Abbrechen");
    const save=picker(p,x,revision);
  }
  function options(x,series){
    const list=[["","Einmaliger Termin"]];
    if(!series&&!x.recurrence&&!x.room19&&!x.invite16&&(!x.dav_source||state.davSources.some(s=>s.id===x.dav_source&&!s.ms_calendar&&s.ms_editable!==0))&&!x.review_followup&&!x.invitation_organizer)list.push(["follow221","An einem anderen Tag wiederholen …"]);
    list.push(["FREQ=DAILY","Täglich"],["FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR","Werktags"],["FREQ=WEEKLY","Wöchentlich"],["FREQ=WEEKLY;INTERVAL=2","Alle zwei Wochen"],["FREQ=MONTHLY","Monatlich"],["FREQ=YEARLY","Jährlich"]);
    if(x.recurrence&&!list.some(([k])=>k===x.recurrence))list.push([x.recurrence,"Bestehende benutzerdefinierte Serie"]);
    list.push(["custom221","Benutzerdefiniert …"]);
    return list.map(([k,t])=>[k,tr(t)]);
  }
  function bind(body,x,revision){
    const rule=body.querySelector("#i-recurrence"),book=body.querySelector("#i-book"),panel=el("div");
    panel.className="repeat221";rule.closest("label").after(panel);
    const submit=$("#dialog .submit"),label=submit.textContent;
    let edited=false;
    body.addEventListener("input",e=>{if(x.id&&!["i-start","i-end","i-all_day","i-location"].includes(e.target.id)&&e.target!==rule&&!panel.contains(e.target)&&e.target.matches("input,textarea,select"))edited=true;});
    body.addEventListener("change",e=>{
      if(rule.value==="follow221"&&["i-start","i-end","i-all_day","i-location"].includes(e.target.id))panel.refreshTime28?.()
    });
    let save,custom;
    function update(){
      panel.replaceChildren();submit.textContent=label;save=custom=null;
      const remote=book?.value.startsWith("dav:");
      const follow=rule.querySelector('[value="follow221"]');
      if(follow){follow.disabled=!!remote&&(!x.id||!x.dav_source);if(follow.disabled&&rule.value==="follow221")rule.value=""}
      if(rule.disabled)return;
      if(rule.value==="follow221"){
        const base=x.id?x:{start:body.querySelector("#i-start").value,all_day:body.querySelector("#i-all_day").checked,local_calendar:book?.value.startsWith("local:")?Number(book.value.slice(6)):null};
        if(!base.start){rule.value="";return notify(tr("Bitte zuerst den Beginn festlegen."))}
        if(x.id)panel.append(el("small",tr("Uhrzeit, Dauer und Ort aus diesem Fenster gelten für die Folgetermine. Ohne zusätzliche Auswahl bleibt der ursprüngliche Termin unverändert.")));
        save=picker(panel,base,revision,body);
      }else if(rule.value==="custom221"){
        const fields=el("div");fields.className="fields2";panel.append(fields);
        function field(text,control){const l=el("label",tr(text));l.className="field";l.append(control);fields.append(l);return control}
        const every=field("Alle",el("input")),unit=field("Zeiteinheit",el("select")),count=field("Anzahl einschließlich Starttermin",el("input"));
        for(const [k,t] of [["DAILY","Tage"],["WEEKLY","Wochen"],["MONTHLY","Monate"],["YEARLY","Jahre"]])unit.add(new Option(tr(t),k));
        unit.value="WEEKLY";every.type=count.type="number";every.min="1";count.min="2";every.max=count.max="999";every.required=true;every.value="1";count.placeholder=tr("Unbegrenzt");
        custom=()=>{if(!every.checkValidity()||!count.checkValidity())throw Error(tr("Bitte das Intervall und die Anzahl prüfen."));
          return "FREQ="+unit.value+";INTERVAL="+every.valueAsNumber+(count.value?";COUNT="+count.valueAsNumber:"")};
      }
    }
    rule.addEventListener("change",update);
    book?.addEventListener("change",()=>{if(rule.value==="follow221")rule.value="";update()});
    body._repeat221=async data=>{
      if(rule.value==="custom221")data.recurrence=custom();
      if(rule.value!=="follow221")return false;
      if(edited)throw Error(tr("Bitte die Änderungen zuerst als Einzeltermin speichern und den Termin erneut öffnen."));
      data.recurrence="";await save(x.id?{...x,start:data.start,end:data.end,all_day:data.all_day,location:data.location}:data);return true;
    };
  }
  return {open,move,options,bind};
})();
