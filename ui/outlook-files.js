"use strict";
const OutlookFiles = (() => {
  function node(tag,text="",cls="") {
    const item=document.createElement(tag);
    if(text)item.textContent=text;
    if(cls)item.className=cls;
    return item;
  }
  function field(panel,label,control) {
    const row=node("label",label,"field");
    control.setAttribute("aria-label",label);row.append(control);panel.append(row);
    return control;
  }
  function templateBody(subject,text,html,cids={}) {
    const form={subject,text,html:"",inline_images:[],files:[]};
    if(html) {
      const editor=node("div");
      editor.innerHTML=RichMail.cleanMarkup(html,cids);
      Object.assign(form,RichMail.output(editor));
    }
    return form;
  }
  function exportTemplate(t) {
    const body=ComposeTools.readTemplate(t.body);
    return exportDraft(templateBody(t.subject,body.text,body.html),{},t.name);
  }
  async function exportImported(item) {
    const m=await call("outlookPreview",{id:item.id});
    if(AppLock.locked)return;
    if(m.digest!==item.digest)throw Error(tr("Die Datei hat sich geändert. Bitte öffne die Vorschau erneut."));
    if(m.file_notices?.length)throw Error(tr(m.file_notices[0].reason));
    const form=templateBody(m.subject,m.body_text,m.body_html,m.cids);
    form.to=m.recipient;form.cc=m.cc;
    return exportDraft(form,{id:item.id,digest:m.digest},item.name);
  }
  function exportDraft(data,source={},name="") {
    const panel=node("div","","import-routing");
    const title=tr("Als OFT-Vorlage speichern …");
    panel.append(node("strong",data.subject||tr("(Ohne Betreff)")),
      node("p",tr("Die OFT-Datei enthält Text, eingebettete Bilder und Anhänge im Klartext. Absender, Bcc, Termineinladungen und Versandoptionen werden nicht übernommen."),"dialog-detail"));
    const recipients=node("input");
    recipients.type="checkbox";
    if(data.to||data.cc){
      const label=node("label","","check");
      label.append(recipients,document.createTextNode(tr("An und Cc in der OFT-Datei speichern")));
      panel.append(label,node("small",[data.to,data.cc].filter(Boolean).join(" · "),"dialog-detail"));
    }
    modal(title,panel,async()=>{
      const stem=(name||data.subject||tr("Vorlage")).replace(/[<>:"/\\|?*\x00-\x1f]/g," ").trim().slice(0,100).replace(/[. ]+$/g,"");
      const target=await pick("save",title,["oft"],(stem||tr("Vorlage"))+".oft");
      if(!target||AppLock.locked)return false;
      const form={text:data.text||"",html:data.html||"",subject:data.subject||"",
        files:data.files||[],inline_images:data.inline_images||[],importance:data.importance,
        to:recipients.checked?data.to:"",cc:recipients.checked?data.cc:""};
      await call("oftExport",{...source,target,form,confirmed:true,recipients:recipients.checked});
      notify(tr("OFT-Vorlage gespeichert."));
    },tr("Speichern"));
  }
  async function choose(oft=false,refresh=null) {
    const title=oft?tr("OFT-Vorlage importieren …"):tr("MSG- oder OFT-Datei öffnen …");
    const path=await pick("file",title,oft?["oft"]:["msg","oft"]);
    if(path && !AppLock.locked)await preview({path},refresh);
  }
  async function preview(source,refresh=null) {
    const busy=node("p",tr("Nachrichteninhalt wird geladen …"),"dialog-detail");
    modal(tr("Outlook-Datei"),busy);
    let m;
    try {m=await call("outlookPreview",source);}
    catch(error) {
      if(busy.isConnected)busy.textContent=error.message;
      return;
    }
    if(!busy.isConnected || !$("#dialog").open || AppLock.locked)return;
    const args={...source,digest:m.digest};
    const panel=node("div","","import-routing");
    const title=m.oft?tr("Outlook-Vorlage"):tr("Outlook-Nachricht");
    panel.append(node("strong",m.subject||tr("(Ohne Betreff)")));
    if(m.outlook_object){
      const type={Appointment:tr("Termin"),Task:tr("Aufgabe"),Contact:tr("Kontakt"),StickyNote:tr("Notiz")};
      panel.append(node("p",(type[m.outlook_object]||m.outlook_object)+" · "+tr("Schreibgeschützte Ansicht. Beim Öffnen wird nur eine Mailkopie angelegt."),"dialog-detail"));
    }
    for(const [key,value] of [
      [tr("Absender"),[m.sender_name,m.sender].filter(Boolean).join(" · ")],
      [tr("An"),m.recipient],[tr("Cc"),m.cc],[tr("Bcc"),m.bcc],
      [tr("Datum"),m.date && new Date(m.date).toLocaleString(I18n.locale)]
    ]) {
      if(value)panel.append(node("div",key+" · "+value,"dialog-detail"));
    }
    if(m.body_html) {
      const frame=node("iframe");
      frame.setAttribute("sandbox","");
      frame.setAttribute("title",tr("Nachrichtentext"));
      frame.style.cssText="width:100%;height:28vh;border:0";
      frame.srcdoc=Reader.doc(Reader.sanitize(m.body_html,m.cids,false));
      panel.append(frame);
    } else panel.append(node("pre",m.body_text||tr("(Kein Nachrichtentext)"),"inspection-text"));
    if(m.attachments?.length) {
      const files=node("ul");
      for(const file of m.attachments)files.append(node("li",file.filename+" · "+I18n.number(file.size)+" B"));
      panel.append(node("strong",tr("Anhänge")),files);
    }
    for(const notice of m.file_notices||[])
      panel.append(node("p",notice.filename+" · "+tr(notice.reason),"inspection-warnings"));
    if(!m.oft) {
      panel.append(node("p",tr("Beim Öffnen wird eine lokale Kopie im Ordner „Outlook“ gespeichert."),"dialog-detail"));
      modal(title,panel,async()=>{
        const result=await call("outlookRead",args);
        if(!AppLock.locked)await openMessage(result);
      },tr("Öffnen"));
      return;
    }
    const identity=field(panel,tr("Absenderkonto"),node("select"));
    for(const a of state.accounts)identity.add(new Option(a.email,String(a.id)));
    if(!identity.options.length)identity.add(new Option(tr("Lokaler Entwurf"),"0"));
    const preferred=$("#c-account")?.value||state.prefs.default_sender||state.account;
    if([...identity.options].some(o=>o.value===String(preferred)))identity.value=String(preferred);
    const recipients=node("input");
    recipients.type="checkbox";
    if(m.recipient||m.cc) {
      const row=node("label","","check");
      row.append(recipients,document.createTextNode(tr("An und Cc aus der Vorlage übernehmen")));
      panel.append(row);
    }
    panel.append(node("small",tr("Es entsteht ein neuer Entwurf. Blindkopien werden nicht übernommen."),"dialog-detail"));
    if(!source.id) {
      const name=field(panel,tr("Vorlagenname"),node("input"));
      name.maxLength=180;
      name.value=source.path.split(/[\\/]/).pop().replace(/\.oft$/i,"").slice(0,180);
      const save=button(tr("Vorlage importieren"),"notes",async()=>{
        const value=name.value.trim();
        if(!value) {name.focus();return;}
        save.disabled=true;
        try {
          await call("oftSave",{...args,name:value});
          if(!panel.isConnected)return;
          formDone();
          notify(tr("Outlook-Vorlage gespeichert."));
          if(refresh)await refresh();
        } catch(e) {if(panel.isConnected)$("#dialog-error").textContent=e.message;}
        finally {save.disabled=false;}
      });
      panel.append(save);
    }
    modal(title,panel,async()=>{
      const draft=await call("oftDraft",{...args,recipients:recipients.checked,account:Number(identity.value)});
      if(!AppLock.locked)await openComposer("draft",draft);
    },tr("Als neuen Entwurf öffnen"));
  }
  async function settings(view,refresh) {
    view.append(button(tr("OFT-Vorlage importieren …"),"download",()=>choose(true,refresh)));
    const templates=await call("oftList");
    if(!view.isConnected || !templates?.length)return;
    for(const item of templates) {
      const row=node("div","","toolrow");
      row.dataset.oftTemplate=String(item.id);
      row.append(button("OFT · "+item.name,"notes",()=>preview({id:item.id})),
        ib(tr("Als OFT-Vorlage speichern …"),"download",()=>exportImported(item)),
        ib(tr("Vorlage löschen"),"trash",()=>confirmBox(tr("Vorlage löschen"),item.name,async()=>{
          await call("oftDelete",{id:item.id,digest:item.digest,confirmed:true});
          await refresh();
        },tr("Löschen"))));
      view.append(row);
    }
  }
  async function choices() {
    const list=await call("oftList");
    return [[tr("OFT-Vorlage importieren …"),"download",()=>choose(true)],
      ...list.map(item=>["OFT · "+item.name,"notes",()=>preview({id:item.id})])];
  }
  return {choose,settings,choices,preview,exportDraft,exportTemplate};
})();

// The original PST is opened by Rust via a read-only File. Only explicit copies
// are written to the profile. Never render HTML supplied by the archive.
const Pst134=(()=>{
 const api=(op,x={})=>call("daily132",{op,...x});
 const name=p=>p.split(/[\\/]/).pop();
 async function add(replace=""){
   const path=await pick("file",tr("PST öffnen"),["pst"]);
   if(path)await browse(path,replace);
 }
 async function entries(parent){
   const list=await call("daily132",{op:"pstList"});
   if(!parent.isConnected)return;
   for(const {path} of list){
     const b=button(name(path),"folder",()=>browse(path),"folder");
     b.title=path;b.oncontextmenu=e=>{e.preventDefault();menu(name(path),[
       [tr("Erneut verbinden"),"refresh",()=>add(path)],
       [tr("Archiv aushängen"),"delete",async()=>{await api("pstRemove",{path});folders()}]
     ])};parent.append(b);
   }
 }
 async function browse(path,replace=""){
   const {tree,stamp}=await api("pstMount",{path,replace});folders();
   const box=document.createElement("div"),select=document.createElement("select"),q=document.createElement("input"),from=document.createElement("input"),until=document.createElement("input"),dest=document.createElement("select"),list=document.createElement("div");
   const text=(tag,t)=>{const a=document.createElement(tag);a.textContent=t;return a};
   select.add(new Option(tr("Alle Ordner"),""));
   for(const f of tree)select.add(new Option("  ".repeat(f.depth)+(f.name||name(path))+" ("+f.count+")",f.id));
   q.placeholder=tr("Absender, Empfänger, Betreff oder Inhalt");from.type=until.type="date";
   const field=(title,item)=>{const l=text("label",tr(title));l.className="field";l.append(item);box.append(l)};
   field("Ordner",select);field("Suche",q);field("Von",from);field("Bis",until);
   for(const f of state.folders.filter(f=>["inbox","archive","custom"].includes(f.kind)&&!f.trash_root)){
     const owner=state.accounts.find(a=>a.id===f.account_id);
     dest.add(new Option((owner?.email||tr("Lokale Ordner"))+" · "+f.name,f.id));
   }
   const local=state.folders.find(f=>!f.account_id&&f.kind==="inbox");if(local)dest.value=local.id;
   field("Zielordner",dest);
   const status=text("p",""),choices=new Set(),base={path,stamp};
   let generation=0,more;
   async function load(){
     const g=++generation;choices.clear();list.replaceChildren();let index=0,offset=0,errors=0;
     const dirs=tree.filter(f=>!select.value||f.id==+select.value);
     const query={query:q.value.trim(),from:from.value,until:until.value};
     more=async()=>{
       status.textContent=tr("Laden …");
       do{
         if(g!==generation||!box.isConnected||!dirs[index]||AppLock.locked)return;
         const dir=dirs[index],r=await api("pstRows",{...base,...query,folder:dir.id,offset});
         if(g!==generation||!box.isConnected)return;
         errors+=r.errors;
         for(const v of r.items){
           const row=document.createElement("div"),check=document.createElement("input");
           check.type="checkbox";check.onchange=()=>check.checked?choices.add(v.id):choices.delete(v.id);
           const detail=text("div","");detail.hidden=true;
           row.append(check,button([dir.name,v.date.slice(0,10),v.sender,v.subject||tr("Ohne Betreff")].join(" · "),"mail",async()=>{
             if(!detail.hidden){detail.hidden=true;return}
             const m=await api("pstRead",{...base,id:v.id});
             const p=text("p",m.text);p.style.whiteSpace="pre-wrap";
             detail.replaceChildren(text("p",[m.email,m.to,m.cc].filter(Boolean).join(" → ")),p);
             m.files.forEach((file,index)=>detail.append(button(file,"folder",async()=>{
               const r=await api("pstPreview",{...base,id:v.id,index});
               if(r.image){const img=document.createElement("img");img.alt=file;img.src=r.image;img.style.maxWidth="100%";detail.append(img)}
               else detail.append(text("pre",r.text));
             }),button(tr("Speichern"),"download",async()=>{
               const target=await pick("save",tr("Anhang speichern"),[],file);
               if(target)await api("pstSave",{...base,id:v.id,index,target});
             })));detail.hidden=false;
           }),detail);list.append(row);
         }
         offset=r.next;if(!offset)index++;
       }while(index<dirs.length&&list.children.length<80);
       status.textContent=list.children.length+" "+tr("Nachrichten")+(errors?" · "+errors+" "+tr("nicht lesbar"):"");
       next.hidden=index>=dirs.length;
     };await more();
   }
   const next=button(tr("Weitere laden"),"plus",()=>more());
   async function copyItems(whole){
     const ids=whole?[]:[...choices],target=+dest.value,folder=+select.value;
     if(whole){
       if(!folder)throw Error(tr("Bitte einen einzelnen Quellordner auswählen."));
       let offset=0;do{
         const r=await api("pstRows",{...base,folder,offset});
         if(r.errors)throw Error(tr("Ordner nicht vollständig lesbar. Bitte einzeln auswählen."));
         ids.push(...r.items.map(m=>m.id));offset=r.next;
       }while(offset&&box.isConnected);
     }
     if(!target||!ids.length)throw Error(tr("Nachrichten und Zielordner auswählen."));
     if(!await Planning133.confirmText(tr("Auswahl kopieren"),ids.length+" → "+dest.selectedOptions[0].text+"\n"+tr("Nur Klartext und Dateianhänge. Die PST bleibt unverändert. Im IMAP-Postfach wird die Kopie hochgeladen."),tr("Kopieren")))return;
     let count=0,failed=0;for(const id of ids){if(!box.isConnected||AppLock.locked)break;
       try{if(await api("pstCopy",{...base,id,dest:target,confirmed:true}))count++}catch{failed++}
       status.textContent=count+" "+tr("kopiert")+" · "+failed+" "+tr("Fehler");
     }
     notify(count+" "+tr("Nachrichten"));await snap();folders();
   }
   const copy=button(tr("Auswahl kopieren"),"copy",()=>copyItems(false));
   box.append(button(tr("Ganzen Ordner kopieren"),"folder",()=>copyItems(true)));
   box.append(button(tr("Suchen"),"search",load),button(tr("Alle geladenen auswählen"),"tasks",()=>{for(const c of list.querySelectorAll("input")){c.checked=true;c.onchange()}}),copy,status,list,next);
   select.onchange=wrap(load);modal(name(path)+" · "+tr("Schreibgeschützt"),box);await load();
 }
 return {add,entries};
})();
