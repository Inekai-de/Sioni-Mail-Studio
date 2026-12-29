"use strict";
const MsMeet=(()=>{
  function el(tag,cls="",text=""){
    const e=document.createElement(tag);if(cls)e.className=cls;if(text)e.textContent=text;return e;
  }
  function toggle(parent,id,label){
    const row=el("label","book-default ms-meet-option"),check=el("input");
    check.type="checkbox";check.id=id;row.append(check,el("span","",tr(label)));parent.append(row);
    return check;
  }
  function group(box,tenant,directory,access){
    const group=toggle(box,"ms-group","Microsoft-365-Gruppenkalender");
    const label=el("label","field ms-group-id",tr("Objekt-ID der Microsoft-365-Gruppe"));
    const id=el("input");
    id.id="ms-group-id";id.autocomplete="off";id.spellcheck=false;id.pattern=directory.pattern;
    id.placeholder="00000000-0000-0000-0000-000000000000";
    label.append(id,el("small","dialog-detail",tr("Die Suche und der Lesezugriff erfordern Group.Read.All. Eventuell muss deine Organisation zustimmen.")));
    box.append(label);
    let previous=access.value;
    function update(){
      const allowed=tenant.value==="organizations";
      group.parentElement.hidden=!allowed;
      if(!allowed)group.checked=false;
      id.required=group.checked;
      id.disabled=label.hidden=!group.checked;
      if(group.checked){
        if(!access.disabled)previous=access.value;
        access.value="read";
      } else if(access.disabled)access.value=previous;
      access.disabled=group.checked;
    }
    group.addEventListener("change",()=>{update();if(group.checked)id.focus();});
    tenant.addEventListener("change",update);update();
    return ()=>group.checked?id.value.trim():"";
  }
  const eligible=key=>key?.startsWith("dav:") && (state.davSources||[]).find(
    s=>s.id===Number(key.slice(4)) && s.ms_calendar && !s.ms_calendar.startsWith("group:")
      && s.ms_editable===1 && s.ms_teams===1);
  const automatic=key=>eligible(key)?.ms_teams_default===1;
  function settings(panel,source){
    const book=eligible(source?.key);
    if(!book)return null;
    const check=toggle(panel,"ms-teams-default","Für neue Termine automatisch einen Teams-Link erstellen");
    check.checked=automatic(source.key);
    panel.append(el("small","dialog-detail ms-meet-note",tr("Gilt für diesen Kalender. Manuell eingefügte Links bleiben erhalten.")));
    return async()=>{
      if(check.checked===(book.ms_teams_default===1))return;
      await call("msTeamsDefault",{id:book.id,enabled:check.checked});
      await snap();
    };
  }
  function metadata(x){
    try{return JSON.parse(x?.metadata||"{}")||{};}catch{return {};}
  }
  function linkBox(link,id){
    const row=el("div","ms-meet-link");
    if(!link) {
      row.append(el("p","dialog-detail",tr("Termin gespeichert. Microsoft hat noch keinen Teams-Link geliefert. Bitte den Kalender später aktualisieren.")));
      return row;
    }
    const label=el("label","field","Microsoft Teams"),input=el("input");
    input.className="ms-join";input.readOnly=true;input.value=link;
    input.addEventListener("click",()=>input.select());label.append(input);
    const status=el("small","dialog-detail");status.setAttribute("role","status");
    const copy=button(tr("Teams-Link kopieren"),"copy",async()=>{
      try{await navigator.clipboard.writeText(link);status.textContent=tr("Link kopiert.");}
      catch{input.focus();input.select();status.textContent=tr("Zum Kopieren Strg+C drücken.");}
    },"ms-copy-join");
    row.append(label,copy,status);
    if(typeof MeetingChat!=="undefined" && id)MeetingChat.attach(row,id);
    return row;
  }
  // Guest fields are deliberately outside the i-* save payload. The first
  // Graph write must create an appointment with no attendees.
  const guestRoles=[["required","Pflichtgäste"],["optional","Optionale Gäste"]];
  const guestLabels=[...guestRoles,["resource","Räume und Ressourcen"]];
  function field(panel,title,input){
    const row=el("label","field",tr(title));row.append(input);panel.append(row);return input;
  }
  function guestFields(panel,initial={}){
    const area=el("div","ms-guests");
    for(const [role,title] of guestRoles){
      const input=field(area,title,el("textarea","ms-guest-"+role));
      input.rows=2;input.spellcheck=false;input.autocomplete="off";
      input.value=(initial[role]||[]).join("; ");
    }
    area.append(el("small","dialog-detail",tr("Mehrere E-Mail-Adressen mit Komma oder Semikolon trennen.")));
    panel.append(area);
    return area;
  }
  function guests(panel){
    return Object.fromEntries(guestRoles.map(([key])=>[key,
      (panel?.querySelector(".ms-guest-"+key)?.value||"").split(/[,;\s]+/).filter(Boolean)]));
  }
  const hasGuests=x=>guestLabels.some(([k])=>x[k]?.length);
  function participants(panel,info){
    for(const [key,title] of guestLabels){
      if(!info[key]?.length)continue;
      panel.append(el("strong","",tr(title)),el("p","dialog-detail",info[key].join("; ")));
    }
  }
  function localValue(time){
    const d=new Date(time);
    return new Date(d.getTime()-d.getTimezoneOffset()*60000).toISOString().slice(0,16);
  }
  function stamp(raw){
    const d=new Date(raw);
    if(!Number.isFinite(+d)||localValue(d)!==raw)throw Error(tr("Bitte einen geänderten Zeitraum mit Ende nach Beginn wählen."));
    return d.toISOString();
  }
  function range(a,b){
    const fmt=new Intl.DateTimeFormat(I18n.locale,{dateStyle:"medium",timeStyle:"short"});
    return fmt.format(new Date(a))+" – "+fmt.format(new Date(b));
  }
  async function preview(id,info,action,params){
    const view=await call("msTeamsGuests",{op:"preview",id,etag:info.etag,action,...params});
    const label=tr(action==="move"?"Aktualisierung senden":action==="cancel"?"Absage senden":"Einladungen senden");
    const panel=el("div","ms-guest-review");
    panel.append(el("h3","",view.subject),el("p","dialog-detail",tr("Organisiert von ")+view.owner));
    if(view.old_start)panel.append(el("small","dialog-detail",tr("Bisher")+" · "+range(view.old_start,view.old_end)));
    panel.append(el("p","",range(view.start,view.end)+" · "+Intl.DateTimeFormat().resolvedOptions().timeZone));
    if(view.location)panel.append(el("p","dialog-detail",view.location));
    participants(panel,view);
    panel.append(linkBox(view.link));
    if(view.description && action!=="cancel") {
      const details=el("details");
      details.append(el("summary","",tr("Beschreibung")),el("p","dialog-detail",view.description));
      panel.append(details);
    }
    if(view.comment)panel.append(el("strong","",tr("Grund der Absage")),el("p","dialog-detail",view.comment));
    panel.append(el("p","dialog-detail",tr(action==="invite"
      ?"Der Termin ist gespeichert. Erst nach Bestätigung lädt Microsoft die aufgeführten Gäste ein."
      :action==="cancel"?"Microsoft sagt den Termin für alle aufgeführten Gäste ab.":"Microsoft sendet den aufgeführten Gästen die geänderte Zeit.")));
    const agree=toggle(panel,"ms-guest-confirm","Empfänger und Angaben geprüft");
    modal(tr("Versandvorschau")+" · "+label,panel,async()=>{
      if(!agree.checked)return false;
      agree.disabled=true;
      let result;
      try{
        result=await call("msTeamsGuests",{op:"send",id,ticket:view.ticket,confirmed:true});
      }catch(e){
        if(panel.isConnected)modal("Microsoft Teams",el("p","dialog-detail",e.message));
        return;
      }
      if(panel.isConnected)modal("Microsoft Teams",el("p","dialog-detail",tr(result.pending
        ?"Microsoft hat den Auftrag angenommen. Bitte den Kalender aktualisieren.":"Microsoft hat den Auftrag angenommen.")));
      await snap();if(state.page==="events")await Forms.section("events");
    },label);
    const submit=document.querySelector("#dialog .submit");
    submit.disabled=true;
    agree.onchange=()=>{submit.disabled=!agree.checked;};
  }
  function setGuests(id,info,initial={}){
    const panel=el("div","ms-guest-entry");
    panel.append(el("strong","",info.subject));
    guestFields(panel,initial);
    modal(tr("Gäste einladen"),panel,()=>preview(id,info,"invite",guests(panel)),tr("Versandvorschau"));
  }
  function move(id,info){
    const panel=el("div","ms-guest-move");
    panel.append(el("strong","",info.subject));
    const start=field(panel,"Beginn",el("input","ms-move-start"));
    const end=field(panel,"Ende",el("input","ms-move-end"));
    for(const input of [start,end]){input.type="datetime-local";input.required=true;}
    start.value=localValue(info.start);end.value=localValue(info.end);
    let elapsed=new Date(info.end)-new Date(info.start);
    start.onchange=()=>{if(start.value)end.value=localValue(new Date(+new Date(start.value)+elapsed));};
    end.onchange=()=>{const span=new Date(end.value)-new Date(start.value);if(span>0)elapsed=span;};
    modal(tr("Besprechung verschieben"),panel,()=>preview(id,info,"move",{start:stamp(start.value),end:stamp(end.value)}),tr("Versandvorschau"));
  }
  function cancel(id,info){
    const panel=el("div","ms-guest-cancel");
    panel.append(el("strong","",info.subject));
    const comment=field(panel,"Grund der Absage",el("textarea","ms-cancel-comment"));
    comment.rows=3;
    modal(tr("Besprechung absagen"),panel,()=>preview(id,info,"cancel",{comment:comment.value}),tr("Versandvorschau"));
  }
  async function controls(row,x){
    let info;
    try{info=await call("msTeamsGuests",{op:"details",id:x.id});}
    catch{return;}
    if(!row.isConnected||x.dav_etag!==info.etag)return;
    if(info.pending){
      row.append(el("p","dialog-detail",tr("Für diese Terminversion wurde bereits ein Versand versucht. Bitte den Status in Microsoft prüfen und den Kalender aktualisieren.")));
      return;
    }
    const tools=el("div","toolrow");
    if(hasGuests(info)){
      participants(row,info);
      tools.append(button(tr("Besprechung verschieben"),"calendar",()=>move(x.id,info),"ms-reschedule"),
        button(tr("Besprechung absagen"),"close",()=>cancel(x.id,info),"ms-cancel"));
    }else{
      tools.append(button(tr("Gäste einladen"),"contacts",()=>setGuests(x.id,info),"ms-invite"));
    }
    row.append(tools);
  }
  function editor(body,x,meta){
    const find=name=>body.querySelector("#i-"+name);
    const book=find("book"),description=find("description"),location=find("location");
    if(x.id) {
      if(!x.dav_source || !MicrosoftCalendar.kind(x.dav_source))return;
      if(meta.ms_online){
        if(description)description.readOnly=true;
        const room=body.querySelector(".room-choice");
        if(room)room.disabled=true;
      }
      if(meta.ms_join_url){
        const row=linkBox(meta.ms_join_url,x.id);
        body.prepend(row);
        const source=MicrosoftCalendar.kind(x.dav_source);
        if(source.ms_editable && !source.ms_calendar.startsWith("group:"))void controls(row,x);
      }
      return;
    }
    if(!book || ![...book.options].some(o=>eligible(o.value)))return;
    const box=el("div","ms-meet-box");
    const check=toggle(box,"i-ms_teams_create","Teams-Link beim Speichern erstellen");
    const note=el("small","dialog-detail ms-meet-note");box.append(note);
    (description?.closest("label")||book.closest("label")).before(box);
    const inputs=guestFields(box);
    function reflect(){
      inputs.hidden=!check.checked;
      body.dispatchEvent(new Event("teamsroomchange"));
    }
    const choices=new Map();
    const update=()=>{
      box.hidden=!eligible(book.value);
      const linked=/https?:\/\//i.test((description?.value||"")+" "+(location?.value||""));
      const onsite=find("in_person")?.checked || find("meeting_type")?.value==="onsite";
      const allDay=find("all_day")?.checked;
      const offline=state.prefs?.work_offline || navigator.onLine===false;
      check.disabled=!!(box.hidden||linked||onsite||allDay||offline);
      check.checked=!check.disabled && (choices.get(book.value)??automatic(book.value));
      note.textContent=linked?tr("Der vorhandene Link bleibt erhalten."):
        onsite||allDay?tr("Für ganztägige oder reine Präsenztermine wird kein Teams-Link erstellt."):
        offline?tr("Teams-Links lassen sich nur online für neue Termine erstellen."):
        tr("Gäste erhalten erst nach der Versandvorschau und deiner Bestätigung eine Einladung.");
      reflect();
    };
    check.addEventListener("change",()=>{choices.set(book.value,check.checked);reflect();});
    for(const input of [book,find("all_day"),find("in_person"),find("meeting_type"),body.querySelector(".room-choice")])
      input?.addEventListener("change",update);
    for(const input of [description,location])input?.addEventListener("input",update);
    update();
  }
  async function showResult(id,body){
    const values=guests(body);
    let link="",info=null;
    try {
      const row=await call("eventById",{id:id});
      link=metadata(row).ms_join_url;
      if(link && hasGuests(values)){
        info=await call("msTeamsGuests",{op:"details",id});
        if(!hasGuests(info)){
          await preview(id,info,"invite",values);
          return;
        }
      }
    } catch(e) {
      // Saving the event succeeded. Only retry guest preparation.
      if(hasGuests(values)){
        const box=linkBox(link,id);
        box.append(el("p","dialog-detail",e.message));
        if(info && !hasGuests(info)){
          guestFields(box,values);
          modal(tr("Gäste einladen"),box,()=>preview(id,info,"invite",guests(box)),tr("Versandvorschau"));
        }else{
          participants(box,values);modal("Microsoft Teams",box);
        }
        return;
      }
    }
    const box=linkBox(link,id);
    if(!link && hasGuests(values)){
      box.append(el("p","dialog-detail",tr("Es wurden keine Gäste eingeladen. Bitte die Adressen nach der Aktualisierung wieder eintragen.")));
      participants(box,values);
    }
    modal("Microsoft Teams",box);
  }
  return {group,settings,automatic,editor,showResult};
})();
