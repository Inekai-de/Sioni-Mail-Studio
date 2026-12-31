"use strict";

// Profile-local labels. No changes to remote folders, contact data or mail flags.
const Organize = (() => {
  const node = (tag, cls, text) => {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text) n.textContent = text;
    return n;
  };
  const names = items => Array.isArray(items) ? items.filter(n=>typeof n==="string" && n.trim()) : [];
  const color = value => typeof value==="string" && /^#[\da-f]{6}$/i.test(value);
  let updates = Promise.resolve();
  function write(key, change) {
    // Two quick clicks on different contacts must not undo the first write.
    const save = async () => {
      const value = change(state.prefs[key]);
      await call("setting", {key,value});
      state.prefs[key] = value;
    };
    const pending = updates.then(save,save);
    updates = pending.catch(()=>{});
    return pending;
  }
  function check(text, active, tone) {
    const wrapper = node("label","check"), box = node("input");
    box.type = "checkbox"; box.checked = active;
    wrapper.append(box);
    if (color(tone)) {
      const dot = node("span","org-dot");
      dot.style.backgroundColor = tone;
      wrapper.append(dot);
    }
    wrapper.append(document.createTextNode(text));
    return wrapper;
  }
  function field(text, element) {
    const label=node("label","field");
    label.append(node("span","",text),element);
    return label;
  }
  function folderMark(row,folder) {
    const value=state.prefs.folder_colors?.[folder.id];
    if (!color(value)) return;
    row.querySelector(".ico").style.color=value;
    row.dataset.folderColor=value;
  }
  function folderAction(folder) {
    return [tr("Ordnerfarbe"),"brush",()=>{
      const panel=node("div","org-folder-color"), input=node("input");
      input.type="color";
      input.value=state.prefs.folder_colors?.[folder.id] || "#3985ff";
      const save=async value=>{
        await write("folder_colors", old=>{
          const next={...old};
          if(value)next[folder.id]=value;
          else delete next[folder.id];
          return next;
        });
        folders();
      };
      panel.append(field(folder.path || folder.name,input),button(tr("Standardfarbe"),"restore",async()=>{
        await save("");formDone();
      }));
      modal(tr("Ordnerfarbe"),panel,()=>save(input.value));
    }];
  }

  const pins = () => { const known=new Set(cats());return names(state.prefs.pinned_categories).filter(n=>known.has(n)); };
  async function savePins(list) {
    await write("pinned_categories",()=>list);
    folders();
  }
  function managePins() {
    const panel=node("div","org-pins"), chosen=new Set(pins());
    const options=cats().map(name=>{
      const item=check(name,chosen.has(name),categoryColor(name));
      panel.append(item);
      return [name,item.querySelector("input")];
    });
    modal(tr("Kategorien anheften"),panel,()=>savePins(options.filter(([,b])=>b.checked).map(([name])=>name)));
  }
  function categoryRow(row,parent,name,pinned,active) {
    const b=row(parent,name,"flag",()=>{
      // A pinned category is a profile-wide shortcut even if a single account was open.
      if(pinned){state.account=0;state.localScope=false;}
      return openFolder("all",name,0,name);
    },state.category===name);
    b.style.setProperty("--mail-category",categoryColor(name));
    b.classList.add("category-folder");
    b.dataset.category=name;
    if(pinned || active) {
      const badge=node("span","org-pinned");
      badge.innerHTML=icon("pin");
      b.append(badge);
    }
    b.oncontextmenu=e=>{
      e.preventDefault();
      menu(name,[[active?tr("Aus Favoriten lösen"):tr("An Favoriten anheften"),"pin",
        ()=>savePins(active?pins().filter(n=>n!==name):[...pins(),name])]]);
    };
  }

  function contactInfo(c) {
    const data=state.prefs.contact_labels?.[c.id];
    return {favorite:data?.favorite===true,categories:names(data?.categories)};
  }
  function contactItems() {
    const choices=new Set(cats());
    for(const entry of Object.values(state.prefs.contact_labels || {}))
      for(const name of names(entry?.categories))choices.add(name);
    return [...choices];
  }
  function contactFilter(filter) {
    const current=filter.value;
    filter.replaceChildren(new Option(tr("Alle Kontakte"),""),new Option(tr("Kontaktfavoriten"),"favorite"),
      new Option(tr("Ohne Kategorie"),"uncategorized"));
    for(const name of contactItems())filter.add(new Option(name,"cat:"+name));
    filter.value=current;
    if(filter.selectedIndex<0)filter.selectedIndex=0;
  }
  function contactMatch(c,value) {
    if(!value)return true;
    const rec=contactInfo(c);
    if(value==="favorite")return rec.favorite;
    if(value==="uncategorized")return !rec.categories.length;
    return rec.categories.includes(value.slice(4));
  }
  function contactActions(c,actions,words,redraw) {
    const info=contactInfo(c);
    async function update(change) {
      await write("contact_labels",old=>{
        const next={...old}, data=change(contactInfo(c));
        if(data.favorite || data.categories.length)next[c.id]=data;
        else delete next[c.id];
        return next;
      });
      redraw();
    }
    const favorite=ib(info.favorite?tr("Aus Kontaktfavoriten entfernen"):tr("Zu Kontaktfavoriten hinzufügen"),
      "star",()=>update(data=>({...data,favorite:!data.favorite})));
    favorite.classList.add("org-contact-star");
    favorite.setAttribute("aria-pressed",String(info.favorite));
    const categories=ib(tr("Kontaktkategorien"),"flag",()=>{
      const panel=node("div","org-contact-labels");
      const choices=contactItems().map(name=>{
        const item=check(name,info.categories.includes(name),categoryColor(name));
        panel.append(item);
        return [name,item.querySelector("input")];
      });
      const additional=node("input");
      additional.type="text";
      panel.append(field(tr("Weitere Kategorien, durch Komma getrennt"),additional));
      modal(tr("Kontaktkategorien"),panel,async()=>{
        const selected=choices.filter(([,input])=>input.checked).map(([name])=>name);
        const extra=additional.value.split(",").map(n=>n.trim()).filter(Boolean);
        await update(data=>({...data,categories:[...new Set([...selected,...extra])]}));
      });
    });
    actions.append(favorite,categories);
    if(info.categories.length){
      const label=node("p","org-category-caption",info.categories.join(" · "));
      label.title=label.textContent;
      words.append(label);
    }
  }

  const defaults={name:"",sender:"",recipient:"",subject:"",category:"",enabled:true,
    starred:false,unread:false,attachment:false,bold:true,color:"#2982ce"};
  const rules=()=>Array.isArray(state.prefs.row_styles)?state.prefs.row_styles:[];
  const fold=s=>String(s||"").normalize("NFC").toLowerCase();
  const normalized = new WeakMap();
  function test(rule,m) {
    if(!rule?.enabled || !color(rule.color))return false;
    if(rule.any28){
      return !!((rule.unread&&(m.thread_unread??m.unread))||(rule.attachment&&(m.thread_attachments??m.has_attachments))||
        (rule.starred&&m.marked135)||(rule.favorite14&&m.favorite135)||(rule.category&&(m.category===rule.category||m.labels14?.includes(rule.category)))||
        (rule.sender&&(fold(m.sender).includes(fold(rule.sender))||fold(m.sender_name).includes(fold(rule.sender))))||
        (rule.recipient&&fold(m.recipient).includes(fold(rule.recipient)))||(rule.subject&&fold(m.subject).includes(fold(rule.subject))))
    }
    if(rule.unread && !(m.thread_unread??m.unread))return false;
    if(rule.attachment && !(m.thread_attachments??m.has_attachments))return false;
    if(rule.starred && !m.marked135)return false;
    if(rule.favorite14&&!m.favorite135)return false;
    if(rule.category && rule.category!==m.category&&!m.labels14?.includes(rule.category))return false;
    let terms=normalized.get(rule);
    if(!terms){
      terms={sender:fold(rule.sender),recipient:fold(rule.recipient),subject:fold(rule.subject)};
      normalized.set(rule,terms);
    }
    return (!terms.sender || fold(m.sender).includes(terms.sender) || fold(m.sender_name).includes(terms.sender))
      && (!terms.recipient || fold(m.recipient).includes(terms.recipient))
      && (!terms.subject || fold(m.subject).includes(terms.subject));
  }
  function paint(row,m) {
    const matched=rules().find(rule=>test(rule,m));
    if(!matched && !row.dataset.styleRule)return;
    if(matched){
      row.dataset.styleRule=matched.name;
      row.style.setProperty("--org-color",matched.color);
      row.classList.toggle("org-strong",matched.bold);row.classList.toggle("italic25",!!matched.italic);
      row.title+=" · "+matched.name;
    }else{
      delete row.dataset.styleRule;
      row.style.removeProperty("--org-color");
      row.classList.remove("org-strong","italic25");
    }
  }
  function styleEditor(index=-1) {
    const item={...defaults,...rules()[index]}, body=node("div","org-style-editor");
    const fields=node("div","fields2"), form={};
    const input=(key,title,type="text")=>{
      const el=node("input");
      el.type=type;
      el.value=item[key]; el.name=key;
      form[key]=el;
      fields.append(field(tr(title),el));
    };
    input("name","Name");input("color","Textfarbe","color");
    form.name.required=true;
    input("sender","Absender enthält");input("recipient","Empfänger enthält");input("subject","Betreff enthält");
    const categories=node("select");
    categories.name="category";categories.add(new Option(tr("Alle Kategorien"),""));
    for(const name of new Set([...cats(),item.category].filter(Boolean)))categories.add(new Option(name,name));
    categories.value=item.category;
    fields.append(field(tr("Kategorie"),categories));form.category=categories;
    body.append(node("p","dialog-detail",tr("Standardmäßig müssen alle Bedingungen zutreffen. Die erste passende Regel bestimmt das Aussehen.")),fields);
    const toggles=node("div","fields2");body.append(toggles);
    for(const [key,text] of [["any28","Mindestens eine Bedingung (ODER)"],["unread","Ungelesen"],["attachment","Mit Anhang"],["starred","Markiert"],["favorite14","Mail-Favorit"],["bold","Fett"],["italic","Kursiv"],["enabled","Aktiv"]]){
      const option=check(tr(text),item[key]);
      form[key]=option.querySelector("input");form[key].name=key;
      toggles.append(option);
    }
    const panel=node("div","s16"),sample=state.list?.find(m=>m.id===state.selected)||state.list?.[0]||{};
    function preview25(){
      const r=Object.fromEntries(Object.entries(form).map(([k,v])=>[k,v.type==="checkbox"?v.checked:v.value.trim()]));
      const list=[...rules()];list[index<0?list.length:index]=r;
      panel.replaceChildren(node("strong","","Vorschau · "+(sample.subject||"Beispielmail")));
      for(const [t,u] of [["Gelesen",false],["Ungelesen",true],["Ausgewählt",false]]){
        const hit=list.find(x=>test(x,{...sample,unread:u,thread_unread:u}));
        const row=node("div","",""+t+" · "+(hit?hit.name||"Neue Regel":"Standard"));
        row.style.fontStyle=hit?.italic?"italic":"normal";row.style.fontWeight=hit?.bold||u?"bold":"normal";
        if(hit)row.style.color=hit.color;if(t==="Ausgewählt")row.style.background="rgba(88,156,214,.22)";
        panel.append(row)
      }
    }
    body.append(panel);body.addEventListener("input",preview25);preview25();
    modal(tr("Bedingte Formatierung"),body,async()=>{
      const next=Object.fromEntries(Object.entries(form).map(([key,el])=>[key,el.type==="checkbox"?el.checked:el.value.trim()]));
      if(!next.name)throw Error(tr("Bitte einen Namen eingeben."));
      if(!["sender","recipient","subject","category","unread","attachment","starred","favorite14"].some(k=>next[k]))
        throw Error(tr("Wähle mindestens eine Bedingung."));
      const entries=[...rules()];
      if(index<0)entries.push(next);else entries[index]=next;
      await write("row_styles",()=>entries);
      styles();
    });
  }
  function styles() {
    const panel=node("div","org-styles");
    panel.append(button(tr("Regel hinzufügen"),"plus",()=>styleEditor(),"primary"));
    const list=rules();
    const update=async entries=>{await write("row_styles",()=>entries);styles();};
    for(const [index,entry] of list.entries()){
      const line=node("div","entry"), label=button(entry.name,"edit",()=>styleEditor(index));
      label.classList.add("org-rule-label");
      if(color(entry.color))label.querySelector(".ico").style.color=entry.color;
      if(!entry.enabled)label.classList.add("org-disabled");
      line.append(label,spacer());
      const move=step=>{
        const next=list.slice();
        next.splice(index+step,0,...next.splice(index,1));
        return update(next);
      };
      if(index>0)line.append(ib(tr("Nach oben"),"up",()=>move(-1)));
      if(index+1<list.length)line.append(ib(tr("Nach unten"),"down",()=>move(1)));
      line.append(ib(tr("Löschen"),"trash",()=>confirmBox(tr("Regel löschen"),entry.name,
        ()=>update(list.filter((_,i)=>i!==index)),tr("Löschen"))));
      panel.append(line);
    }
    modal(tr("Bedingte Formatierung"),panel);
  }
  function explain(m){
    const p=node("div","org-style-editor");let active=true;
    rules().forEach((r,i)=>{
      if(!test(r,m))return;
      const b=button((active?"Aktiv":"Ebenfalls passend")+" · "+(i+1)+". "+r.name+(r.any28?" · ODER · "+["sender","recipient","subject","category","unread","attachment","starred","favorite14"].filter(k=>r[k]&&test({enabled:true,color:r.color,[k]:r[k]},m)).map(k=>({sender:"Absender",recipient:"Empfänger",subject:"Betreff",category:"Kategorie",unread:"Ungelesen",attachment:"Anhang",starred:"Markiert",favorite14:"Favorit"})[k]).join(", "):"")+" · Bearbeiten","edit",()=>styleEditor(i));
      b.style.borderLeft="5px solid "+r.color;p.append(b);active=false;
    });
    if(active)p.append(node("p","","Keine passende Formatierungsregel."));
    const note=node("p","",m.favorite_name?"Mail-Favorit · "+m.favorite_name:"Keine Favoritenfarbe");
    if(color(m.favorite_color))note.style.borderLeft="5px solid "+m.favorite_color;
    p.append(note,button("Reihenfolge bearbeiten","edit",styles));modal("Warum diese Farbe?",p)
  }
  return {explain,folderMark,folderAction,pins,managePins,categoryRow,contactInfo,contactFilter,contactMatch,contactActions,styles,paint};
})();
