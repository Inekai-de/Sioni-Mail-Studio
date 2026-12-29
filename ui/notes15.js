"use strict";
const Notes15=(()=>{
 let requested=0,active=0,flush=null;
 const api=(op,args={})=>call("desk15",{...args,op});
 function safe(html){
  const tpl=document.createElement("template");tpl.innerHTML=html;
  for(const x of [...tpl.content.querySelectorAll("*")]){
   if(!/^(B|STRONG|EM|I|U|S|STRIKE|H1|H2|H3|P|DIV|BR|UL|OL|LI|BLOCKQUOTE|PRE|CODE|INPUT|A|LABEL)$/.test(x.tagName)){
     x.replaceWith(...x.childNodes);continue;
   }
   const url=x.getAttribute("href"),checked=x.hasAttribute("checked");
   for(const a of [...x.attributes])x.removeAttribute(a.name);
   if(x.tagName==="INPUT"){x.type="checkbox";x.toggleAttribute("checked",checked)}
   if(x.tagName==="A"&&/^https?:\/\//i.test(url))x.href=url;
  }
  return tpl.innerHTML;
 }
 const tags=v=>[...new Set((v||"").split(",").map(x=>x.trim()).filter(Boolean))];
 async function render(view,header){
  const {frame,el,colors,link,search,choice}=Desk15;
  const {side,mid,right,back,reveal}=frame(view,"pad15");
  let list=[],mode="all",name="",term="",doc=null,dirty=0,timer,generation=0,sequence=Promise.resolve(),version=0;
  const query=el("input");query.type="search";query.ariaLabel=query.placeholder=tr("Notizen durchsuchen");
  const groups=el("div"),title=el("h2","",tr("Alle Notizen")),rows=el("div","nrows15");
  const add=button(tr("Neue Notiz"),"plus",async()=>{
    await save();const book=mode==="book"?name:"",tag=mode==="tag"?name:"";
    const id=await api("create",{book,tags:tag,hue:list.length%colors.length});
    mode="all";term=query.value="";await refresh(id,true);
    right.querySelector(".ntitle15")?.select();
  },"primary");
  side.append(add,groups,button(tr("Mailnotizen"),"mail",ReaderTools.noteList));
  mid.append(title,search(query),rows);
  const input=(key,label,value,cls)=>{const x=el("input",cls);x.ariaLabel=x.placeholder=tr(label);x.value=value||"";x.maxLength=key==="title"?220:320;x.oninput=()=>{doc[key]=x.value;mark()};return x};
  function mark(){
   dirty++;clearTimeout(timer);const out=right.querySelector(".state15");if(out)out.textContent=tr("Speichern …");
   timer=setTimeout(wrap(save),280);
  }
  async function save(){
   clearTimeout(timer);
   const item=doc;
   if(!item||!dirty)return sequence;
   const token=dirty,body=right.querySelector(".editor15");
   if(!body)return sequence;
   const data={...item,files:undefined,plain:body.innerText,body:safe(body.innerHTML)};
   const out=right.querySelector(".state15");
   sequence=sequence.catch(()=>{}).then(async()=>{
     try{
       item.rev=await api("write",{...data,rev:item.rev});
       const row=list.find(x=>x.id===item.id);
       if(row)Object.assign(row,{...data,body:undefined,plain:undefined,sample:data.plain.slice(0,125),changed:Date.now()/1000});
       if(doc===item&&token===dirty){dirty=0;out.textContent=tr("Gespeichert");draw()}
     }catch(e){out.textContent=tr("Nicht gespeichert");throw e}
   });return sequence;
  }
  flush=save;
  async function open(id,show=false){
   await save();let n=++generation;
   const item=id?await api("read",{id}):null;
   if(!view.isConnected||n!==generation)return;
   if(dirty)await save();
   if(n!==generation)return;
   doc=item;active=id;dirty=0;draw();
   right.replaceChildren(back());
   if(!item){right.append(emptyState("notes",tr("Keine Notizen.")));return}
   if(show)reveal();
   const top=el("div","head15"),book=input("book","Notizbuch",item.book,"book15"),tag=input("tags","Schlagwörter, mit Komma trennen",item.tags,"tags15");
   const action=(key,label,ico)=>{
    const b=ib(tr(label),ico,async()=>{
     item[key]=+!item[key];b.setAttribute("aria-pressed",String(!!item[key]));mark();await save();
     if(key==="trash"||key===mode)await refresh(0);
    });b.setAttribute("aria-pressed",String(!!item[key]));return b
   };
   const status=el("small","state15",tr("Gespeichert"));
   const color=choice("Farbe",["Blau","Violett","Grün","Orange","Rosa","Türkis"].map((x,i)=>[i,x]),item.hue,k=>{item.hue=+k;color.style.borderLeftColor=colors[k];mark()});
   color.style.borderLeft="5px solid "+colors[item.hue];
   top.append(book,color,action("pin","Anheften","pin"),action("star","Favoriten","star"),action("trash",item.trash?"Wiederherstellen":"In den Papierkorb",item.trash?"undo":"trash"));
   const line=el("div","format15"),text=el("div","editor15 notes15");text.contentEditable="true";text.role="textbox";text.ariaLabel=tr("Notiztext");text.setAttribute("aria-multiline","true");
   if(item.body)text.innerHTML=safe(item.body);else text.textContent=item.plain;
   text.oninput=mark;text.onchange=e=>{if(e.target.type==="checkbox"){e.target.toggleAttribute("checked",e.target.checked);mark()}};
   text.onclick=e=>{const a=e.target.closest("a");if(a?.href){e.preventDefault();confirmBox(tr("Link öffnen"),a.href,()=>call("link",{url:a.href}),tr("Öffnen"))}};
   text.onpaste=e=>{e.preventDefault();document.execCommand("insertText",false,e.clipboardData.getData("text/plain"))};
   text.ondrop=e=>e.preventDefault();
   const exec=(cmd,val)=>{text.focus();document.execCommand(cmd,false,val);mark()};
   const format=choice("Format",[["p","Text"],["h2","Überschrift 1"],["h3","Überschrift 2"]],"p",v=>{exec("formatBlock",v);format.value="p"});
   line.append(format);
   const tool=(name,glyph,fn)=>{const b=button(glyph,"",fn);b.title=b.ariaLabel=tr(name);b.onmousedown=e=>e.preventDefault();line.append(b)};
   for(const [name,glyph,cmd] of [["Fett","B","bold"],["Kursiv","I","italic"],["Unterstrichen","U","underline"],["Aufzählung","• ≡","insertUnorderedList"],["Nummerierung","1. ≡","insertOrderedList"]])tool(name,glyph,()=>exec(cmd));
   tool("Checkliste","☑",()=>exec("insertHTML",'<input type="checkbox"> '));
   tool("Link","↗",()=>{
    const sel=getSelection(),range=sel.rangeCount&&text.contains(sel.anchorNode)?sel.getRangeAt(0).cloneRange():null;
    const url=el("input");url.placeholder="https://";url.type="url";url.required=true;
    modal(tr("Link"),url,async()=>{
     if(!/^https?:\/\//i.test(url.value))throw Error("HTTP oder HTTPS erforderlich");
     text.focus();if(range){sel.removeAllRanges();sel.addRange(range)}
     const a=el("a","",range?.toString()||url.value);a.href=url.value;exec("insertHTML",a.outerHTML);
    });
   });
   const files=el("div","nfiles15"),file=el("input");file.type="file";file.hidden=true;
   function showFiles(){
    files.replaceChildren();
    for(const f of item.files){
     const chip=el("div","nchip15");
     chip.append(button(f.name+" · "+Math.ceil(f.size/1024)+" KB","attachment",async()=>{
       const path=await pick("save",tr("Speichern unter …"),[],f.name,true);if(path)await api("export",{id,file:f.id,path})
     }),ib(tr("Anhang entfernen"),"close",()=>confirmBox(tr("Anhang entfernen"),f.name,async()=>{
       await api("detach",{id,file:f.id});item.files=item.files.filter(z=>z!==f);showFiles()
     },tr("Entfernen"))));files.append(chip);
    }
   }
   const attach=ib(tr("Datei anhängen"),"attachment",()=>file.click());
   file.onchange=wrap(async()=>{
    const f=file.files[0];file.value="";if(!f)return;if(f.size>10485760)throw Error("Maximal 10 MB je Datei.");
    const data=await new Promise((ok,fail)=>{const r=new FileReader();r.onload=()=>ok(r.result.split(",")[1]);r.onerror=()=>fail(r.error);r.readAsDataURL(f)});
    const key=await api("file",{id,data,name:f.name});item.files.push({id:key,name:f.name,size:f.size});showFiles()
   });
   line.append(attach,file);showFiles();
   const meta=el("div","meta15");meta.append(el("small","",new Date(item.changed*1000).toLocaleDateString(I18n.locale)),tag);
   const foot=el("div","nfoot15");foot.append(status,ib(tr("Speichern"),"save",save));
   right.append(top,line,input("title","Titel",item.title,"ntitle15"),meta,text,files,foot);
   right.scrollTop=0;
  }
  function draw(){
   const normal=list.filter(x=>!x.trash),books=new Map(),labels=new Map();
   for(const x of normal){if(x.book)books.set(x.book,1+(books.get(x.book)||0));for(const v of tags(x.tags))labels.set(v,1+(labels.get(v)||0))}
   groups.replaceChildren();
   function nav(k,n,ico,total,v="",i){
    const sel=k===mode&&name===v;if(sel)title.textContent=n;
    groups.append(link(n,ico,total,sel,async()=>{await save();mode=k;name=v;query.value=term="";await refresh(0)},i))
   }
   nav("all",tr("Alle Notizen"),"notes",normal.length);nav("pin",tr("Angeheftet"),"pin",normal.filter(x=>x.pin).length);
   nav("star",tr("Favoriten"),"star",normal.filter(x=>x.star).length);nav("recent",tr("Zuletzt bearbeitet"),"clock",Math.min(normal.length,25));nav("trash",tr("Papierkorb"),"trash",list.length-normal.length);
   for(const [kind,label,map] of [["book","Notizbücher",books],["tag","Schlagwörter",labels]]){
    groups.append(el("h3","",tr(label)));let i=0;
    for(const [v,total] of map)nav(kind,v,"",total,v,i++);
   }
   const filtered=mode==="trash"?list.filter(x=>x.trash):normal.filter(x=>mode==="book"?x.book===name:mode==="tag"?tags(x.tags).includes(name):["pin","star"].includes(mode)?x[mode]:true);
   filtered.sort((a,b)=>(mode==="recent"?0:b.pin-a.pin)||b.changed-a.changed);
   if(mode==="recent")filtered.splice(25);
   const items=document.createDocumentFragment();
   for(const x of filtered){
    const b=el("button","note15"+(x.id===active?" picked15":""));b.style.setProperty("--stripe",colors[x.hue]);
    b.append(el("strong","",(x.pin?"◆  ":"")+(x.title||tr("Ohne Titel"))),el("small","",new Date(x.changed*1000).toLocaleDateString(I18n.locale)),el("span","",x.sample||"…"));
    b.onclick=wrap(()=>open(x.id,true));items.append(b)
   }
   rows.replaceChildren(items);return filtered;
  }
  async function refresh(id,show=false){
    const seq=++version,items=await api("list",{query:term});
    if(seq!==version||!view.isConnected)return;
    list=items;const found=draw();await open(found.find(x=>x.id===id)?.id||found[0]?.id||0,show);
  }
  let wait;query.oninput=()=>{clearTimeout(wait);term=query.value;wait=setTimeout(wrap(async()=>{await save();await refresh(0)}),150)};
  const target=requested;requested=0;await refresh(target||active,!!target);if(target)right.querySelector(".editor15")?.focus();
 }
 return {render,select:id=>requested=id,save:()=>flush?.(),leave:async()=>{if(flush){await flush();flush=null}}};
})();
