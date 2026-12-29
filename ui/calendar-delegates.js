"use strict";
const CalendarDelegates=(()=>{
  const plain="delegateWithoutPrivateEventAccess",privateRole="delegateWithPrivateEventAccess";
  const labels={none:"Kein Zugriff",freeBusyRead:"Nur frei/belegt",limitedRead:"Frei/belegt, Betreff und Ort",
    read:"Alle Details außer privaten Terminen",write:"Bearbeiten ohne private Termine",
    delegateWithoutPrivateEventAccess:"Stellvertretung ohne private Termine",
    delegateWithPrivateEventAccess:"Stellvertretung mit privaten Terminen",custom:"Benutzerdefiniert"};
  const textRole=role=>tr(Object.hasOwn(labels,role)?labels[role]:labels.custom);
  const title=()=>tr("Microsoft-Kalenderrechte");
  function el(tag,text="",css=""){
    const e=document.createElement(tag);e.className=css;e.textContent=text;return e;
  }
  const panel=()=>el("div","","calendar-delegates");
  const owner=data=>el("strong",tr("Hauptkalender von {email}",{email:data.owner}));
  const active=box=>!!box.closest("dialog[open]")&&!AppLock.locked;
  const cancel=()=>document.querySelector("#dialog .cancel");
  function back(action){
    cancel().textContent=tr("Zurück");
    cancel().onclick=action;
    cancel().focus();
  }
  function failed(error,account){
    const box=panel();
    box.append(el("p",error.message||tr("Die Kalenderrechte sind nicht verfügbar.")));
    box.append(button(tr("Neu laden"),"refresh",()=>open(account)));
    modal(title(),box);
  }
  async function open(account=0){
    formDone();
    const grant=await WorkGraph.args("delegates",account);
    if(!grant||AppLock.locked||document.querySelector("#dialog[open]"))return;
    const pending=panel();
    pending.append(el("p",tr("Wird geladen …")));
    modal(title(),pending);
    try{
      const data=await call("calendarDelegates",{...grant,op:"list"});
      if(active(pending))show(grant,data);
    }catch(error){if(active(pending))failed(error,grant.account);}
  }
  function show(grant,data,updated=false){
    const box=panel(),tools=el("div","","delegate-tools"),list=el("div","","delegate-list");
    box.append(owner(data));
    if(updated){
      const result=el("p",tr("Microsoft hat die geänderten Kalenderrechte bestätigt."));
      result.setAttribute("role","status");box.append(result);
    }
    tools.append(button(tr("Person hinzufügen"),"plus",()=>edit(grant,data)),
      button(tr("Neu laden"),"refresh",()=>open(grant.account)));
    box.append(tools,list);
    if(!data.items.length)list.append(el("p",tr("Keine Kalenderfreigaben vorhanden.")));
    for(const entry of data.items){
      const row=el("section","","delegate-row");
      const identity=entry.name||entry.email||tr("Meine Organisation");
      row.append(el("strong",identity));
      if(entry.email && entry.email!==identity)row.append(el("span",entry.email));
      const info=[textRole(entry.role)];
      if(entry.email && entry.inside===false)info.push(tr("Extern"));
      if(!entry.removable)info.push(tr("Schreibgeschützt"));
      row.append(el("span",info.join(" · "),"delegate-role"));
      const tools=el("div","","delegate-tools");
      if(entry.allowed.some(role=>role!==entry.role))
        tools.append(button(tr("Rolle ändern"),"edit",()=>edit(grant,data,entry)));
      if(entry.removable)
        tools.append(button(tr("Zugriff entziehen"),"trash",()=>confirmChange(grant,data,
          {op:"remove",id:entry.id,email:entry.email},entry,()=>show(grant,data))));
      if(tools.children.length)row.append(tools);
      list.append(row);
    }
    modal(title(),box);
  }
  function edit(grant,data,entry=null,draft=null){
    const box=panel();
    box.append(owner(data));
    const email=el("input");
    email.ariaLabel=tr("E-Mail-Adresse");email.type="email";email.required=true;email.autocomplete="off";email.maxLength=254;
    email.value=entry?.email||draft?.email||"";email.readOnly=!!entry;
    const address=el("label",tr("E-Mail-Adresse"),"field");address.append(email);box.append(address);
    const roles=entry?.allowed||["freeBusyRead","limitedRead","read","write",plain,privateRole];
    const role=el("select"),selected=draft?.role||entry?.role||"freeBusyRead";
    const delegated=roles.includes(plain)||roles.includes(privateRole);
    for(const r of roles){
      if(r===privateRole||r===plain)continue;
      role.add(new Option(textRole(r),r));
    }
    if(delegated)role.add(new Option(tr("Stellvertretung"),"delegate"));
    role.value=selected===plain||selected===privateRole?"delegate":selected;
    if(!role.value)role.add(new Option(tr("Rolle auswählen"),"",true,true),0);
    role.ariaLabel=tr("Kalenderrolle");role.required=true;
    const row=el("label",tr("Kalenderrolle"),"field");row.append(role);box.append(row);
    const priv=el("input"),sharing=el("label","","delegate-private");
    priv.ariaLabel=tr("Private Termine einsehen");priv.type="checkbox";priv.checked=selected===privateRole && roles.includes(privateRole);
    sharing.append(priv,tr("Private Termine einsehen"));
    const hint=el("p",tr("Stellvertretungen können Termine bearbeiten und Einladungen im Namen des Kalenderinhabers beantworten. Nur innerhalb derselben Organisation."),"dialog-detail");
    const toggle=()=>{
      sharing.hidden=hint.hidden=role.value!=="delegate";
      priv.disabled=sharing.hidden||!roles.includes(privateRole);
      if(sharing.hidden)priv.checked=false;
      priv.required=!roles.includes(plain)&&!priv.disabled;
    };
    role.onchange=toggle;toggle();box.append(sharing,hint);
    modal(entry?tr("Rolle ändern"):tr("Person hinzufügen"),box,()=>{
      const next=role.value==="delegate"?(priv.checked?privateRole:plain):role.value;
      if(entry && entry.role===next)throw Error(tr("Bitte eine andere Rolle wählen."));
      if(!roles.includes(next))throw Error(tr("Die Kalenderberechtigung ist ungültig oder wird nicht unterstützt."));
      const change={op:entry?"change":"add",email:email.value.trim(),role:next,private:next===privateRole};
      if(entry)change.id=entry.id;
      confirmChange(grant,data,change,entry,()=>edit(grant,data,entry,change));
    },tr("Weiter"));
    back(()=>show(grant,data));
    (entry?role:email).focus();
  }
  function confirmChange(grant,data,change,entry,goBack){
    const removing=change.op==="remove",box=panel();
    box.append(owner(data),el("strong",change.email));
    if(entry)box.append(el("p",tr("Bisherige Rolle")+" · "+textRole(entry.role)));
    if(removing)box.append(el("p",tr("Die direkte Kalenderfreigabe für diese Person wird entfernt.")));
    else{
      box.append(el("p",tr("Neue Rolle")+" · "+textRole(change.role)));
      if(change.private)box.append(el("strong",tr("Diese Person kann auch die Details privater Termine sehen.")));
      box.append(el("p",tr("Microsoft kann die Person über die Freigabe informieren."),"dialog-detail"));
    }
    const label=removing?tr("Zugriff entziehen"):tr("Kalenderrechte übernehmen");
    modal(tr("Kalenderrechte bestätigen"),box,async()=>{
      if(!active(box))return;
      // Never restore a previous confirmation while the server is committing.
      cancel().textContent=tr("Schließen");cancel().onclick=formDone;
      try{
        const result=await call("calendarDelegates",{...grant,...change,owner:data.owner,revision:data.revision,confirmed:true});
        if(active(box))show(grant,result,true);
      }catch(error){if(active(box))failed(error,grant.account);}
    },label);
    back(goBack);
  }
  return {open};
})();
