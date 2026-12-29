"use strict";
const PlannerExtras=(()=>{
  const el=(name,cls,value)=>{
    const node=document.createElement(name);node.className=cls;
    if(value!==undefined)node.textContent=value;
    return node;
  };
  const time=minutes=>[Math.floor(minutes/60),minutes%60].map(n=>String(n).padStart(2,"0")).join(":");
  const min=t=>Number(t.slice(0,2))*60+Number(t.slice(3,5));
  const pct=m=>m/14.4+"%";
  const minute=(day,ms)=>{
    if(ms<=+day)return 0;
    const d=new Date(ms);
    return Planner.iso(d)===Planner.iso(day)?d.getHours()*60+d.getMinutes():1440;
  };
  // The dialog body is reused. Register the same handler only once, including
  // controls added later by EventEditor and TimeBuffers. A room or suggested
  // time can also update the description or date through a synthetic input.
  function markEventChange(event){
    if(event.target.matches?.('[id^="i-"],[id^="time-"]'))event.currentTarget._eventFieldsEdited=true;
  }
  function context(body,item){
    if(!item.id||item.shared)return;
    body._eventFieldsEdited=false;
    body.addEventListener("input",markEventChange);
    body.addEventListener("change",markEventChange);
    const recap=typeof MeetingExtras!=="undefined"&&MeetingExtras.past(item);
    const details=el("details","meeting-material"),summary=el("summary","",tr(recap?"Besprechungsrückblick":"Passende Mails, Anhänge und Notizen"));
    const list=el("div","meeting-material-list");details.append(summary,list);
    let loaded=false;
    details.ontoggle=wrap(async()=>{
      if(!details.open||loaded||!details.isConnected||AppLock.locked)return;
      loaded=true;list.textContent=tr("Wird geladen …");
      try{
        const {items}=await call("eventContext",{id:item.id});
        if(!details.isConnected||AppLock.locked)return;
        list.replaceChildren();
        if(recap){
          await MeetingExtras.review(list,item,body);
          if(!details.isConnected||AppLock.locked)return;
          list.append(el("strong","",tr("Passende Mails, Anhänge und Notizen")));
        }else{
          const tasks=await call("meetingReview",{op:"linked",id:item.id});
          if(!details.isConnected||AppLock.locked)return;
          if(tasks.length)list.append(el("strong","",tr("Verknüpfte Aufgaben")));
          for(const task of tasks)list.append(el("p","review-task",(task.done?"✓ ":"○ ")+task.title+(task.due?" · "+task.due:"")));
        }
        const title=(item.title||"").trim().toLowerCase();
        if(title.length>=4){
          const notes=String(state.prefs.notes||"").split(/\r?\n/).filter(n=>n.toLowerCase().includes(title));
          for(const n of notes.slice(0,5))list.append(el("p","material-note",tr("Notizen")+" · "+n.slice(0,450)));
        }
        for(const mail of items){
          const group=el("div","material-entry");
          const name=mail.subject||tr("(Ohne Betreff)");
          const open=button(name,"mail",()=>ReaderTools.openMail(mail.id),"material-open");
          const day=new Date(mail.date);
          group.append(open,el("small","muted",[mail.original?tr("Originalmail"):"",mail.sender,
            Number.isNaN(+day)?"":day.toLocaleDateString(I18n.locale)].filter(Boolean).join(" · ")));
          if(mail.note)group.append(el("p","material-note",tr("Private Notiz")+" · "+mail.note));
          for(const file of mail.files)group.append(button(file.filename,"paperclip",()=>
            AttachmentPreview.supports(file)?AttachmentPreview.open(file):ReaderTools.openMail(mail.id),"material-file"));
          list.append(group);
        }
        if(!list.children.length)list.append(el("small","muted",tr("Keine passenden Unterlagen im lokalen Profil.")));
        list.append(el("small","muted",tr("Nur für dich sichtbar. Diese Unterlagen werden nicht mit der Einladung verschickt.")));
      }catch(err){loaded=false;list.textContent=err.message;}
    });
    body.append(details);
  }
  function keyboard(nav,go){
    nav._jump=go;
    const hint=(target,keys)=>{
      if(!target)return;
      target.setAttribute("aria-keyshortcuts",keys);
      target.title+=" · "+keys.replace("Control",I18n.locale.startsWith("de")?"Strg":"Ctrl");
    };
    Array.from(nav.querySelectorAll(".calendar-modes button")).forEach((b,i)=>hint(b,["Control+Alt+1","Alt+3","Control+Alt+2","Control+Alt+3","Control+Alt+4"][i]));
    Array.from(nav.querySelectorAll(".calendar-steppers button")).forEach((b,i)=>hint(b,["Control+Alt+ArrowLeft","Alt+Home","Control+Alt+ArrowRight"][i]));
  }
  function goTo(nav) {
    const label=el("label","field",tr("Gehe zu Datum")),input=el("input","calendar-jump");
    input.type="date";input.required=true;input.value=Planner.selectedDate();label.append(input);
    modal(tr("Gehe zu Datum"),label,async()=>{
      if(!input.value||!input.validity.valid)throw Error(tr("Ungültiges Datum."));
      await nav._jump(new Date(input.value+"T00:00"));
    },tr("Öffnen"));
    input.focus();
  }
  document.addEventListener("keydown",e=>{
    if(e.defaultPrevented||e.isComposing||e.repeat||mode!=="main"||AppLock.locked||e.metaKey||e.shiftKey||
      document.querySelector("dialog[open]")||e.target.closest("input,textarea,select,[contenteditable=true]"))return;
    if(e.ctrlKey&&!e.altKey&&e.key==="2"&&state.page!=="events"){
      e.preventDefault();e.stopImmediatePropagation();wrap(()=>navigate("events"))();return;
    }
    const nav=document.querySelector(".calendar-page .planner-nav");if(!nav||state.page!=="events")return;
    let run;
    const key=e.key.toLowerCase();
    if(e.ctrlKey&&e.altKey){
      const i={1:0,2:2,3:3,4:4}[key]??{Digit1:0,Digit2:2,Digit3:3,Digit4:4}[e.code];
      if(i!==undefined)run=()=>nav.querySelectorAll(".calendar-modes button")[i].click();
      if(["ArrowLeft","ArrowRight"].includes(e.key))run=()=>nav.querySelectorAll(".calendar-steppers button")[key==="arrowleft"?0:2].click();
    }else if(e.ctrlKey){
      if(key==="n")run=()=>Forms.item("events",0,{start:Planner.selectedDate(),...CalendarBooks.target()});
      if(key==="g")run=()=>goTo(nav);
    }else if(e.altKey){
      if(e.key==="Home")run=()=>nav.querySelectorAll(".calendar-steppers button")[1].click();
      if(key==="3")run=()=>nav.querySelectorAll(".calendar-modes button")[1].click();
    }
    if(run){e.preventDefault();e.stopImmediatePropagation();wrap(run)();}
  },true);
  function timePick(track,book,date){
    if(book.readOnly)return;
    const grid22=CalendarActions.prefs(),{step}=grid22;
    const at=e=>{const r=track.getBoundingClientRect();return Math.max(0,Math.min(1440,Math.round((e.clientX-r.left)*1440/r.width/step)*step));};
    const stamp=m=>{const d=new Date(date+"T00:00");d.setMinutes(m);return Planner.iso(d)+"T"+time(m===1440?0:m);};
    track.addEventListener("pointerdown",e=>{
      if(e.target!==track||e.pointerType==="touch"||e.button!==0||!e.isPrimary)return;
      e.preventDefault();
      const scope=new AbortController(),opt={signal:scope.signal},origin=at(e),id=e.pointerId,mark=el("div","plan-mark");
      let a,b;
      track.setPointerCapture(id);track.append(mark);
      const paint=ev=>{
        const current=at(ev);
        a=Math.min(1440-step,origin,current);
        b=origin===current?Math.min(1440,a+Math.max(30,step)):Math.max(current,origin);
        [a,b]=CalendarActions.pause22(a,b,grid22);
        mark.style.left=pct(a);mark.style.width=pct(b-a);
        mark.textContent=time(a)+" – "+time(b);
        mark.classList.toggle("conflict",CalendarActions.conflict(+new Date(stamp(a)),+new Date(stamp(b))));
      };
      const clear=()=>{scope.abort();if(track.hasPointerCapture(id))track.releasePointerCapture(id);mark.remove();};
      paint(e);track.addEventListener("pointermove",ev=>{if(ev.pointerId===id)paint(ev);},opt);
      track.addEventListener("pointerup",ev=>{
        if(ev.pointerId!==id)return;paint(ev);clear();
        if(!track.isConnected||AppLock.locked||document.querySelector("dialog[open]"))return;
        if(stamp(a)!==date+"T"+time(a)||b!==1440&&stamp(b)!==date+"T"+time(b)){
          notify(tr("Diese Uhrzeit entfällt durch die Zeitumstellung. Bitte wähle eine andere Uhrzeit."));return;
        }
        wrap(()=>Forms.item("events",0,{...CalendarBooks.target(book),start:stamp(a),end:stamp(b)}))();
      },opt);
      for(const type of ["pointercancel","lostpointercapture"])track.addEventListener(type,clear,opt);
      window.addEventListener("blur",clear,opt);
      window.addEventListener("keydown",ev=>{if(ev.key==="Escape"){ev.preventDefault();ev.stopPropagation();clear();}},{...opt,capture:true});
    });
  }
  function schedule(days,byDay,cursor,eventButton,choose,shown,mode){
    const panel=el("section","horizontal-plan");
    const day=new Date(cursor.getFullYear(),cursor.getMonth(),cursor.getDate());
    const date=Planner.iso(day),end=new Date(day);end.setDate(end.getDate()+1);
    const tabs=el("div","plan-days");
    const before=ib(tr("Vorheriger Tag"),"chevron_left",()=>move(-1)),after=ib(tr("Nächster Tag"),"chevron_right",()=>move(1));
    async function move(delta){
      const d=new Date(day);do{d.setDate(d.getDate()+delta);}while(mode==="Arbeitswoche"&&!CalendarActions.hours(d).active);
      if(!days.some(x=>Planner.iso(x)===Planner.iso(d)))return document.querySelector(".calendar-page .planner-nav")._jump(d);
      return choose(d);
    }
    const caption=day.toLocaleDateString(I18n.locale,{weekday:"long",day:"numeric",month:"long",year:"numeric"});
    tabs.append(before,el("strong","",caption),after);
    const place=CalendarActions.workplace?.(day);
    if(place)tabs.append(el("small","muted",place));
    const scroll=el("div","plan-scroll"),grid=el("div","plan-table");
    const header=el("div","plan-hours");
    for(let i=0;i<24;i++)header.append(el("time","",time(i*60)));
    grid.append(el("strong","plan-label plan-corner",tr("Kalender")),header);
    const work=CalendarActions.hours(day);
    const summary=el("div","plan-summary");
    summary.setAttribute("role","status");
    const defaultText=tr("Für einen neuen Termin einen freien Zeitraum ziehen.");
    summary.textContent=defaultText;
    for(const book of shown){
      const label=el("strong","plan-label",book.name),track=el("div","plan-track");
      label.title=book.name;label.style.setProperty("--book-color",book.color);
      track.dataset.date=date;track.dataset.book=book.key;
      track.setAttribute("aria-label",book.name+" · "+caption);
      track.style.setProperty("--plan-start",work.active?pct(min(work.start)):"0%");
      track.style.setProperty("--plan-end",work.active?pct(min(work.end2||work.end)):"0%");
      TimeBuffers.outside(track,day,true);
      const [lo,hi]=Availability.coverage(book.share);
      if(lo>+day||hi<+end){
        const hidden=el("span","plan-unavailable",lo>=+end||hi<=+day?tr("Keine Freigabe für diesen Tag"):tr("Teilweise freigegeben"));
        track.append(hidden);
      }
      const lanes=[];
      for(const row of (byDay.get(date)||[]).filter(r=>r.calendarKey===book.key).sort((a,b)=>a.begin-b.begin||b.end-a.end)){
        const start=minute(day,row.begin),finish=Math.min(1440,Math.max(start+5,minute(day,row.end)));
        let lane=lanes.findIndex(to=>to<=start);if(lane===-1)lane=lanes.length;
        lanes[lane]=finish;
        const b=eventButton(row,day,"plan-event");
        b.style.left=pct(start);b.style.width=pct(finish-start);b.style.top=5+lane*37+"px";
        b.classList.toggle("plan-free",!row.busy);
        b.classList.toggle("plan-long",finish-start>=210);
        const info=[book.name,b.title,row.conflict?tr("Überschneidung"):""].filter(Boolean).join(" · ");
        b.onpointerenter=b.onfocus=()=>{summary.textContent=info;};
        b.onpointerleave=b.onblur=()=>{summary.textContent=defaultText;};
        track.append(b);
      }
      track.style.height=Math.max(58,10+lanes.length*37)+"px";
      timePick(track,book,date);grid.append(label,track);
    }
    scroll.append(grid);panel.append(tabs,scroll,summary);
    requestAnimationFrame(()=>{if(scroll.isConnected)scroll.scrollLeft=header.offsetWidth*Math.max(0,(work.active?min(work.start):480)-30)/1440;});
    return panel;
  }
  return {context,schedule,keyboard};
})();
