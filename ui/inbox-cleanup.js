"use strict";
const InboxCleanup = (() => {
  const request = (op, args={}) => call("inboxCleanup",{op,...args});
  const mailbox = r => r.mailbox || tr("Lokale Ordner");
  const kind = r => r.mode==="thread" ? tr("Unterhaltung ignorieren") :
    r.mode==="latest" ? tr("Nur die neueste Mail behalten") :
    I18n.counted(r.days,"Älter als {count} Tag","Älter als {count} Tage");
  const manageText = () => tr("Aufräumregeln verwalten");
  function para(parent,text,style="dialog-detail"){
    const p=document.createElement("p");p.className=style;p.textContent=text;parent.append(p);
  }
  async function finish(result,caption) {
    await MailComfort.finishFiling(result,caption);
    status();
  }
  async function preview(params) {
    const plan=await request("preview",params);
    const box=document.createElement("div");
    para(box,mailbox(plan)+" · "+plan.label,"");
    para(box,params.mode==="thread"
      ? tr("Nur Nachrichten dieser Unterhaltung im Posteingang werden archiviert. Neue Antworten bleiben stumm.")
      : tr("Die Regel gilt für diesen Absender im Posteingang, auch für neue Mails. Maßgeblich ist das Nachrichtendatum."));
    para(box,tr("Angeheftete, zurückgestellte und zur Nachverfolgung markierte Mails bleiben zunächst liegen. Es wird nichts gelöscht."));
    para(box,I18n.counted(plan.count,"Jetzt ins Archiv verschieben · {count} Mail","Jetzt ins Archiv verschieben · {count} Mails"),"");
    for(const m of plan.sample) para(box,(m.date ? m.date.slice(0,10)+" · " : "")+(m.subject || tr("Ohne Betreff")));
    if(plan.count>plan.sample.length)para(box,tr("Weitere Mails · {count}",{count:I18n.number(plan.count-plan.sample.length)}));
    box.append(button(manageText(),"rules",manage));
    modal(kind(params)+" · "+tr("Vorschau"),box,async()=>{
      const result=await request("apply",{...params,digest:plan.digest});
      await finish(result,tr("Regel aktiv. Archiviert · {count}",{count:I18n.number(result.ids.length)}));
    },tr("Regel aktivieren"));
  }
  function age(id){
    const box=document.createElement("div");
    const label=document.createElement("label");label.className="field";label.textContent=tr("Älter als (Tage)");
    const input=document.createElement("input");input.type="number";input.value="30";input.required=true;input.min="1";input.max="36500";input.step="1";
    label.append(input);box.append(label);
    modal(tr("Ältere Mails archivieren"),box,()=>preview({id,mode:"age",days:input.valueAsNumber}),tr("Vorschau"));
  }
  function options(m){
    menu(tr("Posteingang aufräumen"),[
      [tr("Nur die neueste Mail dieses Absenders behalten"),"archive",()=>preview({id:m.id,mode:"latest"})],
      [tr("Ältere Mails dieses Absenders archivieren …"),"clock",()=>age(m.id)],
      [manageText(),"rules",manage],
    ]);
  }
  function remove(r){
    const box=document.createElement("div");
    para(box,mailbox(r)+" · "+r.label,"");
    para(box,kind(r));
    const label=document.createElement("label");label.className="check";
    const restore=document.createElement("input");restore.type="checkbox";
    label.append(restore,document.createTextNode(tr("Archivierte Mails in den Posteingang zurückholen")));box.append(label);
    para(box,tr("Inzwischen verschobene Nachrichten bleiben an ihrem aktuellen Ort."));
    modal(tr("Regel beenden"),box,async()=>{
      const result=await request("stop",{rule:r.id,restore:restore.checked});
      const caption=tr("Regel beendet. Zurückgeholt · {count}",{count:I18n.number(result.ids.length)});
      await finish(result,caption+(result.skipped ? " · "+tr("Übersprungen · {count}",{count:I18n.number(result.skipped)}) : ""));
    },tr("Regel beenden"));
  }
  async function manage(){
    const rules=await request("list");
    const box=document.createElement("div");
    para(box,rules.length ? tr("Wähle eine Regel zum Beenden oder Rückgängigmachen.") : tr("Keine aktiven Aufräumregeln."));
    for(const r of rules){
      box.append(button(kind(r)+" · "+r.label,"undo",()=>remove(r),"menu-item"));
      para(box,mailbox(r)+" · "+tr("Archiviert · {count}",{count:I18n.number(r.moved)}));
    }
    modal(manageText(),box);
  }
  // Also advance age rules while a mailbox stays online without receiving new mail.
  let timer=0;
  function arm(){
    if(mode!=="main" || timer)return;
    const run=async()=>{
      try{
        if(!AppLock.locked && !state.busy){
          const result=await request("tick");
          if(result.ids.length)await finish(result,tr("Automatisch archiviert · {count}",{count:I18n.number(result.ids.length)}));
        }
      } catch(err){ if(!AppLock.locked)showError(err); }
      finally{timer=setTimeout(run,15*60*1000);}
    };
    timer=setTimeout(run,12000);
  }
  return {arm,manage,options,mute:m=>preview({id:m.id,mode:"thread"})};
})();
