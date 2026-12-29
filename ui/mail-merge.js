"use strict";
const MailMerge = (() => {
  const pattern = /\{\{\s*([^{}]+?)\s*\}\}/giu;
  const hasFields = data => [data.subject,data.text].some(v=>String(v||"").match(pattern));
  const key = email => email.trim().toLowerCase();
  const element = (tag, cls="", text="") => {
    const node=document.createElement(tag);
    if(cls) node.className=cls;
    node.textContent=text;
    return node;
  };
  function field(text,control) {
    const label=element("label","field",text);
    label.append(control);
    return label;
  }

  // The format and inline image CIDs come from RichMail. Substitute only
  // text nodes, never HTML attributes, link targets or CSS.
  function personalize(data,recipient) {
    const email=recipient.email;
    const name=String(recipient.name||"").replace(/[\x00-\x1f]+/g," ").trim() || email;
    const first=(name.split(",")[1]?.trim() || name).split(/\s+/)[0];
    const fields={name,vorname:first,...recipient.values,"e-mail":email};
    const fill=value=>String(value||"").replace(pattern,(raw,k)=>Object.hasOwn(fields,k.toLowerCase())?fields[k.toLowerCase()]:raw);
    const letter={to:email,subject:fill(data.subject),text:fill(data.text),html:data.html||""};
    if(letter.html && letter.html.match(pattern)) {
      const t=element("template");
      t.innerHTML=letter.html;
      const walker=document.createTreeWalker(t.content,NodeFilter.SHOW_TEXT);
      while(walker.nextNode()) walker.currentNode.data=fill(walker.currentNode.data);
      letter.html=t.innerHTML;
    }
    return letter;
  }

  async function open(data,commit) {
    if(data.cc || data.bcc || data.calendar || data.is_reply || data.in_reply_to || data.references)
      throw Error(tr("Für Serienmails bitte eine neue Nachricht ohne Cc und Bcc verwenden."));
    const sender=state.accounts.find(account=>account.id===data.account_id);
    if(!sender) throw Error(tr("Bitte zuerst ein E-Mail-Konto einrichten."));
    if(!sender.enabled) throw Error(tr("Dieses Absenderkonto ist deaktiviert."));
    const [contacts,groups,initial]=await Promise.all([
      call("contactDirectory"),call("contactLists"),call("mailMergeRecipients",{to:data.to})
    ]);
    const people=new Map(), selected=new Set(), sources=new Map((data.policy_lists||[]).map(g=>[g.id,g]));
    function include(person) {
      const email=person.email.trim(), id=key(email);
      const old=people.get(id);
      if(!old || !old.name || key(old.name)===id)
        people.set(id,{email,name:person.name||old?.name||""});
      return id;
    }
    initial.forEach(person=>selected.add(include(person)));
    contacts.forEach(include);
    const lists=groups.filter(g=>g.members.length).map(g=>({
      group:g,name:g.name,detail:tr("Kontaktliste · ")+g.members.length,
      ids:[...new Set(g.members.map(email=>include({email})))]
    }));
    const rows=[...lists,...Array.from(people,([id,p])=>({
      name:p.name||p.email,detail:p.email,ids:[id]
    }))];
    const body=element("div","recipient-book");
    const find=element("input"), list=element("div","recipient-book-options"), count=element("small");
    find.type="search";
    count.setAttribute("role","status");
    let limit=80;
    const more=button(tr("Weitere anzeigen"),"chevron_down",()=>{limit+=80;render();});
    body.append(element("p","dialog-detail",tr("Platzhalter für Betreff und Text")+" · {{Vorname}}, {{Name}}, {{E-Mail}}"),
      field(tr("Kontakte und Listen suchen"),find),list,more,count);
    function summary() {
      count.textContent=tr("Einzelne Nachrichten · {n}",{n:selected.size});
    }
    function render() {
      const filter=find.value.toLowerCase().trim();
      const matches=rows.filter(o=>(o.name+" "+o.detail).toLowerCase().includes(filter));
      const controls=[];
      list.replaceChildren();
      function refresh() {
        for(const [check,ids] of controls) {
          check.checked=ids.every(id=>selected.has(id));
          check.indeterminate=!check.checked && ids.some(id=>selected.has(id));
        }
        summary();
      }
      for(const row of matches.slice(0,limit)) {
        const label=element("label","check"), check=element("input"), info=element("span");
        check.type="checkbox";
        check.onchange=()=>{
          for(const id of row.ids) check.checked ? selected.add(id) : selected.delete(id);
          if(row.group){
            const g=row.group;
            if(check.checked)sources.set(g.id,{id:g.id,name:g.name,kind:g.kind,baseline:g.members,selected:row.ids});
            else sources.delete(g.id);
          }
          refresh();
        };
        controls.push([check,row.ids]);
        info.append(element("strong","",row.name));
        if(row.name!==row.detail) info.append(element("small","",row.detail));
        label.append(check,info);
        list.append(label);
      }
      if(!matches.length) list.append(element("small","",tr("Keine Treffer")));
      more.hidden=matches.length<=limit;
      refresh();
    }
    find.oninput=()=>{limit=80;render();};
    const file=element("input");file.type="file";file.accept=".csv,.xlsx";
    file.onchange=wrap(async()=>{if(!file.files.length)return;const source=file.files[0];file.value="";await Studio16.sheet(source,recipients=>{
      if(!recipients.length)throw Error("Keine Empfänger.");
      preview({...data,policy_lists:[]},sender,recipients,commit,choose)});
    });
    body.prepend(field("Alternativ nur Datei verwenden · CSV / XLSX · Spalte E-Mail und {{Spaltenname}}",file));
    function choose() {
      render();
      modal(tr("Serienmail"),body,()=>{
        if(!selected.size) throw Error(tr("Bitte einen Empfänger angeben."));
        data.policy_lists=[...sources.values()].filter(g=>g.selected.some(id=>selected.has(id)));
        preview(data,sender,Array.from(selected,id=>people.get(id)),commit,choose);
      },tr("Vorschau"));
    }
    choose();
  }

  function preview(data,sender,people,commit,back) {
    const panel=element("div","recipient-book"), recipient=element("select");
    const subject=element("strong"), text=element("div","recipient-book-options");
    text.style.whiteSpace="pre-wrap";
    text.style.overflowWrap=subject.style.overflowWrap="anywhere";
    const count=people.length;
    people.forEach((person,i)=>recipient.add(new Option((i+1)+" / "+count+" · "+person.email,i)));
    recipient.onchange=()=>{
      const letter=personalize(data,people[recipient.selectedIndex]);
      subject.textContent=letter.subject;
      text.textContent=letter.text;
    };
    recipient.onchange();
    const send=element("input"), confirm=element("label","check");
    send.type="checkbox";
    confirm.append(send,tr("Ich möchte alle {n} Nachrichten einzeln über den Postausgang versenden.",{n:count}));
    const status=element("small");
    status.setAttribute("role","status");
    panel.append(element("strong","",tr("Von")+" · "+sender.email),
      field(tr("Textvorschau pro Empfänger"),recipient),subject,text,
      element("small","",tr("Anhänge · {n}   Bilder · {m}",{n:data.files.length,m:data.inline_images?.length||0})),
      button(tr("Empfänger ändern"),"contacts",back),confirm,status);
    const problems=[],bad=new Set();
    const required=Array.from((data.subject+" "+data.text).matchAll(pattern),m=>m[1].toLowerCase());
    people.forEach((v,i)=>{
      const fields={name:v.name,vorname:v.name,...v.values,"e-mail":v.email};
      for(const key of required)if(!Object.hasOwn(fields,key)||!String(fields[key]||"").trim())bad.add(i),problems.push("Zeile "+(v.line||i+1)+" · "+key);
    });
    if(problems.length){let pos=0;const indices=[...bad];panel.append(button("Nächste fehlerhafte Zeile","search",()=>{recipient.selectedIndex=indices[pos++%indices.length];recipient.onchange();subject.textContent="Zeile "+(people[recipient.selectedIndex].line||recipient.selectedIndex+1)+" · "+subject.textContent}));panel.append(element("p","",problems.length+" fehlende Werte · "+problems.join(", ")));send.disabled=true}
    panel.append(button("Testmail an "+sender.email,"mail",async()=>{
      const v=personalize(data,people[recipient.selectedIndex]);
      if(await Planning133.confirmText("Testmail",sender.email+" · "+v.subject,"Test senden"))
        await commit({sample17:true,token:crypto.randomUUID(),action:"queue",confirmed:true,letters:[{...v,to:sender.email,subject:"[Test] "+v.subject}],delay:Number(state.prefs.undo_seconds??10)});
    }));
    const individual=people.some(p=>Object.hasOwn(p.values||{},"dateiname"));
    let directory24="",checked25=false;
    const report=element("div"),only=element("input"),label=element("label"),summary=element("strong");
    only.type="checkbox";label.append(only," Nur Fehler");
    let results=[];
    function review25(){
      const issues=people.map((person,i)=>[bad.has(i)?"Pflichtfeld fehlt":"",results[i]?.error].filter(Boolean).join(" · "));
      const count=issues.filter(Boolean).length;
      summary.textContent=people.length+" Personen · "+count+" fehlerhafte Zeilen";
      report.replaceChildren();
      people.forEach((v,i)=>{if(!only.checked||issues[i])report.append(element("p","","Zeile "+(v.line||i+1)+" · "+v.email+" · "+(v.values?.dateiname||"")+" "+(issues[i]||(results[i]?results[i].bytes+" B":""))))});
      checked25=!count&&(!individual||results.length===people.length)
    }
    only.onchange=review25;review25();
    if(individual){
      send.disabled=true;send.checked=false;
      const folder=element("small");
      panel.append(button("Ordner für persönliche Anlagen wählen","folder",async()=>{
        const chosen=await pick("directory","Ordner der persönlichen Anlagen wählen");if(!chosen)return;
        directory24=chosen;folder.textContent=directory24;results=[];review25();
        const data=await call("mailMerge",{action:"preview25",directory24,letters:people.map(p=>({file24:p.values?.dateiname||""}))});
        if(directory24===chosen){results=data;review25()}
      }),folder,element("strong","","Spalte Dateiname · nur Einzelentwürfe"));
    }
    panel.append(summary,label,report);
    const token=crypto.randomUUID();
    modal(tr("Serienmail"),panel,async()=>{
      if(!checked25)throw Error("Bitte erst alle Zuordnungen und Pflichtfelder prüfen.");
      const queue=send.checked;
      const dlg=$("#dialog"), blockCancel=e=>e.preventDefault();
      dlg.addEventListener("cancel",blockCancel);
      const close=[$("#dialog .close"),$("#dialog .cancel")];
      close.forEach(b=>b.disabled=true);
      panel.inert=true;
      status.textContent=tr("Nachrichten werden vorbereitet …");
      try {
        if(individual&&!directory24)throw Error("Bitte den Ordner für die persönlichen Anlagen wählen.");
        const letters=people.map(person=>({...personalize(data,person),file24:individual?person.values?.dateiname:""}));
        await commit({token,directory24,action:queue?"queue":"draft",confirmed:queue,letters,
          delay:Number(state.prefs.undo_seconds??10)});
      } finally {
        status.textContent="";
        panel.inert=false;
        close.forEach(b=>b.disabled=false);
        dlg.removeEventListener("cancel",blockCancel);
      }
    },tr("Einzelentwürfe speichern"));
    send.onchange=()=>{$("#dialog .submit").textContent=send.checked
      ? tr("Einzeln senden") : tr("Einzelentwürfe speichern");};
  }

  return {open,hasFields};
})();
