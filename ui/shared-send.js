"use strict";
// A declared role documents the operator's intent. Exchange resolves the
// effective delegation for the verified user. Do not retry as another sender.
const SharedSend=(()=>{
  function selection(a){
    if(!a?.shared_parent)return null;
    return {account:a.id,parent:a.shared_parent,actor:a.shared_actor,mode:a.shared_send_mode,
      email:a.email,revoked:!!a.shared_revoked,revision:a.shared_revision};
  }
  function label(account){
    const base=account.name+" <"+account.email+">";
    const route=selection(account);
    if(!route)return base;
    if(!account.enabled||account.shared_paused||route.revoked||route.mode==="none")
      return base+" · "+tr("Kein Versand");
    if(route.mode==="as")return tr("Senden als")+" · "+base;
    return tr("{actor} im Auftrag von {address}",{actor:route.actor,address:route.email});
  }
  function prompt(route,prior){
    return new Promise((resolve,reject)=>{
      const el=(tag,txt="",cls="")=>{
        const node=document.createElement(tag);node.textContent=txt;node.className=cls;return node;
      };
      const dlg=el("dialog","","work-grant shared-send-review"),form=el("form"),head=el("header");
      const title=tr("Gemeinschaftspostfach prüfen");
      head.append(el("h2",title));dlg.setAttribute("aria-label",title);
      const body=el("div","","work-grant-body");
      if(prior && ["parent","actor","email","mode","account","revision"].some(k=>route[k]!==prior[k])){
        body.append(el("p",tr("Das Konto oder die Versandrolle wurde seit dem Speichern geändert."),"work-grant-error"));
      }
      body.append(el("strong",route.mode==="as"?tr("Senden als")+" · "+route.email:
        tr("{actor} im Auftrag von {address}",{actor:route.actor,address:route.email})),
        el("p",tr("Angemeldetes Hauptkonto · {actor}",{actor:route.actor})),
        el("p",tr("Exchange bestimmt anhand der vergebenen Rechte, welchen Absender die Empfänger sehen. Bei beiden Rechten gilt „Senden als“. Sioni kann die Rechte vor dem Versand nicht abfragen.")),
        el("p",tr("Versand über Microsoft Graph. Die Serverkopie liegt normalerweise unter „Gesendet“ des Hauptkontos."),"dialog-detail"));
      const foot=el("footer"),cancel=button(tr("Abbrechen"),"",()=>dlg.close()),approve=el("button",tr("Versand bestätigen"),"primary");
      approve.type="submit";foot.append(cancel,approve);form.append(head,body,foot);dlg.append(form);
      form.onsubmit=event=>{event.preventDefault();dlg.close("confirmed");};
      dlg.onclose=()=>{dlg.remove();resolve(dlg.returnValue==="confirmed");};
      document.body.append(dlg);
      try{dlg.showModal();cancel.focus();}catch(e){dlg.remove();reject(e);}
    });
  }
  async function review(data,prior){
    const account=state.accounts.find(a=>a.id===data.account_id);
    const route=selection(account);
    if(!route)return true;
    if(!account.enabled||account.shared_paused||account.restore_pending||route.revoked||
       !["as","behalf"].includes(route.mode)||!WorkGraph.available(route.parent))
      throw Error(tr("Versand aus diesem Gemeinschaftspostfach ist nicht freigegeben."));
    if(!await prompt(route,prior)||AppLock.locked)return false;
    if(state.prefs?.work_offline){
      const status=await call("workGraph",{op:"status",account:route.parent,feature:"sharedSend"});
      if(!status.connected)throw Error(tr("Bitte diese Funktion erneut mit Microsoft verbinden."));
    }else{
      const auth=await WorkGraph.args("sharedSend",route.parent);
      if(!auth||auth.account!==route.parent||AppLock.locked)return false;
    }
    if(JSON.stringify(route)!==JSON.stringify(selection(state.accounts.find(a=>a.id===data.account_id))))
      throw Error(tr("Die Versandrolle oder das Hauptkonto hat sich geändert. Bitte den Entwurf erneut prüfen."));
    data.shared_send=route;data.shared_confirmed=true;
    return true;
  }
  return {label,selection,review};
})();
