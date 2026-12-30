"use strict";
const ContactBook = (() => {
  const addrFields = I18n.table(() => ([["street",I18n.translate("Straße und Hausnummer")],["extra",I18n.translate("Adresszusatz")],["box",I18n.translate("Postfachnummer")],["zip",I18n.translate("PLZ")],["city",I18n.translate("Stadt")],["region",I18n.translate("Bundesland / Region")],["country",I18n.translate("Land")]]));
  const phoneKinds = I18n.table(() => ({home:I18n.translate("Telefon privat"), mobile:I18n.translate("Handy privat"), work:I18n.translate("Telefon geschäftlich"), work_mobile:I18n.translate("Handy geschäftlich"), home_fax:I18n.translate("Fax privat"), work_fax:I18n.translate("Fax geschäftlich"), fax:"Fax", pager:"Pager", other:I18n.translate("Weiteres Telefon")}));
  const addressKinds = I18n.table(() => ({home:I18n.translate("Private Anschrift"), work:I18n.translate("Geschäftliche Anschrift"), other:I18n.translate("Weitere Anschrift")}));
  let selected = 0, term = "", directoryOffset = 0, narrowDetail = false;
  const refreshers = new WeakMap();
  const collator = I18n.formatter(Intl.Collator, {sensitivity:"base"});
  const node = (tag, cls, text) => { const e=document.createElement(tag); if(cls)e.className=cls; if(text)e.textContent=text; return e; };
  function emails(c) {
    const rows=[[c.home_email,I18n.translate("Privat")],[c.work_email,I18n.translate("Geschäftlich")],...(c.other_emails||[]).map(e=>[e,I18n.translate("Weitere Adresse")])];
    return rows.filter(([v])=>v);
  }
  function avatar(c,large=false,pictures=null){
    const el=node("span","contact-avatar"+(large?" large":""),initials(c.name || c.email, true));el.ariaHidden="true";
    el.style.setProperty("--contact-hue",String([203,173,267,29,217,340][Math.abs(c.id||0)%6]));pictures?.apply(el,c,large);return el;
  }
  function address(c,p){
    const get=k=>c[p ? p+"_"+k : k];
    const lines = [get("street"),get("extra"),get("box")&&I18n.translate("Postfachnummer")+" "+get("box"),[get("zip"),get("city")].filter(Boolean).join(" "),get("region"),get("country")];
    return lines.filter(Boolean).join("\n");
  }
  function channelRows(c,section) {
    const area=kind=>{
      if(["home","mobile","home_fax"].includes(kind))return "home";
      if(["work","work_mobile","work_fax"].includes(kind))return "work";
      return "other";
    };
    const phones=(c.other_phones||[]).filter(r=>area(r.kind)===section).map(r=>[phoneKinds[r.kind],r.value]);
    const addresses=(c.other_addresses||[]).filter(r=>area(r.kind)===section).map(r=>[addressKinds[r.kind],address(r)]);
    return [...phones,...addresses];
  }
  function birthday(raw) {
    if(!raw)return "";
    const partial=raw.startsWith("--");
    const d=new Date((partial?"2000"+raw.slice(1):raw)+"T12:00:00");
    return Number.isNaN(+d)?raw:new Intl.DateTimeFormat(I18n.locale,{day:"numeric",month:"long",...(partial?{}:{year:"numeric"})}).format(d);
  }
  function compose(email){return call("window",{mode:"compose",seed:{type:"new",to:email,account:state.account}});}
  function group(parent,title,glyph,rows){
    const data=rows.filter(r=>r[1]);if(!data.length)return;
    const section=node("section","contact-group"),h=node("h3");h.innerHTML=icon(glyph);h.append(document.createTextNode(title));
    const dl=node("dl");
    for(const [label,value,isMail] of data){
      const dt=node("dt",null,label),dd=node("dd");
      if(isMail){const a=node("button","contact-email",value);a.type="button";a.title=I18n.translate("E-Mail an ")+value;a.onclick=wrap(()=>compose(value));dd.append(a);}
      else dd.textContent=value;
      dl.append(dt,dd);
    }
    section.append(h,dl);parent.append(section);
  }
  async function render(view,header){
    const tools=node("div","toolrow");tools.append(button(I18n.translate("Importieren"),"folder",ContactImport.open),button(I18n.translate("Kontaktlisten"),"contacts",MailTools.lists),...(typeof WorkGraph!=="undefined"&&WorkGraph.hasAccounts()?[button(tr("Firmenverzeichnis"),"contacts",()=>OrgBook.open()),button(tr("Firmenkontakte abgleichen"),"contacts",()=>OrgBook.saved())]:[]),button(tr("LDAP-Verzeichnis"),"search",()=>LdapBook.open()),button(I18n.translate("Neuer Kontakt"),"plus",()=>Forms.item("contacts"),"primary"));header.append(tools);
    view.classList.add("address-book");
    tools.append(button("Vorschläge verwalten","contacts",()=>{
      const key="skip26:"+state.root,box=node("div"),items=JSON.parse(localStorage.getItem(key)||"[]");
      if(!items.length)box.textContent="Keine ausgeblendeten Adressen.";
      for(const email of items){
        const b=button(email+" · Wieder vorschlagen","undo",()=>{
          localStorage.setItem(key,JSON.stringify(JSON.parse(localStorage.getItem(key)||"[]").filter(x=>x!==email)));b.remove()
        });box.append(b)
      }
      modal("Ausgeblendete Adressen",box)
    }),button("Doppelte Kontakte","contacts",async function duplicates27(){
      const api=(merge26,args={})=>call("contactListTools",{merge26,...args}),{people,undo,count,exceptions=[]}=await api("preview");
      const ignored=new Set(exceptions.map(x=>x.a+"-"+x.b)),byId=new Map(people.map(c=>[c.id,c]));
      const refresh=async()=>{await loadContacts();await duplicates27()};
      const box=node("div","poll-panel"),seen=new Map(),pairs=new Set();
      const compare=(a,b)=>{
        const body=node("div","poll-panel"),choose={};
        body.append(node("strong","",(a.name||a.email)+"  /  "+(b.name||b.email)));
        for(const [k,label] of Object.entries({name:"Name",home_email:"E-Mail privat",work_email:"E-Mail Arbeit",phone:"Telefon",mobile:"Mobil",work_phone:"Telefon Arbeit",company:"Firma",birthday:"Geburtstag",notes:"Notizen",department:"Abteilung",street:"Straße",city:"Ort",zip:"PLZ",country:"Land"})){
          if(!a[k]&&!b[k])continue;
          body.append(node("small","",label));const line=node("div","fields2");choose[k]=!a[k];
          for(const [v,second] of [[a,false],[b,true]]){
            const l=node("label","check"),r=node("input");r.type="radio";r.name="merge26"+k;r.checked=choose[k]===second;
            r.onchange=()=>choose[k]=second;l.append(r,v[k]||"–");line.append(l)
          }body.append(line)
        }
        let photo27=a.photo_key?"left":b.photo_key?"right":"none";
        if(a.photo_key||b.photo_key){
          const line=node("div","toolrow");body.append(node("strong","","Kontaktfoto"),line);
          for(const [key,c] of [["left",a],["right",b],["none",null]]){
            if(c&&!c.photo_key)continue;
            const l=node("label","check"),r=node("input");r.type="radio";r.name="photoChoice27";r.checked=photo27===key;
            r.onchange=()=>photo27=key;l.append(r,c?avatar(c,false,pictures):"Kein Foto");l.title=c?.name||"Kein Foto";r.ariaLabel=l.title;line.append(l);
          }
        }
        const both=node("input");both.type="checkbox";
        if(a.notes&&b.notes&&a.notes.trim()!==b.notes.trim()){
          const label=node("label","check"),preview=node("div","",a.notes.trim()+"\n\n"+b.notes.trim());
          preview.style.cssText="white-space:pre-wrap;overflow-wrap:anywhere;max-height:8em;overflow:auto";
          both.checked=true;label.append(both,"Beide Notizen behalten");body.append(label,preview);
          both.onchange=()=>{preview.hidden=!both.checked;for(const r of body.querySelectorAll('[name="merge26notes"]'))r.disabled=both.checked};both.onchange();
        }
        body.append(node("small","","Alle Mailadressen und Listen bleiben erhalten. Weitere Angaben stammen von der linken Karte. Bis zu zehn Schritte werden lokal gespeichert."),
          button("Sind verschiedene Personen","close",async()=>{await api("ignore",{left:a.id,right:b.id});await duplicates27()}));
        modal("Lokale Kontakte vergleichen",body,async()=>{await api("apply",{left:a.id,right:b.id,a,b,choose,photo27,both27:both.checked});await loadContacts()},"Zusammenführen")
      };
      if(undo)box.append(button("Letzte Zusammenführung rückgängig · "+count,"undo",async()=>{await api("undo");await refresh()}),
        button("Verlauf löschen …","trash",()=>confirmBox("Verlauf löschen","Danach lassen sich diese Zusammenführungen nicht mehr zurücknehmen.",async()=>{await api("clear");await duplicates27()})));
      if(exceptions.length){
        const d=node("details");d.append(node("summary","","Ausnahmen · "+exceptions.length));
        for(const {a,b} of exceptions){
          const name=id=>byId.get(id)?.name||byId.get(id)?.email||"Kontakt "+id;
          d.append(button(name(a)+" / "+name(b)+" · Wieder prüfen","restore",async()=>{await api("restore",{left:a,right:b});await duplicates27()}))
        }box.append(d)
      }
      for(const c of people){
        const keys=[c.email,c.home_email,c.work_email,...(c.other_emails||[])].filter(Boolean).map(x=>x.trim().toLowerCase());
        keys.push(...[c.phone,c.mobile,c.work_phone].map(x=>(x||"").replace(/\D/g,"")).filter(x=>x.length>=6));
        for(const key of new Set(keys)){
          const a=seen.get(key);if(!a){seen.set(key,c);continue}
          const id=Math.min(a.id,c.id)+"-"+Math.max(a.id,c.id);if(ignored.has(id)||pairs.has(id))continue;pairs.add(id);
          box.append(button((a.name||a.email)+" / "+(c.name||c.email)+" · "+key,"contacts",()=>compare(a,c)))
        }
      }
      if(!pairs.size)box.append(node("p","","Keine übereinstimmenden lokalen Kontakte gefunden."));
      modal("Doppelte Kontakte",box)
    }));
    const layout=node("div","contact-layout"),side=node("div","contact-directory"),detail=node("article","contact-detail");
    const search=node("input");search.type="search";search.placeholder=I18n.translate("Kontakte durchsuchen …");search.ariaLabel=I18n.translate("Kontakte durchsuchen");search.value=term;
    const searchBox=node("label","contact-search");searchBox.innerHTML=icon("search");searchBox.append(search);
    const status=node("small","contact-count",I18n.translate("Kontakte werden geladen …"));status.setAttribute("aria-live","polite");
    const filter=node("select","org-contact-filter");
    filter.ariaLabel=tr("Kontakte filtern");
    Organize.contactFilter(filter);
    filter.onchange=()=>{ directoryOffset=0;list.scrollTop=0;if(snapshot!==undefined)draw(); };
    const list=node("div","contact-rows");side.append(searchBox,filter,status,list);layout.append(side,detail);view.append(layout);
    list.setAttribute("role","region");list.ariaLabel=I18n.translate("Kontaktliste");list.tabIndex=0;
    layout.classList.toggle("show-contact",narrowDetail);
    list.addEventListener("scroll",()=>{if(list.isConnected && list.clientHeight)directoryOffset=list.scrollTop;},{passive:true});
    let observer, shownContact, snapshot, drawnTerm;
    let generation = 0, sorted = [], labels = new Map();
    const desk=Desk15.contacts(view,tools,layout,filter,side,draw);
    const pictures=ContactPictures.gallery();
    const norm=x=>String(x||"").toLocaleLowerCase(I18n.locale).normalize("NFKD").replace(/\p{M}/gu,"");
    function matches(c){
      const phones=[c.phone,c.mobile,c.work_phone,...(c.other_phones||[]).map(r=>r.value)].filter(Boolean);
      const addresses=[address(c,"home"),address(c,"work"),...(c.other_addresses||[]).map(r=>address(r))];
      return [c.name,c.company,c.office22,c.department,c.job_title,c.honorific,...Organize.contactInfo(c).categories,...phones,...phones.map(v=>v.replace(/\D/g,"")),...addresses,...emails(c).map(a=>a[0])].map(norm).join(" ");
    }
    function show(c){
      if(c && c===shownContact)return;
      shownContact=c;
      observer?.disconnect();detail.replaceChildren();
      const back=button(I18n.translate("Zur Kontaktliste"),"chevron_left",()=>{
        narrowDetail=false;layout.classList.remove("show-contact");
        const row=list.querySelector('[aria-pressed=true]');row?.focus({preventScroll:true});
      },"back-to-contacts");
      detail.append(back);
      if(!c){detail.append(emptyState("contacts",(term||filter.value)?I18n.translate("Kein Kontakt passt zu deiner Suche."):I18n.translate("Lege deinen ersten Kontakt über „Neuer Kontakt“ an.")));return;}
      const head=node("header","contact-heading"),identity=node("div","contact-identity"),words=node("div");
      const title=node("h2",null,[c.honorific,c.name||c.email].filter(Boolean).join(" "));
      const secondary=[c.job_title,c.company].filter(Boolean).join(" · ") || c.email;
      words.append(title);if(secondary)words.append(node("p",null,secondary));const pictureLabel=c.photo_key?I18n.translate("Kontaktfoto ändern"):I18n.translate("Kontaktfoto hinzufügen");
      const picture=button(pictureLabel,"",async()=>{await Forms.item("contacts",c.id);$("#dialog .choose-photo")?.focus();},"contact-photo-button");
      const badge=node("span","contact-photo-badge");badge.innerHTML=icon("image");picture.replaceChildren(avatar(c,true,pictures),badge);identity.append(picture,words);
      const actions=node("div","toolrow");
      Organize.contactActions(c,actions,words,()=>{
        if(!view.isConnected)return;
        Organize.contactFilter(filter);
        labels.set(c.id,matches(c));
        shownContact=null;
        draw();
      });
      actions.append(button(I18n.translate("Bearbeiten"),"edit",()=>Forms.item("contacts",c.id)));
      actions.append(ib(I18n.translate("Kontakt löschen"),"trash",()=>confirmBox(I18n.translate("Kontakt löschen"),
        tr(c.dav_name?"{name} auch aus „{book}“ löschen?":"{name} aus dem Adressbuch löschen?",{name:c.name||c.email,book:c.dav_name}),async()=>{
          await call("deleteItem",{table:"contacts",id:c.id,dav_etag:c.dav_etag});selected=0;await Forms.section("contacts");Reminders.tick();
        },I18n.translate("Löschen"))));
      head.append(identity,actions);detail.append(head,Desk15.quick(c,compose));
      const connected=state.prefs.options134?.links16?.[c.id]||[];
      if(connected.length){const linked=node("div","s16");linked.append(node("strong",null,"Verknüpfte Kontakte"));for(const person of sorted.filter(x=>connected.includes(x.id)))linked.append(button([person.name,person.email,person.phone].filter(Boolean).join(" · "),"contacts",()=>{selected=person.id;show(person)}));detail.append(linked);}
      const summary=node("div","contact-summary"),cards=node("div","contact-groups");
      detail.append(summary);summary.append(cards);
      group(cards,I18n.translate("Privat"),"contacts",[[I18n.translate("E-Mail"),c.home_email,true],[I18n.translate("Telefon privat"),c.phone],[I18n.translate("Handy"),c.mobile],[I18n.translate("Geburtstag"),birthday(c.birthday)],[I18n.translate("Anschrift"),address(c,"home")],...channelRows(c,"home")]);
      group(cards,I18n.translate("Geschäftlich"),"briefcase",[[I18n.translate("Firma"),c.company],[I18n.translate("Position"),c.job_title],[I18n.translate("Abteilung"),c.department],["Büro",c.office22],[I18n.translate("E-Mail"),c.work_email,true],[I18n.translate("Telefon geschäftlich"),c.work_phone],[I18n.translate("Anschrift"),address(c,"work")],...channelRows(c,"work")]);
      group(cards,I18n.translate("Weitere Kontaktdaten"),"contacts",channelRows(c,"other"));
      group(cards,I18n.translate("Weitere E-Mail-Adressen"),"mail",(c.other_emails||[]).map((e,i)=>[I18n.translate("Adresse ")+(i+1),e,true]));
      group(cards,I18n.translate("Notizen"),"notes",[[I18n.translate("Notiz"),c.notes]]);
      if(!cards.childNodes.length)detail.append(node("p","contact-empty",I18n.translate("Über „Bearbeiten“ kannst du die Kontaktdaten ergänzen.")));
      if(c.dav_name)detail.append(node("small","contact-source",c.dav_name));
      const more=button(I18n.translate("Vollständige Kontaktkarte"),"contacts",()=>{
        const full=node("div","contact-full"),copy=cards.cloneNode(true);
        for(const mail of copy.querySelectorAll(".contact-email"))mail.onclick=wrap(()=>compose(mail.textContent));
        if(c.photo_key)full.append(avatar(c,true,pictures));full.append(copy);modal(c.name||c.email||I18n.translate("Kontaktdaten"),full);
      },"contact-overflow");
      detail.append(more);more.hidden=true;
      MailComfort.contactHistory(detail,c);
      function measure(){
        if(!detail.clientHeight)return;
        const height=cards.offsetHeight + parseFloat(getComputedStyle(cards).marginTop) + parseFloat(getComputedStyle(cards).marginBottom);
        const available=summary.clientHeight+(more.hidden?0:more.offsetHeight+parseFloat(getComputedStyle(more).marginTop));
        more.hidden=height<=available+1;
        const bottom=summary.getBoundingClientRect().bottom;
        for(const mail of cards.querySelectorAll(".contact-email"))mail.tabIndex=!more.hidden && mail.getBoundingClientRect().bottom>bottom ? -1 : 0;
      }
      observer=new ResizeObserver(measure);observer.observe(detail);observer.observe(cards);measure();
    }
    function draw(){
      pictures.reset();
      const rows=document.createDocumentFragment();
      const tokens=norm(term).trim().split(/\s+/).filter(Boolean);
      desk.refresh(sorted);
      const recent=filter.value==="recent15";
      const pool=recent?[...sorted].sort((a,b)=>b.id-a.id).slice(0,25):sorted;
      const visible=pool.filter(c=>(recent||Organize.contactMatch(c,filter.value)) && tokens.every(t=>labels.get(c.id).includes(t)));
      if(desk.reverse())visible.reverse();
      let letter="";
      const active=visible.find(c=>c.id===selected)||visible[0];selected=active?.id||0;
      drawnTerm=term;
      status.textContent=(term||filter.value) ? I18n.translate("{shown} von {total} Kontakten",{shown:visible.length.toLocaleString(I18n.locale),total:sorted.length.toLocaleString(I18n.locale)}) : I18n.translate(sorted.length===1?"{count} Kontakt":"{count} Kontakte",{count:sorted.length.toLocaleString(I18n.locale)});
      for(const c of visible){
        const row=node("button","contact-row");row.type="button";row.dataset.contactId=c.id;row.setAttribute("aria-pressed",String(c.id===selected));
        const words=node("span","contact-row-text");words.append(node("strong",null,c.name||c.email));
        const sub=c.company||c.email||c.mobile||c.phone||c.work_phone||c.other_phones?.[0]?.value;if(sub)words.append(node("small",null,sub));
        const initial=(c.name||c.email||"#").slice(0,1).toLocaleUpperCase();
        if(!recent && letter!==initial){letter=initial;row.dataset.initial=letter;}
        row.append(avatar(c,false,pictures),words);
        {
          const star=node("span","org-contact-flag");
          star.innerHTML=icon("star");star.title=tr("Kontaktfavorit");
          if(!Organize.contactInfo(c).favorite)star.classList.add("off15");
          star.onclick=e=>{e.stopPropagation();row.click();detail.querySelector(".org-contact-star")?.click()};
          row.append(star);
        }
        row.onclick=()=>{selected=c.id;
          if(view.clientWidth<=670){narrowDetail=true;layout.classList.add("show-contact");}
          for(const item of list.children)item.setAttribute("aria-pressed",String(item===row));show(c);};
        row.ondblclick=wrap(()=>Forms.item("contacts",c.id));row.onkeydown=e=>{
          const next=e.key==="ArrowDown"?row.nextElementSibling:e.key==="ArrowUp"?row.previousElementSibling:null;
          if(next){e.preventDefault();next.focus();next.click();}
        };rows.append(row);
      }
      list.replaceChildren(rows);
      show(active);
    }
    search.addEventListener("input",()=>{
      term=search.value;
      directoryOffset=0;
      list.scrollTop=0;
      if(snapshot!==undefined)draw();
    });
    async function loadContacts(){
      const request=++generation;
      let records;
      try {
        records=await call("organizer",{table:"contacts",summary:true});
      } catch(error) {
        if(!view.isConnected || request!==generation)return;
        if(snapshot===undefined)status.textContent=I18n.translate("Kontakte konnten nicht geladen werden.");
        throw error;
      }
      if(!view.isConnected || request!==generation)return;
      const nextSnapshot=JSON.stringify([records,state.prefs.contact_labels,state.prefs.categories,state.prefs.options134?.links16]);
      if(nextSnapshot===snapshot){
        if(drawnTerm===term && (shownContact?.id||0)===selected)return;
      }else{
        Organize.contactFilter(filter);
        sorted=records.sort((a,b)=>collator.compare(a.name||a.email||"",b.name||b.email||""));
        labels=new Map(sorted.map(c=>[c.id,matches(c)]));
        snapshot=nextSnapshot;
      }
      draw();
      list.scrollTop=directoryOffset;
    }
    refreshers.set(view,loadContacts);
    return loadContacts();
  }
  function refresh(view){
    return refreshers.get(view)?.();
  }
  function focusSearch(){
    const input=$(".address-book .contact-search input");
    if(!input)return;
    narrowDetail=false;
    input.closest(".contact-layout").classList.remove("show-contact");
    input.focus();
    input.select();
  }

  function editor(x,fld,area) {
    const field=(label,k,type="text")=>fld(label,"i-"+k,x[k]||"",type);
    const clear=(label,k,type)=>'<div class="contact-clearable">'+field(label,k,type)+'<button type="button" class="contact-clear" data-clear="'+k+'" aria-label="'+esc(label)+' entfernen" title="'+esc(label)+' entfernen">'+icon("close")+'</button></div>';
    const postal=(p)=>'<fieldset class="contact-postal"><legend>'+(p==="home"?I18n.translate("Private Anschrift"):I18n.translate("Geschäftliche Anschrift"))+'</legend><div class="contact-fields">'+addrFields.map(([k,l])=>field(l,p+"_"+k)).join("")+'</div><button type="button" class="contact-clear-address" data-postal="'+p+'">'+icon("trash")+I18n.html('Anschrift entfernen</button></fieldset>');
    const tabs=[["home",I18n.translate("Privat")],["work",I18n.translate("Geschäftlich")],["extra",I18n.translate("Weitere Angaben")]];
    return '<div class="contact-edit"><div class="contact-photo-edit"></div><div class="contact-name">'+field(I18n.translate("Name"),"name")+field(I18n.translate("Titel / Namenszusatz"),"honorific")+I18n.html('</div><div class="contact-tabs" role="tablist" aria-label="Kontaktbereiche">')+tabs.map(([k,l],i)=>'<button type="button" role="tab" id="ct-'+k+'" aria-controls="cp-'+k+'" aria-selected="'+(i===0)+'" tabindex="'+(i===0?0:-1)+'">'+l+'</button>').join("")+'</div>'+
      '<div role="tabpanel" id="cp-home" aria-labelledby="ct-home"><div class="contact-fields">'+clear(I18n.translate("Private E-Mail-Adresse"),"home_email","email")+clear(I18n.translate("Telefon privat"),"phone","tel")+clear(I18n.translate("Handy"),"mobile","tel")+field(I18n.translate("Geburtstag"),"birthday",(x.birthday||"").startsWith("--")?"text":"date")+'</div>'+postal("home")+'</div>'+
      '<div role="tabpanel" id="cp-work" aria-labelledby="ct-work" hidden><div class="contact-fields">'+field(I18n.translate("Firma"),"company")+field(I18n.translate("Position / Funktion"),"job_title")+field(I18n.translate("Abteilung"),"department")+field("Büro","office22")+clear(I18n.translate("Telefon geschäftlich"),"work_phone","tel")+clear(I18n.translate("Geschäftliche E-Mail-Adresse"),"work_email","email")+'</div>'+postal("work")+'</div>'+
      I18n.html('<div role="tabpanel" id="cp-extra" aria-labelledby="ct-extra" hidden><h3>Weitere E-Mail-Adressen</h3><div class="contact-aliases"></div><button type="button" class="contact-add">')+icon("plus")+I18n.html(' E-Mail-Adresse hinzufügen</button>')+
      I18n.html('<h3>Weitere Telefonnummern</h3><div data-entries="other_phones"></div><button type="button" class="contact-add-entry" data-add="other_phones">')+icon("plus")+I18n.html(' Telefonnummer hinzufügen</button>')+
      I18n.html('<h3>Weitere Anschriften</h3><div data-entries="other_addresses"></div><button type="button" class="contact-add-entry" data-add="other_addresses">')+icon("plus")+I18n.html(' Anschrift hinzufügen</button>')+area(I18n.translate("Notizen"),"i-notes",x.notes)+'</div></div>';
  }
  function bindEntries(body, x, postal) {
    const key=postal?"other_addresses":"other_phones";
    const kinds=postal?addressKinds:phoneKinds;
    const list=body.querySelector('[data-entries="'+key+'"]'), add=body.querySelector('[data-add="'+key+'"]');
    function append(data, focus) {
      const row=node("div",postal?"contact-extra-address":"contact-extra-phone");
      if(data.source)row.dataset.source=data.source;
      const fields=node("div","contact-fields"), select=node("select");
      select.dataset.field="kind";
      for(const [value,title] of Object.entries(kinds))select.add(new Option(title,value));
      select.value=data.kind||"home";
      function field(label,control) {
        const wrap=node("label","field");
        wrap.append(node("span",null,label),control);
        fields.append(wrap);
      }
      field(postal?I18n.translate("Art der Anschrift"):I18n.translate("Art der Nummer"),select);
      let first;
      for(const [k,label] of postal?addrFields:[["value",I18n.translate("Telefonnummer")]]) {
        const input=node("input");
        input.type=postal?"text":"tel";
        input.dataset.field=k;
        input.value=data[k]||"";
        field(label,input);
        first??=input;
      }
      const remove=ib(postal?I18n.translate("Weitere Anschrift entfernen"):I18n.translate("Weitere Telefonnummer entfernen"),"trash",()=>{
        row.remove();add.focus();
      });
      remove.type="button";
      row.append(fields,remove);list.append(row);
      if(focus)first.focus();
    }
    for(const data of x[key]||[])append(data,false);
    add.onclick=()=>append({},true);
  }
  function bind(body,x){
    ContactPictures.bind(body,x,avatar(x,true));
    const tabs=[...body.querySelectorAll('[role="tab"]')];
    function activate(tab){for(const button of tabs){const active=button===tab;button.setAttribute("aria-selected",String(active));button.tabIndex=active?0:-1;body.querySelector("#"+button.getAttribute("aria-controls")).hidden=!active;}}
    tabs.forEach((tab,i)=>{tab.onclick=()=>activate(tab);tab.onkeydown=e=>{const dir=e.key==="ArrowRight"?1:e.key==="ArrowLeft"?-1:0;if(dir){e.preventDefault();const next=tabs[(i+dir+tabs.length)%tabs.length];activate(next);next.focus();}};});
    body.addEventListener("invalid",e=>{const panel=e.target.closest('[role="tabpanel"]');if(panel?.hidden)activate(body.querySelector("#"+panel.getAttribute("aria-labelledby")));},true);
    for(const button of body.querySelectorAll("[data-clear]")){const input=body.querySelector("#i-"+button.dataset.clear);button.onclick=()=>{input.value="";input.focus();};}
    for(const button of body.querySelectorAll("[data-postal]"))button.onclick=()=>{const p=button.dataset.postal;for(const [k] of addrFields)body.querySelector("#i-"+p+"_"+k).value="";body.querySelector("#i-"+p+"_street").focus();};
    const list=body.querySelector(".contact-aliases"),add=body.querySelector(".contact-add");
    function alias(value,focus){const row=node("div","contact-alias");const input=node("input");input.type="email";input.value=value;input.placeholder="name@beispiel.de";input.ariaLabel=I18n.translate("Weitere E-Mail-Adresse");
      const remove=ib(I18n.translate("Weitere E-Mail-Adresse entfernen"),"trash",()=>{row.remove();add.focus();});remove.type="button";row.append(input,remove);list.append(row);if(focus)input.focus();}
    for(const e of x.other_emails||[])alias(e,false);add.onclick=()=>alias("",true);
    bindEntries(body,x,false);
    bindEntries(body,x,true);
  }
  async function collect(body,data){
    await ContactPictures.collect(body,data);
    data.other_emails=[...body.querySelectorAll(".contact-alias input")].map(i=>i.value.trim()).filter(Boolean);
    for(const list of body.querySelectorAll("[data-entries]")){
      data[list.dataset.entries]=[...list.children].map(row=>{
        const entry=Object.fromEntries([...row.querySelectorAll("[data-field]")].map(e=>[e.dataset.field,e.value.trim()]));
        if(row.dataset.source)entry.source=Number(row.dataset.source);
        return entry;
      }).filter(entry=>Object.keys(entry).some(k=>k!=="source" && k!=="kind" && entry[k]));
    }
    const all=[data.home_email,data.work_email,...data.other_emails].map(e=>(e||"").trim().toLowerCase()).filter(Boolean);
    if(new Set(all).size!==all.length)throw Error(I18n.translate("Eine E-Mail-Adresse steht mehrfach in diesem Kontakt."));
    if(!data.name.trim() && !all.length)throw Error(I18n.translate("Gib einen Namen oder eine E-Mail-Adresse ein."));
  }
  function saved(id){
    selected=id;term="";
    const filter=$(".address-book .org-contact-filter");
    if(filter)filter.value="";
    const input=$(".address-book .contact-search input");
    if(input)input.value="";
  }
  return {render,refresh,focusSearch,editor,bind,collect,saved};
})();
