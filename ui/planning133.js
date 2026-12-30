"use strict";
const Planning133=(()=>{
  const el=(tag,label="",cls="")=>{const e=document.createElement(tag);e.className=cls;e.textContent=label;return e;};
  const send=(op,args={})=>call("planning133",{op,...args});
  const config=()=>state.prefs?.planner_grid?.plan133||{};
  function settings(parent,c){
    const box=el("details"),rows=el("div"),defaults=el("div","","toolrow");
    box.id="settings133";box.append(el("summary",tr("Standarddauer, Zeitzone und Sperrzeiten")),defaults);
    function field(name,key){
      const label=el("label",tr(name)+" · "+tr("Minuten"),"field"),input=el("input");
      Object.assign(input,{type:"number",min:"1",max:"1440",value:c[key]||30,id:"default-"+key,required:true});
      label.append(input);defaults.append(label);return input;
    }
    const business=field("Geschäftlich","business"),priv=field("Privat","private");
    const shorten=el("input"),option=el("label","","check");
    shorten.type="checkbox";shorten.checked=!!c.shorten25;
    option.append(shorten,"Neue geschäftliche Termine kürzen · unter einer Stunde um 5, sonst um 10 Minuten");box.append(option);
    const zone=el("select"),label=el("label",tr("Zweite Zeitzone"),"field");
    zone.id="zone133";zone.add(new Option(tr("Aus"),""));
    for(const z of new Set(["UTC",...(Intl.supportedValuesOf?.("timeZone")||["Europe/Berlin","America/New_York","Asia/Tokyo"])]))zone.add(new Option(z,z));
    zone.value=c.zone||"";label.append(zone);
    function add(b={}){
      const row=el("div","","toolrow"),name=el("input"),day=el("select"),a=el("input"),z=el("input");
      name.value=b.name||tr("Mittagspause");name.size=12;name.maxLength=80;
      day.add(new Option(tr("Arbeitstage"),"-1"));day.add(new Option(tr("Täglich"),"-2"));
      for(let i=0;i<7;i++)day.add(new Option(new Date(2026,0,5+i).toLocaleDateString(I18n.locale,{weekday:"short"}),i));
      day.value=b.day??-1;a.type=z.type="time";a.value=b.from||"12:00";z.value=b.to||"13:00";
      row.append(name,day,a,z,ib(tr("Entfernen"),"trash",()=>row.remove()));rows.append(row);
      row.read=()=>{
        if(!a.value||!z.value||a.value>=z.value)throw Error(tr("Ungültige Uhrzeit."));
        return {name:name.value.trim()||tr("Sperrzeit"),day:+day.value,from:a.value,to:z.value};
      };
    }
    for(const b of c.blocks||[])add(b);
    const other=zone.cloneNode(true),third=el("label","Dritte Zeitzone","field");other.id="zone16";other.value=c.third||"";third.append(other);
    const nick=el("input"),nick3=el("input");
    for(const [x,z,l] of [[nick,zone,label],[nick3,other,third]]){
      x.maxLength=18;x.placeholder="Kurzname";x.value=c.names?.[z.value]||"";l.append(x);
      z.onchange=()=>x.value=c.names?.[z.value]||"";
    }
    box.append(label,third,button("Zeitzonen tauschen","calendar",()=>{const v=other.value;other.value=zone.value;zone.value=v;const n=nick.value;nick.value=nick3.value;nick3.value=n}),rows,button(tr("Sperrzeit hinzufügen"),"plus",()=>add()));parent.append(box);
    box.addEventListener("invalid",()=>box.open=true,true);
    return ()=>({shorten25:shorten.checked,business:+business.value,private:+priv.value,zone:zone.value,third:other.value,names:{...c.names,[zone.value]:nick.value.trim(),[other.value]:nick3.value.trim()},blocks:[...rows.children].map(r=>r.read())});
  }
  function type(value){
    const key=["online","onsite","hybrid"].find((x,i)=>[x,tr(["Online","Vor Ort","Hybrid"][i]).toLowerCase()].includes(value.trim().toLowerCase()));
    if(!key)throw Error(tr("Bitte die Kalenderregeln prüfen."));return key;
  }
  function zone(days,ruler,head,whole,body,lo){
    const all=[...new Set([config().zone,config().third].filter(Boolean))];if(!all.length)return;
    const compact=all.length>1&&window.innerWidth<1440;
    let index=0;
    function draw26(){
    ruler.querySelectorAll(".extra26").forEach(e=>e.remove());
    const zones=compact?[all[index]]:all;

    for(const z of [...zones].reverse()){
    let fmt;
    try{fmt=new Intl.DateTimeFormat("de-DE",{timeZone:z,hour:"2-digit",minute:"2-digit"});}catch{return;}
    for(const section of [head,whole,body])section.style.gridTemplateColumns=(zones.length===2?"174":"115")+"px repeat(var(--columns), minmax(0,1fr))";
    const title=head.firstElementChild;title.title=zones.join(" / ");title.textContent=zones.map(v=>config().names?.[v]||v.split("/").pop().replaceAll("_"," ")).join(" · ");title.style.cssText="overflow:hidden;text-overflow:ellipsis;white-space:nowrap";
    [...ruler.children].forEach((t,i)=>{
      const date=new Intl.DateTimeFormat("sv-SE",{timeZone:z,year:"numeric",month:"2-digit",day:"2-digit"});
      const list=days.map(d=>{
        const local=new Date(d.getFullYear(),d.getMonth(),d.getDate(),lo+i),there=date.format(local),here=Planner.iso(d);
        return fmt.format(local)+(there>here?"⁺¹":there<here?"⁻¹":"");
      });
      const extra=el("span",list[0]+(new Set(list).size>1?"*":""),"muted");
      extra.classList.add("extra26");extra.style.float="left";extra.title=z+"\n"+days.map((d,j)=>Planner.iso(d)+" · "+list[j]).join("\n");
      extra.style.marginRight="5px";t.prepend(extra);
    });
    }
    }
    draw26();
    if(compact){
      const title=head.firstElementChild;title.tabIndex=0;title.setAttribute("role","button");title.style.cursor="pointer";
      title.onclick=()=>{index=1-index;draw26()};
      title.onkeydown=e=>{if(e.key==="Enter"||e.key===" "){e.preventDefault();title.click()}};
    }
  }
  let holds=[];
  function blocks(days){
    const list=[];
    for(const day of days){
      const stamp=v=>+new Date(Planner.iso(day)+"T"+v);
      for(const b of config().blocks||[]){
        if(b.day===-2||(b.day===-1&&CalendarActions.hours(day).active)||b.day===(day.getDay()+6)%7)
          list.push({begin:stamp(b.from),end:stamp(b.to),title:b.name,busy:true});
      }
    }
    if(days.length){
      const end=new Date(days.at(-1));end.setDate(end.getDate()+1);
      for(const h of holds)if(h.begin<+end&&h.end>+days[0])list.push({...h,title:tr("Reserviert")+" · "+h.title,busy:true});
    }
    return list;
  }
  async function range(first,after){
    const data=await send("schedule");holds=data?.holds||[];
    const days=[];for(const d=new Date(first);d<after;d.setDate(d.getDate()+1))days.push(new Date(d));
    return blocks(days);
  }
  const offered=new Set();
  async function due(){
    if(typeof mode==="undefined"||mode!=="main"||!state.accounts?.length||AppLock.locked||document.querySelector("dialog[open]"))return;
    const schedule=await send("schedule");
    for(const id of schedule?.due||[]){
      if(offered.has(id))continue;
      const p=(await call("mailPollList",{token:id}))[0];
      if(!p?.available?.length||p.closed||p.event)continue;
      if(AppLock.locked||document.querySelector("dialog[open]"))return;
      offered.add(id);await MailPolls.remind(p,true);break;
    }
  }
  const tick=()=>due().catch(()=>{});
  if(typeof window!=="undefined"){setTimeout(tick,12000);setInterval(tick,60000);}
  function best(p){
    const optional=new Set(p.optional||[]);
    const required=xs=>(xs||[]).filter(x=>!optional.has(x.toLowerCase())).length;
    const score=o=>[required(o.people),-required(o.declined),required(o.maybe),o.people.length,(o.maybe||[]).length,-Date.parse(o.start)];
    return p.options.filter(o=>Date.parse(o.start)>Date.now()&&o.people.length).sort((a,b)=>{
      const x=score(a),y=score(b);
      for(let i=0;i<x.length;i++)if(x[i]!==y[i])return y[i]-x[i];
      return 0;
    })[0];
  }
  function confirmText(title,text,yes){
    return new Promise(resolve=>{
      const dialog=el("dialog"),p=el("div","","poll-panel"),body=el("div",text);
      body.style.cssText="white-space:pre-wrap;overflow-wrap:anywhere;max-height:48vh;overflow:auto";
      dialog.style.cssText="max-width:min(630px,90vw);background:var(--deep);color:inherit;padding:20px";
      const actions=el("div","","toolrow");
      actions.append(button(tr("Zurück"),"",()=>dialog.close()),button(yes,"",()=>dialog.close("yes"),"primary"));
      p.append(el("strong",title),body,actions);dialog.append(p);document.body.append(dialog);
      dialog.onclose=()=>{dialog.remove();resolve(dialog.returnValue==="yes"&&!AppLock.locked);};
      dialog.showModal();
    });
  }
  function missing(info,people,when){
    return people.filter(email=>!(info?.grants||[]).some(g=>{
      if(g.expires&&!(Date.parse(g.expires)>when))return false;
      return g.scope==="anonymous"||g.email?.toLowerCase()===email;
    }));
  }
  function offer134(name,pick){
    return new Promise(resolve=>{
      const dlg=el("dialog"),panel=el("div","","poll-panel");
      dlg.style.cssText="background:var(--deep);color:inherit;padding:20px";
      panel.append(el("strong",name+" · "+tr("Zugriff nicht bestätigt")),pick,
        button(tr("Freigabe bearbeiten"),"rules",()=>dlg.close("edit")),
        button(tr("Ohne Änderung weiter"),"",()=>dlg.close("next")));
      dlg.append(panel);document.body.append(dlg);dlg.onclose=()=>{dlg.remove();if(dlg.returnValue==="next")resolve(false);else if(dlg.returnValue==="edit"&&!AppLock.locked)resolve(true);else resolve(null)};dlg.showModal();
    });
  }
  async function preflight(data,editor,due){
    const people=[...new Set([data.to,data.cc,data.bcc].flatMap(x=>RecipientPicker.spans(x||"").map(s=>RecipientPicker.normalized(s.raw).toLowerCase())).filter(Boolean))];
    if(!people.length)return true;
    const warnings=[];
    if(data.calendar?.event&&data.calendar.method==="REQUEST"){
      const info=await send("privacy",{id:data.calendar.event});
      const domain=state.accounts.find(a=>a.id===data.account_id)?.email?.toLowerCase().split("@").pop();
      const domains=new Set([domain,...(state.prefs?.online_rooms?.by_people?.domains||[])]);
      const others=people.filter(x=>!domains.has(x.split("@").pop()));
      if(others.length&&(info?.privacy133||info?.calendar_private)){
        warnings.push([tr("Vertraulicher Termin mit externen Teilnehmern"),others.join(", "),info.details?tr("Beschreibung"):"",data.files?.length?tr("Anhänge")+" · "+data.files.length:""].filter(Boolean).join("\n"));
      }
    }
    const files=[...LinkCards.collect(editor).values()].filter(x=>x.checkable);
    if(files.length){
      let auth;
      if(WorkGraph.hasAccounts()&&!state.prefs.work_offline){
        if(!await confirmText(tr("Freigaben prüfen"),files.map(x=>x.host+" · "+x.name).join("\n"),tr("Freigaben prüfen")))return false;
        auth=await WorkGraph.args("files",0);if(!auth)return false;
      }
      for(const f of files){
        let info;
        if(auth)try{info=await call("linkCards",{...auth,op:"inspect",url:f.url});}catch{}
        const unclear=missing(info,people,Math.max(Date.now(),(due||0)*1000));
        if(info?.check&&unclear.length){
          const pick=document.createElement("select");
          for(const addr of unclear)pick.add(new Option(addr,addr));
          const offer=await offer134(f.name,pick);if(offer===null)return false;if(offer){
            LinkCards.review({...auth,url:f.url},info,()=>{
              if(!editor.isConnected||![...LinkCards.collect(editor).values()].some(x=>x.url===f.url))throw Error(tr("Dateilink erneut prüfen."));
            },pick.value);
            return false;
          }
        }
        if(unclear.length)warnings.push(f.name+" · "+tr("Zugriff nicht bestätigt")+"\n"+unclear.join(", "));
      }
    }
    if(AppLock.locked)return false;
    return !warnings.length||await confirmText(tr("Vor dem Senden prüfen"),warnings.join("\n\n"),tr("Trotzdem senden"));
  }
  async function choose(feature,op,title,describe,action){
    const auth=await WorkGraph.args(feature);if(!auth)return;
    const rows=await send(op,auth);
    if(!rows.length)return notify(tr("Keine Ergebnisse"));
    const panel=el("div","","poll-panel"),field=el("select"),details=el("p");
    rows.forEach((v,i)=>field.add(new Option(describe(v)||v.id,i)));
    field.onchange=()=>details.textContent=describe(rows[+field.value]);field.onchange();
    panel.append(field,details);
    modal(title,panel,async()=>{const v=rows[+field.value];formDone();await action(auth,v);},tr("Vorschau"));
  }
  function plain(html){
    const template=document.createElement("template");template.innerHTML=html;
    const doc=template.content;
    doc.querySelectorAll("script,style,head,title,noscript,svg,iframe,object").forEach(x=>x.remove());
    doc.querySelectorAll("p,div,li,br,h1,h2,h3,tr").forEach(x=>x.after("\n"));
    return doc.textContent.replace(/\n{3,}/g,"\n\n").trim();
  }
  const note=()=>choose("notesRead133","pages",tr("OneNote als Entwurf"),p=>p.title,async(auth,page)=>{
    const text=plain(await send("content",{...auth,page:page.id}));
    if(!text)return notify(tr("Kein Text verfügbar."));
    if(await confirmText(page.title,text,tr("Entwurf öffnen")))await call("window",{mode:"compose",seed:{type:"new",account:auth.account,dropAccount:auth.account,subject:page.title,text}});
  });
  const chatName=c=>[c.title,...c.members].filter(Boolean).join(" · ");
  const share=m=>choose("share133","chats",tr("In Teams teilen"),chatName,async(auth,chat)=>{
    const args={...auth,kind:"mail",id:m.id};
    const v=await send("preview",args);
    if(await confirmText(tr("In Teams teilen"),v.destination+"\n"+chatName(chat)+"\n\n"+v.title+"\n\n"+v.text,tr("Senden"))){
      await send("share",{...args,revision:v.revision,chat,confirmed:true});notify(tr("Übertragung bestätigt."));
    }
  });
  async function presence(m){
    const email=RecipientPicker.normalized(m.sender_email||m.sender||"");
    const auth=await WorkGraph.args("presence133");if(!auth)return;
    const recipients=[...new Set([m.recipient,m.cc].flatMap(x=>RecipientPicker.spans(x||"").map(y=>RecipientPicker.normalized(y.raw))).filter(x=>x&&x!==email))];
    const p=await send("presence",{...auth,email});
    const names={Available:"Verfügbar",Away:"Abwesend",Busy:"Beschäftigt",DoNotDisturb:"Nicht stören",Offline:"Offline",PresenceUnknown:"Unbekannt"};
    const box=el("div");box.append(el("p",tr(names[p.availability]||p.availability||"Unbekannt")+" · "+(p.activity||"")));
    for(const address of recipients){
      const b=button(address+" · "+tr("Anwesenheit abrufen"),"contacts",async()=>{
        const result=await send("presence",{...auth,email:address});
        b.textContent=address+" · "+tr(names[result.availability]||result.availability||"Unbekannt");
      });box.append(b);
    }
    modal("Teams · "+email,box);
  }
  return {confirmText,range,blocks,zone,settings,type,best,due,preflight,missing,plain,note,share,presence};
})();
