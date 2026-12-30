"use strict";
const RecipientPicker = (() => {
  const fields = ["c-to","c-cc","c-bcc"];
  const labels = I18n.table(() => ([I18n.translate("An"),I18n.translate("Cc"),I18n.translate("Bcc")]));
  const fold = value => String(value || "").normalize("NFD").replace(/\p{M}/gu,"").toLocaleLowerCase(I18n.locale);
  const normalized = value => (String(value).match(/<([^<>]+)>\s*$/)?.[1] || value).trim().toLowerCase();
  let contacts = [], pending = null, groupsIndex=[], refreshLists=()=>{};
  function inserted(group,members){
    if(!group || !members.length)return;
    document.dispatchEvent(new CustomEvent("sioni-list-inserted",{detail:{
      id:group.id,name:group.name,baseline:group.members.slice(),kind:group.kind || "neutral",members:members.map(normalized)
    }}));
  }

  function reload() {
    if (!pending) {
      pending = Promise.all([call("contactDirectory"),call("contactLists").catch(()=>[])])
      .then(([rows,lists])=>{
        groupsIndex=lists.filter(g=>g.members.length).map(g=>({...g,key:fold(g.name),addr:"",isGroup:true}));
        contacts = rows.map(c=>({...c, key:fold(c.name), addr:fold(c.email)}));
      }).finally(()=>{ pending=null; });
    }
    return pending;
  }

  // Separators inside a quoted contact name or an angle address belong to that mailbox.
  function spans(value) {
    const parts = [];
    let start=0, quoted=false, escaped=false, angled=false;
    for (let i=0; i<=value.length; i++) {
      const c=value[i];
      if (i === value.length || (!quoted && !angled && (c === ";" || c === ","))) {
        parts.push({start,end:i,raw:value.slice(start,i)}); start=i+1;
      } else if (escaped) escaped=false;
      else if (quoted && c === "\\") escaped=true;
      else if (c === '"') quoted=!quoted;
      else if (!quoted && c === "<") angled=true;
      else if (!quoted && c === ">") angled=false;
    }
    return parts;
  }
  function mailbox(c) {
    const name=(c.name || "").replace(/[\r\n\x00-\x1f]/g," ").trim();
    if (!name || name.toLowerCase() === c.email.toLowerCase()) return c.email;
    return '"' + name.replace(/(["\\])/g,"\\$1") + '" <' + c.email + '>';
  }
  function used(skip, span) {
    const out=new Set();
    for (const key of fields) {
      const field=document.getElementById(key);
      for (const part of spans(field.value)) {
        if (field === skip && part.start === span?.start) continue;
        if (part.raw.trim()) out.add(normalized(part.raw));
      }
    }
    return out;
  }
  function score(c, q) {
    if (c.addr === q || c.key === q) return 0;
    if (c.key.startsWith(q) || c.addr.startsWith(q)) return 1;
    if (c.key.split(/[\s,.-]+/u).some(w=>w.startsWith(q))) return 2;
    return c.key.includes(q) || c.addr.includes(q) ? 3 : 4;
  }

  function attach(input) {
    const list=document.createElement("div");
    list.className="recipient-suggestions"; list.id=input.id+"-suggestions"; list.hidden=true;
    list.setAttribute("role","listbox"); list.setAttribute("aria-label",I18n.translate("Passende Kontakte"));
    input.after(list);
    input.setAttribute("role","combobox"); input.setAttribute("aria-autocomplete","list");
    input.setAttribute("aria-controls",list.id); input.setAttribute("aria-expanded","false");
    input.autocomplete="off"; input.spellcheck=false;
    let matches=[], active=-1, composing=false;
    const current=()=>spans(input.value).find(p=>input.selectionStart<=p.end);
    function close() {
      list.hidden=true; input.setAttribute("aria-expanded","false");
      input.removeAttribute("aria-activedescendant"); matches=[]; active=-1;
    }
    function highlight(index) {
      active=index;
      Array.from(list.children).forEach((el,i)=>el.setAttribute("aria-selected",String(i===active)));
      input.setAttribute("aria-activedescendant",list.children[index].id);
      list.children[index].scrollIntoView({block:"nearest"});
    }
    function update(showAll=false) {
      if (document.activeElement !== input || composing || input.selectionStart !== input.selectionEnd) {close(); return;}
      const part=current(), term=fold(part?.raw.trim());
      if (!part || (!term && !showAll) || part.raw.includes("<") && part.raw.includes(">")) {close(); return;}
      const already=used(input,part);
      // Keep the directory order within each rank. Only nine suggestions are displayed.
      const ranks = [[], [], [], []];
      const hidden26=new Set(JSON.parse(localStorage.getItem("skip26:"+state.root)||"[]"));
      for (const contact of contacts) {
        if(hidden26.has(contact.email.toLowerCase()))continue;
        const rank = score(contact, term);
        if (rank < ranks.length && ranks[rank].length < 9 && !already.has(contact.email.toLowerCase())) {
          ranks[rank].push(contact);
        }
        if (ranks[0].length === 9) break;
      }
      if(term)for(const g of groupsIndex){
        const rank=score(g,term);
        if(rank<ranks.length && ranks[rank].length<9)ranks[rank].push(g);
      }
      matches = ranks.flat().slice(0,9);
      if (!matches.length) {close(); return;}
      list.replaceChildren(); list.hidden=false; input.setAttribute("aria-expanded","true");
      for (const [i,c] of matches.entries()) {
        const row=document.createElement("div"), name=document.createElement("strong"), mail=document.createElement("span");
        row.setAttribute("role","option"); row.id=list.id+"-"+i;
        name.textContent=c.name || c.email;
        mail.textContent=c.isGroup ? tr("Kontaktliste · ")+c.members.length : c.email;
        row.append(name); if(name.textContent!==mail.textContent)row.append(mail);
        row.onpointerdown=e=>e.preventDefault();
        if(!c.isGroup){
          const hide=ib("Nicht mehr vorschlagen","close",()=>{});
          hide.onpointerdown=e=>e.preventDefault();
          hide.onclick=e=>{e.stopPropagation();hidden26.add(c.email.toLowerCase());localStorage.setItem("skip26:"+state.root,JSON.stringify([...hidden26]));update(showAll)};
          row.append(hide);
        }
        row.onclick=()=>choose(i); list.append(row);
      }
      highlight(0);
    }
    function choose(i) {
      const c=matches[i], p=current();
      if (!p || !c) return false;
      const left=input.value.slice(0,p.start)+(/^\s*/.exec(p.raw)[0] || (p.start ? " " : ""));
      const right=input.value.slice(p.end);
      let entry,added;
      if(c.isGroup){
        // Only a deliberate choice can expand a list. A blur never performs bulk insertion.
        const already=used(input,p);
        const members=c.members.filter(v=>!already.has(normalized(v)));
        if(input.id==="c-bcc" || !members.length){
          input.value=spans(input.value).filter(part=>part.start!==p.start).map(part=>part.raw.trim()).filter(Boolean).join(", ");
          input.dispatchEvent(new Event("input",{bubbles:true}));
          if(input.id==="c-bcc"){
            insertGroup(c.members,true,false,c);
            input.focus();
          }
          close();return true;
        }
        entry=members.join(", ");
        added=members;
      }else entry=mailbox(c);
      const insert=left+entry+(right ? "" : ", ");
      input.value=insert+right;
      const pos=right ? insert.length+(/^[,;]\s*/.exec(right)?.[0].length || 0) : insert.length;
      input.setSelectionRange(pos,pos);
      input.dispatchEvent(new Event("input",{bubbles:true})); close();
      if(added)inserted(c,added);
      return true;
    }
    input.addEventListener("input",()=>update());
    input.addEventListener("click",()=>update());
    input.addEventListener("compositionstart",()=>{composing=true;close();});
    input.addEventListener("compositionend",()=>{composing=false;update();});
    input.addEventListener("keydown",e=>{
      if (e.isComposing || composing || e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key==="Escape" && !list.hidden) {e.preventDefault();e.stopPropagation();close();return;}
      if (e.key==="ArrowDown" || e.key==="ArrowUp") {
        if (list.hidden) { update(true); if (list.hidden) return; }
        else highlight((active+(e.key==="ArrowDown" ? 1 : -1)+matches.length)%matches.length);
        e.preventDefault(); return;
      }
      if (!list.hidden && !e.shiftKey && (e.key==="Enter" || e.key==="Tab")) {
        if (e.key==="Enter") {e.preventDefault();e.stopPropagation();}
        choose(active); return;
      }
      if (["ArrowLeft","ArrowRight","Home","End"].includes(e.key)) close();
    });
    input.addEventListener("blur",()=>{
      close();
      const all = used(input);
      let changed=false;
      const value=input.value;
      const resolved=spans(value).map(p=>{
        const term=fold(p.raw.trim());
        if (!term || term.includes("@") || groupsIndex.some(g=>g.key===term)) return p.raw;
        const exact=contacts.filter(c=>c.key === term);
        if (exact.length!==1 || all.has(exact[0].email.toLowerCase())) return p.raw;
        all.add(exact[0].email.toLowerCase()); changed=true;
        return (/^\s*/.exec(p.raw)[0])+mailbox(exact[0]);
      });
      if (changed) {
        const parts=spans(value); input.value=parts.map((p,i)=>resolved[i]+(value[p.end] || "")).join("");
        input.dispatchEvent(new Event("input",{bubbles:true}));
      }
    });
    return ()=>update();
  }

  // Advice is local to this composer. Never put contact names or blind
  // recipients into message content, visible fields or a server lookup.
  function guidance(inputs,account){
    const box=document.createElement("div");
    box.className="recipient-guidance";box.hidden=true;box.setAttribute("role","status");
    inputs[2].closest(".recipient-row").after(box);
    let lists=[],byName=new Map(),byAddress=new Map(),generation=0,timer;
    const key=name=>fold(name).trim().replace(/\s+/g," ");
    const valid=addr=>/^[^\s@<>]+@[^\s@<>]+$/.test(addr);
    function draw(){
      box.replaceChildren();box.hidden=true;
      if(AppLock.locked || !box.isConnected)return;
      const sender=state.accounts.find(a=>a.id===Number(account.value))?.email?.toLowerCase();
      const visible=new Set(),seen=new Set();
      function warn(label,el,start,end){
        if(seen.has(label)||seen.size>=3)return;
        seen.add(label);
        box.append(button(label,"edit",()=>{el.focus();el.setSelectionRange(start,end);}));
      }
      for(const field of inputs){
        for(const part of spans(field.value)){
          const address=normalized(part.raw);
          if(!valid(address)||address===sender)continue;
          if(field!==inputs[2])visible.add(address);
          const display=part.raw.match(/^\s*(.*?)\s*<[^<>]+>\s*$/)?.[1]?.replace(/^"|"$/g,"").trim()||"";
          const listed=display && byName.get(key(display));
          const matches=byName.get(byAddress.get(address));
          if((listed && !listed.has(address)) || (valid(display) && display.toLowerCase()!==address)){
            warn(tr("Anzeigename und Adresse prüfen · {name} · {address}",{name:display,address}),field,part.start,part.end);
          }else if(matches?.size>1){
            warn(tr("Mehrere Adressen für denselben Namen · {address}",{address}),field,part.start,part.end);
          }
        }
      }
      if(visible.size>=3){
        const group=lists.find(g=>g.members.length>=3&&g.members.length<=visible.size&&g.members.every(addr=>visible.has(addr)));
        if(group)warn(tr("Alle Adressen der Gruppe „{name}“ sind sichtbar. Bcc prüfen.",{name:group.name}),inputs[2],0,0);
      }
      box.hidden=!box.childElementCount;
    }
    function refresh(){
      const run=++generation;
      reload().then(()=>{
        if(run!==generation||!box.isConnected||AppLock.locked)return;
        lists=groupsIndex.map(g=>({name:g.name,members:[...new Set(g.members.map(normalized).filter(addr=>valid(addr)))]}));
        byName=new Map();byAddress=new Map();
        for(const contact of contacts){
          const name=key(contact.name),address=normalized(contact.email);
          if(!name||name===address||name.length<3)continue;
          if(!byName.has(name))byName.set(name,new Set());
          byName.get(name).add(address);byAddress.set(address,name);
        }
        draw();
      }).catch(()=>{box.hidden=true;});
    }
    for(const input of inputs)input.addEventListener("input",()=>{
      box.hidden=true;clearTimeout(timer);timer=setTimeout(draw,160);
    });
    account.addEventListener("change",draw);
    window.addEventListener("focus",refresh);
    refreshLists=()=>{
      // A save may finish during a pending directory lookup. Always reload after it.
      if(pending)pending.then(refresh,refresh);else refresh();
    };
    refresh();
  }
  function install() {
    const refresh=fields.map(key=>attach(document.getElementById(key)));
    const account=$("#c-account"), to=$("#c-to"), cc=$("#c-cc");
    const self=()=>state.accounts.find(a=>a.id===Number(account.value))?.email || "";
    const visible=()=>[...spans(to.value), ...spans(cc.value)].map(part=>part.raw.trim()).filter(Boolean);
    let ownCopy="";
    const hide=button(tr("Adressen verbergen"),"shield",()=>{
      if (!self()) return;
      insertGroup(visible(),true);
      ownCopy=self();
    });
    hide.id="c-hide-addresses";
    hide.title=tr("An und Cc nach Bcc verschieben und die eigene Adresse in An eintragen.");
    const row=$("#c-bcc").closest(".recipient-row");
    row.classList.add("recipient-private");
    row.append(hide);
    function refreshButton() {
      const sender=self();
      hide.disabled=!sender || !visible().some(value=>normalized(value)!==normalized(sender));
    }
    to.addEventListener("input",()=>{ownCopy=""; refreshButton();});
    cc.addEventListener("input",refreshButton);
    account.addEventListener("change",()=>{
      // Follow the sender only while the automatically supplied self-address is untouched.
      if (ownCopy && to.value===ownCopy && self()) {
        to.value="";
        insertGroup([],true);
        ownCopy=self();
      }
      refreshButton();
    });
    refreshButton();
    function refreshDirectory() {
      reload().then(()=>refresh.forEach(fn=>fn())).catch(e=>console.debug(I18n.translate("Kontakte"),e.message));
    }
    refreshDirectory(); window.addEventListener("focus",refreshDirectory);
    guidance(fields.map(key=>document.getElementById(key)),account);
    MailReceipts.install(account,fields.map(key=>document.getElementById(key)),
      ()=>fields.flatMap(key=>spans(document.getElementById(key).value).map(part=>normalized(part.raw))),
      async()=>{await reload();return contacts.map(c=>c.email.toLowerCase());});
  }

  async function book(targetField="c-to") {
    await reload();
    const groups=groupsIndex;
    const body=document.createElement("div");
    body.className="recipient-book";
    const target=document.createElement("select"), query=document.createElement("input");
    target.id="field"; query.id="contact-filter"; query.type="search";
    for (const [i,k] of fields.entries()) target.add(new Option(document.getElementById(k)?.dataset.roleLabel || labels[i],k));
    target.value=fields.includes(targetField) ? targetField : fields[0];
    for (const [title,control] of [[tr("Einfügen in"),target],[I18n.translate("Kontakte und Listen suchen"),query]]) {
      const label=document.createElement("label"); label.className="field"; label.append(document.createTextNode(title),control); body.append(label);
    }
    const box=document.createElement("div"), info=document.createElement("small");
    box.id="contact-options"; box.className="recipient-book-options"; info.setAttribute("role","status");
    const more=button(I18n.translate("Weitere anzeigen"),"chevron_down",()=>{limit+=80;render();});
    const sender=Number($("#c-account").value);
    if(typeof WorkGraph!=="undefined" && WorkGraph.available(sender)) {
      body.append(button(tr("Firmenverzeichnis"),"contacts",()=>OrgBook.open(sender,{
        field:target.value,
        insert(rows,field){
          if(Number($("#c-account").value)!==sender)throw new Error(tr("Bitte das Absenderkonto prüfen."));
          const dest=document.getElementById(field);
          const entries=rows.map(mailbox);
          if(field==="c-bcc")insertGroup(entries,true,false);
          else{
            const present=used();
            const next=spans(dest.value).map(p=>p.raw.trim()).filter(Boolean);
            for(const addr of entries){
              const key=normalized(addr);
              if(!present.has(key)){next.push(addr);present.add(key);}
            }
            dest.value=next.join(", ");
            dest.dispatchEvent(new Event("input",{bubbles:true}));
          }
          requestAnimationFrame(()=>dest.focus());
        }
      })));
    }
    body.append(box,info,more);
    const options=[
      ...groups.map(g=>({group:g,name:g.name,hint:I18n.translate("Kontaktliste · ")+g.members.length,items:g.members})),
      ...contacts.map(c=>({name:c.name || c.email,hint:c.email,items:[mailbox(c)]}))
    ];
    const selected=new Set();
    let limit=80;
    function render() {
      const q=fold(query.value.trim()), filtered=options.filter(o=>fold(o.name+" "+o.hint).includes(q));
      box.replaceChildren();
      for (const o of filtered.slice(0,limit)) {
        const label=document.createElement("label"), cb=document.createElement("input"), name=document.createElement("strong"), sub=document.createElement("small"), details=document.createElement("span");
        label.className="check"; cb.type="checkbox"; cb.checked=selected.has(o);
        cb.onchange=()=>{if(cb.checked)selected.add(o);else selected.delete(o); count();};
        name.textContent=o.name; sub.textContent=o.hint; details.append(name);
        if(o.name!==o.hint) details.append(sub);
        label.append(cb,details); box.append(label);
      }
      more.hidden=filtered.length<=limit;
      function count() {info.textContent=(filtered.length ? Math.min(limit,filtered.length)+I18n.translate(" von ")+filtered.length : I18n.translate("Keine Treffer"))+" · "+selected.size+I18n.translate(" ausgewählt");}
      count();
    }
    query.oninput=()=>{limit=80;render();};
    render();
    modal(I18n.translate("Adressbuch"),body,()=>{
      const dest=document.getElementById(target.value);
      if (target.value === "c-bcc" && [...selected].some(option => option.group)) {
        insertGroup([...selected].flatMap(option => option.items), true, false);
        for(const o of selected)if(o.group)inserted(o.group,o.items);
        requestAnimationFrame(()=>dest.focus());
        return;
      }
      const present=used();
      const entries=spans(dest.value).map(p=>p.raw.trim()).filter(Boolean);
      const groupsAdded=[];
      for(const o of selected){
        const additions=[];
        for(const addr of o.items) {
          const key=normalized(addr);
          if(!present.has(key)){entries.push(addr);present.add(key);additions.push(addr);}
        }
        if(o.group)groupsAdded.push([o.group,additions]);
      }
      dest.value=entries.join(", ");dest.dispatchEvent(new Event("input",{bubbles:true}));
      for(const [g,members] of groupsAdded)inserted(g,members);
      requestAnimationFrame(()=>dest.focus());
    },I18n.translate("Übernehmen"));
    query.focus();
  }
  function insertGroup(members, privateCopy, copyToSelf = true, source = null) {
    if(source && !members.length){notify(tr("Bitte einen Empfänger angeben."));return;}
    const [to,cc,bcc] = fields.map(key => document.getElementById(key));
    const account = state.accounts.find(a => a.id === Number($("#c-account").value));
    const self = copyToSelf ? account?.email || "" : "";
    const group = new Set(members.map(normalized));
    const values = field => spans(field.value).map(p => p.raw.trim()).filter(Boolean);
    const toValues = values(to), ccValues = values(cc), bccValues = values(bcc);
    let result;
    if (privateCopy) {
      // A group member already in To or Cc must also become a blind recipient.
      const visible = row => !group.has(normalized(row)) && (!self || normalized(row) !== normalized(self));
      const toNext = toValues.filter(visible);
      if (self) toNext.push(self);
      result = [toNext,ccValues.filter(visible),[...bccValues,...members]];
    } else {
      // An address already deliberately hidden stays hidden.
      const already = new Set([...toValues,...bccValues].map(normalized));
      result = [toValues,[...ccValues,...members.filter(v=>!already.has(normalized(v)))],bccValues];
    }
    const seen = new Set();
    [to,cc,bcc].forEach((input,index) => {
      const next = result[index].filter(v => {
        const key = normalized(v);
        if (seen.has(key)) return false;
        seen.add(key); return true;
      }).join(", ");
      if (next === input.value) return;
      input.value = next;
      input.dispatchEvent(new Event("input",{bubbles:true}));
    });
    if(source){
      const inDestination=new Set(values(privateCopy?bcc:cc).map(normalized));
      inserted(source,members.filter(v=>inDestination.has(normalized(v))));
    }
    $("#c-subject").focus();
  }
  async function groups() {
    const lists = await call("contactLists");
    const body = document.createElement("div");
    body.className = "recipient-book";
    const select = document.createElement("select"), field = document.createElement("label");
    select.id = "group-visibility";
    select.add(new Option(tr("Bcc · Adressen verbergen"),"bcc"));
    select.add(new Option(tr("Cc · Adressen für alle sichtbar"),"cc"));
    field.className = "field"; field.append(tr("Gruppe einfügen als"),select);
    const hint = document.createElement("p");
    hint.className = "dialog-detail";hint.setAttribute("aria-live","polite");
    const sender = state.accounts.find(a => a.id === Number($("#c-account").value));
    function describe() {
      hint.textContent = select.value === "cc" ? tr("Alle Empfänger sehen die Adressen im Cc-Feld.") :
        sender ? tr("Deine Adresse {email} steht in An. Die Gruppe erhält eine Blindkopie.",{email:sender.email}) :
          tr("Die Gruppe erhält eine Blindkopie. Wähle vor dem Senden ein Absenderkonto.");
    }
    select.onchange=describe;describe();
    if (lists.length) {
      const choose=document.createElement("label"), subset=document.createElement("input");
      subset.type="checkbox";subset.id="group-subset";choose.className="check";
      choose.append(subset,tr("Mitglieder für diese Nachricht auswählen"));
      body.append(field,hint,choose);
      const list = document.createElement("div");
      list.className = "recipient-book-options";
      for (const group of lists) {
        list.append(menuItem([group.name + " (" + group.members.length.toLocaleString(I18n.locale) + ")", "contacts",
          ()=>{
            const privateCopy=select.value==="bcc";
            if(!group.members.length)throw Error(tr("Bitte einen Empfänger angeben."));
            if(!subset.checked){insertGroup(group.members,privateCopy,true,group);return;}
            const body=document.createElement("div"),options=document.createElement("div");
            body.className="recipient-book";options.className="recipient-book-options";
            const choices=group.members.map(address=>{
              const label=document.createElement("label"),check=document.createElement("input"),text=document.createElement("span");
              check.type="checkbox";check.checked=true;check.value=address;
              label.className="check";text.textContent=address;label.append(check,text);
              options.append(label);return check;
            });
            const count=document.createElement("small");
            const chosen=()=>choices.filter(c=>c.checked).map(c=>c.value);
            function update(){count.textContent=chosen().length+" / "+choices.length+" · "+select.selectedOptions[0].text;}
            const controls=document.createElement("div");
            function markAll(value){choices.forEach(c=>c.checked=value);update();}
            controls.append(button(tr("Alle auswählen"),"check",()=>markAll(true)),button(tr("Auswahl aufheben"),"close",()=>markAll(false)));
            options.onchange=update;update();
            if(choices.length>10){
              const query=document.createElement("input");
              query.type="search";query.placeholder=tr("Suchen");query.ariaLabel=tr("Suchen");
              query.oninput=()=>{
                const term=fold(query.value.trim());
                for(const option of choices)option.parentElement.style.display=fold(option.value).includes(term)?"":"none";
              };
              query.onkeydown=e=>{if(e.key==="Enter")e.preventDefault();};
              body.append(query);
            }
            body.append(controls,options,count);
            modal(group.name,body,()=>{
              const members=chosen();
              if(!members.length)throw Error(tr("Bitte einen Empfänger angeben."));
              insertGroup(members,privateCopy,true,group);
            },tr("Übernehmen"));
          }]));
      }
      body.append(list);
    } else {
      const empty = document.createElement("p");
      empty.textContent = tr("Lege eine Gruppe für Adressen an, an die du regelmäßig schreibst.");
      body.append(empty);
    }
    body.append(button(tr("Neue Kontaktliste"),"plus",()=>MailTools.editList({},RecipientPicker.groups),lists.length ? "" : "primary"));
    modal(tr("E-Mail an eine Gruppe"),body);
  }
  return {install,book,spans,groups,normalized,insertGroup,refreshLists:()=>refreshLists()};
})();
