"use strict";
const MailReactions=(()=>{
  function el(tag,cls="",text=""){
    const e=document.createElement(tag);e.className=cls;e.textContent=text;return e;
  }
  function choose(data,ready){
    if(!ready())return;
    const {preview,choices}=data;
    const panel=el("div","reaction-panel"),palette=el("div","reaction-choices");
    const plain=el("input"),option=el("label","reaction-plain");
    let selected="";
    plain.type="checkbox";
    plain.checked=plain.disabled=!preview.original;
    option.append(plain,el("span","",tr("Als normale Kurzantwort senden")));
    for(const emoji of choices){
      const b=button(emoji,"",()=>{
        selected=emoji;
        for(const item of palette.children)item.setAttribute("aria-pressed",String(item===b));
        $("#dialog .submit").disabled=false;
      });
      b.setAttribute("aria-pressed","false");
      palette.append(b);
    }
    panel.append(el("strong","",preview.subject||tr("(Ohne Betreff)")),
      el("div","reaction-address",preview.from+" → "+preview.to),palette,option,
      el("small","dialog-detail",tr("Nur der Absender erhält das Emoji. Eine normale Kurzantwort erscheint als Text im Posteingang.")));
    if(!preview.original)panel.append(el("small","dialog-detail",tr("Ohne Nachrichten-ID ist nur eine Kurzantwort möglich.")));
    const label=()=>tr(plain.checked?"Kurzantwort senden":"Reaktion senden");
    modal(tr("Mit Emoji reagieren"),panel,async()=>{
      if(!ready())throw Error(tr("Die Nachricht oder das Konto hat sich geändert. Bitte öffne die Nachricht erneut."));
      if(!selected)return false;
      await call("reactions",{op:"queue",id:preview.id,preview,confirmed:true,token:data.token,emoji:selected,
        plain:plain.checked,delay:Number(state.prefs.undo_seconds??10)});
      data.token=crypto.randomUUID();
      notify(tr("Antwort im Postausgang."));
      if(mode==="main")await snap();
    },label());
    plain.onchange=()=>{$("#dialog .submit").textContent=label();};
    $("#dialog .submit").disabled=true;
    palette.firstElementChild.focus();
  }
  async function attach(meta,m,valid){
    if(!m.account_id || m.body_state!=="full" || ["junk","trash","drafts","outbox"].includes(m.folder_kind))return;
    const ready=()=>valid() && meta.isConnected && !AppLock.locked;
    const request={op:"read",id:m.id};
    let data;
    try{data=await call("reactions",request);}catch(e){if(ready())showError(e);return;}
    if(!ready())return;
    if(data.preview?.can_send){
      const react=button(tr("Mit Emoji reagieren"),"",()=>choose(data,ready),"mail-react");
      react.prepend(el("span","","☺"));
      meta.append(react);
    }
    if(!data.groups?.length)return;
    const list=el("div","reaction-list");
    for(const group of data.groups){
      const people=Object.entries(group.people);
      const detail=el("details"),summary=el("summary","",group.emoji+" "+people.length);
      const addresses=people.map(([address,checked])=>checked?address:address+" · "+tr("Absender nicht bestätigt"));
      summary.title=addresses.join("\n");
      if(people.some(([,checked])=>!checked))summary.append(el("span","reaction-uncertain"," ?"));
      detail.append(summary);
      for(const row of addresses)detail.append(el("small","",row));
      list.append(detail);
    }
    meta.append(list);
  }
  return {attach};
})();
