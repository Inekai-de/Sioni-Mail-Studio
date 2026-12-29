"use strict";
const ContactImport = (() => {
  const el=(tag,cls,text)=>{const e=document.createElement(tag);if(cls)e.className=cls;if(text!==undefined)e.textContent=text;return e;};
  function notes(panel,issues,total=issues.length) {
    if(!total)return;
    const detail=el("details","contact-import-notes"),list=el("ul");
    detail.append(el("summary","",I18n.counted(total,"{count} Hinweis","{count} Hinweise")));
    for(const issue of issues)list.append(el("li","",issue));
    detail.append(list);panel.append(detail);
  }
  async function run(args) {
    const result=await job("importContacts",args,I18n.translate("Kontakte importieren"));
    await snap();
    if(state.page==="contacts")await Forms.section("contacts");
    Reminders.tick();
    const panel=el("div","contact-import-result");
    panel.append(el("p","",I18n.counted(result.count,"{count} Kontakt neu übernommen","{count} Kontakte neu übernommen")+" · "+tr("{count} bereits vorhanden",{count:I18n.number(result.duplicates)})));
    if(result.photos)panel.append(el("p","",I18n.counted(result.photos,"{count} Kontaktfoto übernommen","{count} Kontaktfotos übernommen")));
    notes(panel,result.issues||[],result.issueCount);
    modal(tr("Kontaktimport abgeschlossen"),panel);
  }
  async function outlook() {
    const data=await job("outlookContactFolders",{},tr("Outlook-Kontaktordner suchen"));
    const panel=el("div","contact-import-sources");
    if(!data.folders.length){panel.append(el("p","",tr("Im geöffneten Outlook-Profil wurden keine Kontaktordner gefunden.")));notes(panel,data.issues);modal(I18n.translate("Outlook-Kontaktordner"),panel);return;}
    panel.append(el("p","dialog-detail",tr("Wähle die Ordner aus, deren Kontakte du in dein lokales Adressbuch übernehmen möchtest.")));
    const list=el("fieldset","mailbox-select"),all=el("input"),choose=el("label","scope-all"),entries=[];
    all.type="checkbox";choose.append(all,document.createTextNode(I18n.translate("Alle Kontaktordner")));list.append(choose);
    const update=()=>{
      const count=entries.filter(e=>e.input.checked).length;
      all.checked=count===entries.length;all.indeterminate=count>0&&count<entries.length;
      $("#dialog .submit").disabled=!count;
    };
    for(const source of data.folders){
      const row=el("label","scope-item"),input=el("input");input.type="checkbox";input.onchange=update;
      row.append(input,document.createTextNode(source.name));list.append(row);entries.push({source,input});
    }
    all.onchange=()=>{for(const e of entries)e.input.checked=all.checked;update();};
    panel.append(list);notes(panel,data.issues);
    modal(tr("Outlook-Kontaktordner auswählen"),panel,async()=>{
      const folders=entries.filter(e=>e.input.checked).map(({source})=>({storeId:source.storeId,id:source.id}));
      if(!folders.length)return false;
      formDone();await run({folders});
    },I18n.translate("Kontakte übernehmen"));update();
  }
  async function files() {
    const selected=await pick("files",I18n.translate("Kontaktdateien auswählen"),["vcf","vcard","csv"]);
    if(selected?.length)await run({paths:Array.isArray(selected)?selected:[selected]});
  }
  function open() {
    const panel=el("div","contact-import-options");
    function option(title,description,glyph,action) {
      const b=button(title,glyph,async()=>{formDone();await action();},"contact-import-option");
      const words=el("span","");words.append(el("strong","",title),el("small","",description));b.replaceChildren();b.innerHTML=icon(glyph);b.append(words);panel.append(b);
    }
    option(I18n.translate("Outlook-Kontaktordner"),tr("Einzelne Ordner oder alle Kontakte aus klassischem Outlook für Windows."),"contacts",outlook);
    option(tr("vCard oder CSV"),I18n.translate("Kontakte vom Handy oder aus iCloud. Eingebettete Fotos werden aus vCard-Dateien übernommen."),"folder",files);
    option(I18n.translate("Adressbuch synchronisieren"),tr("Über CardDAV mit der HTTPS-Sammlungsadresse deines Anbieters verbinden."),"refresh",()=>Forms.editCollection({kind:"contacts"}));
    modal(I18n.translate("Kontakte übernehmen"),panel);
  }
  return {open};
})();
