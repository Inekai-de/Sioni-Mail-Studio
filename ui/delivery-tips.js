"use strict";
const DeliveryTips=(()=>{
  // Each editor has its own in-memory snapshot. No MailTip is added to the
  // draft, the address book, the message or the local failure history.
  let localAccount=0,local=new Map(),lookup=null;
  const valid=address=>/^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(address);
  const recipients=list=>[...new Set(list.filter(valid).map(x=>x.toLowerCase()))].sort();
  const key=(account,list)=>JSON.stringify([account,list]);
  const load=account=>account ? call("deliveryTips",{op:"local",account}) : Promise.resolve([]);
  function setLocal(account,rows) {
    localAccount=account;
    local=new Map(rows.map(row=>[row.address,row]));
  }
  function assess(account,addresses) {
    const failed=[],online=[];
    if(lookup && (lookup.key!==key(account,addresses) || Date.now()>=lookup.expires))lookup=null;
    for(const address of addresses){
      const last=localAccount===account && local.get(address);
      if(last)failed.push([address,tr("Frühere Zustellung fehlgeschlagen"),last.code,last.date && dateTime(last.date)].filter(Boolean).join(" · "));
      const tip=lookup?.byAddress.get(address);
      if(!tip || tip.unavailable)continue;
      if(tip.auto_reply)online.push(address+" · "+tr("Abwesenheitsantwort aktiv"));
      if(tip.full)online.push(address+" · "+tr("Postfach voll"));
      if(tip.restricted)online.push(address+" · "+tr("Zustellung eingeschränkt"));
      if(tip.moderated)online.push(address+" · "+tr("Freigabe durch Moderation erforderlich"));
      if(tip.external>0)online.push(address+" · "+(tip.total!=null?
        tr("Externe Mitglieder im Verteiler ({external} von {total})",tip):
        tr("Externe Mitglieder im Verteiler ({external})",tip)));
    }
    return {failed,online};
  }
  // Keep the intended audience local to this composer. Lists are already
  // expanded by the picker. Only addresses still in the fields count.
  let audience=null;
  function distribution(){
    const groups=new Map();
    const context={limit:10,types:null,pending:null};
    function refresh(account,draw){
      // Selecting several lists at once needs one shared local lookup.
      if(!groups.size || !account || context.pending)return;
      const task=call("deliveryTips",{op:"addressTypes",account}).then(rows=>new Map(Object.entries(rows)));
      context.pending=task;
      task.then(types=>{
        context.pending=null;
        if(audience===context && !AppLock.locked){
          context.types=types;
          draw();
        }
      },()=>{context.pending=null;context.types=null;});
    }
    function select(group){
      if(!group?.id || !["private","business"].includes(group.kind))return false;
      const seen=groups.get(group.id);
      const members=new Set([...(seen?.members||[]), ...recipients(group.members)]);
      groups.set(group.id,{kind:group.kind,name:group.name,members});
      return true;
    }
    function prune(active){
      for(const [id,g] of groups){
        for(const email of g.members)if(!active.has(email))g.members.delete(email);
        if(!g.members.size)groups.delete(id);
      }
    }
    function warnings(list,sender){
      const active=new Set(list);
      active.delete(sender);
      const included=[...groups.values()].filter(g=>[...g.members].some(a=>active.has(a)));
      if(!included.length)return [];
      const notes=[];
      if(context.types===null)notes.push(tr("Die Adressarten konnten nicht geprüft werden."));
      const kinds=new Map([["private",new Set()],["business",new Set()]]);
      for(const email of active)kinds.get(context.types?.get(email))?.add(email);
      const audienceNames=kind=>included.filter(g=>g.kind===kind).map(g=>g.name);
      const home=audienceNames("private"),work=audienceNames("business");
      if(home.length && work.length){
        notes.push(tr("Private und geschäftliche Listen zusammen · {names}",{names:[...home,...work].join(", ")}));
      }
      if(home.length && kinds.get("business").size){
        notes.push(tr("Private Liste „{names}“ mit geschäftlichen Adressen · {addresses}",
          {names:home.join(", "),addresses:[...kinds.get("business")].join(", ")}));
      }
      if(work.length && kinds.get("private").size){
        notes.push(tr("Geschäftliche Liste „{names}“ mit privaten Adressen · {addresses}",
          {names:work.join(", "),addresses:[...kinds.get("private")].join(", ")}));
      }
      return notes;
    }
    return Object.assign(context,{select,prune,refresh,warnings});
  }
  async function ready(){
    let pending;
    do{
      pending=audience?.pending;
      if(pending)await pending.catch(()=>{});
    }while(pending!==audience?.pending);
  }
  function limit(){return audience?.limit ?? 10;}
  function warnings(data){
    const list=recipients([data.to,data.cc,data.bcc].flatMap(value=>RecipientPicker.spans(value||"").map(p=>RecipientPicker.normalized(p.raw))));
    const {failed,online}=assess(data.account_id,list);
    const sender=state.accounts.find(a=>a.id===data.account_id)?.email?.toLowerCase();
    return failed.concat(online,audience?.warnings(list,sender)||[]);
  }
  function installCount(account,inputs,draw){
    const context=distribution();
    audience=context;
    lookup=null;
    const field=document.createElement("button");
    field.id="recipient-count";
    field.type="button";
    field.hidden=true;
    field.className="text-btn";
    field.style.cssText="min-height:0;padding:0 6px;white-space:normal;font-size:inherit";
    const small=document.createElement("small");
    small.append(field);
    $("#c-state").after(small);
    const id=()=>Number(account.value);
    const refresh=()=>{
      if(field.isConnected && !AppLock.locked)context.refresh(id(),draw);
    };
    window.addEventListener("focus",refresh);
    account.addEventListener("change",refresh);
    document.addEventListener("sioni-list-inserted",event=>{
      if(!field.isConnected || AppLock.locked || !context.select(event.detail))return;
      refresh();
    });
    function counts(){
      const fields=inputs.map(input=>RecipientPicker.spans(input.value).map(p=>RecipientPicker.normalized(p.raw)));
      const all=recipients(fields.flat()),visible=recipients([...fields[0],...fields[1]]);
      const sender=state.accounts.find(a=>a.id===id())?.email?.toLowerCase();
      const others=all.filter(email=>email!==sender);
      const publicCount=visible.filter(email=>email!==sender).length;
      return {all,others,sender,publicCount,blind:others.length-publicCount,self:others.length!==all.length};
    }
    function message(info){
      return tr("Empfänger {count} · sichtbar {visible} · Bcc {blind}",{count:info.others.length,visible:info.publicCount,blind:info.blind})+
        (info.self ? " · "+tr("plus eigene Kopie") : "");
    }
    function render(){
      // Invitations have visible attendee roles and their own review dialog.
      if(!field.isConnected || AppLock.locked || inputs[0].dataset.roleLabel){field.hidden=true;return;}
      const info=counts();
      context.prune(new Set(info.all));
      field.hidden=!info.all.length;
      field.textContent=info.all.length ? message(info) : "";
      field.title=tr("Empfänger und Sichtbarkeit");
      if(info.publicCount>=context.limit)field.textContent+=" · "+tr("Bcc prüfen");
      if(context.types && context.warnings(info.all,info.sender).length)field.textContent+=" · "+tr("Listentyp prüfen");
    }
    field.onclick=()=>{
      if(AppLock.locked)return;
      const info=counts(),panel=document.createElement("div");
      panel.className="delivery-tips";
      const line=text=>{const p=document.createElement("p");p.textContent=text;panel.append(p);};
      line(message(info));
      line(tr("Jede Adresse zählt einmal. Verteilernamen auf dem Mailserver zählen als eine Adresse."));
      for(const note of context.warnings(info.all,info.sender))line(note);
      const label=document.createElement("label"),select=document.createElement("select");
      select.id="visible-threshold";label.className="field";
      for(let n=5;n<=10;n++)select.add(new Option(String(n),String(n)));
      select.value=String(context.limit);
      label.append(tr("Bei dieser Mail vor so vielen sichtbaren Empfängern warnen"),select);panel.append(label);
      const hide=$("#c-hide-addresses");
      if(info.publicCount && hide && !hide.disabled)panel.append(menuItem([tr("Adressen verbergen"),"shield",()=>hide.click()]));
      modal(tr("Empfänger und Sichtbarkeit"),panel,()=>{
        context.limit=Number(select.value);
        render();
      },tr("Übernehmen"));
    };
    let timer;
    function later(){clearTimeout(timer);timer=setTimeout(render,90);}
    for(const input of inputs)input.addEventListener("input",later);
    account.addEventListener("change",render);
    render();
    return render;
  }
  function install(account,inputs,addresses,draw){
    const renderCount=installCount(account,inputs,draw);
    const id=()=>Number(account.value),list=()=>recipients(addresses());
    const available=()=>typeof WorkGraph!=="undefined" && WorkGraph.available(id());
    const row=inputs[0].closest(".recipient-row");
    const open=button(tr("Zustellhinweise"),"mail",show);
    open.id="c-delivery-tips";
    open.hidden=true;
    row.append(open);
    const reset=()=>{lookup=null;};
    for(const input of inputs)input.addEventListener("input",reset);
    account.addEventListener("change",reset);
    function summary(){
      renderCount();
      const addresses=list(),{failed,online}=assess(id(),addresses);
      open.hidden=!addresses.length || (!failed.length && !available());
      row.classList.toggle("recipient-delivery",!open.hidden);
      const notes=[];
      if(failed.length)notes.push(tr("Frühere Zustellung fehlgeschlagen")+" ("+failed.length+")");
      if(online.length)notes.push(tr("Zustellhinweise")+" ("+online.length+")");
      return notes.join(" · ");
    }
    function show(){
      const accountId=id(),targets=list(),snapshot=key(accountId,targets);
      if(!targets.length || AppLock.locked)return;
      const panel=document.createElement("div");
      panel.className="delivery-tips";
      function line(text,strong=false){
        const el=document.createElement(strong?"strong":"p");
        el.textContent=text;
        panel.append(el);
      }
      const {failed,online}=assess(accountId,targets);
      if(failed.length){
        line(tr("Lokale Zustellberichte"),true);
        failed.forEach(note=>line(note));
      }
      if(!available()){modal(tr("Zustellhinweise"),panel);return;}
      line("Microsoft 365",true);
      if(lookup){
        online.forEach(note=>line(note));
        if(!online.length)line(tr("Keine Warnung in den verfügbaren Angaben."));
        const missing=targets.filter(address=>lookup.byAddress.get(address)?.unavailable || !lookup.byAddress.has(address));
        if(missing.length)line(tr("Keine Angabe verfügbar")+" · "+missing.join(", "));
        line(tr("Die Angaben können unvollständig sein. Sie garantieren keine Zustellung."));
      }
      line(tr("Für die Prüfung erhält Microsoft die folgenden Empfängeradressen einschließlich Bcc. Betreff, Inhalt und Anhänge bleiben lokal."));
      line(targets.join(", "));
      const current=()=>open.isConnected && !AppLock.locked && snapshot===key(id(),list()) && available();
      modal(tr("Zustellhinweise"),panel,async()=>{
        if(!current())return;
        const grant=await WorkGraph.args("tips",accountId);
        if(!grant || Number(grant.account)!==accountId || !current())return;
        const active=()=>current() && panel.isConnected && $("#dialog").open;
        // An OAuth dialogue can replace this form. In that case the user
        // must see the actual recipient list again before it is sent.
        if(!active()){
          if(!$("#dialog").open)show();
          return false;
        }
        const rows=await call("deliveryTips",{...grant,op:"microsoft",confirmed:true,addresses:targets});
        if(!active())return false;
        lookup={key:snapshot,expires:Date.now()+300000,byAddress:new Map(rows.map(t=>[t.address,t]))};
        draw();
        show();
        return false;
      },tr("Bei Microsoft prüfen"));
    }
    return summary;
  }
  return {install,load,setLocal,warnings,ready,limit};
})();
