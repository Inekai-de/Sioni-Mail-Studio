"use strict";
const TaskBlocks=(()=>{
  let drag=null,preview=null;
  const api=(op,args={})=>call("taskBlocks",{op,...args});
  const el=(tag,cls="",text="")=>{
    const a=document.createElement(tag);a.className=cls;a.textContent=text;return a;
  };
  function field(text,input) {
    const label=el("label","field",text);label.append(input);input.ariaLabel=text;
    return label;
  }
  function minutes(value,optional=false){
    const i=el("input");i.type="number";i.min=1;i.max=2147483647;
    i.value=String(value||"");i.required=!optional;return i;
  }
  const pad=v=>String(v).padStart(2,"0");
  const stamp=d=>Planner.iso(d)+"T"+pad(d.getHours())+":"+pad(d.getMinutes());
  const later=(d,n)=>new Date(+d+n*60000);
  const pretty=d=>d.toLocaleString(I18n.locale,{weekday:"short",day:"numeric",month:"short",hour:"2-digit",minute:"2-digit"});
  function deadline(task){
    if(!task.due)return null;
    if(task.due.includes("T"))return new Date(task.due);
    const d=new Date(task.due+"T00:00");d.setDate(d.getDate()+1);return d;
  }
  function summary(task){
    const parts=[];
    if(task.done)parts.push(tr("Erledigt"));
    else if(task.due) {
      if(+deadline(task)<=Date.now())parts.push(tr("Überfällig"));
      parts.push(new Date(task.due.includes("T")?task.due:task.due+"T12:00").toLocaleDateString(I18n.locale));
    }else parts.push(tr("Ohne Fälligkeit"));
    if(task.estimate)parts.push(EventEditor.spanText(task.estimate));
    if(task.planned)parts.push(tr("Zeitblöcke")+" · "+task.planned);
    return parts.join(" · ");
  }
  function used(blocks){
    return blocks.reduce((sum,b)=>{
      const minutes=Math.round((Date.parse(b.end)-Date.parse(b.start))/60000);
      return sum+(b.all_day||!Number.isFinite(minutes)?0:Math.max(minutes,0));
    },0);
  }
  // The dialog body persists across edits. Keep just one listener pair and
  // associate changes with the currently displayed form.
  const tracked=new WeakMap();
  function track(body){
    if(!tracked.has(body)){
      const mark=()=>tracked.set(body,true);
      body.addEventListener("input",mark);
      body.addEventListener("change",mark);
    }
    tracked.set(body,false);
  }
  function openLink(body,buttonNode) {
    buttonNode.addEventListener("click",event=>{
      if(tracked.get(body)) {
        event.stopImmediatePropagation();
        const note=el("span","dialog-detail",tr("Bitte Änderungen zuerst speichern."));
        if(!body.querySelector(".task-save-first")){note.classList.add("task-save-first");buttonNode.after(note);}
      }
    },true);
    return buttonNode;
  }
  function taskEditor(body,task) {
    if(!task.dav_source) {
      const i=minutes(task.estimate,true);i.id="task-estimate";
      const label=field(tr("Zeitaufwand in Minuten"),i);
      body.querySelector("#i-remind").closest("label").before(label);
      const source=body.querySelector("#i-dav_source");
      if(source){
        const update=()=>{i.disabled=Number(source.value)>0;label.hidden=i.disabled;};
        source.addEventListener("change",update);update();
      }
    }
    if(!task.id)return;
    track(body);
    const list=el("div","task-reservations");body.append(list);
    if(!task.done)list.append(openLink(body,button(tr("Zeit einplanen"),"clock",()=>plan(task.id),"task-plan")));
    api("task",{task:task.id}).then(({blocks})=>{
      if(!list.isConnected||!blocks.length)return;
      list.append(el("small","dialog-detail",tr("Eingeplant")+" · "+EventEditor.spanText(used(blocks))));
      for(const b of blocks){
        const text=dateTime(b.start)+" · "+b.title;
        list.append(openLink(body,button(text,"calendar",()=>Forms.item("events",b.id),"task-event-link")));
      }
    }).catch(showError);
  }
  function taskData(body,data) {
    const i=body.querySelector("#task-estimate");
    if(i&&!i.disabled)data.estimate=Number(i.value||0);
  }
  function eventEditor(body,event) {
    if(!event.id||event.dav_source)return;
    track(body);
    const target=el("div","task-reservations");target.hidden=true;
    body.querySelector("#event-duration").after(target);
    api("event",{event:event.id}).then(task=>{
      if(!target.isConnected||!task)return;
      target.hidden=false;
      target.append(openLink(body,button(tr("Aufgabe")+" · "+task.title+(task.done?" · "+tr("Erledigt"):""),"tasks",
        ()=>Forms.item("tasks",task.id),"task-backlink")));
    }).catch(showError);
  }
  function mount(side) {
    const toggle=el("input");toggle.type="checkbox";toggle.id="calendar-tasks";toggle.checked=!!state.prefs.planner_tasks_visible;
    const label=el("label","task-blocks-toggle");label.append(toggle,tr("Aufgaben"));
    const list=el("div","task-block-list");list.hidden=true;
    side.append(label,list);
    let page=0,all=[];
    function draw(){
      list.replaceChildren();
      if(!all.length){list.append(el("small","",tr("Keine passenden Aufgaben.")));return;}
      list.append(el("small","",tr("In die Zeitspalte ziehen oder anklicken.")));
      for(const task of all.slice(page*6,page*6+6)) {
        const node=button(task.title,"",()=>plan(task.id),"task-block-item");
        node.append(el("small","",summary(task)));
        node.draggable=true;node.dataset.taskId=task.id;
        node.classList.toggle("late",!!task.due && +deadline(task)<=Date.now());
        node.addEventListener("dragstart",e=>{
          drag=task;e.dataTransfer.setData("application/x-sioni-task",String(task.id));e.dataTransfer.effectAllowed="copy";
        });
        node.addEventListener("dragend",reset);
        list.append(node);
      }
      if(all.length>6) {
        const controls=el("div","toolrow"),prev=ib(tr("Zurück"),"chevron_left",()=>{page--;draw();}),
          next=ib(tr("Weiter"),"chevron_right",()=>{page++;draw();});
        prev.disabled=!page;next.disabled=(page+1)*6>=all.length;
        controls.append(prev,el("small","",(page+1)+" / "+Math.ceil(all.length/6)),next);list.append(controls);
      }
    }
    async function refresh(){
      list.hidden=!toggle.checked;
      if(toggle.checked) {
        all=await api("list");
        if(list.isConnected){page=0;draw();}
      }
    }
    toggle.onchange=wrap(async()=>{
      toggle.disabled=true;
      try{
        await call("setting",{key:"planner_tasks_visible",value:toggle.checked});
        state.prefs.planner_tasks_visible=toggle.checked;
        await refresh();
      }finally{toggle.disabled=false;}
    });
    refresh().catch(showError);
  }
  function reset(){
    drag=null;preview?.remove();preview=null;
  }
  function column(col,day,book){
    if(!book||book.readOnly||book.dav)return;
    function point(e) {
      const rect=col.getBoundingClientRect(),step=CalendarActions.prefs().step;
      return Math.max(0,Math.min(1440-step,Math.round((e.clientY-rect.top)*1440/rect.height/step)*step));
    }
    col.addEventListener("dragover",e=>{
      if(!drag||AppLock.locked)return;
      e.preventDefault();e.stopPropagation();e.dataTransfer.dropEffect="copy";
      const minute=point(e);
      if(!preview)preview=el("div","task-block-preview");
      if(preview.parentElement!==col)col.append(preview);
      preview.style.top=100*minute/1440+"%";
      preview.style.height=100*Math.min(1440-minute,drag.planned?30:(drag.estimate||30))/1440+"%";
      preview.textContent=pad(Math.floor(minute/60))+":"+pad(minute%60)+" · "+drag.title;
    });
    col.addEventListener("dragleave",e=>{
      if(preview?.parentElement===col&&!col.contains(e.relatedTarget))preview.remove();
    });
    col.addEventListener("drop",e=>{
      if(!drag||AppLock.locked)return;
      e.preventDefault();e.stopPropagation();
      const task=drag,minute=point(e),when=new Date(day);
      reset();when.setHours(0,minute,0,0);
      if(when.getHours()*60+when.getMinutes()!==minute)return notify(tr("Diese Uhrzeit entfällt durch die Zeitumstellung. Bitte wähle eine andere Uhrzeit."));
      plan(task.id,when,book).catch(showError);
    });
  }
  async function plan(id,drop=null,source=null){
    const [{task,blocks}]=await Promise.all([api("task",{task:id}),CalendarBooks.load()]);
    if(AppLock.locked)return;
    if(task.done)throw Error(tr("Die Aufgabe oder der Kalender wurde geändert. Bitte erneut öffnen."));
    const books=CalendarBooks.all().filter(b=>!b.dav&&!b.share&&!b.readOnly);
    const target=CalendarBooks.target(source);
    const selected=books.find(b=>(b.local||null)===target.local_calendar&&b.visible)||books.find(b=>b.visible)||books[0];
    const pane=el("div","task-reserve-panel"),picker=el("select"),rows=el("section","task-reservations"),
      notice=el("small","dialog-detail"),times=el("div","task-reserve-options"),conflict=el("div","task-conflict"),
      total=el("small","dialog-detail"),actions=el("div","toolrow");
    picker.id="task-target";
    for(const b of books)picker.add(new Option(b.name,b.key,false,b===selected));
    notice.textContent=tr("Die Zeitblöcke sind privat. Die Fälligkeit bleibt unverändert.");
    pane.append(el("h3","",task.title),el("small","dialog-detail",summary(task)),field(tr("Kalender"),picker),
      notice,rows,total,actions,times,conflict);
    const booked=used(blocks),left=task.estimate-booked,due=deadline(task);
    const initial=left>0?Math.min(left,1440):30;
    let active=null,generation=0,reviewed="";
    const getRows=()=>[...rows.children].map(node=>({node,start:node.querySelector(".task-start"),length:node.querySelector(".task-duration")}));
    const read=()=>getRows().map(r=>{
      const from=new Date(r.start.value),length=Number(r.length.value),to=later(from,length);
      if(!Number.isFinite(+from)||stamp(from)!==r.start.value||length<=0||!Number.isInteger(length)||!Number.isFinite(+to)||to.getFullYear()>9999)
        throw Error(tr("Bitte Beginn und Dauer der Zeitblöcke prüfen."));
      return {from,to,length};
    });
    function update(){
      ++generation;reviewed="";conflict.replaceChildren();times.replaceChildren();
      const scheduled=booked+getRows().reduce((sum,r)=>sum+(Number(r.length.value)||0),0);
      total.textContent=tr("Eingeplant")+" · "+EventEditor.spanText(scheduled)+
        (task.estimate?" / "+EventEditor.spanText(task.estimate):"");
      if(due&&getRows().some(r=>+later(new Date(r.start.value),Number(r.length.value))>+due))
        conflict.textContent=tr("Mindestens ein Zeitblock liegt nach der Fälligkeit.");
    }
    function add(date,duration){
      const node=el("div","task-reserve-row"),start=el("input","task-start"),length=minutes(duration);
      length.className="task-duration";start.type="datetime-local";start.required=true;
      if(date)start.value=stamp(date);
      const remove=ib(tr("Zeitblock entfernen"),"trash",()=>{
        if(rows.children.length===1)return;
        node.remove();active=rows.lastElementChild;
        rows.firstElementChild.querySelector("button").disabled=rows.children.length===1;
        update();
      });
      remove.disabled=!rows.children.length;
      if(rows.children.length)rows.firstElementChild.querySelector("button").disabled=false;
      node.append(field(tr("Beginn"),start),field(tr("Minuten"),length),remove);
      node.addEventListener("input",update);
      node.addEventListener("focusin",()=>{if(active!==node){active=node;++generation;times.replaceChildren();}});
      rows.append(node);active=node;update();
    }
    async function options(autofill=false){
      const anchor=getRows().find(r=>r.node===active);
      if(!anchor||!anchor.length.reportValidity())return;
      const serial=++generation,minutes=Number(anchor.length.value);
      times.replaceChildren(el("small","dialog-detail",tr("Wird geladen …")));
      const from=new Date(),until=due||later(from,60*24*30);
      const choices=until>from?await TimeBuffers.suggest({from,until,minutes,limit:12}):[];
      if(serial!==generation||!pane.isConnected||AppLock.locked)return;
      const chosen=getRows().filter(r=>r.node!==active);
      const available=choices.filter(t=>!chosen.some(r=>{
        const a=new Date(r.start.value);
        return +a<+later(t,minutes)&&+later(a,+r.length.value)>+t;
      })).slice(0,5);
      if(autofill&&available.length&&!anchor.start.value){
        anchor.start.value=stamp(available[0]);update();
      }
      times.replaceChildren();
      if(!available.length)times.append(el("small","dialog-detail",tr("Keine passende freie Zeit gefunden.")));
      for(const t of available)times.append(button(pretty(t),"",()=>{
        anchor.start.value=stamp(t);update();
      },"task-option"));
    }
    actions.append(button(tr("Freie Zeiten"),"clock",()=>options(),"task-suggest"),
      button(tr("Weiterer Zeitblock"),"plus",()=>{
        const current=getRows(),last=current.at(-1),start=new Date(last.start.value);
        if(Number.isFinite(+start))start.setDate(start.getDate()+1);
        const remaining=left-current.reduce((sum,r)=>sum+Number(r.length.value),0);
        add(Number.isFinite(+start)?start:null,Math.min(+last.length.value||30,remaining>0?remaining:Infinity));
      },"task-add-block"));
    const revision=state.calendarRevision;
    modal(tr("Zeit einplanen"),pane,async()=>{
      const values=read();
      const sorted=values.slice().sort((a,b)=>a.from-b.from);
      if(sorted.some((v,i)=>i>0&&sorted[i-1].to>v.from))throw Error(tr("Bitte Beginn und Dauer der Zeitblöcke prüfen."));
      const dest=books.find(b=>b.key===picker.value);
      if(!dest)throw Error(tr("Bitte einen lokalen Kalender wählen."));
      const planned=values.map(v=>({start:stamp(v.from),end:stamp(v.to)}));
      const key=JSON.stringify([planned,dest.key,revision]);
      if(reviewed!==key){
        const messages=[];
        if(due&&values.some(v=>v.to>due))messages.push(tr("Mindestens ein Zeitblock liegt nach der Fälligkeit."));
        let overlap=false;
        for(const v of values){
          const from=new Date(v.from),until=new Date(v.to);
          from.setDate(from.getDate()-3);until.setDate(until.getDate()+4);
          const data=await Planner.occurrences(Planner.iso(from),Planner.iso(until),true);
          if(data.issues.length)messages.push(...data.issues);
          if(data.items.some(r=>{
            if(r.busy===false)return false;
            const [a,b]=TimeBuffers.bounds(r);
            return a<+v.to && b>+v.from;
          }))overlap=true;
        }
        if(overlap)messages.push(tr("Überschneidung"));
        if(messages.length){
          reviewed=key;
          conflict.textContent=[...new Set(messages),tr("Zum Bestätigen erneut speichern.")].join(" ");
          return false;
        }
      }
      if(!pane.isConnected||AppLock.locked)return false;
      const ids=await api("book",{task:id,title:task.title,due:task.due,estimate:task.estimate,
        local_calendar:dest.local||null,revision,blocks:planned});
      const saved=new Set(ids);
      const after=(await call("organizer",{table:"events"})).filter(e=>saved.has(e.id));
      if(after.length===saved.size)CalendarActions.remember({before:[],after});
      await snap();
      if(state.page==="events"||state.page==="tasks")await Forms.section(state.page);
      notify(tr("Zeit eingeplant."));
    });
    add(drop,initial);
    if(!drop)await options(true);
  }
  function dropDay(cell,key){
    cell.addEventListener("dragover",e=>{if(drag&&!AppLock.locked)e.preventDefault()});
    cell.addEventListener("drop",wrap(async e=>{
      if(!drag||AppLock.locked)return;e.preventDefault();e.stopPropagation();
      const id=drag.id;reset();
      const task=(await call("organizer",{table:"tasks"})).find(t=>t.id===id);
      if(!task||task.task_readonly||task.done)throw Error(tr("Aufgabe nicht verfügbar."));
      if(await Planning133.confirmText(tr("Fällig am"),task.title+" · "+key,tr("Speichern"))){
        await call("saveItem",{table:"tasks",data:{id,due:key,dav_etag:task.dav_etag}});
        await snap();await Forms.section("events");
      }
    }));
  }
  return {mount,column,dropDay,plan,eventEditor,taskEditor,taskData};
})();
