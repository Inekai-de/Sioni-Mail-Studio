"use strict";
const MailPolicy=(()=>{
  const el=(tag,text="",cls="")=>{
    const node=document.createElement(tag);
    if(text)node.textContent=text;
    if(cls)node.className=cls;
    return node;
  };
  const names=["public","internal","confidential","strict"];
  const display=level=>names.includes(level.id)?tr(level.name):level.name;
  const title=()=>tr("Vertraulichkeit und Versandrichtlinien");
  const read=account=>call("mailPolicy",{op:"read",account});
  function field(text,child){
    const row=el("label",text,"field");row.append(child);return row;
  }
  function mark(node,level){
    node.textContent=display(level);
    node.style.borderInlineStart="5px solid "+(/^#[0-9a-f]{6}$/i.test(level.color)?level.color:"currentColor");
    node.style.paddingInlineStart="7px";
    Object.assign(node.style,{whiteSpace:"normal",overflowWrap:"anywhere",maxWidth:"100%"});
    node.title=tr("Lokale Kennzeichnung");
  }
  function tag(level){
    const chip=el("small","","tag");mark(chip,level);
    return chip;
  }
  function settings(){
    if(!state.accounts.length)throw Error(tr("Bitte zuerst ein E-Mail-Konto einrichten."));
    menu(title(),state.accounts.map(a=>[a.email,"mail",()=>configure(a.id)]));
  }
  async function configure(account){
    const info=await read(account);
    if(AppLock.locked)return;
    const c=info.config,box=el("div");
    box.append(el("strong",info.sender),el("p",tr("Die Kennzeichnung bleibt in Sioni. Sie schützt oder verschlüsselt den Inhalt nicht."),"dialog-detail"));
    function toggle(key,text){
      const label=el("label","","check"),input=el("input");
      input.id="policy-"+key;input.type="checkbox";input.checked=c[key];
      label.append(input,text);box.append(label);return input;
    }
    function hosts(key,text){
      const input=el("textarea");input.id="policy-"+key;input.rows=2;
      input.spellcheck=false;input.value=c[key].join("\n");
      input.placeholder="example.org";box.append(field(text,input));
      return ()=>input.value.split(/[\s,;]+/u).filter(Boolean);
    }
    const required=toggle("required",tr("Kennzeichnung für dieses Konto verlangen"));
    box.append(el("p",tr("Bei Pflichtkennzeichnung benötigen auch Kurzantworten und automatische Nachrichten eine Stufe. Ohne Stufe bleibt der Versand angehalten."),"dialog-detail"));
    const warn=toggle("warn_external",tr("Ab „Intern“ vor externen Empfängern warnen"));
    const check=toggle("check_lists",tr("Geänderte Listen und geplante Empfänger erneut prüfen"));
    box.append(el("p",tr("Adressänderungen werden nicht automatisch übernommen. Bei einer Änderung nach der Freigabe bleibt die Mail im Postausgang."),"dialog-detail"));
    const files=el("select");files.id="policy-files";
    for(const [key,text] of [["off",tr("Keine Einschränkung")],["external",tr("An externe Empfänger sperren")],["all",tr("Für alle Empfänger sperren")]])files.add(new Option(text,key));
    files.value=c.files;box.append(field(tr("Anhänge ab „Vertraulich“"),files));
    const internal=hosts("internal",tr("Weitere interne Domains"));
    const blocked=hosts("blocked",tr("Gesperrte Empfängerdomains für alle Stufen"));
    box.append(el("p",tr("Die Absenderdomain ist intern. Jede Domain gilt exakt ohne Unterdomains. An, Cc und Bcc werden geprüft."),"dialog-detail"),
      el("h3",tr("Eigene Vertraulichkeitsstufen")));
    const rows=el("div"),entries=new Map();
    function add(item={}){
      const name=el("input"),color=el("input"),base=el("select"),row=el("div","","toolrow");
      row.classList.add("policy-level");
      Object.assign(row.style,{display:"flex",flexWrap:"wrap",alignItems:"center",gap:"6px",margin:"8px 0"});
      name.style.flex="1 1 10rem";name.style.minWidth="0";
      const id=item.id||crypto.randomUUID();
      name.value=item.name||"";name.required=true;name.maxLength=80;
      name.placeholder=tr("Bezeichnung");name.ariaLabel=tr("Bezeichnung");
      color.type="color";color.ariaLabel=tr("Farbe");color.value=item.color||"#536bc7";
      color.style.width="46px";
      for(const std of info.levels.slice(0,4))base.add(new Option(display(std),String(std.rank)));
      base.value=String(item.rank??2);base.ariaLabel=tr("Regeln wie bei");base.title=base.ariaLabel;
      entries.set(id,()=>({id,name:name.value.trim(),color:color.value,rank:Number(base.value)}));
      row.append(name,color,base,ib(tr("Entfernen"),"trash",()=>{entries.delete(id);row.remove();}));
      rows.append(row);
      if(!item.id)name.focus();
    }
    for(const custom of c.custom)add(custom);
    box.append(el("p",tr("Jede eigene Stufe verwendet die Regeln der gewählten Standardstufe."),"dialog-detail"),
      rows,button(tr("Vertraulichkeitsstufe hinzufügen"),"plus",()=>add()));
    modal(title(),box,async()=>{
      await call("mailPolicy",{op:"save",account,confirmed:true,revision:info.revision,sender:info.sender,
        config:{required:required.checked,warn_external:warn.checked,check_lists:check.checked,
          files:files.value,internal:internal(),blocked:blocked(),custom:[...entries.values()].map(entry=>entry())}});
      notify(tr("Versandrichtlinien gespeichert."));
    });
  }

  // Group metadata stays in local draft extras. Never infer a list based only
  // on overlapping addresses and never add a new member to an existing draft.
  function install(form,dirty){
    const editor=$("#c-edit"),sender=$("#c-account"),stateNode=$("#c-state");
    const badge=el("button","","text-btn");badge.type="button";badge.id="policy-badge";
    badge.style.marginInlineStart="6px";badge.onclick=wrap(choose);stateNode.after(badge);
    function paint(){
      badge.hidden=!form.classification;
      if(form.classification)mark(badge,form.classification);
    }
    function pick(level){
      form.classification=level;paint();dirty();
    }
    async function choose(){
      const account=Number(sender.value);
      if(!account)throw Error(tr("Bitte ein Absenderkonto einrichten."));
      const info=await read(account);
      if(AppLock.locked || !editor.isConnected || Number(sender.value)!==account)return;
      const panel=el("div");
      panel.append(el("strong",info.sender),el("p",tr("Die Kennzeichnung bleibt in Sioni. Sie schützt oder verschlüsselt den Inhalt nicht."),"dialog-detail"));
      if(info.config.required)panel.append(el("p",tr("Kennzeichnung für dieses Konto erforderlich.")));
      else panel.append(menuItem([tr("Ohne Kennzeichnung"),"close",()=>pick(null)]));
      for(const level of info.levels){
        const action=menuItem([display(level),level.id===form.classification?.id?"check":"flag",()=>pick(level)]);
        action.dataset.policyId=level.id;
        Object.assign(action.style,{whiteSpace:"normal",overflowWrap:"anywhere",textAlign:"start"});
        action.style.borderInlineStart="5px solid "+level.color;
        if(!names.includes(level.id))action.append(el("small",display(info.levels[level.rank])));
        panel.append(action);
      }
      modal(tr("Vertraulichkeit"),panel);
    }
    paint();
    const inputs=["#c-to","#c-cc","#c-bcc"].map(key=>$(key));
    function prune(){
      if(!editor.isConnected || !form.policy_lists?.length)return;
      const key=RecipientPicker.normalized;
      const current=new Set(inputs.flatMap(input=>RecipientPicker.spans(input.value).map(p=>key(p.raw))));
      form.policy_lists=form.policy_lists.filter(list=>list.selected.some(addr=>current.has(key(addr))));
    }
    for(const input of inputs)input.addEventListener("input",()=>queueMicrotask(prune));
    document.addEventListener("sioni-list-inserted",e=>{
      if(!editor.isConnected||AppLock.locked)return;
      const g=e.detail;
      if(!g?.id || !g.members?.length)return;
      const lists=form.policy_lists||[],previous=lists.find(item=>item.id===g.id);
      if(previous){
        previous.selected=[...new Set([...previous.selected,...g.members])];
      }else{
        lists.push({id:g.id,name:g.name,kind:g.kind,baseline:g.baseline||g.members,selected:g.members});
      }
      form.policy_lists=lists;dirty();
    });
    return choose;
  }
  // Inline replies have no label picker. Offer the normal draft handoff
  // before requesting a delegated identity or a Microsoft grant.
  async function inline(account,to,attached,openEditor){
    const info=await read(account);
    if(AppLock.locked)return false;
    if(info.config.required){
      confirmBox(tr("Kennzeichnung für dieses Konto erforderlich."),
        tr("Bitte unter „Versandoptionen“ eine Vertraulichkeitsstufe wählen."),
        openEditor,tr("Im Schreibfenster fortsetzen"));
      return false;
    }
    const check=await call("mailPolicy",{op:"check",account,to,attached});
    if(AppLock.locked)return false;
    if(check.warning){
      confirmBox(tr("Vertraulichkeit und Empfänger prüfen"),
        tr("Bitte die Empfänger im Entwurf prüfen und den Versand bestätigen."),
        openEditor,tr("Im Schreibfenster fortsetzen"));
      return false;
    }
    return true;
  }
  async function review(data,approved,proceed){
    const r=await call("mailPolicy",{op:"check",account:data.account_id,classification:data.classification,
      policy_lists:data.policy_lists,to:data.to,cc:data.cc,bcc:data.bcc,attached:!!data.files?.length});
    if(AppLock.locked)return false;
    if(!r.warning && !approved)return true;
    if(approved===r.stamp){
      data.policy_approval=approved;return true;
    }
    if(!r.warning)throw Error(tr("Die Nachricht wurde geändert. Bitte öffne die Vorschau erneut."));
    $("#c-state").textContent=tr("Vertraulichkeit und Empfänger prüfen");
    const panel=el("div","","delivery-tips");
    panel.style.overflowWrap="anywhere";
    if(data.classification)panel.append(tag(data.classification));
    if(r.changed.length)panel.append(el("p",tr("Verteiler geändert · {names}",{names:r.changed.join(", ")})),
      el("p",tr("Die Auswahl im Entwurf bleibt unverändert. Für aktuelle Mitglieder bitte die Empfänger bearbeiten und die Liste neu einsetzen.")));
    if(r.external.length)panel.append(el("strong",tr("Externe Empfänger")),el("p",r.external.join(", ")));
    panel.append(el("strong",tr("Aktuelle Auswahl")));
    for(const [k,text] of [["to",tr("An")],["cc",tr("Cc")],["bcc",tr("Bcc")]]){
      if(data[k])panel.append(el("p",text+" · "+data[k]));
    }
    panel.append(menuItem([tr("Empfänger bearbeiten"),"edit",()=>$("#c-to").focus()]));
    modal(tr("Vertraulichkeit und Empfänger prüfen"),panel,()=>proceed(r.stamp),tr("Mit dieser Auswahl senden"));
    return false;
  }
  return {settings,install,review,inline,tag};
})();
