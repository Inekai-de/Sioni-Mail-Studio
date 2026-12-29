"use strict";
const Minutes125 = (() => {
  function documentFor(text){
    return '<!doctype html><html lang="'+esc(I18n.code)+'"><head><meta charset="utf-8">'+
      '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; base-uri \'none\'; form-action \'none\'">'+
      '<title>'+esc(tr("Ergebnisprotokoll"))+'</title><style>@page{size:A4;margin:19mm}body{max-width:176mm;margin:0 auto;color:#1a2934;font:11pt/1.5 "Segoe UI",sans-serif}h1{font-size:20pt;color:#195578;border-bottom:1pt solid #5685a4;padding-bottom:8pt}main{white-space:pre-wrap;overflow-wrap:anywhere;widows:3;orphans:3}@media screen{body{padding:10mm}}</style></head>'+
      '<body><h1>'+esc(tr("Ergebnisprotokoll"))+'</h1><main>'+esc(text)+'</main></body></html>';
  }
  function install(tools,item,current,save){
    const action=button(tr("Ergebnisprotokoll"),"edit",async()=>{
      await save();
      if(!tools.isConnected || AppLock.locked || tools.querySelector(".minutes-editor")) return;
      const data=current(),panel=document.createElement("section"),textbox=document.createElement("textarea");
      panel.className="minutes-editor";textbox.className="minutes-text";textbox.rows=9;
      textbox.setAttribute("aria-label",tr("Ergebnisprotokoll"));
      // The export starts without private notes, attendees or addresses.
      const fields=[item.title,dateTime(item.start)+(item.end?" – "+dateTime(item.end):""),item.location].filter(Boolean);
      textbox.value=data.minutes??(fields.join("\n")+"\n\n"+tr("Ergebnisse")+"\n\n"+(data.tasks.length?tr("Aufgaben")+"\n"+data.tasks.map(t=>(t.done?"✓ ":"○ ")+t.title+(t.due?" · "+t.due:"")).join("\n"):""));
      const info=document.createElement("small");info.className="dialog-detail";
      info.textContent=tr("Nur der sichtbare Text wird übernommen. Prüfe ihn vor der Weitergabe.");
      const row=document.createElement("div");row.className="toolrow";
      const draft=async(pdf)=>{
        if(AppLock.locked||!textbox.isConnected||!textbox.value.trim())return;
        const text=textbox.value.trim();
        await call("window",pdf?{mode:"print",seed:{calendar:{minutesText:text}}}:
          {mode:"compose",seed:{type:"new",subject:tr("Ergebnisprotokoll")+" · "+item.title,text}});
      };
      row.append(button(tr("Protokoll speichern"),"save",()=>save(),"minutes-save"));
      if(data.notes.trim())row.append(button(tr("Private Notizen übernehmen"),"plus",e=>{
        textbox.value=textbox.value.trimEnd()+"\n\n"+current().notes; e.target.closest("button").hidden=true;
      }));
      row.append(button(tr("Druckansicht und PDF"),"print",()=>draft(true)),button(tr("Als E-Mail öffnen"),"mail",()=>draft(false)));
      panel.append(info,textbox,row);
      action.hidden=true;tools.append(panel);textbox.focus();
    },"minutes-open");
    tools.append(action);
  }
  return {install,documentFor};
})();
const Support125=(()=>{
  function field(name,node){
    const label=document.createElement("label");label.className="field";label.append(tr(name),node);return label;
  }
  function option(name,id){
    const label=document.createElement("label"),box=document.createElement("input");
    label.className="check";box.type="checkbox";box.id=id;label.append(box,tr(name));return label;
  }
  function open(feedback){
    const panel=document.createElement("div"),target=document.createElement("input"),topic=document.createElement("input"),
      note=document.createElement("textarea"),type=document.createElement("select"),details=document.createElement("pre"),file=document.createElement("small");
    panel.className="support-editor";
    const title=feedback?tr("Feedback geben"):tr("Support kontaktieren");
    target.id="support-target";target.type="email";target.required=true;target.value=state.prefs.support_contact||"";
    type.id="support-kind";
    for(const key of (feedback?["Verbesserung vorschlagen","Fehler melden","Sonstiges"]:["Frage zur Bedienung","Technisches Problem","Sonstiges"]))
      type.add(new Option(tr(key),tr(key)));
    const remember=option("Adresse für Support und Feedback merken","support-remember");
    remember.firstChild.checked=!!target.value;
    topic.id="support-topic";topic.required=true;note.rows=5;note.required=true;note.id="support-text";
    panel.append(field("Empfänger",target),remember,field("Anliegen",type),field("Betreff",topic),field("Beschreibung",note));
    const consent=option("Technische Angaben einfügen","support-diagnostics");
    const diagnostic=["Sioni Mail Studio "+state.version,"Windows x64 · WebView2",tr("Sprache")+" · "+I18n.code,
       tr("Fenstergröße")+" · "+innerWidth+" × "+innerHeight+" · "+Math.round(devicePixelRatio*100)+" %",
       tr("Offline arbeiten")+" · "+tr(state.prefs.work_offline?"Ja":"Nein")].join("\n");
    details.hidden=true;details.textContent=diagnostic;
    consent.firstChild.onchange=()=>details.hidden=!consent.firstChild.checked;
    panel.append(consent,details);
    let path="";
    const files=document.createElement("div");files.className="toolrow";
    const upload=button(tr("Screenshot anhängen"),"attachment",async()=>{
      const selected=await pick("file",tr("Screenshot anhängen"),["png","jpg","jpeg","webp"]);
      if(!selected||!panel.isConnected)return;
      if(!/[.](png|jpe?g|webp)$/i.test(selected))throw Error(tr("Bitte eine Bilddatei auswählen."));
      path=selected;file.textContent=path.split(/[\\/]/).pop();remove.hidden=false;
    });
    const remove=ib(tr("Entfernen"),"trash",()=>{path=file.textContent="";remove.hidden=true;});
    remove.hidden=true;file.className="support-shot";files.append(upload,file,remove);
    const info=document.createElement("p");info.className="dialog-detail";info.textContent=tr("Prüfe den Screenshot auf private Daten. Du sendest die Nachricht selbst im Schreibfenster.");
    panel.append(files,info);
    modal(title,panel,async()=>{
      const address=target.value.trim();
      if(!address||!target.checkValidity())throw Error(tr("Bitte eine gültige E-Mail-Adresse eingeben."));
      if(!topic.value.trim()||!note.value.trim())throw Error(tr("Bitte Betreff und Beschreibung eingeben."));
      const preference=remember.firstChild.checked?address:"";
      if((state.prefs.support_contact||"")!==preference){
        await call("setting",{key:"support_contact",value:preference});state.prefs.support_contact=preference;
      }
      if(!panel.isConnected||AppLock.locked)return false;
      await call("window",{mode:"compose",seed:{type:"new",to:address,subject:"Sioni Mail Studio · "+type.value+" · "+topic.value.trim(),
         text:note.value.trim()+(consent.firstChild.checked?"\n\n"+diagnostic:""),...(path?{supportShot:path}:{})}});
    },tr("Entwurf öffnen"));
  }
  function buttons(header){
    header.append(button(tr("Support kontaktieren"),"mail",()=>open(false),"support-contact"),
      button(tr("Feedback geben"),"edit",()=>open(true),"support-feedback"));
  }
  return {buttons};
})();

const SwipeMail=(()=>{
  // Opt in per direction. Leave mouse dragging and vertical scrolling alone.
  const bindings=new WeakMap();
  const labels={off:"Aus",archive:"Archivieren",read:"Gelesen / ungelesen",trash:"In den Papierkorb verschieben"};
  const options=()=>state.prefs.swipe_actions||{left:"off",right:"off"};
  function settings(view,group,setPref){
    const panel=group(view,tr("Wischgesten"),tr("Mit dem Finger auf einer einzelnen Mail wischen. Nach oben und unten scrollst du wie bisher."),"mail");
    const fields=document.createElement("div");fields.className="fields2";panel.append(fields);
    for(const [side,name] of [["left","Nach links"],["right","Nach rechts"]]){
      const label=document.createElement("label"),select=document.createElement("select");
      label.className="field";label.append(tr(name),select);select.id="swipe-"+side;
      for(const [op,title] of Object.entries(labels))select.add(new Option(tr(title),op));
      select.value=options()[side];fields.append(label);
      select.onchange=wrap(async()=>{
        const all=[...fields.querySelectorAll("select")];for(const c of all)c.disabled=true;
        try{await setPref("swipe_actions",{...options(),[side]:select.value});}
        finally{for(const c of all)c.disabled=false;select.value=options()[side];}
      });
    }
  }
  function bind(row,message){
    const enabled=Object.values(options()).some(v=>v!=="off") && !Deletion.active &&
      !["outbox","drafts","trash"].includes(message.folder_kind) && !(message.thread_count>1);
    row.classList.toggle("mail-swipe",enabled);
    const previous=bindings.get(row);
    if(previous){previous.update(enabled?message:null);return;}
    if(!enabled)return;
    let m=message,gesture=null,ignoreUntil=0,busy=false;
    const valid=()=>m && row.isConnected && Number(row.dataset.mid)===m.id &&
      !Deletion.active && state.checked.size<=1 && !AppLock.locked && !document.querySelector("dialog[open]");
    function clear(){
      gesture=null;row.removeAttribute("data-swipe");row.classList.remove("swipe-ready","swipe-right");
    }
    bindings.set(row,{update(value){if(value?.id!==m?.id)clear();m=value;}});
    row.addEventListener("pointerdown",e=>{
      if(e.pointerType!=="touch" || busy || !valid() || e.target.closest(".row-star,input,a"))return;
      if(!e.isPrimary){clear();return;}
      gesture={id:e.pointerId,x:e.clientX,y:e.clientY,limit:Math.min(110,Math.max(58,row.clientWidth*.22)),m:m.id};
      try{row.setPointerCapture(e.pointerId);}catch{}
    });
    function move(e){
      if(!gesture || gesture.id!==e.pointerId)return;
      if(!valid() || gesture.m!==m.id){clear();return;}
      const dx=e.clientX-gesture.x,dy=Math.abs(e.clientY-gesture.y);
      if(dy>12 && dy>Math.abs(dx)*.65){clear();return;}
      if(Math.abs(dx)<10){row.removeAttribute("data-swipe");return;}
      const op=options()[dx<0?"left":"right"];
      ignoreUntil=performance.now()+500;
      if(!labels[op]||op==="off"||(op==="archive" && m.folder_kind==="archive")){row.removeAttribute("data-swipe");return;}
      const ready=Math.abs(dx)>=gesture.limit;
      row.dataset.swipe=tr(op==="read"?(m.unread?"Als gelesen markieren":"Als ungelesen markieren"):labels[op]);
      row.classList.toggle("swipe-right",dx>0);row.classList.toggle("swipe-ready",ready);
      if(ready)return op;
    }
    row.addEventListener("pointermove",move);
    row.addEventListener("pointerup",e=>{
      if(!gesture||gesture.id!==e.pointerId)return;
      const op=move(e);clear();
      if(!op || !valid() || busy)return;
      const mid=m.id,unread=!!m.unread;busy=true;
      const list=row.closest(".rows");
      const run=op==="trash"?()=>Deletion.selected(false,[mid]):async()=>{
        await mailAction(op,op==="read"?unread:null,[mid]);
        if(list?.isConnected && !AppLock.locked && state.page==="mail"){
          await snap();
          if(list.isConnected){folders();status();await loadList(false);}
        }
      };
      Promise.resolve().then(run).catch(showError).finally(()=>{busy=false;});
    });
    for(const evt of ["lostpointercapture","pointercancel","dragstart"])row.addEventListener(evt,clear);
    row.addEventListener("click",e=>{
      if(e.detail && performance.now()<ignoreUntil){e.stopImmediatePropagation();e.preventDefault();}
    },true);
  }
  return {settings,bind};
})();
