"use strict";
const DispatchRules=(()=>{
  function el(tag,text="",cls="") {
    const node=document.createElement(tag);
    if(text) node.textContent=text;
    if(cls) node.className=cls;
    return node;
  }
  function provider(box,current,required=false) {
    const line=el("label",tr("Meldeadresse des Anbieters"),"field");
    const input=el("input");
    input.id="phishing-provider";
    input.value=current || "";
    input.required=required;
    input.inputMode="email";
    input.autocomplete="off";
    input.spellcheck=false;
    line.append(input);box.append(line);
    return input;
  }
  async function settings() {
    const [prefs,log]=await Promise.all([call("dispatchOptions"),call("reportLog")]);
    if(AppLock.locked)return;
    const box=el("div"), list=el("div");
    box.append(el("h3",tr("Versand verzögern")),
      el("p",tr("Bei mehreren Treffern gilt die längste Wartezeit. Ein manuell gewählter Zeitpunkt hat Vorrang.")),
      el("p",tr("Sioni prüft An, Cc und Bcc. Domains gelten exakt, ohne Subdomains. Im Postausgang kannst du den Versand ändern oder zurücknehmen.")),list);
    const add=(rule=null)=>{
      const row=el("div","","rule-line dispatch-delay");
      const kind=el("select"), value=el("input"), mins=el("input");
      const labels=[
        ["recipient",tr("Empfängeradresse")],
        ["domain",tr("Empfängerdomain")],
        ["subject",tr("Betreff enthält")],
      ];
      for (const [key,label] of labels) kind.append(new Option(label,key));
      kind.value=rule?.kind || "recipient";
      kind.ariaLabel=tr("Bedingung");
      value.value=rule?.value || "";
      value.required=true;
      value.autocomplete="off";
      value.spellcheck=false;
      kind.onchange=()=>{
        value.ariaLabel=kind.selectedOptions[0].text;
        value.placeholder=kind.value==="recipient" ? "name@example.org" : kind.value==="domain" ? "example.org" : tr("Suchtext");
      };
      kind.onchange();
      mins.type="number";mins.min="1";mins.step="1";mins.required=true;
      mins.value=String(rule?.minutes ?? 5);
      mins.ariaLabel=tr("Wartezeit in Minuten");
      mins.style.flex="0 1 5em";
      row.append(kind,value,mins,el("small",tr("Min.")),
        ib(tr("Regel entfernen"),"trash",()=>row.remove()));
      list.append(row);
      if(!rule) value.focus();
    };
    for(const rule of prefs.rules) add(rule);
    box.append(button(tr("Verzögerungsregel hinzufügen"),"plus",()=>add()),
      el("h3",tr("Phishing melden")),
      el("p",tr("Hier kannst du eine vom Anbieter bestätigte Adresse hinterlegen. Sioni erstellt nur einen Entwurf zur Prüfung.")));
    const email=provider(box,prefs.provider);
    const changes=ReportLog.configure(box,log);
    modal(tr("Versandregeln und Phishingmeldungen"),box,async()=>{
      const rules=Array.from(list.children,row=>({
        kind:row.children[0].value,value:row.children[1].value.trim(),minutes:Number(row.children[2].value)
      }));
      await call("setDispatchOptions",{rules,provider:email.value.trim(),endpoints:changes()});
      notify(tr("Versandeinstellungen gespeichert."));
    });
  }
  function check(box,text,required=false) {
    const row=el("label","","check"), input=el("input");
    input.type="checkbox";
    input.required=required;
    row.append(input,document.createTextNode(text));
    box.append(row);
    return input;
  }
  async function report(m) {
    if(m.body_state!=="full") {
      notify(tr("Für die Meldung muss die vollständige Originalnachricht lokal vorliegen."));
      return;
    }
    const [prefs,log]=await Promise.all([call("dispatchOptions"),call("reportLog",{id:m.id})]);
    if(AppLock.locked)return;
    const box=el("div","","phishing-report");
    box.append(el("strong",m.subject || tr("Ohne Betreff")),
      el("p",tr("Prüfe die Meldeadresse unabhängig von dieser E-Mail. Die Originaldatei enthält alle Kopfzeilen und Anhänge, möglicherweise auch persönliche Daten.")));
    if(log.email)box.append(el("p",log.email,"dialog-detail"));
    const email=provider(box,log.provider||prefs.provider,true);
    const remember=check(box,tr(log.account?"Meldeadresse für dieses Postfach speichern":"Meldeadresse für weitere Meldungen speichern"));
    const details=ReportLog.prepare(box,log,m.id);
    const confirmed=check(box,tr("Die vollständige Originalnachricht als EML anhängen"),true);
    box.append(el("p",tr("Du erhältst einen Entwurf. Erst mit „Senden“ übermittelst du die Meldung.")));
    let reviewed="",detail=null;
    const dialog=modal(tr("Phishing melden"),box,async()=>{
      if(detail && !detail.checked) throw Error(tr("Bitte den Prüfhinweis bestätigen."));
      const result=await call("reportPhishing",{id:m.id,provider:email.value.trim(),confirmed:confirmed.checked,
        remember:remember.checked,reviewed,...details.fields()});
      if(result.repeat_id){details.duplicate(result.repeat_id);return false;}
      if(result.review){
        reviewed=result.review;
        if(detail)detail.parentNode.remove();
        detail=check(box,tr(result.detail)+" · "+tr("Trotzdem als Entwurf vorbereiten"),true);
        detail.focus();
        return false;
      }
      if(dialog.isConnected && box.isConnected && $("#dialog").open)formDone();
      const open=()=>openComposer("draft",{id:result.draft,account_id:result.account_id});
      try {await open();}
      catch(error){confirmBox(tr("Entwurf gespeichert"),tr("Du findest die vorbereitete E-Mail unter Entwürfe.")+" "+error.message,open,tr("Entwurf öffnen"));}
    },tr("Entwurf erstellen"));
  }
  return {settings,report};
})();
