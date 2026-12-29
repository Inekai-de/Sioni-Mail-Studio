"use strict";
const MeetingExtras=(()=>{
  function el(tag,cls="",text){
    const e=document.createElement(tag);e.className=cls;
    if(text!=null)e.textContent=text;
    return e;
  }
  function field(text,input){
    const f=el("label","field",tr(text));f.append(input);return f;
  }
  function valid(room){
    try{
      const u=new URL(room.url);
      return !!room.name && room.name.trim()===room.name && !/[·\x00-\x1f]/.test(room.name)
        && /^https:\/\//.test(room.url) && !/[\s\\]/.test(room.url) && !u.username && !u.password && !!u.hostname;
    } catch {return false;}
  }
  const value=r=>"Online · "+r.name+" · "+r.url;
  function line(text){
    return String(text||"").split(/\r?\n/).find(l=>{
      const [tag,name,url,more]=l.split(" · ");
      return tag==="Online" && !more && valid({name,url});
    })||"";
  }
  function rooms(){
    const saved=state.prefs?.online_rooms;
    return Array.isArray(saved?.rooms)?saved.rooms.filter(valid):[];
  }
  // Templates only format a user-supplied existing meeting ID or URL. No
  // request is made to a provider here, including when switching calendars.
  const providers=[
    ["zoom","Zoom","https://zoom.us/j/","12345678901"],
    ["teams","Microsoft Teams","","https://teams.microsoft.com/l/meetup-join/…"],
    ["meet","Google Meet","https://meet.google.com/","abc-defg-hij"],
    ["jitsi","Jitsi","https://meet.jit.si/","Team"]
  ];
  const generatedLabel=()=>tr("Jitsi · Eigener Link je Termin");
  function uniqueRoom(){
    // Generated locally once per editor. No title, date, emails or lookup.
    return value({name:"Jitsi",url:"https://meet.jit.si/Sioni-"+crypto.randomUUID().replaceAll("-","")});
  }
  function selectedRoom(book,people,generated){
    const prefs=state.prefs?.online_rooms;
    let name=prefs?.by_calendar?.[book]??(prefs?.fresh_jitsi?true:prefs?.default);
    const rules=prefs?.by_people;
    if(rules?.domains?.length){
      const addresses=(people||[]).map(a=>String(a?.address||a).trim().toLowerCase()).filter(Boolean);
      if(!addresses.length && people===null)return ""; // wait for the real invitation recipients
      if(addresses.length){
        const internal=addresses.every(a=>/^[^\s<>@]+@[^\s<>@]+$/.test(a)&&rules.domains.includes(a.split("@")[1]));
        name=rules[internal?"internal":"external"]??name;
      }
    }
    if(name===true)return generated;
    const room=rooms().find(r=>r.name===name);
    return room?value(room):"";
  }
  function domains(value){
    const list=value.toLowerCase().split(/[\s,;]+/).filter(Boolean).map(s=>s.replace(/^@/,""));
    if(list.some(d=>d.length>253||!d.includes(".")||d.split(".").some(part=>!/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(part))))
      throw Error(tr("Bitte gültige interne Domains und Konferenzräume auswählen."));
    return [...new Set(list)];
  }
  function settings(parent,group,setPref){
    const panel=group(parent,tr("Onlinebesprechungen"),tr("Hinterlege persönliche Raumlinks. Der Standardlink steht in der Terminbeschreibung und wird mit der Einladung geteilt."),"calendar");
    const rows=el("div","room-rows"),inputs=new Map(),assignments=el("div","calendar-rooms");
    const prefs=state.prefs?.online_rooms;
    let counter=0;
    const routing=el("details","room-presets-people"),domain=el("input","room-domains");
    const audience=[el("select","room-internal"),el("select","room-external")];
    const label=el("label","check"),fresh=el("input","room-generate");
    fresh.type="radio";fresh.name="room-default";fresh.checked=prefs?.fresh_jitsi===true;
    label.append(fresh,generatedLabel());
    function populate(select,chosen=select.value||"global"){
      select.replaceChildren(new Option(tr("Standard übernehmen"),"global"),new Option(tr("Kein automatischer Link"),"off"));
      select.add(new Option(generatedLabel(),"fresh"));
      for(const row of rows.children){
        const name=row.querySelector("input").value.trim();
        if(name)select.add(new Option(name,row.dataset.number));
      }
      select.value=chosen;if(select.selectedIndex<0)select.value="off";
    }
    const refresh=()=>{for(const select of [...inputs.values(),...audience])populate(select);};
    function append(room,standard=false){
      const row=el("div","room-entry"),name=el("input"),url=el("input"),radio=el("input"),provider=el("select","room-provider");
      row.dataset.number=String(++counter);row.oldName=room.name;
      provider.add(new Option(tr("Eigener Link"),""));
      for(const [code,label] of providers)provider.add(new Option(label,code));
      provider.value=room.provider||"";
      name.value=room.name;name.placeholder="Zoom, Jitsi, Google Meet …";
      name.oninput=refresh;
      url.value=room.url;url.type="url";url.placeholder="https://…";
      function template(){
        const entry=providers.find(p=>p[0]===provider.value);
        if(!name.value||providers.some(p=>p[1]===name.value))name.value=entry?.[1]||"";
        url.placeholder=entry ? entry[2]+entry[3] : "https://…";
        url.title=entry?.[2]?tr("Bestehenden Link oder Raum-ID eintragen"):tr("Konferenzlink");
        refresh();
      }
      provider.onchange=template;
      function expand(){
        const entry=providers.find(p=>p[0]===provider.value);
        const id=url.value.trim();
        if(!entry?.[2]||!id||id.includes(":"))return;
        if(provider.value==="zoom"&&!/^\d{9,11}$/.test(id))return;
        if(provider.value==="meet"&&!/^[a-z]{3}-[a-z]{4}-[a-z]{3}$/i.test(id))return;
        if(provider.value==="jitsi"&&!/^[\p{L}\p{N}_-]+$/u.test(id))return;
        url.value=entry[2]+encodeURIComponent(id);
      }
      url.onchange=expand;row.expand=expand;
      radio.type="radio";radio.name="room-default";radio.checked=standard;
      const option=el("label","check");option.append(radio,tr("Standard"));
      const remove=ib(tr("Entfernen"),"trash",()=>{if(radio.checked)off.checked=true;row.remove();refresh();});
      row.append(field("Vorlage",provider),field("Raumname",name),field("Konferenzlink",url),option,remove);
      rows.append(row);return name;
    }
    const off=el("input");off.type="radio";off.name="room-default";off.checked=!fresh.checked;
    const none=el("label","check");none.append(off,tr("Kein automatischer Link"));
    panel.append(none,label,rows);
    rooms().forEach(room=>append(room,room.name===prefs.default));
    if(!rows.children.length)append({name:"",url:""});
    const preset=assigned=>assigned==null?"global":assigned===""?"off":assigned===true?"fresh":
      [...rows.children].find(r=>r.oldName===assigned)?.dataset.number||"off";
    domain.value=prefs?.by_people?.domains?.join(", ")||"";
    domain.placeholder="example.org, example.de";
    populate(audience[0],preset(prefs?.by_people?.internal));
    populate(audience[1],preset(prefs?.by_people?.external));
    routing.append(el("summary","",tr("Anbieter nach Teilnehmern")),field("Interne Domains",domain),
      field("Nur interne Teilnehmer",audience[0]),field("Mit externen Teilnehmern",audience[1]),
      el("small","dialog-detail",tr("Es zählen die genauen Domains der erforderlichen und optionalen Teilnehmer. Deine Auswahl im Termin hat Vorrang.")));
    const tools=el("div","toolrow");
    const details=el("details","room-presets");
    details.append(el("summary","",tr("Standard je Kalender")),assignments);
    const ready=call("calendarBooks").then(data=>{
      if(!data||!Array.isArray(data.local))return;
      const books=[["main",tr("Mein Kalender")],...data.local.map(c=>["local:"+c.id,c.name]),
        ...(state.davSources||[]).filter(s=>s.kind==="events"&&s.ms_editable!==0).map(c=>["dav:"+c.id,c.name])];
      for(const [key,title] of books){
        const select=el("select","room-calendar");select.dataset.book=key;
        const assigned=prefs?.by_calendar?.[key];
        populate(select,preset(assigned));
        inputs.set(key,select);const label=el("label","field",title);label.append(select);assignments.append(label);
      }
    }).catch(()=>{details.hidden=true;});
    tools.append(button(tr("Raum hinzufügen"),"plus",()=>append({name:"",url:""}).focus()),
      button(tr("Konferenzräume speichern"),"check",async()=>{
        await ready;
        const next={rooms:[],default:"",by_calendar:{}};
        const names=new Map(),rename=new Map();
        for(const row of rows.children){
          const [name,url,radio]=row.querySelectorAll("input");
          row.expand();
          const room={name:name.value.trim(),url:url.value.trim(),provider:row.querySelector("select").value};
          if(!room.name&&!room.url&&!radio.checked)continue;
          if(!valid(room)||next.rooms.some(r=>r.name.toLowerCase()===room.name.toLowerCase())){
            (!room.name?name:url).focus();
            throw Error(tr("Bitte einen eindeutigen Namen und einen gültigen HTTPS-Link eintragen."));
          }
          if(radio.checked)next.default=room.name;
          next.rooms.push(room);names.set(row.dataset.number,room.name);
          if(row.oldName)rename.set(row.oldName,room.name);
        }
        for(const [key,room] of Object.entries(state.prefs?.online_rooms?.by_calendar||{})){
          if(!inputs.has(key))next.by_calendar[key]=room===true?true:rename.get(room)||"";
        }
        const selected=select=>select.value==="fresh"?true:select.value==="global"?null:names.get(select.value)||"";
        for(const [key,select] of inputs)if(select.value!=="global")next.by_calendar[key]=selected(select);
        if(fresh.checked)next.fresh_jitsi=true;
        const hosts=domains(domain.value);
        if(hosts.length || audience.some(choice=>choice.value!=="global")){
          if(!hosts.length){domain.focus();throw Error(tr("Bitte gültige interne Domains und Konferenzräume auswählen."));}
          next.by_people={domains:hosts,internal:selected(audience[0]),external:selected(audience[1])};
        }
        await setPref("online_rooms",next);
        for(const row of rows.children)row.oldName=names.get(row.dataset.number)||"";
        notify(tr("Konferenzräume gespeichert."));
      }));
    panel.append(details,routing,tools);
  }
  function selector(panel,initial=null,before=null,target=null,people=null){
    const entries=rooms();
    const generated=/^Online · Jitsi · https:\/\/meet\.jit\.si\/Sioni-[0-9a-f]{32}$/.test(initial)?initial:uniqueRoom();
    const select=el("select","room-choice");
    select.add(new Option(tr("Ohne Konferenzlink"),""));
    for(const r of entries)select.add(new Option(r.name,value(r)));
    select.add(new Option(generatedLabel(),generated));
    if(initial && initial!==generated && !entries.some(r=>value(r)===initial))select.add(new Option(initial.split(" · ")[1],initial));
    select.preset=(key,guests=people)=>selectedRoom(key,guests,generated);
    select.value=initial??select.preset(target?.value||"main");
    const label=field("Onlinebesprechung",select);
    const url=el("small","dialog-detail room-url");
    function show(){url.textContent=select.value.split(" · ")[2]||"";url.hidden=!url.textContent;}
    select.showRoom=show;label.append(url);select.addEventListener("change",show);show();
    if(target){
      let manual=false;
      select.addEventListener("change",()=>manual=true);
      target.addEventListener("change",()=>{if(!manual){select.value=select.preset(target.value);show();}});
    }
    if(before)before.before(label);else panel.append(label);
    return select;
  }
  function editor(body,item){
    const description=body.querySelector("#i-description");
    if(!description)return;
    const all=body.querySelector("#i-all_day"),presence=body.querySelector("#i-in_person"),
      type=body.querySelector("#i-meeting_type"),book=body.querySelector("#i-book");
    const location=body.querySelector("#i-location");
    const rawGuests=item.participants||item.attendees;
    const guests=Array.isArray(rawGuests)?rawGuests:null;
    let last=line(description.value);
    const existing=item.id||item.uid||item.invitation_organizer||item.ical_raw;
    let automatic=!existing&&!last&&!/https?:\/\//i.test(description.value);
    const choice=selector(body,last,description.closest("label"));
    if(!choice)return;
    function apply(){
      const parts=description.value.split(/\r?\n/);
      const old=last?parts.indexOf(last):-1;
      if(old>=0)parts.splice(old,1);
      if(choice.value&&!parts.includes(choice.value)) {
        if(parts.length===1&&!parts[0])parts.length=0;
        parts.push(choice.value);
      }
      last=choice.value;description.value=parts.join("\n");
      description.dispatchEvent(new Event("input",{bubbles:true}));
    }
    let chosen=false;
    choice.addEventListener("change",()=>{automatic=false;chosen=true;apply();});
    description.addEventListener("input",()=>{
      if(last&&!description.value.split(/\r?\n/).includes(last)) {
        last="";choice.value="";automatic=false;
        const s=choice.parentElement.querySelector("small");s.hidden=true;
      }
    });
    let suspended=null;
    const adapt=(event)=>{
      const onsite=presence?.checked||type?.value==="onsite";
      const other=description.value.split(/\r?\n/).filter(l=>l!==last).join("\n");
      const linked=/https?:\/\//i.test(other+" "+(location?.value||""));
      if(!automatic){
        // A newly selected onsite-only mode withdraws our managed line. Never
        // rewrite arbitrary URLs or mutate an existing appointment on open.
        if(onsite&&last&&[type,presence].includes(event?.target)&&(chosen||rooms().some(r=>value(r)===last))){
          suspended={line:last,other};choice.value="";
        }else if(!onsite&&suspended){
          choice.value=linked&&other!==suspended.other?"":suspended.line;suspended=null;
        }else{
          choice.disabled=onsite&&!last;return;
        }
      }else{
        const key=book?.value||(item.local_calendar?"local:"+item.local_calendar:item.dav_source?"dav:"+item.dav_source:"main");
        choice.value=(all?.checked||onsite||linked||MsMeet.automatic(key))?"":choice.preset(key,guests);
      }
      choice.disabled=onsite;
      const hint=choice.parentElement.querySelector("small");
      hint.textContent=choice.value.split(" · ")[2]||"";hint.hidden=!hint.textContent;
      if(last!==choice.value)apply();
    };
    for(const c of [all,presence,book,type])c?.addEventListener("change",adapt);
    location?.addEventListener("input",adapt);
    adapt();
  }
  function warning(item,creatingTeams=false){
    const type=EventEditor.meetingType(item);
    const hybrid=type==="hybrid";
    if(!hybrid && type!=="onsite" && !EventEditor.inPerson(item))return "";
    const place=String(item.location||"");
    const physical=place.replace(/https?:\/\/\S+/gi,"").replace(/[\s\u200b-\u200f\ufeff]+/g,"");
    const missing=[];
    if(!physical)missing.push(tr("Bitte einen Treffpunkt vor Ort angeben."));
    if(hybrid&&!creatingTeams){
      let teams="";
      try{teams=JSON.parse(item.metadata||"{}").ms_join_url||"";}catch{}
      const links=(place+" "+(item.description||"")+" "+teams).match(/https:\/\/[^\s<>"']+/gi)||[];
      if(!links.some(url=>valid({name:"Meeting",url})))missing.push(tr("Für die hybride Teilnahme fehlt ein gültiger HTTPS-Konferenzlink."));
    }
    return missing.join(" ");
  }
  function checkEditor(body,item){
    const input=name=>body.querySelector("#i-"+name);
    const location=input("location");
    if(!location)return;
    const hint=el("small","dialog-detail meeting-check");
    hint.setAttribute("role","status");
    location.closest("label").append(hint);
    const refresh=()=>{
      const teams=input("ms_teams_create");
      const result=warning({meeting_type:input("meeting_type")?.value,in_person:input("in_person")?.checked,
        location:location.value,description:input("description")?.value,metadata:item.metadata},
        teams?.checked&&!teams.disabled);
      hint.hidden=!result;hint.textContent=result;
    };
    for(const key of ["location","description","book","meeting_type","in_person","all_day"]){
      input(key)?.addEventListener("input",refresh);
      input(key)?.addEventListener("change",()=>queueMicrotask(refresh));
    }
    body.addEventListener("teamsroomchange",refresh);
    body.addEventListener("change",refresh);
    refresh();
  }
  async function invitation(id,editor,people,dirty){
    let event=await call("meetingReview",{id,op:"conference"});
    const tray=el("div","room-invite"),hint=el("small","dialog-detail meeting-check");
    const panel=el("div","room-suggestion");
    hint.setAttribute("role","status");
    tray.append(hint,panel);
    editor.closest(".compose-view").querySelector(".compose-meta").append(tray);
    function refresh(){
      hint.textContent=warning(event);hint.hidden=!hint.textContent;
      panel.hidden=!event.writable || (!state.prefs?.online_rooms?.by_people && event.meeting_type!=="hybrid");
      tray.hidden=hint.hidden&&panel.hidden;
    }
    refresh();
    let applying=false,manual=false,choice,accept;
    if(!panel.hidden){
      choice=selector(panel,"");
      const apply=async()=>{
        if(!choice.value||applying)return;
        const text=choice.value;
        applying=choice.disabled=accept.disabled=true;
        try{
          event=await call("meetingReview",{id,op:"add_room",before:event,line:text});
          if(!editor.innerText.includes(text.split(" · ")[2])){
            editor.append(el("div","",text));dirty();
          }
          refresh();
        }finally{applying=choice.disabled=accept.disabled=false;}
      };
      accept=button(tr("Link im Termin speichern"),"check",apply,"room-apply");
      panel.append(accept);
      const update=()=>{
        if(applying||panel.hidden)return;
        if(!manual){
          const guests=people();
          choice.value=guests.length?choice.preset(event.local_calendar?"local:"+event.local_calendar:"main",guests):"";
          choice.showRoom();
        }
        accept.disabled=!choice.value;
      };
      choice.addEventListener("change",()=>{manual=true;update();});
      for(const field of ["#c-to","#c-cc"]){
        $(field).addEventListener("input",update);
        $(field).addEventListener("change",update);
      }
      update();
    }
    return async (confirmed,proceed)=>{
      if(applying || (choice?.value && !panel.hidden)){
        choice?.focus();
        throw Error(tr("Bitte den vorgeschlagenen Link im Termin speichern oder „Ohne Konferenzlink“ auswählen."));
      }
      const current=await call("meetingReview",{id,op:"conference"});
      const message=warning(current);
      if(!message || confirmed===JSON.stringify(current))return true;
      const note=el("p","",message);
      modal(tr("Termindaten prüfen"),note,()=>proceed(JSON.stringify(current)),tr("Trotzdem senden"));
      return false;
    };
  }
  function past(item){
    const raw=item.end||item.start;
    if(!raw||item.shared||!item.id)return false;
    const end=new Date(/^\d{4}-\d\d-\d\d$/.test(raw)?raw+"T00:00":raw);
    if(!item.end&&item.all_day)end.setDate(end.getDate()+1);
    return +end<=Date.now();
  }
  async function followUp(panel,item,result,body,info,dirty){
    const open=result.tasks.filter(task=>!task.done);
    panel.replaceChildren();
    if(!open.length){info.textContent=tr("Keine offenen Aufgaben.");return;}
    const events=await call("organizer",{table:"events"});
    if(!panel.isConnected||AppLock.locked)return;
    const available=events.filter(e=>e.id!==item.id&&!e.dav_source&&!e.shared&&!e.recurrence&&!e.meeting_cancelled&&
      !e.invitation_cancelled&&!/(?:^|\n)(?:RRULE|RDATE|RECURRENCE-ID)[;:]/i.test(e.ical_raw||"")&&
      +new Date(e.start.length===10?e.start+"T00:00":e.start)>Date.now()).sort((a,b)=>Date.parse(a.start)-Date.parse(b.start));
    const target=el("select","review-target");
    target.add(new Option(tr("Neuen Folgetermin anlegen"),""));
    for(const e of available)target.add(new Option(dateTime(e.start)+" · "+e.title,String(e.id)));
    panel.append(field("Folgetermin",target));
    const selected=open.map(task=>{
      const label=el("label","check"),box=el("input","review-include");box.type="checkbox";box.checked=true;
      label.append(box,task.title+(task.due?" · "+task.due:""));panel.append(label);return box;
    });
    const carry=button(tr("Aufgaben übernehmen"),"check",async()=>{
      if(dirty()||body._eventFieldsEdited)throw Error(tr("Bitte Änderungen am Termin zuerst speichern."));
      const tasks=open.filter((t,i)=>selected[i].checked);
      if(!tasks.length)throw Error(tr("Bitte mindestens eine Aufgabe auswählen."));
      const source={id:item.id,title:item.title,start:item.start,revision:result.revision,tasks};
      const next=available.find(e=>e.id===Number(target.value));
      if(!target.value){
        const date=new Date(),original=new Date(item.start);date.setDate(date.getDate()+7);
        date.setHours(item.all_day?9:original.getHours(),item.all_day?0:original.getMinutes(),0,0);
        const duration=item.all_day?0:Date.parse(item.end)-original;
        return Forms.item("events",0,{title:tr("Folgetermin")+" · "+item.title,review_followup:source,
          start:date.toISOString(),end:new Date(+date+(duration>0?duration:3600000)).toISOString(),
          local_calendar:item.local_calendar||null,calendar_private:true});
      }
      if(!next)return;
      carry.disabled=true;
      try{
        await call("meetingReview",{...source,op:"followup",confirmed:true,target:{id:next.id,title:next.title,start:next.start}});
        if(!panel.isConnected||AppLock.locked)return;
        panel.replaceChildren();info.textContent=tr("Aufgaben verknüpft.");
      }finally{carry.disabled=false;}
    },"review-carry");
    panel.append(carry);target.focus();
  }
  async function review(list,item,body){
    const id=item.id;
    let result=await call("meetingReview",{id,op:"load"});
    if(!list.isConnected||AppLock.locked)return;
    const pane=el("div","meeting-review"),people=el("div","review-people");
    const org=item.meeting_organizer||item.invitation_organizer;
    if(org)people.append(el("small","",tr("Organisiert von ")+org));
    const status={ACCEPTED:"Zugesagt",DECLINED:"Abgesagt",TENTATIVE:"Unter Vorbehalt","NEEDS-ACTION":"Antwort ausstehend"};
    for(const p of result.members||[])people.append(el("div","",p.address+(status[p.status]?" · "+tr(status[p.status]):"")));
    const text=el("textarea","review-notes");text.rows=3;text.value=result.notes;
    const tasks=el("div","review-tasks"),fresh=el("input","review-new");
    const choose=el("select","review-link"),due=el("input","review-due");due.type="date";
    const inputs=el("div","fields2"),panel=el("div","review-follow-panel");
    inputs.append(field("Neue Aufgabe",fresh),field("Fällig am",due));
    const info=el("small","dialog-detail"),tools=el("div","toolrow");
    const saveButton=button(tr("Rückblick speichern"),"check",()=>save(),"review-save");
    const follow=button(tr("Offene Aufgaben übernehmen"),"calendar",async()=>{
      await save();
      if(pane.isConnected&&!AppLock.locked)await followUp(panel,item,result,body,info,dirty);
    },"review-follow");
    tools.append(saveButton,follow,info);
    if(WorkGraph.hasAccounts())tools.append(button(tr("An OneNote senden"),"notes",async()=>{
      if(dirty())throw Error(tr("Bitte zuerst den Rückblick speichern."));
      await Daily132.publish("event",id);
    }));
    if(typeof Minutes125!=="undefined")Minutes125.install(tools,item,()=>result,save);
    pane.append(el("strong","",item.title),el("small","", [dateTime(item.start),item.location].filter(Boolean).join(" · ")),people,
      field("Private Gesprächsnotizen",text),tasks,field("Aufgabe verknüpfen",choose),inputs,tools,panel);
    list.append(pane);
    function render(){
      panel.replaceChildren();follow.hidden=!result.tasks.some(t=>!t.done);
      tasks.replaceChildren();choose.replaceChildren(new Option(tr("Keine Auswahl"),""));
      for(const task of result.tasks){
        const row=el("div","review-task");
        row.append(el("span","",(task.done?"✓ ":"○ ")+task.title+(task.due?" · "+task.due:"")),
          ib(tr("Verknüpfung entfernen"),"close",()=>save(task.id)));tasks.append(row);
      }
      for(const t of state.tasks||[]){
        if(!result.tasks.some(link=>link.id===t.id))choose.add(new Option((t.done?"✓ ":"")+t.title,String(t.id)));
      }
    }
    const minutes=()=>pane.querySelector(".minutes-text");
    const dirty=()=>text.value!==result.notes||fresh.value.trim()||choose.value||due.value||
      (minutes()&&minutes().value!==result.minutes);
    pane.addEventListener("input",()=>info.textContent="");
    let busy=false;
    async function save(unlink){
      if(busy)throw Error(tr("Wird geladen …"));
      if(!due.validity.valid)throw Error(tr("Ungültiges Datum."));
      if(due.value&&!fresh.value.trim())throw Error(tr("Bitte einen Aufgabentitel angeben."));
      if(!dirty()&&!unlink)return;
      busy=true;for(const c of pane.querySelectorAll("textarea,input,button,select"))c.disabled=true;
      try{
        const data={id,op:"save",revision:result.revision,start:item.start,title:item.title,notes:text.value,
          newTask:fresh.value,due:due.value,link:choose.value?Number(choose.value):null,unlink};
        if(minutes())data.minutes=minutes().value;
        const updated=await call("meetingReview",data);
        if(!list.isConnected||AppLock.locked)return;
        result=updated;fresh.value="";due.value="";choose.value="";
        if(data.newTask.trim())await snap();
        if(!list.isConnected||AppLock.locked)return;
        render();info.textContent=tr("Rückblick gespeichert.");
      }finally{busy=false;for(const c of pane.querySelectorAll("textarea,input,button,select"))c.disabled=false;}
    }
    body._saveReview=()=>pane.isConnected?save():undefined;render();
  }
  return {settings,selector,editor,line,past,review,warning,checkEditor,invitation};
})();
