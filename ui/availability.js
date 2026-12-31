"use strict";
const Availability = (() => {
  const minute = 60000, hour = 60 * minute;
  const clock = I18n.formatter(Intl.DateTimeFormat, { hour:"2-digit", minute:"2-digit" });
  const zonedClock = I18n.formatter(Intl.DateTimeFormat, { hour:"2-digit", minute:"2-digit", timeZoneName:"short" });
  const dateLabel = I18n.formatter(Intl.DateTimeFormat, { weekday:"short", day:"numeric", month:"short" });
  const dateAt = date => new Date(date + "T00:00:00");
  function plusDays(d,n) { const next=new Date(d); next.setDate(next.getDate()+n); return next; }
  function node(tag, cls, value) {
    const el=document.createElement(tag);
    if (cls) el.className=cls;
    if (value!==undefined) el.textContent=value;
    return el;
  }
  function coverage(source) {
    if (source?.cached===0 || source?.cached===false) return [Infinity,-Infinity];
    const spec=source?.spec;
    if (!spec || spec.period==="laufend") return [-Infinity,Infinity];
    if (Array.isArray(source.extent)) return source.extent;
    // For old snapshots only the civil dates are known. These are the hours
    // shared in every possible sender timezone, from UTC-12 through UTC+14.
    return [Date.parse(spec.from+"T00:00:00Z")+12*hour,Date.parse(spec.until+"T00:00:00Z")-14*hour];
  }
  function overlap(busy,a,b) {
    let lo=0, hi=busy.length;
    while (lo<hi) {
      const mid=Math.floor((lo+hi)/2);
      if (busy[mid][1]<=a) lo=mid+1; else hi=mid;
    }
    return lo<busy.length && busy[lo][0]<b;
  }
  async function read(ids,first,after,ownToken=null) {
    if(!ids.length)return {sources:[],version:null,lo:-Infinity,hi:Infinity,busy:[]};
    const local=ids.filter(k=>typeof k==="string").map(k=>Number(k.slice(6)));
    const remote=ids.filter(k=>typeof k==="number");
    const start=Planner.iso(first),until=Planner.iso(after);
    for(const id of remote.filter(id=>MicrosoftCalendar.kind(id))){
      await call("msCalendarRange",{id,from:start,until});
    }
    const data=await call("availabilityData",{ids:remote,local_ids:local,from:start,until});
    // An all-day entry from another zone can extend into either neighbouring local date.
    const from=Planner.iso(plusDays(first,-2)), to=Planner.iso(plusDays(after,2));
    // A retry may follow a lost response to a successful save.
    const records=ownToken ? data.records.filter(r=>r.shared || r.source_key!=="planner:"+ownToken) : data.records;
    const expanded=records.length ? await Planner.expandForPlanning(records,from,to) : {items:[],issues:[]};
    if (expanded.issues.length) throw Error(expanded.issues.join(" "));
    let lo=-Infinity,hi=Infinity;
    for (const source of data.sources) {
      const [a,b]=coverage(source); lo=Math.max(lo,a); hi=Math.min(hi,b);
    }
    const busy=[];
    const extra=remote.includes(0)||local.length?await Planning133.range(first,after):[];
    const reserved=expanded.items.concat(extra.filter(r=>!ownToken||r.poll!==ownToken)).filter(item=>item.busy).map(TimeBuffers.bounds).sort((a,b)=>a[0]-b[0]);
    for (const [a,b] of reserved) {
      if(!(b>a))continue;
      const last=busy[busy.length-1];
      if (last && a<=last[1]) last[1]=Math.max(last[1],b);
      else busy.push([a,b]);
    }
    return {sources:data.sources, version:data.version, lo,hi,busy,reserved};
  }
  async function combined(ids, first, after, live, token=null, start=+first, end=+after) {
    if(!live)return read(ids,first,after,token);
    const [local,graph]=await Promise.all([
      read(ids,first,after,token),
      call("msGetSchedule",{id:live.id,addresses:live.addresses,start:start/1000,end:end/1000})
    ]);
    if(graph.unavailable.length)throw Error(tr("Keine Verfügbarkeit für {addresses}.",{addresses:graph.unavailable.join(", ")}));
    const busy=[];
    for(const interval of [...local.busy,...graph.busy].sort((a,b)=>a[0]-b[0])) {
      const last=busy[busy.length-1];
      if(last && interval[0]<=last[1])last[1]=Math.max(last[1],interval[1]);
      else busy.push([...interval]);
    }
    return {...local,busy};
  }
  function openMeeting(ids, start, end, people, account, live, again) {
    const panel=node("div","planned-meeting");
    const when=node("p","planned-when",dateLabel.format(start)+" · "+zonedClock.format(start)+" – "+zonedClock.format(end));
    const to=node("p","dialog-detail",people.join(", "));
    const title=node("input"), location=node("input");
    title.required=true; title.maxLength=500; title.autocomplete="off";
    const field=(name,input)=>{const wrap=node("label","field",name); wrap.append(input); return wrap;};
    const back=button(I18n.translate("Andere Zeit wählen"),"calendar",again);
    const target=node("select");
    const localBooks=CalendarBooks.all().filter(b=>b.key==="main" || b.local);
    const selected=localBooks.filter(b=>ids.includes(b.local ? b.key : 0));
    const preferred=selected.length===1 ? selected[0].key : "local:"+CalendarBooks.target(null).local_calendar;
    for(const book of localBooks)target.add(new Option(book.name,book.key));
    target.value=localBooks.some(b=>b.key===preferred)?preferred:"main";
    const targetNote=node("small","dialog-detail");
    function describeTarget() {
      const notes=[];
      if(CalendarBooks.audience(target.value).length) notes.push(tr("Dieser Kalender ist freigegeben. Seine Empfänger können den Termin sehen."));
      if(localBooks.find(b=>b.key===target.value)?.visible===false) notes.push(tr("Der Zielkalender ist in deiner Ansicht ausgeblendet."));
      targetNote.textContent=notes.join(" ");targetNote.hidden=!notes.length;
    }
    target.onchange=describeTarget;describeTarget();
    panel.append(when,to,field(tr("Titel"),title),field(tr("Zielkalender"),target),targetNote,field(tr("Ort (optional)"),location),back);
    const conference=typeof MeetingExtras==="undefined"?null:MeetingExtras.selector(panel,null,null,target,people);
    const token=crypto.randomUUID();
    let saved=null, working=false;
    modal(I18n.translate("Einladung vorbereiten"),panel,async()=>{
      if (working) return false;
      working=true;
      title.disabled=location.disabled=target.disabled=back.disabled=true;
      try {
        if (!saved) {
          const key=target.value, chosen=key==="main"?0:key, local=key==="main"?null:Number(key.slice(6));
          const day=dateAt(Planner.iso(new Date(start)));
          const latest=await combined([...new Set([...ids,chosen])],day,plusDays(day,1),live,token,start,end);
          if(!panel.isConnected || !$("#dialog").open)return false;
          if (start<Date.now() || start<latest.lo || end>latest.hi || overlap(latest.busy,start,end))
            throw Error(I18n.translate("Diese Zeit ist inzwischen belegt oder nicht mehr freigegeben. Bitte eine andere Zeit wählen."));
          const event={title:title.value.trim(),location:location.value.trim(),
            start:new Date(start).toISOString(),end:new Date(end).toISOString()};
          if(conference?.value)event.description=conference.value;
          const id=await call("savePlannedMeeting",{...event,local_calendar:local,version:latest.version,token});
          saved={...event,id};
          if (!panel.isConnected || !$("#dialog").open) return;
          $("#dialog .submit").textContent=I18n.translate("Einladung öffnen");
          await snap();
          if (state.page==="events" && mode==="main") await Forms.section("events");
        }
        if (panel.isConnected && $("#dialog").open) await MailTools.composeMeeting(saved,"REQUEST",people,account);
      } finally {
        working=false;
        if(!saved)title.disabled=location.disabled=target.disabled=back.disabled=false;
      }
    },I18n.translate("Termin speichern und Einladung öffnen"));
    title.focus();
  }
  let proposal=null;
  const option29=(kind,id,value)=>Comfort28.api("options29",{kind,id,value});
  function save29(){
    return proposal?.root===state.root?{ids:proposal.ids,chosen:[...proposal.chosen],text:proposal.text||""}:null
  }
  function restore29(data){
    proposal=null;
    if(Array.isArray(data?.chosen)&&data.chosen.length&&data.chosen.length<=5&&data.chosen.every(pair=>Array.isArray(pair)&&pair.length===2&&pair.every(Number.isFinite))&&Array.isArray(data.ids)&&!AppLock.locked)
       proposal={root:state.root,ids:data.ids,chosen:new Map(data.chosen),text:data.text}
  }
  async function recheck28(){
    if(!proposal||proposal.root!==state.root)return;
    const {ids,chosen,text}=proposal;
    const norm=s=>s.replace(/\s+/g," ").trim();
    if(text&&document.querySelector("#c-edit")&&!norm(document.querySelector("#c-edit")?.innerText||"").includes(norm(text))){
      if(!await Planning133.confirmText("Terminvorschläge geändert","Die Zeitangaben im Text stimmen nicht mehr mit der ursprünglichen Auswahl überein. Hast du die Änderungen geprüft?","Geprüft"))throw Error("Bitte die Terminvorschläge prüfen.")
    }
    const first=new Date(Math.min(...chosen.keys()));first.setHours(0,0,0,0);
    const last=plusDays(new Date(Math.max(...chosen.keys())),1);
    const data=await read(ids,first,last);
    if([...chosen].some(([t,e])=>t<Date.now()||t<data.lo||e>data.hi||overlap(data.busy,t,e))){
      proposal=null;
      throw Error("Ein vorgeschlagener Termin ist inzwischen belegt oder abgelaufen. Bitte die Zeiten vor dem erneuten Senden prüfen.")
    }
  }
  async function open(initial, previous=null,insert=null) {
    await Promise.all([CalendarShare.load(),CalendarBooks.load()]);
    const panel=node("div","availability-planner");
    panel.innerHTML='<div class="availability-fields">'+
      I18n.html('<label class="field">Ab Datum<input id="av-date" type="date" required></label>')+
      I18n.html('<label class="field">Zeitraum<select id="av-range"><option value="1">Ein Tag</option><option value="7" selected>7 Tage</option><option value="14">14 Tage</option></select></label>')+
      I18n.html('<label class="field">Dauer<select id="av-duration"><option value="15">15 Minuten</option><option value="30" selected>30 Minuten</option><option value="45">45 Minuten</option><option value="60">1 Stunde</option><option value="90">90 Minuten</option></select></label>')+
      I18n.html('<label class="field">Frühestens<input id="av-start" type="time" value="09:00" required></label>')+
      I18n.html('<label class="field">Spätestens<input id="av-end" type="time" value="17:00" required></label>')+
      I18n.html('<label class="availability-weekdays"><input id="av-weekdays" type="checkbox">Nur Mo–Fr</label></div>');
    const input=id=>panel.querySelector("#av-"+id);
    const custom=!!state.prefs.planner_grid;
    if(custom){
      input("weekdays").nextSibling.textContent=tr("Nur innerhalb meiner Arbeitszeiten");
      input("weekdays").checked=true;
      const days=CalendarActions.prefs().days.filter(d=>d.active);
      if(days.length){
        input("start").value=days.map(d=>d.start).sort()[0];
        input("end").value=days.map(d=>d.end2||d.end).sort().at(-1);
      }
    }
    input("date").value=previous?.date || (initial<Planner.selectedToday() ? Planner.selectedToday() : initial);
    if (previous) {
      for (const key of ["range","duration","start","end"]) input(key).value=previous[key];
      input("weekdays").checked=previous.weekdays;
    }
    const sources=node("fieldset","availability-sources");
    sources.append(node("legend","",I18n.translate("Kalender und Personen")));
    const groupVisible=new Set(CalendarShare.incoming().filter(x=>x.visible).map(x=>x.id));
    function add(id,name,detail,selected,usable=true) {
      const label=node("label"), check=node("input"), desc=node("span");
      check.type="checkbox"; check.value=id; check.checked=usable && (previous ? previous.ids.includes(id) : selected);
      check.disabled=!usable;
      desc.append(node("span","",name)); if (detail) desc.append(node("small","",detail));
      label.append(check,desc); sources.append(label);
    }
    const books=CalendarBooks.all();
    add(0,I18n.translate("Mein Kalender"),I18n.translate("Auf diesem Gerät"),books.find(b=>b.key==="main").visible);
    for(const book of books.filter(b=>b.local))add(book.key,book.name,I18n.translate("Auf diesem Gerät"),book.visible);
    for (const dav of (state.davSources || []).filter(x=>x.kind==="events"))
      add(dav.id,dav.name,dav.last_sync?(dav.ms_calendar?tr("Microsoft 365 / Outlook.com"):"CalDAV"):I18n.translate("Erster Abgleich ausstehend"),!!books.find(b=>b.dav===dav.id)?.visible,!!dav.last_sync);
    for (const share of CalendarShare.allIncoming()) {
      const legacy=share.spec.period!=="laufend" && !share.extent;
      const detail=[share.contact_name ? share.peer : "",CalendarShare.scopeText(share.spec),legacy?tr("Zeitzone der Freigabe unbekannt"):"",share.stamp?tr("Stand {date}", {date:dateTime(share.stamp*1000)}):""].filter(Boolean).join(" · ");
      add(-share.id,CalendarShare.label(share),detail,groupVisible.has(share.id),!!share.cached);
    }
    const status=node("p","availability-status"); status.setAttribute("role","status");
    const matches=node("div","availability-matches");
    const limit=node("select"),cap=node("input"),capLabel=node("label","field","Tageslimit für Vorschläge");
    for(const text of ["Kein Limit","Anzahl belegter Termine","Belegte Minuten"])limit.add(new Option(text));
    cap.type="number";cap.min=1;cap.max=1440;cap.value=3;cap.ariaLabel="Tageslimit";cap.hidden=true;
    limit.onchange=()=>{cap.hidden=!limit.selectedIndex;cap.value=limit.selectedIndex===2?180:3};
    capLabel.append(limit,cap);panel.append(capLabel);
    const stored=await option29("limits",0)||{},limitRows=[];
    const limitsBox=node("details");limitsBox.append(node("summary","","Tageslimit je Kalender merken"));
    for(const c of sources.querySelectorAll("input")){
      const label=node("label","field",c.nextElementSibling.firstChild.textContent),mode=limit.cloneNode(true),max=cap.cloneNode();
      mode.selectedIndex=stored[c.value]?.mode||0;max.value=stored[c.value]?.max||3;max.hidden=!mode.selectedIndex;
      mode.onchange=()=>{max.hidden=!mode.selectedIndex;max.value=mode.selectedIndex===2?180:3};
      label.append(mode,max);limitsBox.append(label);limitRows.push({c,mode,max})
    }
    const saveLimits=node("button","","Grenzen speichern");saveLimits.type="button";
    saveLimits.onclick=wrap(async()=>{
      const values={};
      for(const {c,mode,max} of limitRows)if(mode.selectedIndex){
        if(!max.checkValidity()||!+max.value)throw Error("Tageslimit prüfen.");
        values[c.value]={mode:mode.selectedIndex,max:+max.value}
      }
      await option29("limits",0,values);notify("Grenzen gespeichert.")
    });
    limitsBox.append(saveLimits);panel.append(limitsBox);
    const chosen=new Map(),counter=node("small");
    let chosenIds=[];
    if(insert)panel.append(counter);
    const display=()=>{counter.textContent=chosen.size+" von 2 bis 5 Zeitfenstern gewählt"};display();
    let chosenDay=previous?.chosenDay || "", token=0, lastKey="", pending;
    const exchange=MicrosoftCalendar.scheduleFields(previous?.live,refresh);
    const current=()=>({
      date:input("date").value,range:input("range").value,duration:input("duration").value,
      start:input("start").value,end:input("end").value,weekdays:input("weekdays").checked,live:exchange.selection(),
      ids:Array.from(sources.querySelectorAll("input:checked"),c=>c.value.startsWith("local:")?c.value:Number(c.value)),chosenDay,
    });
    function renderDays(days, data, options) {
      matches.replaceChildren();
      if (!days.length) { status.textContent=I18n.translate("In diesem Zeitraum liegt kein gewählter Wochentag."); return; }
      const sum=days.reduce((n,d)=>n+d.slots.length,0);
      const availableDays=days.filter(d=>d.slots.length);
      status.textContent=sum ? tr(sum===1?"{count} mögliche Startzeit an {days}":"{count} mögliche Startzeiten an {days}",{count:I18n.number(sum),days:I18n.counted(availableDays.length,"{count} Tag","{count} Tagen")}) : tr("Keine gemeinsame freie Zeit im gewählten Zeitraum.");
      const select=node("select"); select.setAttribute("aria-label",I18n.translate("Ergebnistag"));
      for (const d of days) select.add(new Option(dateLabel.format(d.day)+" · "+(d.slots.length ? d.slots.length+I18n.translate(" Startzeiten") : d.known?I18n.translate("Keine passende Zeit"):I18n.translate("Keine gemeinsame Freigabe")),d.key));
      const selected=days.find(d=>d.key===chosenDay && d.slots.length) || availableDays[0] || days.find(d=>d.key===chosenDay) || days[0];
      select.value=selected.key;
      const group=node("section","availability-day");
      matches.append(select,group);
      function show() {
        const d=days.find(x=>x.key===select.value);
        chosenDay=d.key; group.replaceChildren();
        const people=[...new Set([...data.sources.filter(s=>s.peer).map(s=>s.peer.toLowerCase()),...(options.live?.addresses||[])])];
        const peerAccounts=[...new Set(data.sources.filter(s=>s.peer).map(s=>s.account))];
        const active=state.accounts.filter(a=>a.enabled);
        const account=active.find(a=>options.live && a.email.toLowerCase()===options.live.account.toLowerCase())?.id
          || (peerAccounts.length===1 && active.find(a=>a.id===peerAccounts[0])?.id)
          || active.find(a=>a.id===state.prefs.default_sender)?.id || active.find(a=>a.id===state.account)?.id || active[0]?.id;
        if (!d.known) group.append(node("p","dialog-detail",I18n.translate("Für dieses Zeitfenster liegt keine gemeinsame Freigabe vor.")));
        else if (!d.slots.length) group.append(node("p","dialog-detail",I18n.translate("Für die gewählte Dauer ist hier keine Zeit frei.")));
        if (d.partial && d.known) group.append(node("small","dialog-detail",I18n.translate("Ein Teil dieses Tages liegt außerhalb der gemeinsamen Freigabe.")));
        if (d.slots.length) {
          group.append(node("p","availability-action",people.length?I18n.translate("Uhrzeit für die Einladung wählen"):I18n.translate("Uhrzeit für einen neuen Termin wählen")));
          const slots=node("div","free-slots");
          const labels=d.slots.map(t=>clock.format(t));
          const ambiguous=new Set(labels.filter((v,i)=>labels.indexOf(v)!==i));
          d.slots.forEach((t,i)=>{
            const end=t+Number(options.duration)*minute;
            const clockFn=ambiguous.has(labels[i]) || new Date(t).getTimezoneOffset()!==new Date(end).getTimezoneOffset() ? zonedClock : clock;
            const slot=button(clockFn.format(t)+" – "+clockFn.format(end),"",()=>{
              if(insert){
                if(chosen.has(t))chosen.delete(t);else{
                  if(chosen.size===5)throw Error("Höchstens fünf Zeiten wählen.");
                  chosen.set(t,end);chosenIds=options.ids.slice()
                }
                slot.setAttribute("aria-pressed",String(chosen.has(t)));slot.classList.toggle("primary",chosen.has(t));display();return
              }
              if (people.length) {
                if (!account) throw Error(I18n.translate("Für den Versand bitte ein aktives Postfach einrichten."));
                return openMeeting(options.ids,t,end,people,account,options.live,()=>open(options.date,{...options,chosenDay:d.key}));
              }
              return Forms.item("events",0,{start:new Date(t).toISOString().replace(".000Z","Z"),end:new Date(end).toISOString().replace(".000Z","Z"),
                ...CalendarBooks.target(options.ids.length===1?books.find(b=>!b.readOnly && (b.key===options.ids[0]||b.dav===options.ids[0]||(b.key==="main" && options.ids[0]===0))):null)});
            });
            if(insert){slot.setAttribute("aria-pressed",String(chosen.has(t)));slot.classList.toggle("primary",chosen.has(t))}
            slots.append(slot);
          });
          group.append(slots);
        }
        const exp=button(I18n.translate("Frei/Gebucht exportieren …"),"download",async()=>{
          const path=await pick("save",I18n.translate("Frei/Gebucht speichern"),["ics"],"Frei-Gebucht-"+d.key+".ics");
          if (!path || !exp.isConnected) return;
          const verified=await combined(options.ids,d.day,d.next,options.live);
          if (verified.lo>+d.day || verified.hi<+d.next) throw Error(I18n.translate("Die Freigaben decken diesen Tag nicht mehr vollständig ab."));
          await call("exportFreeBusy",{path,date:d.key,start:+d.day/1000,end:+d.next/1000,busy:verified.busy.filter(([a,b])=>a<+d.next && b>+d.day).map(([a,b])=>[Math.floor(a/1000),Math.ceil(b/1000)])});
          notify(I18n.translate("Frei/Gebucht gespeichert."));
        });
        exp.disabled=d.partial;
        if (d.partial) exp.title=I18n.translate("Der Tagesexport benötigt eine Freigabe für den ganzen Tag.");
        group.append(exp);
      }
      select.onchange=show; show();
    }
    async function refresh(force=false) {
      const seq=++token, options=current();
      matches.replaceChildren(); status.textContent="";
      if(exchange.dirty()) {
        status.textContent=tr("Klicke auf „Verfügbarkeit prüfen“, um diese Adressen einzubeziehen.");return;
      }
      if ((!options.ids.length && !options.live) || !options.date || !options.start || !options.end || options.start>=options.end) {
        status.textContent=I18n.translate("Wähle mindestens einen Kalender und ein gültiges Zeitfenster.");return;
      }
      const start=dateAt(options.date), after=plusDays(start,Number(options.range));
      if (!Number.isFinite(+start) || !Number.isFinite(+after)) {status.textContent=I18n.translate("Bitte ein gültiges Datum wählen.");return;}
      const key=JSON.stringify([options.ids,options.date,options.range,options.live]);
      status.textContent=I18n.translate("Kalender werden verglichen …");
      try {
        if (force || key!==lastKey || !pending) { lastKey=key; pending=combined(options.ids,start,after,options.live); }
        const data=await pending;
        if (seq!==token || !panel.isConnected) return;
        const limits=[];
        for(const {c,mode,max} of limitRows)if(c.checked&&mode.selectedIndex){
          if(!max.checkValidity()||!+max.value)throw Error("Tageslimit prüfen.");
          const id=options.ids.find(v=>String(v)===c.value);
          if(id!==undefined)limits.push({mode:mode.selectedIndex,max:+max.value,data:options.ids.length===1&&!options.live?data:await read([id],start,after)})
        }
        if(seq!==token||!panel.isConnected)return;
        const now=Date.now(), duration=Number(options.duration)*minute, days=[];
        for (let day=start; day<after; day=plusDays(day,1)) {
          const own=options.weekdays&&custom?CalendarActions.hours(day):null;
          if(own?!own.active:options.weekdays&&[0,6].includes(day.getDay()))continue;
          const date=Planner.iso(day), next=plusDays(day,1);
          const a=+new Date(date+"T"+options.start),b=+new Date(date+"T"+options.end);
          const periods=own?TimeBuffers.windows(day).map(([m,n])=>[Math.max(a,+new Date(day).setMinutes(m)),Math.min(b,+new Date(day).setMinutes(n))]):[[a,b]];
          if(limits.some(({mode,max,data:d})=>mode===1?(d.reserved||d.busy).filter(([x,y])=>x<+next&&y>+day).length>=max:d.busy.reduce((sum,[x,y])=>sum+Math.max(0,Math.min(+next,y)-Math.max(+day,x))/minute,0)>=max))continue;
          if(limit.selectedIndex){
            if(!cap.checkValidity()||!+cap.value)throw Error("Tageslimit von 1 bis 1440 wählen.");
            const entries=(data.reserved||data.busy).filter(([x,y])=>x<+next&&y>+day);
            const total=data.busy.reduce((sum,[x,y])=>sum+Math.max(0,Math.min(+next,y)-Math.max(+day,x))/minute,0);
            if((limit.selectedIndex===1?entries.length:total)>=+cap.value)continue;
          }
          const slots=[];
          for (const [first,last] of periods)for (let t=first;t+duration<=Math.min(last,data.hi);t+=CalendarActions.prefs().step*minute) {
            if (t>=now && t>=data.lo && !overlap(data.busy,t,t+duration)) slots.push(t);
          }
          days.push({key:date,day,next,slots,known:Math.max(a,data.lo)<Math.min(b,data.hi),partial:data.lo>+day || data.hi<+next});
        }
        renderDays(days,data,options);
      } catch(e) {
        if (seq===token && panel.isConnected) {pending=null;status.textContent=e.message;}
      }
    }
    panel.append(sources,exchange.box,status,matches,node("small","availability-note",tr("Alle Zeiten erscheinen in deiner Ortszeit. Für ausgewählte Kalender gilt der letzte Abgleich.")));
    if(insert){
      panel.addEventListener("change",event=>{if(!matches.contains(event.target)){chosen.clear();display()}});
      modal("Freie Zeiten einfügen",panel,()=>{
        if(chosen.size<2||chosen.size>5)throw Error("Bitte zwei bis fünf Zeiten auswählen.");
        const fmt=new Intl.DateTimeFormat(I18n.locale,{day:"2-digit",month:"2-digit",year:"numeric",hour:"2-digit",minute:"2-digit",timeZoneName:"short"});
        const text=[...chosen].sort(([x],[y])=>x-y).map(([x,y])=>"• "+fmt.format(x)+" – "+fmt.format(y)).join("\n");
        proposal={root:state.root,ids:chosenIds,text,chosen:new Map(chosen)};
        formDone();insert(text+"\n")
      },"Einfügen")
    }else modal(I18n.translate("Freie Zeiten finden"),panel);
    panel.addEventListener("change",event=>{if(!matches.contains(event.target) && !exchange.box.contains(event.target)) refresh();});
    await exchange.init();
    await refresh();
  }
  return {open,coverage,recheck28,save29,restore29,reset28:()=>{proposal=null}};
})();
