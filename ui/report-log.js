"use strict";
const ReportLog=(()=>{
  function el(tag,text="",cls="") {
    const node=document.createElement(tag);
    if(text) node.textContent=text;
    if(cls) node.className=cls;
    return node;
  }
  function section(title,cls) {
    const details=el("details","","report-section "+cls);
    details.append(el("summary",title));
    return details;
  }
  function configure(box,data) {
    const accounts=section(tr("Meldeadressen je Postfach"),"report-accounts"),edits=[];
    if(data.accounts.length) {
      accounts.append(el("p",tr("Ohne eigene Meldeadresse gilt die oben eingetragene Adresse."),"dialog-detail"));
      for(const entry of data.accounts) {
        const label=el("label",entry.email,"field");
        const input=el("input");
        input.value=entry.provider;
        input.inputMode="email";
        input.autocomplete="off";input.spellcheck=false;
        input.dataset.reportAccount=String(entry.id);
        label.append(input);accounts.append(label);
        edits.push({entry,input});
      }
      box.append(accounts);
    }
    history(box,data,0);
    return ()=>edits.filter(({entry,input})=>entry.provider!==input.value.trim())
      .map(({entry,input})=>({...entry,provider:input.value.trim()}));
  }
  function history(box,data,id) {
    const log=section(tr("Meldehistorie"),"report-history");
    const states={
      sent:tr("Versendet"),draft:tr("Entwurf"),ready:tr("Postausgang"),sending:tr("Versand läuft"),
      error:tr("Versand fehlgeschlagen"),uncertain:tr("Versand nicht bestätigt"),
      removed:tr("Entwurf entfernt"),moved:tr("Verschoben"),modified:tr("Meldung verändert")
    };
    const list=el("div"),more=button(tr("Weitere anzeigen"),"chevron_down",async()=>{
      more.disabled=true;
      try {
        const next=await call("reportLog",{id,before});
        if(!more.isConnected || AppLock.locked)return;
        draw(next);
      } finally {more.disabled=false;}
    });
    let before=0;
    function draw(page) {
      for(const row of page.rows) {
        const line=el("div","","report-record");
        const time=dateTime(new Date((row.sent_at||row.created)*1000).toISOString());
        line.append(el("strong",(states[row.status]||states.uncertain)+" · "+time));
        if(!id)line.append(el("span",row.subject||tr("(Ohne Betreff)")));
        line.append(el("small",(row.email||tr("Lokale Ordner"))+" → "+row.provider,"dialog-detail"));
        line.dataset.reportStatus=row.status;
        list.append(line);before=row.id;
      }
      more.hidden=!page.more;
      if(!list.children.length)list.append(el("p",tr("Keine Meldungen vorhanden."),"dialog-detail"));
    }
    log.append(list,more);
    draw(data);
    box.append(log);
  }
  function prepare(box,data,id) {
    const label=el("label",tr("Anmerkung für die Meldestelle (optional)"),"field");
    const comment=el("textarea");
    comment.rows=3;comment.id="report-comment";
    label.append(comment);box.append(label);
    const warning=el("label","","check report-repeat");
    const consent=el("input");consent.type="checkbox";
    const copy=el("span");
    warning.append(consent,copy);
    box.append(warning);
    let repeat=0;
    function requireRepeat(value) {
      repeat=value||0;consent.checked=false;consent.required=!!repeat;
      warning.hidden=!repeat;
      copy.textContent=tr("Zu dieser Nachricht gibt es bereits eine Meldung. Trotzdem einen weiteren Entwurf erstellen.");
    }
    requireRepeat(data.repeat_id);
    if(data.rows.length)history(box,data,id);
    return {
      fields:()=>({account:data.account,email:data.email,comment:comment.value.trim(),
         repeat_id:consent.checked ? repeat:0}),
      duplicate(value){requireRepeat(value);consent.focus();}
    };
  }
  return {configure,prepare};
})();
