"use strict";
const CardDavShare=(()=>{
  function el(tag,text="",css=""){
    const node=document.createElement(tag);node.textContent=text;node.className=css;return node;
  }
  const panel=()=>el("div","","calendar-delegates");
  const active=box=>!!box.closest("dialog[open]")&&!AppLock.locked;
  const title=()=>tr("Adressbuch freigeben");
  function entry(box,caption,type="text",value="",required=true){
    const row=el("label",caption,"field"),control=el(type==="select"?"select":"input");
    if(type!=="select")control.type=type;
    control.required=required;control.value=value;control.ariaLabel=caption;control.autocomplete="off";
    row.append(control);box.append(row);return control;
  }
  function back(action){
    const button=$("#dialog .cancel");button.textContent=tr("Zurück");button.onclick=action;
  }
  function submitting(){
    const close=$("#dialog .cancel");close.textContent=tr("Schließen");close.onclick=formDone;
  }
  function create(draft={}){
    const box=panel();
    box.append(el("p",tr("Gib die neue, noch freie Adresse des Adressbuchs an. Der Server muss das Anlegen über CardDAV erlauben."),"dialog-detail"));
    const name=entry(box,tr("Name"),"text",draft.name);
    name.maxLength=160;
    const url=entry(box,tr("HTTPS-Adresse der neuen Sammlung"),"url",draft.url);
    url.placeholder="https://example.org/addressbooks/chris/familie/";
    const username=entry(box,tr("Benutzername"),"text",draft.username);
    const secret=entry(box,tr("Passwort oder App-Passwort"),"password","",false);
    modal(tr("Adressbuch anlegen"),box,()=>{
      const data={name:name.value.trim(),url:url.value.trim(),username:username.value.trim()};
      if(!data.name||!data.username)throw Error(tr("Namen und Benutzer prüfen."));
      const preview=panel();
      preview.append(el("strong",data.name),el("span",data.url),el("span",data.username),
        el("p",tr("Sioni legt ein leeres Adressbuch auf diesem Server an und verbindet es. Prüfe danach die vom Server vergebenen Rechte."),"dialog-detail"));
      const password=secret.value;secret.value="";
      modal(tr("Adressbuch anlegen"),preview,async()=>{
        if(!active(preview))return;
        submitting();
        await call("carddavShare",{...data,password,op:"create",confirmed:true});
        await snap();
        if(active(preview)){
          formDone();await Forms.section("settings");notify(tr("Adressbuch angelegt und verbunden."));
        }
      },tr("Anlegen und verbinden"));
      back(()=>create(data));
    },tr("Weiter"));
    name.focus();
  }
  function failed(src,error){
    const box=panel();
    box.append(el("strong",src.name),el("p",error.message),button(tr("Neu laden"),"refresh",()=>open(src)));
    modal(title(),box);
  }
  async function open(src){
    const box=panel();
    box.append(el("strong",src.name),el("p",tr("Wird geladen …")));
    modal(title(),box);
    try{
      const data=await call("carddavShare",{op:"list",id:src.id,url:src.url});
      if(active(box))show(src,data);
    }catch(error){if(active(box))failed(src,error);}
  }
  function role(value){
    return value==="read"?tr("Nur lesen"):value==="edit"?tr("Lesen und bearbeiten"):tr("Benutzerdefiniert");
  }
  function book(box,src){
    box.append(el("strong",src.name),el("small",src.url,"dialog-detail"));
  }
  function show(src,data,updated=false){
    const box=panel(),tools=el("div","","delegate-tools"),list=el("div","","delegate-list");
    book(box,src);
    if(updated){
      const info=el("p",tr("Der Server hat die Änderung bestätigt."));info.setAttribute("role","status");box.append(info);
    }
    if(data.writable)tools.append(button(tr("Person hinzufügen"),"plus",()=>edit(src,data)));
    else box.append(el("p",tr("Dieser Server erlaubt keine sichere Bearbeitung der Adressbuchrechte."),"dialog-detail"));
    tools.append(button(tr("Neu laden"),"refresh",()=>open(src)));
    box.append(tools,list);
    if(!data.items.length)list.append(el("p",tr("Keine sichtbaren Freigaben.")));
    for(const grant of data.items){
      const row=el("section","","delegate-row");
      row.append(el("strong",grant.principal||tr("Serverregel")));
      const info=[role(grant.role)];
      if(grant.principal===data.owner)info.push(tr("Inhaber"));
      if(!grant.editable)info.push(tr("Schreibgeschützt"));
      row.append(el("span",info.join(" · "),"delegate-role"));
      if(grant.editable){
        const actions=el("div","","delegate-tools");
        actions.append(button(tr("Rolle ändern"),"edit",()=>edit(src,data,grant)),
          button(tr("Zugriff entziehen"),"trash",()=>confirm(src,data,grant,{op:"remove",principal:grant.principal},()=>show(src,data))));
        row.append(actions);
      }
      list.append(row);
    }
    modal(title(),box);
  }
  function edit(src,data,grant=null,draft=null){
    const box=panel();book(box,src);
    const who=entry(box,tr("Persönliche DAV-Adresse"),"text",grant?.principal||draft?.principal);
    who.placeholder="/principals/users/anna/";who.readOnly=!!grant;who.maxLength=2048;
    if(!grant)box.append(el("p",tr("Verwende den vollständigen Benutzerpfad oder die Principal-URL deines CardDAV-Anbieters. Die Person braucht einen Zugang auf demselben Server."),"dialog-detail"));
    const choice=entry(box,tr("Zugriffsrecht"),"select");
    for(const value of ["read","edit"])choice.add(new Option(role(value),value));
    choice.value=draft?.role||grant?.role||"read";
    modal(grant?tr("Rolle ändern"):tr("Person hinzufügen"),box,()=>{
      if(grant?.role===choice.value)throw Error(tr("Bitte eine andere Rolle wählen."));
      const principal=who.value.trim();
      let valid=false;
      try{
        const u=new URL(principal,src.url);
        valid=(principal.startsWith("/")||principal.includes("://"))&&!principal.startsWith("//") &&
          u.origin===new URL(src.url).origin&&!u.username&&!u.password&&!u.search&&!u.hash&&u.pathname!=="/";
      }catch{}
      if(!valid)throw Error(tr("Bitte die persönliche DAV-Adresse auf demselben Server prüfen."));
      const change={op:grant?"change":"add",principal,role:choice.value};
      confirm(src,data,grant,change,()=>edit(src,data,grant,change));
    },tr("Weiter"));
    back(()=>show(src,data));(grant?choice:who).focus();
  }
  function confirm(src,data,grant,change,goBack){
    const box=panel();book(box,src);box.append(el("strong",change.principal));
    const removing=change.op==="remove";
    if(grant)box.append(el("p",tr("Bisherige Rolle")+" · "+role(grant.role)));
    if(removing)box.append(el("p",tr("Nur die direkte Freigabe entfällt. Zugriffe über Gruppen oder geerbte Rechte können bestehen bleiben.")));
    else{
      box.append(el("p",tr("Neue Rolle")+" · "+role(change.role)));
      box.append(el("p",tr(change.role==="edit"?"Diese Person kann alle Kontakte in diesem Adressbuch lesen, ändern und löschen.":"Diese Person kann alle Kontakte in diesem Adressbuch lesen."),"dialog-detail"));
    }
    modal(tr("Adressbuchrechte bestätigen"),box,async()=>{
      if(!active(box))return;
      submitting();
      try{
        const updated=await call("carddavShare",{id:src.id,url:src.url,...change,revision:data.revision,confirmed:true});
        if(active(box))show(src,updated,true);
      }catch(error){if(active(box))failed(src,error);}
    },removing?tr("Zugriff entziehen"):tr("Rechte übernehmen"));
    back(goBack);
  }
  return {create,open};
})();
