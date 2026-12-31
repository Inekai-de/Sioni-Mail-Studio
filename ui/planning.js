"use strict";
const Planning = (() => {
  let first15=true,selected15=0, sort15="due", mode15="groups";
  let filter = "open",
    query = "",
    collection = "all";
  const repeats = I18n.table(() => ({
    "": I18n.translate("Einmalig"),
    daily: I18n.translate("Täglich"),
    weekdays: I18n.translate("Werktags"),
    fortnight:"Alle 2 Wochen ab Fälligkeit",
    quarterly:"Alle 3 Monate",
    weekly: I18n.translate("Wöchentlich"),
    monthly: I18n.translate("Monatlich"),
    yearly: I18n.translate("Jährlich"),
    custom27:"Benutzerdefiniert …",
  }));
  const localInput = (time) => {
    if (!time) return "";
    const d = new Date(time * 1000);
    return new Date(d.getTime() - d.getTimezoneOffset() * 60000)
      .toISOString()
      .slice(0, 16);
  };
  function taskFields(x) {
    return (
      I18n.html('<label class="field">Erinnerung<input type="datetime-local" id="i-remind" value="') +
      localInput(x.remind_at) +
      '"></label>' +
      I18n.html('<label class="field">Wiederholung<select id="i-repeat">') +
      Object.entries(repeats)
        .map(
          ([value, label]) =>
            '<option value="' +
            value +
            '"' +
            ((x.repeat || "") === value ? " selected" : "") +
            ">" +
            label +
            "</option>",
        )
        .join("") +
      "</select></label>" +
      I18n.html('<label class="field">Notizen<textarea id="i-notes" rows="3">') +
      esc(x.notes || "") +
      "</textarea></label>" +
      I18n.html('<div class="task-steps"><h3>Unterpunkte</h3><div class="task-step-list"></div></div>')
    );
  }
  function taskEditor(body, x) {
    const repeat27=body.querySelector("#i-repeat"),due27=body.querySelector("#i-due");
    const panel=document.createElement("div");panel.className="fields2";
    panel.innerHTML='<label class="field">Alle<input type="number" min="1" max="99" value="2"></label><label class="field">Einheit<select><option value="weeks">Wochen</option><option value="months">Monate</option></select></label><label class="field">Berechnung<select><option value="due">Ab Fälligkeit</option><option value="done">Ab Erledigung</option></select></label><small aria-live="polite"></small>';
    const [num,unit,base,info]=panel.querySelectorAll("input,select,small");
    const parts=(x.repeat||"").split(":");
    if(parts.length===3){repeat27.value="custom27";unit.value=parts[0];num.value=parts[1];base.value=parts[2]}
    repeat27.closest("label").after(panel);
    panel.value27=()=>[unit.value,num.value,base.value].join(":");
    const preview=()=>{
      const active=repeat27.value==="custom27"&&!repeat27.disabled;
      panel.hidden=!active;panel.style.display=active?"":"none";num.disabled=!active;
      if(!active)return;
      const done=base.value==="done",today=new Date();today.setHours(12,0,0,0);
      const val=due27.value,anchor=done?today:new Date((x.repeat===panel.value27()&&x.due===val&&x.anchor?x.anchor:val)+"T12:00:00");
      if(!val||!Number.isInteger(+num.value)||+num.value<1||+num.value>99){info.textContent="Fälligkeit und Abstand von 1 bis 99 wählen.";return}
      const cut=done?today:new Date(Math.max(+today,+new Date(val+"T12:00:00")));
      const result=[];
      const weeks=unit.value==="weeks",step=+num.value;
      let start=weeks?Math.floor((cut-anchor)/(604800000*step)):Math.floor(((cut.getFullYear()-anchor.getFullYear())*12+cut.getMonth()-anchor.getMonth())/step);
      for(let i=Math.max(1,start);i<Math.max(1,start)+6&&result.length<3;i++){
        const d=new Date(anchor);
        if(weeks)d.setDate(d.getDate()+i*7*step);
        else{d.setDate(1);d.setMonth(d.getMonth()+i*step);d.setDate(Math.min(anchor.getDate(),new Date(d.getFullYear(),d.getMonth()+1,0).getDate()))}
        if(d>cut)result.push(d.toLocaleDateString(I18n.locale));
      }
      info.textContent=(done?"Bei Erledigung heute, danach pünktlich · ":"Nächste Termine · ")+result.join(" · ");
    };
    repeat27.addEventListener("change",preview);panel.oninput=preview;due27.addEventListener("input",preview);
    body.querySelector("#i-dav_source")?.addEventListener("change",()=>queueMicrotask(preview));preview();queueMicrotask(preview);
    panel.dataset.interval27="true";
    TaskBlocks.taskEditor(body,x);
    const reminder=body.querySelector("#i-remind");
    if(reminder){
      const shortcuts=document.createElement("div");shortcuts.className="toolrow";
      for(const [name,days,hour] of [["Heute Abend",0,19],["Morgen",1,9],["In einer Woche",7,9],["Datum wählen",-1,0]]){
        shortcuts.append(button(tr(name),"",()=>{
          if(days<0){reminder.focus();reminder.showPicker?.();return}
          const d=new Date();d.setDate(d.getDate()+days);d.setHours(hour,0,0,0);
          if(d<=new Date())d.setTime(Date.now()+3600000);
          reminder.value=localInput(Math.floor(d.getTime()/1000));reminder.dispatchEvent(new Event("change",{bubbles:true}));
        }));
      }
      reminder.parentElement.after(shortcuts);
    }
    if(!x.remind_at && (x.ical_raw||"").includes("BEGIN:VALARM")) {
      const note=document.createElement("p");note.className="dialog-detail";
      note.textContent=I18n.translate("Die importierte Erinnerung bleibt erhalten, kann von Sioni in dieser Form aber nicht ausgelöst werden. Du kannst oben eine eigene Erinnerungszeit festlegen.");
      body.querySelector("#i-remind").closest("label").after(note);
    }
    const list = body.querySelector(".task-step-list");
    const add = (v = {}) => {
      const row = document.createElement("div");
      row.className = "task-step";
      const done = document.createElement("input");
      done.type = "checkbox";
      done.checked = !!v.done;
      done.ariaLabel = I18n.translate("Unterpunkt erledigt");
      const text = document.createElement("input");
      text.type = "text";
      text.maxLength = 1000;
      text.value = v.text || "";
      text.ariaLabel = I18n.translate("Unterpunkt");
      row.append(
        done,
        text,
        ib(I18n.translate("Unterpunkt entfernen"), "close", () => row.remove()),
      );
      list.append(row);
    };
    for (const v of x.steps || []) add(v);
    list.after(
      button(I18n.translate("Unterpunkt hinzufügen"), "plus", () => {
        if (list.children.length >= 100)
          throw Error(I18n.translate("Bis zu 100 Unterpunkte sind möglich."));
        add();
        list.lastElementChild.querySelector('input[type="text"]').focus();
      }),
    );
    if (x.source_message)
      body.append(
        button(I18n.translate("Ursprüngliche E-Mail öffnen"), "mail", () =>
          call("window", { mode: "reader", seed: { id: x.source_message } }),
        ),
      );
    if (x.next_created) {
      const info = document.createElement("p");
      info.className = "dialog-detail";
      info.textContent = I18n.translate("Die nächste Wiederholung wurde bereits angelegt.");
      body.append(info);
      if (x.next_task)
        body.append(
          button(I18n.translate("Nächste Wiederholung öffnen"), "calendar", () =>
            Forms.item("tasks", x.next_task),
          ),
        );
    }
  }
  function taskData(body, data) {
    TaskBlocks.taskData(body,data);
    if(data.repeat==="custom27")data.repeat=body.querySelector("[data-interval27]").value27();
    const time = body.querySelector("#i-remind").value;
    data.remind_at = time ? Math.floor(new Date(time).getTime() / 1000) : 0;
    delete data.remind;
    if (!Number.isFinite(data.remind_at))
      throw Error(I18n.translate("Bitte eine gültige Erinnerungszeit wählen."));
    data.steps = [...body.querySelectorAll(".task-step")]
      .map((row) => ({
        text: row.querySelector('input[type="text"]').value.trim(),
        done: row.querySelector('input[type="checkbox"]').checked,
      }))
      .filter((p) => p.text);
  }
  function fromMessage(m) {
    Forms.item("tasks", 0, {
      title: m.subject || I18n.translate("Aufgabe zur E-Mail"),
      source_message: m.id,
      notes: m.sender ? I18n.translate("E-Mail von ") + m.sender : "",
    });
  }
  async function render(view) {
    const viewAdd=view.querySelector(".section-header .primary");
    const entries = await call("organizer", { table: "tasks" });
    const meta=state.prefs.options134||{},names=meta.taskLists||[],mapping=meta.taskMap||{};
    const custom=names.map((name,i)=>["group-"+i,name]);
    async function changeList(task,group){
      if(!entries.some(t=>t.id===task&&!t.dav_source&&!t.task_readonly))return;
      const value={...state.prefs.options134,taskMap:{...mapping,[task]:group}};
      await call("setting",{key:"options134",value});state.prefs.options134=value;
      await Forms.section("tasks");
    }
    const sources=(state.davSources||[]).filter(c=>c.kind==="tasks");
    if(collection!=="all"&&collection!=="local"&&!custom.some(([key])=>key===collection)&&!sources.some(c=>String(c.id)===collection))collection="all";
    const all=entries.filter(t=>collection==="all"||!t.dav_source&&(mapping[t.id]||"local")===collection||String(t.dav_source)===collection);
    if (!view.isConnected) return;
    const tabs = document.createElement("div");
    tabs.className = "pagetabs task-filters";
    const find = document.createElement("input");
    find.type = "search";
    find.placeholder = I18n.translate("Aufgaben durchsuchen …");
    find.ariaLabel = I18n.translate("Aufgaben durchsuchen");
    find.value = query;
    const box = document.createElement("div");
    box.className = "task-list";
    const today = Planner.selectedToday();
    const now=new Date(today+"T12:00:00");now.setDate(now.getDate()+1);
    const tomorrow=[now.getFullYear(),String(now.getMonth()+1).padStart(2,"0"),String(now.getDate()).padStart(2,"0")].join("-");
    const key26="plan26-"+today, manual=new Set(JSON.parse(localStorage.getItem("plan26")||"{}")[key26]||[]);
    const matches = (t, f) =>
      f==="important" ? !t.done && t.priority===2 :
      f==="planned" ? !t.done && !!t.due :
      f==="day" ? !t.done && (manual.has(t.id)||!!t.due && t.due<=tomorrow) :
      f === "all" || f === "done"
        ? f === "all" || !!t.done
        : !t.done &&
          (f === "open" ||
            (f === "today" && t.due === today) ||
            (f === "overdue" && t.due && t.due < today));
    if(first15){first15=false;if(all.some(t=>matches(t,"day")))filter="day"}
    for (const [id, label] of [
      ["day",tr("Mein Tag")],["important",tr("Wichtig")],["planned",tr("Geplant")],
      ["open", I18n.translate("Offen")],
      ["today", I18n.translate("Heute")],
      ["overdue", I18n.translate("Überfällig")],
      ["done", I18n.translate("Erledigt")],
      ["all", I18n.translate("Alle Aufgaben")],
    ]) {
      const b = button(
        label,
        ({day:"calendar",important:"star",planned:"calendar",done:"check",overdue:"clock"})[id]||"tasks",
        () => {
          filter = id;
          Forms.section("tasks");
        },
      );
      b.classList.add("dlink");b.append(Desk15.el("small","",all.filter(t=>matches(t,id)).length));
      b.dataset.taskFilter = id;
      b.setAttribute("aria-pressed", String(filter === id));
      if (filter === id) b.classList.add("sel");
      if(["today","done","open"].includes(id)){
        b.ondragover=e=>{if(e.dataTransfer.types.includes("application/x-local-task134"))e.preventDefault()};
        b.ondrop=wrap(async e=>{
          e.preventDefault();const task=+e.dataTransfer.getData("application/x-local-task134");
          if(!entries.some(t=>t.id===task&&!t.task_readonly&&!t.dav_source))return;
          await call("saveItem",{table:"tasks",data:{id:task,...(id==="today"?{due:today}:{done:id==="done"})}});
          await snap();await Forms.section("tasks");
        });
      }
      tabs.append(b);
    }
    const controls=document.createElement("div");controls.className="task-collections";
    const selector=document.createElement("select");selector.ariaLabel=I18n.translate("Aufgabenliste");
    for(const [id,name] of [["all",I18n.translate("Alle Aufgabenlisten")],["local",I18n.translate("Auf diesem Gerät")],...custom,...sources.map(c=>[String(c.id),c.name])]){const option=document.createElement("option");option.value=id;option.textContent=name;option.selected=id===collection;selector.append(option);}
    selector.onchange=wrap(async()=>{collection=selector.value;await Forms.section("tasks");});
    const newList=ib(tr("Lokale Aufgabenliste erstellen"),"plus",()=>{
      const name=document.createElement("input");name.required=true;name.maxLength=80;
      modal(tr("Lokale Aufgabenliste erstellen"),name,async()=>{
        const x=name.value.trim();if(!x||names.includes(x))throw Error(tr("Einen eindeutigen Namen angeben."));
        const value={...state.prefs.options134,taskLists:[...names,x]};
        await call("setting",{key:"options134",value});state.prefs.options134=value;await Forms.section("tasks");
      });
    });
    controls.append(newList);
    const targets=document.createElement("div");targets.className="toolrow";targets.hidden=true;
    for(const [key,name] of [["local",tr("Auf diesem Gerät")],...custom]){
      const target=button(name,"folder",()=>{collection=key;Forms.section("tasks")});
      target.ondragover=e=>{if(e.dataTransfer.types.includes("application/x-local-task134"))e.preventDefault()};
      target.ondrop=wrap(async e=>{e.preventDefault();await changeList(+e.dataTransfer.getData("application/x-local-task134"),key)});
      targets.append(target);
    }
    if(WorkGraph.hasAccounts())controls.append(button("Microsoft To Do","tasks",()=>Todo134.open()));
    controls.append(selector,button(I18n.translate("Liste verbinden"),"plus",()=>Forms.editCollection({kind:"tasks"})));
    if(sources.length)controls.append(button(I18n.translate("Abgleichen"),"refresh",async()=>{
      for(const c of sources.filter(c=>collection==="all"||String(c.id)===collection))await Forms.syncCollections(c.id);
      await Forms.section("tasks");
    }));
    controls.append(button("Aufgabenboard","tasks",Comfort28.board),button("Feiertagskalender","calendar",Comfort28.holidays),button(I18n.translate("ICS importieren"),"folder",async()=>{const path=await pick("open",I18n.translate("Aufgaben importieren"),["ics"]);if(path){await Forms.importPath(path);await Forms.section("tasks");}}),
      button(I18n.translate("Liste exportieren"),"save",async()=>{
        if(!all.length)throw Error(I18n.translate("Diese Aufgabenliste ist leer."));
        const path=await pick("save",I18n.translate("Aufgabenliste speichern"),["ics"],"Aufgaben.ics");
        if(path){await job("export",{format:"tasks-ics",ids:all.map(t=>t.id),path},I18n.translate("Aufgaben exportieren"));notify(I18n.translate("Aufgabenliste gespeichert."));}
      }));
    const {el,choice,link,colors}=Desk15,{side,mid,right,reveal,back}=Desk15.frame(view,"todo15");
    const add=viewAdd,lists=el("div","lists15");
    const taskKey=t=>t.dav_source?String(t.dav_source):mapping[t.id]||"local";
    const listName=t=>[...selector.options].find(o=>o.value===taskKey(t))?.text||tr("Auf diesem Gerät");
    for(const [index,opt] of [...selector.options].entries()){
      const b=link(opt.text,"",entries.filter(t=>!t.done&&(opt.value==="all"||taskKey(t)===opt.value)).length,collection===opt.value,()=>{selector.value=opt.value;selector.onchange()},index);
      const old=[...targets.children].find(x=>x.title===opt.text);if(old){b.ondragover=old.ondragover;b.ondrop=old.ondrop}lists.append(b);
    }
    const label=el("div","head15");label.append(el("h3","",tr("Meine Listen")),newList);
    side.append(add,tabs,label,lists,controls,targets);
    const head=el("div","head15"),active=tabs.querySelector(".sel");
    const heading=el("div","taskHeading15");heading.append(el("h2","",active?.title||tr("Aufgaben")));
    if(filter==="day")heading.append(el("small","",new Date(today+"T12:00:00").toLocaleDateString(I18n.locale,{weekday:"long",day:"numeric",month:"long"})));
    head.append(heading,choice("Sortieren",[["due","Fälligkeit"],["priority","Priorität"],["title","Titel"]],sort15,x=>{sort15=x;show()}),choice("Ansicht",[["groups","Gruppiert"],["list","Liste"]],mode15,x=>{mode15=x;show()}));
    mid.append(head,Desk15.search(find),box,button(tr("Aufgabe hinzufügen"),"plus",()=>add.click(),"more15"));
    async function change(t,patch){
      await call("saveItem",{table:"tasks",data:{id:t.id,dav_etag:t.dav_etag,...patch}});
      await snap();if(view.isConnected)await Forms.section("tasks");
    }
    function detail(t,row){
      right.replaceChildren(back());if(!t)return;
      selected15=t.id;box.querySelector(".picked15")?.classList.remove("picked15");row.classList.add("picked15");
      const title=el("div","head15");title.append(el("h2","",t.title),ib(tr("Bearbeiten"),"edit",()=>Forms.item("tasks",t.id)));
      right.append(title,el("p","listName15",listName(t)));
      const info=el("dl","info15");
      for(const [key,val] of [["Fällig",t.due?new Date(t.due+"T12:00:00").toLocaleDateString(I18n.locale):"–"],["Erinnerung",t.remind_at?dateTime(new Date(t.remind_at*1000).toISOString()):"–"],["Priorität",tr(["Niedrig","Normal","Hoch"][t.priority]||"Normal")]]){
        info.append(el("dt","",tr(key)),el("dd","",val));
      }
      if(!t.done)right.append(button(manual.has(t.id)?"Aus Tagesplan nehmen":"Heute einplanen","calendar",()=>{
        if(manual.has(t.id))manual.delete(t.id);else manual.add(t.id);
        localStorage.setItem("plan26",JSON.stringify({[key26]:[...manual]}));return render(view)
      }));
      right.append(info);Studio16.task(t,right);
      if(t.steps?.length){
        const completed=t.steps.filter(x=>x.done).length,progress=el("progress");progress.max=t.steps.length;progress.value=completed;
        right.append(el("h3","",tr("Teilaufgaben")+"   "+completed+"/"+t.steps.length),progress);
        t.steps.forEach((v,i)=>{
          const label=el("label","sub15"),ck=el("input");ck.type="checkbox";ck.checked=!!v.done;ck.disabled=!!t.task_readonly;
          ck.onchange=wrap(async()=>{ck.disabled=true;try{await change(t,{steps:t.steps.map((x,j)=>i===j?{...x,done:ck.checked}:x)})}catch(e){ck.checked=!!v.done;ck.disabled=false;throw e}});
          label.append(ck,el("span","",v.text));right.append(label);
        });
      }
      if(t.repeat&&!t.dav_source&&!t.done)right.append(button("Arbeitstage und Folgetermine …","calendar",()=>Comfort28.future(t)));
      if(t.source_message)right.append(el("h3","",tr("Verknüpfte E-Mail")),button(t.title,"mail",()=>call("window",{mode:"reader",seed:{id:t.source_message}}),"source15"));
      if(t.notes)right.append(el("h3","",tr("Notizen")),el("p","body15",t.notes));
    }
    const bucket=t=>filter==="day"&&manual.has(t.id)?6:t.done?5:!t.due?4:t.due<today?0:t.due===today?1:t.due===tomorrow?2:3;
    const groups=["Überfällig","Heute","Morgen","Später","Ohne Fälligkeit","Erledigt","Selbst eingeplant"];
    function show() {
      box.replaceChildren();
      const term = query.toLocaleLowerCase(I18n.locale);
      const selected = all.filter(
        (t) =>
          matches(t, filter) &&
          [t.title, t.notes, ...(t.steps || []).map((p) => p.text)].some((v) =>
            (v || "").toLocaleLowerCase(I18n.locale).includes(term),
          ),
      );
      const counts=groups.map((_,i)=>selected.filter(t=>bucket(t)===i).length);
      selected.sort((a,b)=>(mode15==="groups"?bucket(a)-bucket(b):0)||(sort15==="title"?a.title.localeCompare(b.title):sort15==="priority"?b.priority-a.priority:0)||(a.due||"9999").localeCompare(b.due||"9999"));
      let last=-1;const first=selected.find(t=>t.id===selected15)||selected[0];
      if(!first)detail(null);
      for (const t of selected) {
        const g=bucket(t);
        if(mode15==="groups"&&last!==g){last=g;box.append(el("h3","day15",tr(groups[g])+" ("+counts[g]+")"))}
        const row = document.createElement("div");
        row.className = "entry task-entry";
        row.dataset.taskId = t.id;
        row.oncontextmenu=e=>{e.preventDefault();menu(t.title,[
          [tr("Aufgabe per E-Mail übergeben"),"send",()=>Todo134.delegate(t)],
          [tr("Übergabestatus"),"tasks",()=>Todo134.track(t)],
          ...(!t.dav_source&&!t.task_readonly&&custom.length?[["→ "+tr("Auf diesem Gerät"),"folder",()=>changeList(t.id,"local")],...custom.map(([k,name])=>["→ "+name,"folder",()=>changeList(t.id,k)])]:[]),
          ...(WorkGraph.hasAccounts()?[[tr("Nach Microsoft To Do kopieren"),"tasks",()=>Todo134.open(t)]]:[]),
          [tr("Wiedervorlage"),"calendar",()=>Forms.item("tasks",t.id)]
        ])};
        if(!t.task_readonly&&!t.dav_source){
          row.draggable=true;row.ondragend=()=>targets.hidden=true;row.ondragstart=e=>{targets.hidden=false;e.dataTransfer.setData("application/x-local-task134",String(t.id));e.dataTransfer.effectAllowed="move"};
        }
        const done = document.createElement("input");
        done.type = "checkbox";
        done.checked = !!t.done;
        done.disabled=!!t.task_readonly;
        if(t.task_readonly)done.title=t.task_readonly;
        done.ariaLabel = I18n.translate("Erledigt");
        done.onchange = wrap(async () => {
          done.disabled = true;
          try {
            await call("saveItem", {
              table: "tasks",
              data: { id: t.id, done: done.checked, dav_etag:t.dav_etag },
            });
            await snap();
            await Forms.section("tasks");
          } catch (e) {
            done.checked = !!t.done;
            throw e;
          } finally {
            done.disabled = false;
          }
        });
        const text = document.createElement("button");
        text.type = "button";
        text.className = "task-title";
        const title = document.createElement("strong");
        title.textContent = t.title;
        const info = document.createElement("small");
        info.textContent = [
          t.due
            ? new Date(t.due + "T12:00:00").toLocaleDateString(I18n.locale)
            : I18n.translate("Ohne Fälligkeit"),
          t.priority === 2 ? I18n.translate("Hohe Priorität") : "",
          t.dav_name||"",
          t.estimate ? EventEditor.spanText(t.estimate) : "",
          t.task_readonly?I18n.translate("Schreibgeschützt"):"",
          t.repeat ? repeats[t.repeat]||("Alle "+t.repeat.split(":")[1]+(t.repeat.startsWith("weeks")?" Wochen":" Monate")+(t.repeat.endsWith("done")?" ab Erledigung":" ab Fälligkeit")) : "",
          t.steps?.length
            ? t.steps.filter((p) => p.done).length +
              " / " +
              t.steps.length +
              I18n.translate(" Unterpunkte")
            : "",
          t.remind_at
            ? I18n.translate("Erinnerung ") +
              dateTime(new Date(t.remind_at * 1000).toISOString())
            : "",
        ]
          .filter(Boolean)
          .join(" · ");
        text.append(title, info);
        text.onclick=()=>{detail(t,row);reveal()};
        text.ondblclick=wrap(()=>Forms.item("tasks",t.id));
        row.append(done, text);
        if (t.source_message)
          row.append(
            ib(I18n.translate("Ursprüngliche E-Mail öffnen"), "mail", () =>
              call("window", {
                mode: "reader",
                seed: { id: t.source_message },
              }),
            ),
          );
        if(!t.done) {
          const plan=ib(tr("Zeit einplanen"),"clock",()=>TaskBlocks.plan(t.id));
          plan.classList.add("task-plan");row.append(plan);
        }
        row.append(
          ib(t.task_readonly?I18n.translate("Öffnen"):I18n.translate("Bearbeiten"), "edit", () => Forms.item("tasks", t.id)),
          ib(I18n.translate("Löschen"), "trash", () =>
            confirmBox(
              I18n.translate("Aufgabe löschen"),
              t.dav_name ? tr("„{title}“ auch aus „{collection}“ auf dem Server löschen?", {title:t.title, collection:t.dav_name}) : tr("„{title}“ löschen?", {title:t.title}),
              async () => {
                await call("deleteItem", { table: "tasks", id: t.id, dav_etag:t.dav_etag });
                await snap();
                await Forms.section("tasks");
              },
              I18n.translate("Löschen"),
            ),
          ),
        );
        if (!t.done && t.due && t.due < today)
          row.classList.add("task-overdue");
        const mark=ib(tr("Wichtig"),"star",()=>change(t,{priority:t.priority===2?1:2}));
        mark.disabled=!!t.task_readonly;mark.setAttribute("aria-pressed",String(t.priority===2));
        const badge=el("span","taskGroup15",taskKey(t)==="local"?"":listName(t));badge.style.setProperty("--tint",colors[Math.max(0,custom.findIndex(x=>x[0]===taskKey(t))+1)%colors.length]);
        row.insertBefore(badge,text.nextSibling);
        if(t.priority===2){const flag=el("span","flag15");flag.innerHTML=icon("flag");row.insertBefore(flag,badge)}
        row.append(mark);box.append(row);
        if(first===t)detail(t,row);
      }
      if (!selected.length)
        box.append(emptyState("tasks", I18n.translate("Keine passenden Aufgaben.")));
    }
    find.oninput = () => {
      query = find.value;
      show();
    };
    show();
  }
  function eventField(x) {
    const value = x.reminder_minutes ?? (x.id ? "original" : 15);
    const choices = [
      ["original", I18n.translate("Aus dem Kalender übernehmen")],
      [-1, I18n.translate("Keine Erinnerung")],
      [0, I18n.translate("Zum Beginn")],
      [5, I18n.translate("5 Minuten vorher")],
      [15, I18n.translate("15 Minuten vorher")],
      [30, I18n.translate("30 Minuten vorher")],
      [60, I18n.translate("1 Stunde vorher")],
      [1440, I18n.translate("1 Tag vorher")],
      [10080, I18n.translate("1 Woche vorher")],
    ];
    if (typeof value === "number" && !choices.some(([v]) => v === value))
      choices.push([value, value + I18n.translate(" Minuten vorher")]);
    const options = (items, selected) => items
        .map(
          ([v, label]) =>
            '<option value="' +
            v +
            '"' +
            (String(v) === String(selected) ? " selected" : "") +
            ">" +
            label +
            "</option>",
        )
        .join("");
    const second = x.second_minutes ?? -1;
    const extra = choices.filter(([v]) => v !== "original");
    if (!extra.some(([v]) => v === second)) extra.push([second, second + tr(" Minuten vorher")]);
    return '<div class="fields2"><label class="field">' + esc(tr("Erinnerung")) + '<select id="i-reminder_minutes">' + options(choices,value) +
      '</select></label><label class="field">' + esc(tr("Zweite Erinnerung")) + '<select id="i-second_minutes">' + options(extra,second) + '</select></label></div>';
  }
  function settings(view, group) {
    const box = group(
      view,
      I18n.translate("Erinnerungen und Teilnahmeantworten"),
      tr("Bei laufender, entsperrter App öffnen sich fällige Terminerinnerungen in einem eigenen Fenster. Über die Glocke findest du alle offenen Erinnerungen."),
    );
    for (const [key, label, fallback] of [
      ["reminders_enabled", I18n.translate("Auf neue Erinnerungen hinweisen"), true],
      ["birthday_reminders", I18n.translate("Am Geburtstag meiner Kontakte erinnern"), true],
      [
        "reminder_sound",
        I18n.translate("Bei neuen Erinnerungen einen Hinweiston abspielen"),
        false,
      ],
      [
        "auto_meeting_replies",
        I18n.translate("Teilnahmeantworten automatisch übernehmen"),
        false,
      ],
      ["keep_declined_meetings", tr("Abgelehnte Besprechungen als frei im Kalender behalten"), false],
      ["archive_answered_invites", tr("Einladungsmail nach erfolgreicher Antwort archivieren"), false],
      ["auto_decline_invites", tr("Neue Einladungen bei eindeutiger Überschneidung automatisch ablehnen"), false],
    ]) {
      const line = document.createElement("label");
      line.className = "checkline";
      const check = document.createElement("input");
      check.type = "checkbox";
      check.dataset.preference = key;
      check.checked = state.prefs[key] ?? fallback;
      check.onchange = wrap(async () => {
        const value = check.checked;
        check.disabled = true;
        try {
          await call("setting", { key, value });
          state.prefs[key] = value;
          if(key==="birthday_reminders" || key==="reminders_enabled") await Reminders.tick();
        } catch (err) {
          check.checked = !value;
          throw err;
        } finally {
          check.disabled = false;
        }
      });
      line.append(check, document.createTextNode(label));
      box.append(line);
    }
    const info = document.createElement("small");
    info.textContent =
      I18n.translate("Die automatische Übernahme verarbeitet lokal geladene Antworten auf eigene Einladungen im jeweiligen Postfach.");
    box.append(info);
    const consent = document.createElement("small");
    consent.textContent = tr("Sioni sendet Absagen ohne Rückfrage nur bei neuen Einzeleinladungen sicherer Absender mit bestätigter Domain. Vor dem Versand prüft Sioni lokale Termine, Serien mit Ausnahmen und ausdrücklich belegte ganze Tage erneut. Über eingehende Serieneinladungen, Änderungen und unklare Fälle entscheidest du selbst.");
    box.append(consent);
    const reason=document.createElement("small");
    reason.textContent=tr("Den Grund für eine automatische oder ausgebliebene Absage findest du in der Einladung. Bei unklarer Zeitzone antwortest du selbst.");
    box.append(reason);
    MailPolls.ruleSettings(box);
  }
  return {
    newSource:()=>Number(collection)||0,
    taskFields,
    taskEditor,
    taskData,
    fromMessage,
    render,
    eventField,
    settings,
  };
})();

const Reminders = (() => {
  let busy = false,
    current = [],
    problem = "",
    planProblem = "",
    badge,
    live = null,
    nextRefresh = 0;
  function control() {
    const b = ib(I18n.translate("Erinnerungen"), "bell", open);
    b.classList.add("reminder-control");
    badge = document.createElement("span");
    badge.className = "reminder-count";
    badge.hidden = true;
    b.append(badge);
    return b;
  }
  async function change(item, op, minutes = 0, popup = false, wake_at = null) {
    await call("changeReminder", {
      kind: item.kind,
      item: item.item,
      slot: item.slot,
      ...(popup ? {shownDue:item.due,shownWake:item.wake} : {}),
      op,
      minutes, wake_at,
    });
    await tick();
  }
  function draw(body) {
    body.replaceChildren();
    setTimeout(()=>MailPolls.notices26(body).catch(showError),0);
    if (problem) {
      const info = document.createElement("p");
      info.textContent = problem;
      body.append(info);
    }
    if (!current.length) {
      body.append(emptyState("bell", I18n.translate("Keine offenen Erinnerungen.")));
      return;
    }
    const bar = document.createElement("div");
    bar.className = "toolrow";
    bar.append(
      button(I18n.translate("Alle schließen"), "check", async () => {
        for (const item of [...current])
          await call("changeReminder", { ...item, op: "dismiss" });
        await tick();
      }),
    );
    body.append(bar);
    for (const item of current) body.append(makeRow(item,false));
  }
  function updateRow(row,item,title=row.querySelector("h3"),info=row.querySelector("p")) {
    title.textContent=item.title;
    if(item.kind==="reply"){info.textContent=tr("Antwort ausstehend")+" · "+new Date(item.due*1000).toLocaleDateString(I18n.locale);return;}
    if(item.kind==="contacts") {
      info.textContent=new Intl.DateTimeFormat(I18n.locale,{dateStyle:"long"}).format(new Date(item.date+"T12:00:00"));
      return;
    }
    const start=item.kind==="events" && item.occurrence ? new Date(item.occurrence*1000) : item.date;
    const when=item.all_day ? new Intl.DateTimeFormat(I18n.locale,{dateStyle:"medium"}).format(new Date(start))+" · "+tr("Ganztägig") : dateTime(start);
    info.textContent=(item.kind==="tasks"?tr("Aufgabe"):tr("Termin"))+" · "+when+(item.location ? " · "+item.location : "");
  }
  function makeRow(item,popup) {
    const row = document.createElement("section");
    row.className = "reminder-row";
    const title = document.createElement("h3");
    const info = document.createElement("p");
    updateRow(row,item,title,info);
    const actions = document.createElement("div");
    actions.className = "toolrow";
    const duration = document.createElement("select");
    duration.ariaLabel = I18n.translate("Erneut erinnern in");
    for (const [v, label] of [
      [5, I18n.translate("5 Minuten")],
      [15, I18n.translate("15 Minuten")],
      [30, I18n.translate("30 Minuten")],
      [60, I18n.translate("1 Stunde")],
      [1440, I18n.translate("1 Tag")],
    ]) {
      const option = new Option(label, String(v));
      duration.append(option);
    }
    duration.add(new Option(tr("Datum und Uhrzeit …"),"at"));
    const at=document.createElement("input");
    at.type="datetime-local";at.className="reminder-at";at.hidden=true;
    at.setAttribute("aria-label",tr("Erneut erinnern am"));
    const localInput=d=>new Date(d.getTime()-d.getTimezoneOffset()*60000).toISOString().slice(0,16);
    duration.onchange=()=>{
      at.hidden=duration.value!=="at";
      if(!at.hidden){
        at.min=localInput(new Date(Date.now()+60000));
        if(!at.value)at.value=localInput(new Date(Date.now()+900000));
        at.focus();
      }
    };
    duration.value = "15";
    if (!popup) actions.append(button(tr("Öffnen"), item.kind==="reply"?"mail":item.kind==="contacts" ? "contacts" : item.kind==="tasks" ? "tasks" : "calendar",
      () => item.kind==="reply"?call("window",{mode:"reader",seed:{id:item.item}}):Forms.item(item.kind,item.item)));
    async function apply(op) {
      let when=null;
      if(op==="snooze" && duration.value==="at"){
        const d=new Date(at.value);
        if(!Number.isFinite(+d)||+d<=Date.now()||localInput(d)!==at.value){
          at.focus();throw Error(tr("Bitte einen zukünftigen Zeitpunkt wählen."));
        }
        op="snooze_at";when=Math.floor(+d/1000);
      }
      for (const child of actions.children) child.disabled=true;
      try {
        await change(item,op,Number(duration.value)||0,popup,when);
        if (popup) await refreshPopup();
      } finally {
        for (const child of actions.children) child.disabled=false;
      }
    }
    actions.append(
      duration, at,
      button(I18n.translate("Erneut erinnern"), "clock", () => apply("snooze"), popup ? "primary" : ""),
      button(I18n.translate("Schließen"), "check", () => apply("dismiss")),
    );
    row.append(title, info, actions);
    return row;
  }
  async function open() {
    await tick();
    live = document.createElement("div");
    const body = modal(I18n.translate("Erinnerungen"), live);
    draw(live);
    DesktopOptions.pauseControls(body);
  }
  async function tick() {
    if (AppLock.locked) return;
    if (mode !== "main" || busy) return;
    busy = true;
    problem = "";
    try {
      await call("processMeetingReplies");
      let stateOf = await call("reminderStatus");
      if (
        stateOf.scheduled.version !== stateOf.revision ||
        Date.now() >= nextRefresh
      ) {
        state.calendarRevision = stateOf.revision;
        const from = new Date();
        from.setDate(from.getDate() - 7);
        const to = new Date();
        to.setDate(to.getDate() + 8);
        const result = await Planner.occurrences(
          Planner.iso(from),
          Planner.iso(to),
        );
        planProblem = result.issues.join(" ");
        {
          const entries = result.items.flatMap((i) =>
            (i.reminders || []).map((a) => ({
              id: i.id,
              slot: a.slot,
              due: Math.floor(a.due / 1000),
              occurrence: Math.floor((a.begin ?? i.begin) / 1000),
            })),
          );
          await call("syncReminders", {
            revision: stateOf.revision,
            items: entries,
          });
          nextRefresh = Date.now() + 3600000;
        }
      }
      problem = planProblem;
      stateOf = await call("reminderStatus", { claim: true });
      current = stateOf.items;
      if (badge) {
        badge.hidden = !current.length;
        badge.textContent =
          current.length > 99 ? "99+" : String(current.length);
      }
      if (stateOf.fresh) {
        notify(
          stateOf.fresh === 1
            ? (stateOf.birthdayNotice || I18n.translate("Eine Erinnerung ist fällig."))
            : stateOf.fresh + I18n.translate(" Erinnerungen sind fällig."),
        );
        await call("reminderNotify", { sound: !!state.prefs.reminder_sound,birthday:stateOf.birthdayNotice || "" });
      }
      if (live?.isConnected && $("#dialog")?.open) draw(live);
    } catch (e) {
      problem = e.message;
      if (badge) {
        badge.title = problem;
      }
    } finally {
      busy = false;
    }
  }
  let popupList, popupRunning=false, popupAgain=false, popupClosing=false;
  const visibleRows=new Map();
  function popupKey(item) {return JSON.stringify([item.item,item.slot,item.due,item.wake]);}
  function mountPopup() {
    const panel=document.createElement("main");
    panel.className="calendar-reminder-window";
    const heading=document.createElement("header");
    heading.innerHTML=icon("calendar")+"<h1></h1>";
    heading.querySelector("h1").textContent=tr("Terminerinnerungen");
    popupList=document.createElement("div");
    popupList.className="calendar-reminder-list";
    popupList.setAttribute("role","region");popupList.setAttribute("aria-label",tr("Terminerinnerungen"));
    panel.append(heading,popupList);
    $("#app").replaceChildren(panel);
    return refreshPopup();
  }
  async function refreshPopup() {
    if (!popupList || popupClosing || AppLock.locked) return;
    if (popupRunning) {popupAgain=true;return;}
    popupRunning=true;
    try {
      do {
        popupAgain=false;
        const due=await call("calendarPopupItems");
        if (due===null || AppLock.locked || popupClosing) return;
        const active=new Set(), fresh=[];
        for (const item of due) {
          const key=popupKey(item);
          let row=visibleRows.get(key);
          if (item.popup_shown && !row) continue;
          active.add(key);
          if (!row) {
            row=makeRow(item,true);
            visibleRows.set(key,row);
            popupList.append(row);
          } else updateRow(row,item);
          if (!item.popup_shown) fresh.push({item:item.item,slot:item.slot,due:item.due,wake:item.wake});
        }
        for (const [key,row] of visibleRows) {
          if (!active.has(key)) {row.remove();visibleRows.delete(key);}
        }
        if (!active.size) {
          popupClosing=true;
          call("close").catch(e=>{popupClosing=false;showError(e);});
          return;
        }
        await call("presentCalendarReminders",{items:fresh});
      } while (popupAgain && !AppLock.locked && !popupClosing);
    } finally {popupRunning=false;}
  }
  function start() {
    tick();
    window.sioniReminderTick = () => tick();
    setInterval(tick, 30000);
  }
  return { control, start, tick, open, mountPopup, refreshPopup };
})();

const Todo134=(()=>{
 const api=(auth,op,data={})=>call("planning133",{...auth,op,...data});
 function el(tag,text){const e=document.createElement(tag);e.textContent=text||"";return e}
 function field(box,name,input){const label=el("label",tr(name));label.className="field";label.append(input);box.append(label);return input}
 async function record(t,email,status,ref){
   const p=state.prefs.options134||{};
   const value={...p,assignments:{...p.assignments,[t.id]:{...(p.assignments?.[t.id]?.email===email?p.assignments[t.id]:{}),email,status,...(ref?{ref,seen:[],last:0}:{})}}};
   await call("setting",{key:"options134",value});state.prefs.options134=value;
 }
 function track(t){
   const a=state.prefs.options134?.assignments?.[t.id]||{},box=el("div");
   const to=field(box,"E-Mail-Adresse",el("input"));to.type="email";to.value=a.email||"";
   const status=field(box,"Übergabestatus",el("select"));
   for(const name of ["Entwurf","Angefragt","Übernommen","Abgelehnt","Erledigt"])status.add(new Option(tr(name),name,false,a.status===name));
   box.append(el("small",tr("Lokal nach Rückmeldung pflegen. Es wird keine Nachricht versendet.")));
   modal(t.title,box,()=>record(t,to.value,status.value));
 }
 async function delegate(t){
   const box=el("div"),to=field(box,"E-Mail-Adresse",el("input"));
   to.type="email";to.required=true;
   const note=field(box,"Nachricht",el("textarea"));note.value=t.title+"\n"+(t.due||"")+"\n"+tr("Bitte bestätige die Übernahme und melde die Erledigung per Antwort.");
   modal(tr("Aufgabe per E-Mail übergeben"),box,async()=>{
     const ref=crypto.randomUUID();
     await call("window",{mode:"compose",seed:{type:"new",to:to.value,subject:"[Sioni Task "+t.id+" "+ref+"] "+tr("Aufgabe")+" #"+t.id+" · "+t.title,text:note.value}});
     await record(t,to.value,"Entwurf",ref);
   },tr("Entwurf öffnen"));
 }
 async function open(local=null){
   const auth=await WorkGraph.args("todo134");if(!auth)return;
   async function pages(op,params={},valid=()=>true){
     const result=[],keys=new Set(),visited=new Set();let next="";
     do{
       if(visited.has(next))throw Error("Microsoft wiederholt dieselbe Seite.");
       visited.add(next);
       const page=await api(auth,op,{...params,next});
       if(!valid())return {value:[]};
       for(const entry of page.value)if(!keys.has(entry.id)){result.push(entry);keys.add(entry.id)}
       next=page["@odata.nextLink"];
     }while(next);
     return {value:result}
   }
   const lists=await pages("todoLists");
   const box=el("div"),select=field(box,"Liste",el("select")),rows=el("div");
   for(const l of lists.value)select.add(new Option(l.displayName,l.id));
   const search=field(box,"Aufgaben suchen",el("input")),counter=el("small");
   search.type="search";box.append(counter);
   const links=()=>state.prefs.options134?.links17||{};
   const linked=local&&links()[local.id];
   if(linked?.account===auth.account&&lists.value.some(x=>x.id===linked.list))select.value=linked.list;
   const localState=t=>({title:t.title,due:(t.due||"").slice(0,10),done:!!t.done,priority:t.priority??1,remind_at:t.remind_at||0});
   async function onlineState(t){
     let remind_at=0;
     if(t.isReminderOn){
       const zone=t.reminderDateTime?.timeZone,time=t.reminderDateTime?.dateTime?.slice(0,19);
       if(!zone||!time)throw Error("Erinnerung prüfen.");
       remind_at=zone==="UTC"?Date.parse(time+"Z")/1000:await call("studio16",{op:"reminder21",zone,time});
       if(!Number.isFinite(remind_at)||remind_at<=0)throw Error("Ungültige Erinnerungszeit.");
     }
     return {title:t.title,due:(t.dueDateTime?.dateTime||"").slice(0,10),done:t.status==="completed",priority:({high:2,normal:1,low:0})[t.importance]??1,remind_at}
   }
   const format22=(k,v)=>k==="priority"?["Niedrig","Normal","Hoch"][v]:k==="remind_at"?v?new Date(v*1000).toLocaleString()+" · "+new Date(v*1000).toISOString():"Aus":v;
   const describe=t=>format22("priority",t.priority)+" · Erinnerung "+format22("remind_at",t.remind_at)+" · "+t.title+" · "+(t.due||"ohne Datum")+" · "+(t.done?"erledigt":"offen");
   const storeLink=async value=>{
     const items={...links()};if(value)items[local.id]=value;else delete items[local.id];
     const prefs={...state.prefs.options134,links17:items};await call("setting",{key:"options134",value:prefs});state.prefs.options134=prefs;
   };
   async function compare(t,list){
     const read=async()=>{const v=(await call("organizer",{table:"tasks"})).find(v=>v.id===local.id);if(!v||v.task_readonly)throw Error("Lokale Aufgabe nicht verfügbar.");return v};
     const here=await read(),left=localState(here),right=await onlineState(t),old=links()[local.id],p=el("div");
     if(old&&(old.account!==auth.account||old.list!==list||old.remote!==t.id))throw Error("Zuerst bestehende Verknüpfung lösen.");
     if(old&&old.version!==t.lastModifiedDateTime&&JSON.stringify(left)!==JSON.stringify(old.local))p.append(el("strong","Konflikt · beide Seiten geändert"));
     p.append(el("p","Lokal · "+describe(left)),el("p","Microsoft · "+describe(right)));
     async function sync(push){
       if(!await Planning133.confirmText("Aufgaben abgleichen",push?"Titel, Datum, Status, Priorität und Erinnerung bei Microsoft ersetzen?":"Titel, Datum, Status, Priorität und Erinnerung lokal ersetzen?","Übernehmen"))return;
       const fresh=await read();
       if(JSON.stringify(localState(fresh))!==JSON.stringify(left))throw Error("Lokal geändert. Bitte neu laden.");
       let result=t;
       if(push)result=await api(auth,"todoWrite",{list,remote:t.id,version:t.lastModifiedDateTime,confirmed:true,...left,repeat:"keep"});
       else{
         const check=await api(auth,"todoRead17",{list,remote:t.id});
         if(!check.lastModifiedDateTime||check.lastModifiedDateTime!==t.lastModifiedDateTime)throw Error("Online geändert. Bitte neu laden.");
         await call("saveItem",{table:"tasks",data:{...fresh,...right,done:+right.done}});
       }
       await storeLink({account:auth.account,list,remote:t.id,version:result.lastModifiedDateTime,local:push?left:right});
       await show();
     }
     p.append(button("Lokal → Microsoft","tasks",()=>sync(true)),button("Microsoft → Lokal","tasks",()=>sync(false)));
     modal("Verknüpfen und abgleichen",p)
   }
   box.append(button("Verknüpfte Aufgaben abgleichen","tasks",()=>compare19()));
   const checkpoint21=data=>call("studio16",{op:"save21",key:"todo",id:auth.account,data});
   box.append(button("Offenen Abgleich fortsetzen","refresh",async()=>{const ids=await call("studio16",{op:"load21",key:"todo",id:auth.account});if(ids?.length)await compare19(ids);else notify("Kein offener Abgleich.")}));
   async function compare19(pending=null){
     const p=el("div"),jobs=[],items=await call("organizer",{table:"tasks"});
     for(const [id,old] of Object.entries(links())){
       if(old.account!==auth.account||pending&&!pending.includes(id))continue;
       const item=items.find(x=>x.id===+id);if(!item||item.task_readonly)continue;
       const params={list:old.list,remote:old.remote};
       const remote=await api(auth,"todoRead17",params);
       const left=localState(item),right=await onlineState(remote),fields={};
       for(const k of ["title","due","done","priority","remind_at"]){
         if(left[k]===right[k])continue;
         const choice=document.createElement("select"),conflict=old.local[k]!==left[k]&&old.local[k]!==right[k];
         if(conflict)choice.add(new Option("Konflikt · bitte wählen",""));
         choice.add(new Option("Lokal · "+format22(k,left[k]),"left"));choice.add(new Option("Microsoft · "+format22(k,right[k]),"right"));
         if(!conflict)choice.value=old.local[k]===left[k]?"right":"left";
         fields[k]=choice
       }
       if(!Object.keys(fields).length)continue;
       const section=el("div");section.append(el("strong",item.title));
       for(const [k,select] of Object.entries(fields))section.append(el("p",({title:"Titel",due:"Datum",done:"Erledigt",priority:"Priorität",remind_at:"Erinnerung · Ortszeit und UTC ("+(remote.reminderDateTime?.timeZone||"–")+")"})[k]),select);
       p.append(section);jobs.push({id,old,params,remote,left,right,fields,section})
     }
     if(!jobs.length){await checkpoint21([]);notify("Keine Unterschiede.");return}
     modal("Aufgaben abgleichen",p,async()=>{
       if(jobs.some(j=>Object.values(j.fields).some(x=>!x.value)))throw Error("Bitte alle Konflikte klären.");
       await checkpoint21(jobs.filter(j=>!j.done).map(j=>j.id));
       for(const j of jobs){
         if(j.done)continue;
         try{const {id,old,params,remote,left,right,fields,section}=j;
         const fresh=(await call("organizer",{table:"tasks"})).find(x=>x.id===+id);
         if(!fresh||fresh.task_readonly||JSON.stringify(localState(fresh))!==JSON.stringify(left)||JSON.stringify(links()[id])!==JSON.stringify(old))throw Error("Lokale Aufgabe geändert. Neu laden.");
         const merged={...left};for(const [k,v] of Object.entries(fields))if(v.value==="right")merged[k]=right[k];
         let r=await api(auth,"todoRead17",params);
         if(!r.lastModifiedDateTime||r.lastModifiedDateTime!==remote.lastModifiedDateTime)throw Error("Microsoft-Aufgabe geändert. Neu laden.");
         if(JSON.stringify(merged)!==JSON.stringify(right))r=await api(auth,"todoWrite",{...params,...merged,confirmed:true,version:r.lastModifiedDateTime,repeat:"keep"});
         if(JSON.stringify(merged)!==JSON.stringify(left))await call("saveItem",{table:"tasks",data:{...fresh,...merged,done:+merged.done}});
         const prefs={...state.prefs.options134,links17:{...links(),[id]:{...old,version:r.lastModifiedDateTime,local:merged}}};
         await call("setting",{key:"options134",value:prefs});state.prefs.options134=prefs;
         j.done=true;await checkpoint21(jobs.filter(v=>!v.done).map(v=>v.id));section.replaceChildren(el("p","✓ "+merged.title))
         }catch(e){
          j.section.append(el("p",e.message),button("Nur offene Aufgaben neu vergleichen","sync",()=>compare19(jobs.filter(x=>!x.done).map(x=>x.id))));
          throw Error("Teilabgleich gestoppt. Offene Aufgaben bitte neu vergleichen.")
         }
       }
       await show()
     },"Auswahl übernehmen")
   }
   if(local&&linked&&linked.account===auth.account){
     const result=el("div");
     const refresh25=button("Schritte anzeigen und abhaken","tasks",async()=>{
       result.textContent="Laden …";
       try{
         const steps=await pages("steps22",{list:linked.list,remote:linked.remote},()=>box.isConnected&&!state.locked);
         result.textContent=steps.value.length?"":"Keine Schritte";
         const owner25=auth.account;
         function edit25(step){
           const row=el("div"),input=el("input"),reason=el("small");
           input.maxLength=200;input.ariaLabel="Schritt";input.value=step?.displayName||"";
           const save=button("Speichern","save",async()=>{
             if(state.locked||!row.isConnected||owner25!==auth.account||!input.value.trim())return;
             save.disabled=true;
             try{
               const saved=await api(auth,"step25",{list:linked.list,remote:linked.remote,confirmed:true,add:!step,step:step?.id,name:step?.displayName,checked:step?.isChecked,title:input.value.trim()});
               if(saved.displayName!==input.value.trim())throw Error();
               refresh25.click()
             }catch(e){reason.textContent="Änderung nicht bestätigt. Schreibrechte und aktuellen Stand prüfen. "+(e.message||"");save.disabled=false}
           });
           row.append(input,save,button("Abbrechen","close",()=>row.remove()),reason);
           result.prepend(row);input.focus()
         }
         result.append(button("Schritt hinzufügen","plus",()=>edit25()));
         for(const step of steps.value){
           const row=el("label"),c=el("input");row.className="check";c.type="checkbox";c.checked=step.isChecked;
           row.append(c,step.displayName);result.append(row,button("Umbenennen","edit",()=>edit25(step)));
           const owner=auth.account,task=linked.remote,list=linked.list;
           c.onchange=async()=>{
             c.disabled=true;
             try{
               if(state.locked||owner!==auth.account||!row.isConnected)throw Error();
               const saved=await api(auth,"step24",{list,remote:task,step:step.id,checked:c.checked,name:step.displayName,confirmed:true});
               if(saved.isChecked!==c.checked)throw Error();
               step.isChecked=saved.isChecked;c.disabled=false
             }catch{c.checked=step.isChecked;notify("Änderung nicht bestätigt. Schreibrechte prüfen und Schritte erneut laden.")}
           }
         }
       }catch{result.textContent="Schritte nicht verfügbar"}
     });box.append(refresh25,result)
   }
   if(local&&linked)box.append(button("Verknüpfung lösen","delete",async()=>{await storeLink(null);await load()}));
   if(!select.value)throw Error(tr("Keine Aufgabenliste gefunden."));
   let serial=0;
   async function load(){
     const id=++serial,list=select.value;
     rows.replaceChildren(el("p",tr("Laden …")));
     const result=await pages("todoTasks",{list},()=>serial===id&&box.isConnected);
     if(serial!==id||!box.isConnected)return;
     rows.replaceChildren();
     const render=()=>{
     rows.replaceChildren();
     const found=result.value.filter(t=>t.title.toLowerCase().includes(search.value.toLowerCase()));
     counter.textContent=found.length+" / "+result.value.length+" Aufgaben · "+lists.value.length+" Listen";
     let offset=0;
     function more(){
     for(const t of found.slice(offset,offset+100)){
       const row=el("div"),b=button((t.status==="completed"?"✓ ":"")+(t.dueDateTime?.dateTime.slice(0,10)||"")+" "+t.title,"tasks",()=>edit(t));
       row.append(b);rows.append(row);
       if(local&&!local.task_readonly&&(!links()[local.id]||links()[local.id].remote===t.id))
         row.append(button(links()[local.id]?"Abgleich prüfen":"Verknüpfen","tasks",()=>compare(t,list)));
     }
     offset+=100;if(offset<found.length){const next=button("Weitere Aufgaben","plus",()=>{next.remove();more()});rows.append(next)}
     }more()};search.oninput=render;render();
   }
   function show(){
     modal("Microsoft To Do",box);return load();
   }
   function edit(t={}){
     const form=el("div"),title=field(form,"Aufgabe",el("input")),due=field(form,"Fällig am",el("input")),repeat=field(form,"Wiederholung",el("select")),done=field(form,"Erledigt",el("input"));
     title.value=t.title||"";title.required=true;due.type="date";due.value=t.dueDateTime?.dateTime.slice(0,10)||"";
     done.type="checkbox";done.checked=t.status==="completed";
     const priority=field(form,"Priorität",el("select")),when=field(form,"Erinnerung · Ortszeit",el("input"));
     for(const label of ["Niedrig","Normal","Hoch"])priority.add(new Option(label,priority.length));
     priority.value=t.id?({high:2,normal:1,low:0})[t.importance]??1:local?.priority??1;when.type="datetime-local";
     if(t.id)when.parentElement.hidden=true;else if(local?.remind_at){const d=new Date(local.remind_at*1000);when.value=new Date(+d-d.getTimezoneOffset()*60000).toISOString().slice(0,16)}
     if(t.id)repeat.add(new Option(tr("Unverändert")+" · "+(t.recurrence?.pattern?.type||tr("Einmalig")),"keep"));
     for(const [k,v] of Object.entries({"":"Einmalig",daily:"Täglich",weekly:"Wöchentlich",absoluteMonthly:"Monatlich"}))repeat.add(new Option(tr(v),k));
     const data={list:select.value,remote:t.id||"",version:t.lastModifiedDateTime,confirmed:true};
     if(t.id)form.append(button(tr("Löschen"),"delete",async()=>{
       if(!await Planning133.confirmText("Microsoft To Do",t.title,tr("Löschen")))return;
       await api(auth,"todoDelete",data);await show();
     }));
     form.append(button(tr("Zurück"),"",show));
     modal("Microsoft To Do · "+select.selectedOptions[0].text,form,async()=>{
       if(!title.value.trim()||(!due.value&&repeat.value&&repeat.value!=="keep"))throw Error(tr("Titel und bei Serien ein Fälligkeitsdatum angeben."));
       await api(auth,"todoWrite",{...data,priority:+priority.value,...(t.id?{}:{remind_at:when.value?new Date(when.value).getTime()/1000:0}),title:title.value,due:due.value,repeat:repeat.value,done:done.checked});
       await show();return false;
     },tr("In Microsoft To Do speichern"));
   }
   box.append(button(local?tr("Auswahl kopieren"):tr("Aufgabe hinzufügen"),"plus",()=>edit(local?{title:local.title,dueDateTime:{dateTime:local.due||""},status:local.done?"completed":"notStarted"}:{})),button(tr("Abgleichen"),"refresh",load),rows);
   select.onchange=wrap(load);await show();
 }
 return {open,delegate,track};
})();
