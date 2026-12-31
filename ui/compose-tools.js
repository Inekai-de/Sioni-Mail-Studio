"use strict";
// User-authored content is local. Imported templates and signatures still pass through
// the same allow-list as pasted email. Substitution only operates on text nodes.
const ComposeTools = (() => {
  const marker = "<!--sioni-template-html-1-->";
  const tag = (name, cls="", text="") => {
    const node=document.createElement(name);
    if(cls)node.className=cls;
    if(text)node.textContent=text;
    return node;
  };
  function field(parent,title,control){
    control.ariaLabel=tr(title);const l=tag("label","field",tr(title));l.append(control);parent.append(l);return control;
  }
  function select(parent,title,items,selected){
    const box=field(parent,title,tag("select"));box.style.minWidth="0";box.parentElement.style.minWidth="0";
    for (const [value,name] of items)box.add(new Option(name,value));
    if(selected!==undefined)box.value=selected;
    return box;
  }
  function plainFrom(html){
    const t=tag("template");t.innerHTML=html;
    for(const n of t.content.querySelectorAll("img"))n.replaceWith(document.createTextNode(n.alt||tr("Bild")));
    for(const n of t.content.querySelectorAll("br,p,li,div,tr,h1,h2,h3"))n.after(document.createTextNode("\n"));
    return t.content.textContent.replace(/\n{3,}/g,"\n\n").trim();
  }
  const clean = html => RichMail.cleanMarkup(String(html||""));
  function readTemplate(body=""){
    if(typeof body!=="string")return {text:""};
    if(!body.startsWith(marker))return {text:body};
    const html=clean(body.slice(marker.length));
    return {html,text:plainFrom(html)};
  }
  function packageTemplate(ed){
    const html=clean(ed.innerHTML);
    return plainFrom(html) ? marker+html : "";
  }
  function selectionBody(ed,range,all){
    if(ed.contentEditable==="plaintext-only")return range?.toString() || (all ? ed.innerText : "");
    const t=tag("div");
    if(range&&!range.collapsed&&ed.contains(range.commonAncestorContainer))t.append(range.cloneContents());
    else if(all)return packageTemplate(ed);
    return packageTemplate(t);
  }
  function variables(ed){
    const recipient=$("#c-to")?.value||ed.dataset.to||"";
    const from=$("#c-account")?.value||ed.dataset.sender;
    const account=state.accounts.find(x=>String(x.id)===String(from));
    const first=RecipientPicker.spans(recipient)[0]?.raw||recipient;
    const email=RecipientPicker.normalized(first);
    const display=first.includes("<")?first.split("<")[0].trim().replace(/^"|"$/g,""):"";
    const person=display||email;
    return {Empfänger:person,Empfängeradresse:email,Vorname:display.split(/\s+/)[0],Anrede:display?"Guten Tag "+display+",":"Guten Tag,",Uhrzeit:new Date().toLocaleTimeString(I18n.locale,{hour:"2-digit",minute:"2-digit"}),Datum:new Date().toLocaleDateString(I18n.locale),An:recipient,
      Betreff:$("#c-subject")?.value||ed.dataset.subject||"",
      Absender:account?.email||"",Name:account?.name||account?.email||""};
  }
  function expand(text,vars){
    return String(text||"").replace(/\{\{(Datum|An|Betreff|Absender|Name|Empfänger|Empfängeradresse|Vorname|Anrede|Uhrzeit)\}\}/g,(_,k)=>vars[k]||"");
  }
  function insertTemplate(ed,range,t,subject=false){
    const vars=variables(ed),item=readTemplate(t.body);
    const plain=ed.contentEditable==="plaintext-only";
    ed.focus();
    const r=range || document.createRange(),s=window.getSelection();
    if(!range||!ed.contains(r.commonAncestorContainer)){r.selectNodeContents(ed);r.collapse(false);}
    s.removeAllRanges();s.addRange(r);
    if(plain||!item.html)document.execCommand("insertText",false,expand(item.text,vars));
    else{
      const temp=tag("template");temp.innerHTML=item.html;
      const walker=document.createTreeWalker(temp.content,NodeFilter.SHOW_TEXT);
      while(walker.nextNode())walker.currentNode.nodeValue=expand(walker.currentNode.nodeValue,vars);
      document.execCommand("insertHTML",false,temp.innerHTML);
    }
    if(subject&&t.subject&&$("#c-subject"))$("#c-subject").value=expand(t.subject,vars);
  }
  async function picture(file){
    const src=await new Promise((ok,fail)=>{
      const r=new FileReader();r.onload=()=>ok(r.result);r.onerror=()=>fail(r.error);r.readAsDataURL(file);
    });
    if(!/^data:image\/(?:gif|png|jpeg|webp);base64,/i.test(src))throw Error(tr("Bitte PNG, JPEG, GIF oder WebP wählen."));
    const image=new Image();image.src=src;image.alt=file.name||tr("Bild");image.style.cssText="max-width:100%;height:auto";
    await image.decode();return image;
  }
  function miniEditor(parent,name,templates=false){
    const tools=tag("div","toolrow"),ed=tag("div","inline-editor");
    ed.contentEditable="true";ed.setAttribute("role","textbox");ed.ariaLabel=tr(name);ed.setAttribute("aria-multiline","true");
    ed.style.cssText="min-height:110px;max-height:34vh";
    tools.style.cssText="display:flex;flex-wrap:wrap;gap:4px;align-items:center;margin-bottom:6px";
    const urlBox=tag("div","toolrow");urlBox.hidden=true;
    const url=tag("input");url.placeholder="https://";url.ariaLabel=tr("Adresse");
    let range=null,activeImage=null;
    function remember(){
      const s=window.getSelection();
      if(s.rangeCount&&ed.contains(s.anchorNode)&&ed.contains(s.focusNode))range=s.getRangeAt(0).cloneRange();
    }
    function run(cmd,arg=null){
      ed.focus();const s=window.getSelection(),r=range||document.createRange();
      if(!range||!ed.contains(r.commonAncestorContainer)){r.selectNodeContents(ed);r.collapse(false);}
      s.removeAllRanges();s.addRange(r);
      document.execCommand(cmd,false,arg);remember();
    }
    for(const ev of ["mouseup","input","keyup","blur"])ed.addEventListener(ev,remember);
    tools.onmousedown=e=>{if(e.target.closest("button"))e.preventDefault();};
    for(const [label,icon,cmd] of [["Fett","bold","bold"],["Kursiv","italic","italic"],["Unterstrichen","underline","underline"]])
      tools.append(ib(tr(label),icon,()=>run(cmd)));
    const ink=tag("input");ink.type="color";ink.value="#215d93";ink.title=ink.ariaLabel=tr("Schriftfarbe");
    ink.onchange=()=>run("foreColor",ink.value);ink.style.cssText="width:32px;height:30px;padding:2px";
    tools.append(ink);
    function link(){
      let dest;
      try{dest=new URL(url.value.trim());}catch{}
      if(!dest||!["https:","http:","mailto:"].includes(dest.protocol)||dest.username||dest.password){
        url.setCustomValidity(tr("Bitte eine gültige Web- oder E-Mail-Adresse mit https://, http:// oder mailto: eingeben."));url.reportValidity();return;
      }
      urlBox.hidden=true;
      if(range&&!range.collapsed)run("createLink",dest.href);
      else{const a=tag("a","",dest.href);a.href=dest.href;run("insertHTML",a.outerHTML);}
    }
    url.oninput=()=>url.setCustomValidity("");
    url.onkeydown=e=>{if(e.key==="Enter"){e.preventDefault();link();}};
    urlBox.append(url,button(tr("Übernehmen"),"check",link),ib(tr("Schließen"),"close",()=>{urlBox.hidden=true;url.setCustomValidity("");}));
    tools.append(button(tr("Link"),"link",()=>{url.value="";url.setCustomValidity("");urlBox.hidden=false;url.focus();}));
    const file=tag("input");file.type="file";file.accept="image/png,image/jpeg,image/gif,image/webp";file.hidden=true;
    const width=tag("input");width.type="number";width.min="1";width.ariaLabel=width.title=tr("Bildbreite in Pixeln");width.style.width="6rem";width.hidden=true;
    function size(img){activeImage=img;width.hidden=!img;if(img)width.value=img.width||img.naturalWidth;}
    width.onchange=()=>{if(ed.contains(activeImage)&&width.validity.valid&&width.valueAsNumber>0){activeImage.setAttribute("width",width.value);activeImage.style.width=width.value+"px";activeImage.removeAttribute("height");activeImage.style.height="auto";}};
    async function addImage(f){
      if(!f)return;
      const img=await picture(f);
      if(!ed.isConnected)return;
      run("insertHTML",img.outerHTML);
      size([...ed.querySelectorAll("img")].findLast(x=>x.src===img.src));
    }
    file.onchange=wrap(async()=>{const f=file.files[0];file.value="";await addImage(f);});
    tools.append(file,button(tr("Bild"),"image",()=>file.click()),width);
    if(templates){
      const tokens=tag("select");tokens.ariaLabel=tr("Platzhalter");tokens.add(new Option(tr("Platzhalter"),""));
      for(const token of ["Datum","An","Betreff","Absender","Name","Empfänger","Empfängeradresse","Vorname","Anrede","Uhrzeit"])tokens.add(new Option(token==="Name"?tr("Absendername"):tr(token),token));
      tokens.onchange=()=>{if(tokens.value)run("insertText","{{"+tokens.value+"}}");tokens.value="";};tools.append(tokens);
    }
    ed.onclick=e=>{if(e.target.closest("a"))e.preventDefault();size(e.target.closest("img"));};
    ed.onpaste=e=>{
      e.preventDefault();remember();const d=e.clipboardData,html=d.getData("text/html");
      const f=[...d.files].find(x=>x.type.startsWith("image/"));
      if(f)addImage(f).catch(showError);
      else if(html)run("insertHTML",clean(html));
      else run("insertText",d.getData("text/plain"));
    };
    ed.ondrop=e=>e.preventDefault();
    parent.append(tools,urlBox,ed);
    return {ed,load(value){range=null;size(null);urlBox.hidden=true;url.setCustomValidity("");if(value.html)ed.innerHTML=clean(value.html);else ed.innerText=value.text||"";}};
  }
  function templateEditor(parent,body){
    const form=miniEditor(parent,"Vorlagentext",true);
    form.load(readTemplate(body));return ()=>packageTemplate(form.ed);
  }
  async function signatureFor(id){
    if(!(Number(id)>0))return {};
    const p=(await call("signatureFor",{id:Number(id)}))||{};
    if(p.rotate21&&p.items?.length){
      const last=await call("studio16",{op:"load21",key:"signature",id:Number(id)});
      p.newId=p.items[(p.items.findIndex(x=>x.id===last)+1)%p.items.length].id;
    }
    return p;
  }
  function verifyEmbedded(m){
    if(!m?.body_html||!/cid:/i.test(m.body_html))return;
    const source=tag("template");source.innerHTML=m.body_html;
    for(const node of source.content.querySelectorAll("img,[background],[style]")){
      const refs=[node.localName==="img"?Reader.imageSource(node):"",node.getAttribute("background"),
        node.style.backgroundImage?.match(/^url\(["']?(cid:[^"')]+)["']?\)$/i)?.[1]];
      for(const src of refs){
        if(!/^cid:/i.test(src||""))continue;
        let key=src.slice(4).trim().replace(/^<|>$/g,"").toLowerCase();
        try{key=decodeURIComponent(key).toLowerCase();}catch{}
        if(!Object.hasOwn(m.cids||{},key)||!m.cids[key]){
          const cause=m.file_notices?.map(x=>x.reason).filter(Boolean).join(" · ");
          throw Error(tr("Die Nachricht enthält ein eingebettetes Bild, das nicht geladen oder nicht freigegeben wurde. Das Original bleibt unverändert.")+(cause?" "+cause:""));
        }
      }
    }
  }
  function choices(p){
    if(typeof p==="string")p={text:p};
    return Array.isArray(p.items)?p.items.filter(v=>v&&v.id&&typeof v.name==="string"):
      p.text?[{id:"legacy",name:tr("Standard"),text:p.text}]:[];
  }
  function current(p,isNew){
    const kind=isNew?"new":"reply";
    if(p[kind]===false)return null;
    const list=choices(p);
    return list.find(x=>x.id===p[kind+"Id"])||list[0]||null;
  }
  function signatureSettings(parent,account,p,save){
    const list=choices(p).map(x=>({...x})),row=tag("div","toolrow");
    const fresh=()=>({id:crypto.randomUUID(),name:tr("Signatur")+" "+(list.length+1),text:""});
    if(!list.length)list.push(fresh());
    const pick=tag("select");pick.style.maxWidth="100%";pick.ariaLabel=tr("Signatur auswählen");
    const name=tag("input");name.ariaLabel=tr("Name");name.placeholder=tr("Name");
    row.append(pick,name);parent.append(row);
    const form=miniEditor(parent,"Signatur");
    const rot=tag("input"),label21=tag("label","check");rot.type="checkbox";rot.checked=!!p.rotate21;label21.append(rot,"Signaturen für neue Mails der Reihe nach verwenden");parent.append(label21);
    const defaults=tag("div","fields2");parent.append(defaults);
    const forNew=select(defaults,"Bei neuen Nachrichten",[]),forReply=select(defaults,"Bei Antworten und Weiterleitungen",[]);
    let active=list[0];
    function options(first=false){
      const n=first?(p.new===false?"":p.newId||list[0].id):forNew.value;
      const r=first?(p.reply===false?"":p.replyId||list[0].id):forReply.value;
      for(const box of [pick,forNew,forReply]){
        box.replaceChildren();if(box!==pick)box.add(new Option(tr("Keine"),""));
        for(const v of list)box.add(new Option(v.name||tr("Signatur"),v.id));
      }
      forNew.value=list.some(x=>x.id===n)?n:"";forReply.value=list.some(x=>x.id===r)?r:"";pick.value=active.id;
    }
    function load(v){active=v;pick.value=v.id;name.value=v.name;form.load(v);}
    function store(){active.html=clean(form.ed.innerHTML);active.text=plainFrom(active.html);active.name=name.value.trim();}
    name.oninput=()=>{active.name=name.value.trim();options();};
    pick.onchange=()=>{store();load(list.find(x=>x.id===pick.value));};
    row.append(ib(tr("Neue Signatur"),"plus",()=>{store();active=fresh();list.push(active);options();load(active);name.focus();name.select();}),
      ib(tr("Signatur löschen"),"trash",()=>{list.splice(list.indexOf(active),1);if(!list.length)list.push(fresh());active=list[0];options();load(active);}));
    options(true);load(active);
    const saveButton=button(tr("Speichern"),"check",async()=>{
      store();
      const names=new Set();
      for(const v of list){
        const id=v.name.toLocaleLowerCase();
        if(!id||names.has(id)||(!v.text&&list.length>1)){load(v);throw Error(tr("Bitte jede Signatur benennen und ausfüllen. Die Namen müssen verschieden sein."));}
        names.add(id);
      }
      const items=list.filter(x=>x.text).map(x=>({...x}));
      const value={items,rotate21:rot.checked,new:!!(items.length&&forNew.value),reply:!!(items.length&&forReply.value),newId:forNew.value,replyId:forReply.value};
      // Keep the text fallback readable by the legacy EML-as-attachment command.
      value.text=current(value,false)?.text||current(value,true)?.text||"";
      await save("signature_"+account.id,value);notify(tr("Signatur gespeichert."));
    });
    saveButton.style.marginTop="8px";parent.append(saveButton);
  }
  const untouched=new WeakMap();
  function signatureNode(v,plain){
    const box=tag("div");box.dataset.editorSignature="true";box.dataset.sig21=v.id||"";
    if(v.html&&!plain)box.innerHTML=clean(v.html);
    else box.innerText=v.text||"";
    untouched.set(box,box.innerHTML);
    return box;
  }
  function switchAccount(editor,value,plain){
    const previous=editor.querySelector("[data-editor-signature]");
    if(previous&&untouched.get(previous)===previous.innerHTML){
      if(value)previous.replaceWith(signatureNode(value,plain));else previous.remove();
    }else if(previous){
      // Never delete text the user typed inside an automatic signature block.
      previous.removeAttribute("data-editor-signature");
    }else if(value)editor.append(signatureNode(value,plain));
  }
  function signatureMenu(editor,p,plain,exec,dirty){
    const list=choices(p);
    if(!list.length){notify(tr("Unter Einstellungen → Signaturen kannst du deine Signatur hinterlegen."));return;}
    const insert=v=>{
      const old=editor.querySelector("[data-editor-signature]");
      if(old){editor.dataset.manual21="true";old.replaceWith(signatureNode(v,plain));dirty();return;}
      if(editor.classList.contains("inline-editor")||plain){
        const node=signatureNode(v,plain);
        editor.append(node);
        editor.dataset.signatureInserted="true";
        dirty();return;
      }
      exec("insertHTML",signatureNode(v,false).outerHTML);
    };
    if(list.length===1)return insert(list[0]);
    menu(tr("Signatur"),list.map(v=>[v.name,"edit",()=>insert(v)]));
  }
  async function businessCard(exec,attachCard){
    const contacts=await call("organizer",{table:"contacts",summary:true});
    if(!contacts.length){notify(tr("Lege deinen ersten Kontakt über „Neuer Kontakt“ an."));return;}
    const box=tag("div"),search=field(box,"Kontakte durchsuchen …",tag("input"));
    const who=select(box,"Kontakt",[]),accent=field(box,"Farbe",tag("input"));accent.type="color";accent.value="#2370a9";
    const flags=tag("div","fields2"),preview=tag("div");
    box.append(flags,preview);preview.style.cssText="margin-top:12px;padding:12px;background:white;color:#263343;overflow-wrap:anywhere";
    const values=[["company","Firma"],["job_title","Position"],["work_email","E-Mail"],["work_phone","Telefon geschäftlich"],["mobile","Handy"],["phone","Telefon privat"],["photo_key","Kontaktfoto"]];
    const checks=values.map(([k,label])=>{
      const check=tag("input");check.type="checkbox";check.checked=!["phone","mobile","photo_key"].includes(k);
      const l=tag("label","check");l.append(check,document.createTextNode(" "+tr(label)));flags.append(l);
      check.onchange=wrap(draw);return [k,check];
    });
    const type=tag("select");
    for(const text of ["Sichtbare Visitenkarte","VCF-Anhang","Karte und VCF-Anhang"])type.add(new Option(text));
    if(attachCard)field(box,"Einfügen als",type);
    const basket=new Set(),basketList=tag("div");
    if(attachCard){
      const add=tag("button","","Kontakt zur Auswahl hinzufügen");add.type="button";
      add.onclick=()=>{if(who.value){basket.add(who.value);type.selectedIndex=1;displayBasket()}};
      function displayBasket(){
        basketList.replaceChildren();type.disabled=!!basket.size;
        for(const id of basket){
          const c=contacts.find(v=>String(v.id)===id),b=tag("button","",c.name+" · "+c.email+" ×");b.type="button";b.onclick=()=>{basket.delete(id);displayBasket()};basketList.append(b)
        }
      }
      box.append(add,basketList)
    }
    let generation=0,ready="",card28="";
    async function draw(){
      const gen=++generation,c=contacts.find(v=>String(v.id)===who.value);
      ready="";preview.replaceChildren();
      if(!c){preview.textContent=tr("Kein Kontakt passt zu deiner Suche.");return;}
      const card=tag("table"),row=card.insertRow();
      card.style.cssText="border-collapse:collapse;border:1px solid #c9d5df;background-color:white;color:#253342";
      const item={...c,work_email:c.work_email||c.email||c.home_email};
      const photo=checks.find(([k])=>k==="photo_key")[1];
      if(c.photo_key&&photo.checked){
        const src=await call("contactPhoto",{id:c.id,key:c.photo_key});
        if(gen!==generation)return;
        if(/^data:image\/(?:gif|png|jpeg|webp);base64,/i.test(src)){
          const cell=row.insertCell(),img=new Image();cell.style.padding="8px";
          img.width=66;img.alt=tr("Kontaktfoto");img.src=src;cell.append(img);
        }
      }
      const cell=row.insertCell();cell.style.padding="10px 14px";const title=tag("strong","",c.name||c.email);title.style.color=accent.value;cell.append(title);
      for(const [k,check] of checks){
        check.disabled=!item[k];if(!item[k]||!check.checked||k==="photo_key")continue;
        cell.append(tag("br"));
        if(k==="work_email"&&/^[^@\s]+@[^@\s]+$/.test(item[k])){
          const mail=tag("a","",item[k]);mail.href="mailto:"+item[k];mail.style.color=accent.value;cell.append(mail);
        }else cell.append(document.createTextNode(item[k]));
      }
      const value=v=>String(v||"").replaceAll("\\","\\\\").replace(/[\r\n]+/g," ").replace(/[,;]/g,x=>"\\"+x);
      const name=value(item.name||"Kontakt");
      const lines=["BEGIN:VCARD","VERSION:3.0","FN:"+name,"N:"+name+";;;;"];
      const keys={company:"ORG",job_title:"TITLE",work_email:"EMAIL",work_phone:"TEL;TYPE=WORK",mobile:"TEL;TYPE=CELL",phone:"TEL;TYPE=HOME"};
      for(const [k,c] of checks)if(c.checked&&keys[k]&&item[k])lines.push(keys[k]+":"+value(item[k]));
      const picture=card.querySelector("img")?.src.match(/^data:image\/(png|jpeg|gif|webp);base64,(.+)$/i);
      if(photo.checked&&picture)lines.push("PHOTO;ENCODING=b;TYPE="+picture[1].toUpperCase()+":"+picture[2]);
      lines.push("END:VCARD");
      const enc=new TextEncoder();
      card28=lines.map(line=>{let out="",bytes=0;for(const ch of line){const len=enc.encode(ch).length;if(bytes+len>75){out+="\r\n ";bytes=1}out+=ch;bytes+=len}return out}).join("\r\n")+"\r\n";
      ready=clean(card.outerHTML);preview.innerHTML=ready;
    }
    function list(){
      const term=search.value.toLowerCase();who.replaceChildren();
      for(const c of contacts)if([c.name,c.company,c.email].join(" ").toLowerCase().includes(term))
        who.add(new Option([c.name,c.company,c.email].filter(Boolean).join(" · "),c.id));
      return draw();
    }
    who.onchange=wrap(draw);accent.oninput=wrap(draw);search.oninput=wrap(list);
    preview.onclick=e=>e.preventDefault();
    modal(tr("Visitenkarte einfügen"),box,async()=>{
      if(basket.size){
        const files=[];search.value="";await list();
        for(const id of basket){
          who.value=id;await draw();if(!ready||new TextEncoder().encode(card28).length>2000000)throw Error("Kontakt oder Foto prüfen.");
          files.push({vcard28:card28,filename:"Kontakt-"+id+".vcf",size:new TextEncoder().encode(card28).length})
        }
        files.forEach(f=>attachCard(f));formDone();return
      }
      if(!ready)throw Error(tr("Bitte einen Kontakt wählen."));
      if(type.selectedIndex>0){
        if(card28.length>2000000)throw Error("Bitte ein kleineres Foto verwenden.");
        attachCard({vcard28:card28,filename:"Kontakt.vcf",size:new TextEncoder().encode(card28).length})
      }
      formDone();if(type.selectedIndex!==1)exec("insertHTML",ready+"<div><br></div>");
    },tr("Einfügen"));
    await list();
  }
  // Decode one indexed frame at a time. Preserve palettes, timing, transparency,
  // disposal, looping and frame rectangles rather than flattening animation to PNG.
  function gifError(){throw Error(tr("Das GIF ließ sich nicht bearbeiten. Das Original bleibt erhalten."));}
  function decodeFrame(data,min,width,height,interlace){
    if(min<2||min>8||!width||!height)gifError();
    const clear=1<<min,end=clear+1,rows=new Uint16Array(height);
    let next=end+1,bits=min+1,last=-1,first=0,pos=0,buf=0,used=0,n=0;
    const prefix=new Uint16Array(4096),suffix=new Uint8Array(4096),stack=new Uint8Array(4097);
    if(interlace){let j=0;for(const [start,step] of [[0,8],[4,8],[2,4],[1,2]])for(let y=start;y<height;y+=step)rows[j++]=y;}
    const out=new Uint8Array(width*height);
    while(n<out.length){
      while(used<bits){if(pos>=data.length)gifError();buf|=data[pos++]<<used;used+=8;}
      let entry=buf&((1<<bits)-1);buf>>>=bits;used-=bits;
      if(entry===clear){next=end+1;bits=min+1;last=-1;continue;}
      if(entry===end||entry>next)gifError();
      const original=entry;let top=0;
      if(entry===next){if(last<0)gifError();stack[top++]=first;entry=last;}
      while(entry>=clear){
        if(top>=4096||entry>=next||entry<=end)gifError();
        stack[top++]=suffix[entry];entry=prefix[entry];
      }
      first=entry;stack[top++]=first;
      if(n+top>out.length)gifError();
      while(top){out[interlace?rows[Math.floor(n/width)]*width+n%width:n]=stack[--top];n++;}
      if(last>=0&&next<4096){
        prefix[next]=last;suffix[next++]=first;
        if(next===(1<<bits)&&bits<12)bits++;
      }
      last=original;
    }
    return out;
  }
  function encodeFrame(pixels,min){
    const clear=1<<min,end=clear+1,dict=new Map();
    let next=end+1,bits=min+1,buffer=0,used=0,block=0,k=1;
    const out=new Uint8Array(pixels.length*2+32);
    function write(value){
      if(k-block===256){out[block]=255;block=k++;}
      out[k++]=value;
    }
    function code(value){
      buffer|=value<<used;used+=bits;
      while(used>=8){write(buffer&255);buffer>>>=8;used-=8;}
    }
    code(clear);let last=pixels[0];
    for(let i=1;i<pixels.length;i++){
      const v=pixels[i],key=last*256+v,existing=dict.get(key);
      if(existing!==undefined){last=existing;continue;}
      code(last);
      if(next===(1<<bits)&&bits<12)bits++;
      if(next<4096)dict.set(key,next++);
      else{code(clear);dict.clear();next=end+1;bits=min+1;}
      last=v;
    }
    code(last);if(next===(1<<bits)&&bits<12)bits++;
    code(end);if(used)write(buffer&255);
    out[block]=k-block-1;out[k++]=0;
    return out.subarray(0,k);
  }
  const stamp=(bytes,i,v)=>{bytes[i]=v&255;bytes[i+1]=v>>8;};
  function bytesOf(src){
    const data=src.slice(src.indexOf(",")+1).replace(/\s/g,"");
    if(Uint8Array.fromBase64)return Uint8Array.fromBase64(data);
    const out=new Uint8Array(Math.ceil(data.length/4)*3);
    let n=0;
    for(let i=0;i<data.length;i+=65536){
      const str=atob(data.slice(i,i+65536));
      for(let j=0;j<str.length;j++)out[n++]=str.charCodeAt(j);
    }
    return out.subarray(0,n);
  }
  function asData(parts,mime){
    return new Promise((ok,fail)=>{
      const r=new FileReader();r.onload=()=>ok(r.result);r.onerror=()=>fail(r.error);
      r.readAsDataURL(new Blob(parts,{type:mime}));
    });
  }
  async function transformGif(src,cut,rotation){
    const data=bytesOf(src),word=i=>data[i]|data[i+1]<<8;
    const tableLength=flags=>flags&128?3*(2<<(flags&7)):0;
    const w=word(6)-cut.left-cut.right,h=word(8)-cut.top-cut.bottom,swap=rotation%180!==0;
    if(data.length<13||w<=0||h<=0)gifError();
    let p=13+tableLength(data[10]),gce=null,frames=0;
    const header=data.slice(0,p);stamp(header,6,swap?h:w);stamp(header,8,swap?w:h);
    const parts=[header];
    function blocks(){
      const start=p;
      while(p<data.length&&data[p])p+=1+data[p];
      if(p>=data.length)gifError();p++;return data.subarray(start,p);
    }
    while(p<data.length&&data[p]!==59){
      const start=p,kind=data[p++];
      if(kind===33){
        const label=data[p++];blocks();
        const ext=data.slice(start,p);
        if(label===249)gce=ext;
        parts.push(ext);continue;
      }
      if(kind!==44||p+9>data.length)gifError();
      const left=word(p)-cut.left,top=word(p+2)-cut.top,W=word(p+4),H=word(p+6),flags=data[p+8];
      p+=9+tableLength(flags);
      const desc=data.slice(start,p),min=data[p++],sub=blocks(),raw=new Uint8Array(sub.length);
      let i=0,j=0;
      while(sub[i]){const n=sub[i++];raw.set(sub.subarray(i,i+n),j);i+=n;j+=n;}
      const x=Math.max(0,left),y=Math.max(0,top),cw=Math.min(w,left+W)-x,ch=Math.min(h,top+H)-y;
      let dx=x,dy=y,rw=cw,rh=ch,pixels;
      if(cw<1||ch<1){
        // Keep the frame delay but don't dispose any visible pixel.
        if(!gce){gce=Uint8Array.of(33,249,4,0,0,0,0,0);parts.push(gce);}
        gce[3]=5;gce[6]=0;
        pixels=new Uint8Array(1);rw=rh=1;dx=dy=0;
      }else{
        const indices=decodeFrame(raw.subarray(0,j),min,W,H,flags&64);
        pixels=new Uint8Array(cw*ch);
        if(swap){rw=ch;rh=cw;}
        if(rotation===90){dx=h-y-ch;dy=x;}
        if(rotation===180){dx=w-x-cw;dy=h-y-ch;}
        if(rotation===270){dx=y;dy=w-x-cw;}
        for(let v=0;v<ch;v++){
          const offset=(v+y-top)*W+x-left;
          for(let u=0;u<cw;u++){
            const to=rotation===90?u*ch+ch-v-1:rotation===180?(ch-v)*cw-u-1:rotation===270?(cw-u-1)*ch+v:v*cw+u;
            pixels[to]=indices[offset+u];
          }
        }
      }
      desc[9]&=~64;stamp(desc,1,dx);stamp(desc,3,dy);stamp(desc,5,rw);stamp(desc,7,rh);
      parts.push(desc,Uint8Array.of(min),encodeFrame(pixels,min));gce=null;
      if(++frames%3===0)await new Promise(ok=>setTimeout(ok,0));
    }
    if(!frames||data[p]!==59)gifError();
    parts.push(Uint8Array.of(59));return asData(parts,"image/gif");
  }
  function draw(canvas,img,cut,rot,preview=false){
    const w=img.naturalWidth-cut.left-cut.right,h=img.naturalHeight-cut.top-cut.bottom;
    if(w<1||h<1)throw Error(tr("Der Ausschnitt muss mindestens ein Pixel groß sein."));
    const rw=rot%180?h:w,rh=rot%180?w:h,scale=preview?Math.min(1,430/rw,Math.max(58,Math.min(160,innerHeight*.85-430))/rh):1;
    canvas.width=Math.max(1,Math.round(rw*scale));canvas.height=Math.max(1,Math.round(rh*scale));
    const ctx=canvas.getContext("2d");if(!ctx)throw Error(tr("Bild lässt sich nicht lesen."));
    ctx.translate(canvas.width/2,canvas.height/2);ctx.scale(canvas.width/rw,canvas.height/rh);ctx.rotate(rot*Math.PI/180);
    ctx.drawImage(img,cut.left,cut.top,w,h,-w/2,-h/2,w,h);
  }
  async function transformed(img,cut,rot){
    if(!rot&&!Object.values(cut).some(Boolean))return img.src;
    if(cut.left+cut.right>=img.naturalWidth||cut.top+cut.bottom>=img.naturalHeight)throw Error(tr("Der Ausschnitt muss mindestens ein Pixel groß sein."));
    if(/^data:image\/gif;/i.test(img.src))return transformGif(img.src,cut,rot);
    if(/^data:image\/(?:webp|png);/i.test(img.src)){
      const bytes=bytesOf(img.src);
      const view=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength);
      const webp=/^data:image\/webp;/i.test(img.src);
      let animated=false;
      for(let pos=webp?12:8;pos+8<=bytes.length;){
        const kind=view.getUint32(pos+(webp?0:4)),size=view.getUint32(pos+(webp?4:0),webp);
        if(kind===0x414e494d||kind===0x6163544c){animated=true;break;}
        if(kind===0x49444154)break;
        pos+=webp?8+size+(size&1):12+size;
      }
      if(animated) throw Error(tr("Diese Animation kann nur in Größe und Ausrichtung geändert werden."));
    }
    const canvas=tag("canvas");draw(canvas,img,cut,rot);
    const blob=await new Promise(ok=>canvas.toBlob(ok,"image/png"));
    if(!blob)throw Error(tr("Bild lässt sich nicht lesen."));
    return asData([blob],"image/png");
  }
  function imageControls(editor,media,tool,dirty){
    let selected;
    async function edit(img){
      if(!img||!editor.contains(img)){notify(tr("Klicke zuerst auf ein Bild in der Nachricht."));return;}
      await img.decode();if(!editor.contains(img))return;
      const box=tag("div"),preview=tag("canvas"),settings=tag("div","fields2");
      preview.style.cssText="max-width:100%;height:auto;display:block;margin:4px auto 12px";
      box.append(preview,settings);
      const width=field(settings,"Bildbreite in Pixeln",tag("input"));width.type="number";width.min="1";width.required=true;
      width.value=parseInt(img.getAttribute("width"),10)||img.naturalWidth;
      const align=select(settings,"Ausrichtung",[["",tr("Wie bisher")],["left",tr("Linksbündig")],["center",tr("Zentriert")],["right",tr("Rechtsbündig")]]);
      const rot=select(settings,"Drehen",[["0","0°"],["90","90°"],["180","180°"],["270","270°"]]);
      const alt=field(settings,"Alternativtext",tag("input"));alt.value=img.alt||"";
      box.append(tag("p","dialog-detail",tr("Zuschneiden in Pixeln vor der Drehung")+" · "+img.naturalWidth+" × "+img.naturalHeight));
      const crop=tag("div","fields2"),inputs={};box.append(crop);
      for(const [k,l] of [["left","Links"],["right","Rechts"],["top","Oben"],["bottom","Unten"]]){
        const v=inputs[k]=field(crop,l,tag("input"));v.type="number";v.min="0";v.value=0;v.required=true;
      }
      const cuts=()=>Object.fromEntries(Object.entries(inputs).map(([k,v])=>[k,Number(v.value)]));
      function show(){try{draw(preview,img,cuts(),Number(rot.value),true);preview.hidden=false;}catch{preview.hidden=true;}}
      box.oninput=show;show();
      modal(tr("Bild bearbeiten"),box,async()=>{
        const src=await transformed(img,cuts(),Number(rot.value));
        const check=new Image();check.src=src;await check.decode();
        if(!box.isConnected||!$("#dialog").open||!editor.contains(img))return;
        if(src!==img.src)img.src=src;
        img.alt=alt.value;img.width=Number(width.value);img.removeAttribute("height");
        img.style.width=width.value+"px";img.style.maxWidth="100%";img.style.height="auto";
        if(align.value){
          const node=img.closest("a")||img;
          let parent=node.parentElement;
          if(parent===editor||parent.childNodes.length>1||!["P","DIV","TD","TH"].includes(parent.tagName)){
            parent=tag("div");node.replaceWith(parent);parent.append(node);
          }
          parent.style.textAlign=align.value;
        }
        dirty();
      },tr("Übernehmen"));
    }
    editor.addEventListener("click",e=>{selected=e.target.closest("img");});
    editor.addEventListener("dblclick",e=>{if(e.target.localName==="img"){e.preventDefault();edit(e.target).catch(showError);}});
    media.style.flexWrap="wrap";
    tool(media,tr("Bild bearbeiten"),"edit",()=>edit(selected||(editor.querySelectorAll("img").length===1?editor.querySelector("img"):null)),true);
  }
  return {verifyEmbedded,signatureFor,readTemplate,selectionBody,insertTemplate,templateEditor,signatureSettings,current,signatureNode,switchAccount,signatureMenu,businessCard,imageControls};
})();
