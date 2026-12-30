"use strict";
const MailPolls=(()=>{
  function el(tag,cls="",value=""){
    const e=document.createElement(tag);e.className=cls;e.textContent=value;return e;
  }
  function line(...items){const row=el("div","poll-line");row.append(...items);return row;}
  function field(key,input){const label=el("label","field",tr(key));label.append(input);input.required=true;return label;}
  function ruleSettings(container){
    const settings=button(tr("Konfliktregeln und Ausnahmen"),"settings",async()=>{
      const values=await call("inviteRules",{});
      const panel=el("div","poll-panel");
      const mode=el("select");
      mode.add(new Option(tr("Beschäftigt oder abwesend"),"busy"));
      mode.add(new Option(tr("Nur bei Abwesenheit"),"oof"));
      mode.value=values.absence_only?"oof":"busy";
      const before=el("input"),after=el("input"),except=el("textarea");
      for(const [name,input] of [["before",before],["after",after]]){
        Object.assign(input,{type:"number",min:"0",max:"240",step:"1",value:String(values[name])});
      }
      except.rows=3;
      except.value=values.except.join("\n");
      const exclusions=field("Ausnahmen für Organisatoren",except);
      except.required=false;
      panel.append(field("Automatisch ablehnen bei",mode),
        line(field("Puffer davor (Minuten)",before),field("Puffer danach (Minuten)",after)),
        el("small","dialog-detail",tr("Der Puffer erweitert die Zeit belegter lokaler Termine für die Konfliktprüfung. Mit 0 entfällt er.")),
        exclusions,el("small","dialog-detail",tr("Eine E-Mail-Adresse oder @domain.de pro Zeile. Für diese Absender entscheidest du selbst.")),
        el("small","dialog-detail",tr("Die Regeln aktivieren keine Absagen. Änderungen gelten ab der nächsten Einladung. Bereits vorbereitete automatische Absagen werden dann angehalten.")));
      modal(tr("Konfliktregeln und Ausnahmen"),panel,async()=>{
        await call("saveInviteRules",{rules:{absence_only:mode.value==="oof",before:Number(before.value),after:Number(after.value),
          except:except.value.split(/[\n,;]+/).map(x=>x.trim()).filter(Boolean)}});
        notify(tr("Konfliktregeln gespeichert."));
      });
    });
    container.append(line(settings));
  }
  async function remind(p,dates){
    const fresh=(await call("mailPollList",{token:p.id}))[0];
    if(!fresh?.available?.length){await open(dates);notify(tr("Keine offenen Erinnerungen."));return;}
    const choice=el("div","poll-panel"),request=crypto.randomUUID();
    choice.append(el("strong","",fresh.question),el("p","",tr("Nur diese Personen ohne Antwort erhalten je eine eigene Erinnerung.")),
      el("p","",fresh.available.join(", ")),el("small","dialog-detail",tr("Berücksichtigt werden vollständig abgerufene Antworten. Bitte vorher das Postfach aktualisieren.")));
    modal(tr("An Umfrage erinnern"),choice,async()=>{
      await job("mailPollRemind",{token:p.id,request,confirmed:true,delay:Number(state.prefs.undo_seconds??10),recipients:fresh.available},tr("Erinnerungen vorbereiten"));
      await snap();if(choice.isConnected && $("#dialog").open) await open(dates);
    },tr("Einzeln senden"));
  }
  async function exportResults(p){
    const path=await pick("save",tr("Ergebnis mit E-Mail-Adressen speichern"),["csv"],tr("Umfrage")+".csv");
    if(path){await call("mailPollExport",{token:p.id,path});notify(tr("Umfrage als CSV gespeichert."));}
  }
  // Load a snapshot only when opening the picker. The backend checks it again
  // before making the private, per-address ballots.
  function listPicker(panel,to,send,roles){
    const choices=el("div","recipient-book-options"),result=el("details","poll-option");
    const count=el("summary"),preview=el("p"),section=el("div","poll-panel");
    const chosen=new Map();
    const snapshot=()=>[...chosen.values()];
    function previewAddress(raw){
      const value=RecipientPicker.normalized(raw).normalize("NFC");
      const at=value.lastIndexOf("@"),domain=value.slice(at+1);
      if(at>0 && /[^\x00-\x7f]/.test(domain) && !/[\s%?#:/@\\]/.test(domain)){
        try{return value.slice(0,at+1)+new URL("https://"+domain).hostname;}catch{}
      }
      return value;
    }
    result.append(count,preview);
    result.hidden=true;
    function update(){
      to.required=chosen.size===0;
      send.checked=false;
      result.hidden=!chosen.size;
      const all=RecipientPicker.spans(to.value).map(x=>previewAddress(x.raw)).filter(Boolean);
      for(const row of chosen.values())for(const address of row.members)all.push(previewAddress(address));
      const unique=new Set(all);
      if(roles){
        const selected=new Set([...roles.querySelectorAll("input:checked")].map(x=>x.value));
        roles.replaceChildren(el("summary","",tr("Optionale Teilnehmer")+" · "+unique.size));
        for(const email of unique){
          const label=el("label","check"),check=el("input");
          check.type="checkbox";check.value=email;check.checked=selected.has(email);check.onchange=()=>send.checked=false;
          label.append(check,email);roles.append(label);
        }
      }
      count.textContent=tr("Empfänger ohne Duplikate")+" · "+unique.size;
      preview.textContent=[...unique].join(", ");
    }
    const refresh=button(tr("Listen neu laden"),"sync",load);
    const toggle=button(tr("Kontaktlisten"),"contacts",async()=>{
      if(section.hidden && !choices.childElementCount)await load();
      section.hidden=!section.hidden;
      toggle.setAttribute("aria-expanded",String(!section.hidden));
    });
    async function load(){
      refresh.disabled=toggle.disabled=true;
      const firstLoad=!choices.childElementCount;
      try{
        const rows=await call("contactLists");
        if(!panel.isConnected)return;
        choices.replaceChildren();
        const previous=new Set(chosen.keys());
        chosen.clear();
        for(const {id,name,members} of rows){
          const label=el("label","check"),box=el("input");
          box.type="checkbox";
          box.disabled=!members.length;
          box.checked=previous.has(id)&&!box.disabled;
          const row={id,name,members};
          if(box.checked)chosen.set(id,row);
          box.onchange=()=>{
            if(box.checked)chosen.set(id,row);else chosen.delete(id);
            update();
          };
          label.append(box,el("span","",name+" ("+members.length+")"));
          choices.append(label);
        }
        if(!rows.length)choices.append(el("small","dialog-detail",tr("Keine Kontaktlisten vorhanden.")));
        update();
        if(!firstLoad)result.open=true;
      }finally{refresh.disabled=toggle.disabled=false;}
    }
    to.addEventListener("input",update);
    toggle.setAttribute("aria-expanded","false");
    section.hidden=true;
    section.append(choices,line(refresh));
    panel.append(line(field("Empfänger (durch Komma getrennt)",to),toggle),section,result);
    return snapshot;
  }
  function participantList(p,dates){
    const panel=el("div","poll-panel"),choices=el("div","recipient-book-options");
    const members=new Map(),count=el("small","dialog-detail");
    function add(email,label){
      const key=RecipientPicker.normalized(email);
      if(!members.has(key))members.set(key,{email,labels:[],box:el("input")});
      members.get(key).labels.push(label);
    }
    for(const o of p.options){
      for(const email of o.people)add(email,p.dates?o.label+" · "+tr("Zusagen"):o.label);
      for(const email of o.maybe)add(email,o.label+" · "+tr("Vielleicht"));
      for(const email of o.declined)add(email,o.label+" · "+tr("Absagen"));
    }
    for(const email of p.waiting)add(email,tr("Ohne Antwort"));
    const checked=()=>[...members.values()].filter(row=>row.box.checked).map(row=>row.email);
    function refresh(){count.textContent=tr("Teilnehmer")+" · "+checked().length+" / "+members.size;}
    function setAll(value){
      for(const row of members.values())row.box.checked=value;
      refresh();
    }
    for(const {email,labels,box} of members.values()){
      const label=el("label","check"),text=el("span");
      box.type="checkbox";box.onchange=refresh;
      text.append(el("strong","",email),el("small","dialog-detail",labels.join(" · ")));
      label.append(box,text);choices.append(label);
    }
    refresh();
    panel.append(el("strong","",p.question),line(button(tr("Alle auswählen"),"check",()=>setAll(true)),
      button(tr("Auswahl aufheben"),"close",()=>setAll(false)),count),choices);
    modal(tr("Kontaktliste aus Teilnehmern"),panel,async()=>{
      const addresses=checked();
      if(!addresses.length)throw Error(tr("Bitte mindestens eine Person auswählen."));
      await MailTools.editList({name:"",members:addresses},()=>open(dates));
    },tr("Neue Kontaktliste"));
  }
  function create(dates=false,preset=null){
    const panel=el("div","poll-panel"),token=crypto.randomUUID(),account=el("select"),to=el("input"),question=el("input"),minutes=el("input");
    for(const a of state.accounts.filter(a=>a.enabled && !a.restore_pending))account.add(new Option(a.email,a.id,false,a.id===state.account));
    const send=el("input");
    panel.append(field("Von",account));
    const roles=el("details"),reserve=el("input"),alarm=el("input");
    const selectedLists=listPicker(panel,to,send,dates?roles:null);
    panel.append(field(dates?"Termintitel":"Frage",question));
    if(dates){
      Object.assign(minutes,{type:"number",min:"1",max:"1440",value:"60"});
      panel.append(field("Dauer in Minuten",minutes));
      const label=el("label","check"),when=field("Erinnerung zum Versand vorlegen",alarm);
      reserve.type="checkbox";alarm.type="datetime-local";alarm.required=false;
      label.append(reserve,tr("Vorschläge im Kalender reservieren"));
      roles.append(el("summary","",tr("Optionale Teilnehmer")));panel.append(roles,label,when);
    }
    const deadline=el("input");
    deadline.type="datetime-local";
    const until=field("Abstimmungsfrist (optional)",deadline);
    deadline.required=false;
    const options=el("div","poll-options"),confirm=el("label","check");
    function add(){
      const input=el("input");
      input.type=dates?"datetime-local":"text";
      input.required=true;input.setAttribute("aria-label",tr(dates?"Terminoption":"Antwortoption"));
      const del=ib(tr("Entfernen"),"trash",()=>row.remove());
      const row=line(input,del);
      if(dates){
        const place=el("input","place25");place.placeholder=place.ariaLabel="Ort";place.maxLength=160;
        place.value=preset?.places25?.[options.children.length]||"";del.before(place)
      }
      options.append(row);input.focus();
    }
    if(preset){
      question.value=[preset.title,preset.location].filter(Boolean).join(" · ");
      minutes.value=String(preset.minutes);
      for(const date of preset.dates){add();options.lastElementChild.querySelector("input").value=date}
      if(preset.guests)to.value=preset.guests.join(", ")
    }else{add();add()}
    send.type="checkbox";send.required=true;
    confirm.append(send,tr("Je Empfänger eine eigene E-Mail in den Postausgang legen."));
    panel.append(options,line(button(tr("Option hinzufügen"),"plus",add),button(tr("Umfragen"),"tasks",()=>open(dates))),
      until,el("small","dialog-detail",tr("Es zählt der erste lokale Eingang vor der Frist. Danach siehst du die Ergebnisse weiterhin.")),
      el("small","dialog-detail",tr(dates?"Pro Termin wählen oder in der ersten Zeile antworten, z. B. 1+, 2?, 3- (Zusage, vielleicht, Absage). 0 sagt alle Termine ab. Die letzte Antwort je Termin zählt.":"Eine Option anklicken oder mit ihrer Nummer in der ersten Zeile antworten.")),confirm);
    modal(tr(dates?"Neue Terminumfrage":"Neue Umfrage"),panel,async()=>{
      const values=[...options.querySelectorAll("input:not(.place25)")].map(node=>{
        if(!dates)return node.value.trim();
        const d=new Date(node.value);
        if(Planner.iso(d)+"T"+String(d.getHours()).padStart(2,"0")+":"+String(d.getMinutes()).padStart(2,"0")!==node.value)
          throw Error(tr("Ungültige Uhrzeit."));
        return d.toISOString();
      });
      const end=deadline.value?new Date(deadline.value):null;
      if(end && (!Number.isFinite(end.getTime()) || Planner.iso(end)+"T"+String(end.getHours()).padStart(2,"0")+":"+String(end.getMinutes()).padStart(2,"0")!==deadline.value))
        throw Error(tr("Ungültige Frist."));
      const args={deadline:end?Math.floor(end.getTime()/1000):null,account:Number(account.value),question:question.value.trim(),to:RecipientPicker.spans(to.value).map(x=>x.raw.trim()).filter(Boolean).join(", "),lists:selectedLists(),options:values,places25:[...options.querySelectorAll(".place25")].map(x=>x.value.trim()),
        dates,optional:[...roles.querySelectorAll("input:checked")].map(x=>x.value),reserve:reserve.checked,
        remindAt:alarm.value?Math.floor(Date.parse(alarm.value)/1000):0,minutes:Number(minutes.value),confirmed:send.checked,delay:Number(state.prefs.undo_seconds??10),token};
      panel.inert=true;
      try{
        await job("mailPollCreate",args,tr("Umfrage vorbereiten"));
        await snap();
        if(panel.isConnected && $("#dialog").open) await open(dates);
      }finally{panel.inert=false;}
    },tr("Einzeln senden"));
    question.focus();
  }
  async function plan(p,o,dates){
    await CalendarBooks.load();
    const target=el("select");
    target.add(new Option(tr("Mein Kalender"),""));
    for(const book of CalendarBooks.local())target.add(new Option(book.name,book.id));
    const people=o.people;
    const panel=el("div","poll-panel");
    panel.append(el("strong","",p.question),el("p","",o.label),el("p","",people.join(", ")),
      el("small","dialog-detail",tr("Der Termin wird lokal gespeichert. Beim Senden der Einladung sehen die Teilnehmer die Adressen der anderen.")));
    panel.append(field("Zielkalender",target));target.required=false;
    const conference=typeof MeetingExtras==="undefined"?null:MeetingExtras.selector(panel,null,null,null,people);
    modal(tr("Termin übernehmen"),panel,async()=>{
      const day=new Date(o.start),after=new Date(o.end);after.setDate(after.getDate()+1);
      const data=await call("availabilityData",{ids:[0],local_ids:target.value?[+target.value]:[],from:Planner.iso(day),until:Planner.iso(after)});
      const event={title:p.question,start:o.start,end:o.end,location:o.location||""};
      if(conference?.value)event.description=conference.value;
      event.id=await call("savePlannedMeeting",{...event,local_calendar:+target.value||null,version:data.version,token:p.id});
      await call("mailPollClose",{token:p.id});
      await snap();
      if(state.page==="events" && mode==="main")await Forms.section("events");
      await MailTools.composeMeeting(event,"REQUEST",people.map(address=>({address,optional:p.optional?.includes(address.toLowerCase())})),p.owner);
    },tr("Termin speichern und Einladung öffnen"));
  }
  function votes26(p){
    const map=new Map();
    p.options.forEach((o,i)=>["people","declined","maybe"].forEach(k=>(o[k]||[]).forEach(email=>{
      const key=email.toLowerCase();map.set(key,(map.get(key)||"")+i+k);
    })));
    return Object.fromEntries(map)
  }
  const key26=p=>"votes26:"+state.root+":"+p.id;
  function consensus26(p,o){
    const optional=new Set((p.optional||[]).map(x=>x.toLowerCase()));
    const required=p.total-optional.size;
    return required>0&&new Set(o.people.map(x=>x.toLowerCase()).filter(x=>!optional.has(x))).size===required;
  }
  async function notices26(body){
    if(!body.isConnected||AppLock.locked)return;
    const list=await call("mailPollList",{});
    if(!body.isConnected||AppLock.locked)return;
    for(const p of list){
      if(p.closed)continue;
      const seen=JSON.parse(localStorage.getItem(key26(p))||"{}");
      const count=Object.entries(votes26(p)).filter(([k,v])=>seen[k]!==v).length;
      if(count)body.prepend(button(p.question+" · "+count+(count===1?" neue Antwort":" neue Antworten"),"calendar",()=>open(p.dates,p.id)));
    }
  }
  async function open(dates=false,focus26=null){
    const list=await call("mailPollList",{}),panel=el("div","poll-panel");
    panel.append(line(button(tr(dates?"Neue Terminumfrage":"Neue Umfrage"),"plus",()=>create(dates),"primary"),
      button(tr(dates?"Alle Umfragen":"Terminumfragen"),"tasks",()=>open(!dates)),ib(tr("Aktualisieren"),"sync",()=>open(dates))),
      el("small","dialog-detail",tr("Es zählen vollständig geladene Antworten der angeschriebenen Adressen. Bei Terminen zählt die letzte Antwort pro Zeitvorschlag.")));
    for(const p of list.filter(x=>focus26!=null?x.id===focus26:!dates || x.dates)){
      localStorage.setItem(key26(p),JSON.stringify(votes26(p)));
      const article=el("article","poll-panel"),owner=state.accounts.find(a=>a.id===p.owner);
      article.append(el("h3","",p.question),el("small","",(owner?.email||"")+" · "+p.answered+" / "+p.total+" · "+tr(p.closed?"Beendet":"Antworten")));
      if(p.deadline)article.append(el("small","dialog-detail",tr(p.expired?"Frist abgelaufen":"Abstimmungsfrist")+" · "+dateTime(new Date(p.deadline*1000).toISOString())));
      const winner=p.dates?Planning133.best(p):null;
      if(p.reserve&&!p.closed&&!p.event)article.append(el("small","dialog-detail",tr("Reserviert")));
      if(p.optional?.length)article.append(el("small","dialog-detail",tr("Optionale Teilnehmer")+" · "+p.optional.join(", ")));
      const best=Math.max(...p.options.filter(o=>!p.dates||Date.parse(o.start)>Date.now()).map(o=>o.people.length));
      for(const o of p.options){
        const row=el("div","poll-option"),count=o.people.length,bar=el("progress");
        const win=p.dates?o===winner:count && count===best && (!p.dates || Date.parse(o.start)>Date.now());
        bar.max=p.total;bar.value=count;bar.setAttribute("aria-label",o.label);
        const title=el(win?"strong":"span","",(win?"✓ ":"")+o.label);
        const heading=line(title,spacer(),el("strong","",String(count)));
        row.append(heading,bar);
        if(p.dates){
          const status=line();status.classList.add("poll-status");
          for(const [label,names] of [["Zusagen",o.people],["Vielleicht",o.maybe],["Absagen",o.declined]]){
            const details=el("details");details.append(el("summary","",tr(label)+" · "+names.length),el("p","",names.join(", ")));status.append(details);
          }
          status.append(el("small","",tr("Ohne Antwort")+" · "+(p.total-count-o.maybe.length-o.declined.length)));
          row.append(status);
          if(consensus26(p,o))row.append(el("strong","","Alle Pflichtteilnehmer haben zugesagt"));
          if(count && Date.parse(o.start)>Date.now() && !p.event)row.append(button(tr("Termin übernehmen"),"calendar",async e=>{if(row.inert)return;row.inert=true;try{await plan(p,o,dates)}finally{row.inert=false}}));
        }else if(count){
          const details=el("details");details.append(el("summary","",tr("Teilnehmer")),el("p","",o.people.join(", ")));row.append(details);
        }
        article.append(row);
      }
      const controls=line();
      if(!p.closed) controls.append(button(tr("Umfrage beenden"),"check",()=>confirmBox(tr("Umfrage beenden"),
        tr("Weitere Antworten werden danach nicht mehr gezählt."),async()=>{await call("mailPollClose",{token:p.id});await open(dates);},tr("Beenden"))));
      if(!p.closed && p.available?.length)controls.append(button(tr("An Umfrage erinnern"),"clock",()=>remind(p,dates)));
      controls.append(button(tr("Kontaktliste aus Teilnehmern"),"contacts",()=>participantList(p,dates)));
      controls.append(button(tr("Ergebnis als CSV"),"download",()=>exportResults(p)));
      controls.append(button(tr("Löschen"),"trash",()=>confirmBox(tr("Umfrage löschen"),
        tr("Nur die lokale Auswertung wird gelöscht. Nachrichten im Postausgang bleiben erhalten."),async()=>{await call("mailPollDelete",{token:p.id});await open(dates);},tr("Löschen"))));
      article.append(controls);panel.append(article);
    }
    modal(tr(dates?"Terminumfragen":"Umfragen"),panel);
  }
  return {notices26,consensus26,votes26,open,create,ruleSettings,remind};
})();
