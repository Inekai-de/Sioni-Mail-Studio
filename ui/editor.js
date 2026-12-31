"use strict";
const RichMail = (() => {
  const sizes=[8,10,12,14,18,24,36];
  const fonts=["Segoe UI","Arial","Calibri","Verdana","Georgia","Times New Roman","Courier New"];
  const validImage=/^data:image\/(png|jpeg|gif|webp);base64,([A-Za-z0-9+/=\s]+)$/i;
  const safeStyle=new Set("color background-color font-family font-weight font-size font-style text-align text-decoration text-decoration-line vertical-align line-height margin-left padding border border-collapse border-color border-style border-width width max-width height list-style-type".split(" "));
  function safeLink(text) {
    try {
      const u=new URL(text);
      return ["https:","http:","mailto:"].includes(u.protocol)&&!u.username&&!u.password&&!/[\r\n]/.test(text)?u.href:"";
    } catch {return "";}
  }
  function cleanMarkup(raw,cids={}) {
    const safe=Reader.sanitize(raw,cids), t=document.createElement("template");
    t.innerHTML=safe.markup;
    for (const el of t.content.querySelectorAll("*")) {
      const url=el.localName==="a" ? safe.links[el.getAttribute("data-sioni-link")] : "";
      for (const name of el.getAttributeNames()) {
        if(["id","class","href","background"].includes(name)||name.startsWith("data-")) el.removeAttribute(name);
      }
      for (const prop of Array.from(el.style)) {
        if (prop==="background-image" && backgroundData(el)) continue;
        if (!safeStyle.has(prop)) el.style.removeProperty(prop);
      }
      if(url)el.setAttribute("href",url);
      if(el.localName==="img"&&!validImage.test(el.getAttribute("src")||"")){
        el.replaceWith(document.createTextNode(el.alt || ""));
      }
    }
    return t.innerHTML;
  }
  const fallback={family:"Segoe UI",points:12,color:"#20252c"};
  function baseStyle(editor,style) {
    editor.style.fontFamily=style.family+", "+(["Georgia","Times New Roman"].includes(style.family)?"serif":style.family==="Courier New"?"monospace":"sans-serif");editor.style.fontSize=style.points+"pt";editor.style.color=style.color;
    editor.dataset.editorBase="true";
  }
  function restoreDraft(editor,raw,cids) {
    const t=document.createElement("template");t.innerHTML=raw;
    const original=t.content.firstElementChild;
    editor.innerHTML=cleanMarkup(raw,cids);
    const first=editor.firstElementChild;
    if(original?.hasAttribute("data-sioni-mail-style") && t.content.children.length===1 && first?.localName==="div") {
      editor.style.fontFamily=first.style.fontFamily;editor.style.fontSize=first.style.fontSize;editor.style.color=first.style.color;
      editor.replaceChildren(...first.childNodes);editor.dataset.editorBase="true";
    }
  }
  function backgroundData(el) {
    const value=(el.style.backgroundImage||"").match(/^url\(["']?(data:image\/(?:png|jpeg|gif|webp);base64,[A-Za-z0-9+/=]+)["']?\)$/i);
    return value?value[1]:"";
  }
  function output(editor) {
    const doc=editor.cloneNode(true), images=[], bySource=new Map();
    function embed(src,name) {
      if(bySource.has(src))return bySource.get(src);
      const match=validImage.exec(src);
      if(!match)return null;
      const id=crypto.randomUUID()+"@bild.sioni";
      bySource.set(src,id);
      images.push({cid:id,name:name || I18n.translate("Bild.")+match[1],data:match[2].replace(/\s/g,"")});
      return id;
    }
    for(const img of doc.querySelectorAll("img")) {
      const id=embed(img.getAttribute("src")||"",img.alt);
      if(!id){img.replaceWith(document.createTextNode(img.alt || ""));continue;}
      img.setAttribute("src","cid:"+id);
    }
    for(const el of doc.querySelectorAll("[style]")){
      const bg=backgroundData(el);
      if(bg){
        const id=embed(bg);
        if(id)el.style.backgroundImage='url("cid:'+id+'")';
      }
    }
    for(const el of doc.querySelectorAll("font[size]")) {
      const size=sizes[Number(el.getAttribute("size"))-1];
      if(size){el.style.fontSize=size+"pt";el.removeAttribute("size");}
    }
    for(const el of doc.querySelectorAll("[data-editor-signature],[data-editor-cursor]")){
      el.removeAttribute("data-editor-signature");el.removeAttribute("data-editor-cursor");
    }
    if(editor.dataset.editorBase==="true"){
      const wrapper=document.createElement("div");wrapper.setAttribute("data-sioni-mail-style","1");
      wrapper.style.fontFamily=editor.style.fontFamily;wrapper.style.fontSize=editor.style.fontSize;wrapper.style.color=editor.style.color;
      wrapper.append(...doc.childNodes);return {html:wrapper.outerHTML,inline_images:images};
    }
    return {html:doc.innerHTML,inline_images:images};
  }
  function install(editor,bar,snippet,signature,smileys,plain,{dirty=Forms.draftChanged,embedded=false,attachDrawing=null,attachCard=null}={}) {
    if (!embedded && editor.id === "c-edit") LinkCards.install(editor);
    WritingAssist.install(editor, embedded ? null : document.getElementById("c-subject"));
    let remembered=null,painter=null,tab="text";
    if(!plain && seed.type!=="draft" && editor.dataset.editorBase!=="true")baseStyle(editor,state.prefs.compose_style || fallback);
    const tabs=document.createElement("div");tabs.className="editor-tabs";tabs.setAttribute("role","tablist");tabs.ariaLabel=I18n.translate("Schreibwerkzeuge");
    const panels={};
    let quickInsert;
    function followSelection(update) {
      if (!embedded) { document.addEventListener("selectionchange",update); return; }
      // Reading panes are replaced when the selected message changes.
      for (const event of ["focus","keyup","pointerup","input","focusout"])
        editor.addEventListener(event,update);
      bar.addEventListener("pointerdown",update,true);
      bar.addEventListener("focusin",update);
    }
    const selection=()=>window.getSelection();
    function capture(){
      const s=selection();
      if(s.rangeCount&&editor.contains(s.anchorNode)&&editor.contains(s.focusNode))remembered=s.getRangeAt(0).cloneRange();
    }
    function restore() {
      editor.focus({preventScroll:true});
      const r=remembered?.cloneRange()||document.createRange();
      if(!remembered||!editor.contains(r.commonAncestorContainer)){r.selectNodeContents(editor);r.collapse(false);}
      const s=selection();s.removeAllRanges();s.addRange(r);return r;
    }
    function exec(cmd,value=null){
      restore();
      if(cmd==="fontSize")document.execCommand("styleWithCSS",false,false);
      document.execCommand(cmd,false,value);
      capture();dirty();if(!plain)sync();
    }
    function addTab(id,label) {
      const pane=document.createElement("div");pane.className="editor-panel";pane.id="editor-panel-"+id;pane.setAttribute("role","tabpanel");pane.setAttribute("aria-labelledby","editor-tab-"+id);
      const b=button(label,"",()=>show(id),"editor-tab");b.id="editor-tab-"+id;b.setAttribute("role","tab");b.setAttribute("aria-controls",pane.id);
      b.onkeydown=e=>{if(!["ArrowLeft","ArrowRight","Home","End"].includes(e.key))return;e.preventDefault();const keys=Object.keys(panels);const next=e.key==="Home"?keys[0]:e.key==="End"?keys.at(-1):keys[(keys.indexOf(id)+(e.key==="ArrowRight"?1:keys.length-1))%keys.length];show(next);panels[next].b.focus();};
      tabs.append(b);bar.append(pane);panels[id]={b,pane};return pane;
    }
    function show(id){
      tab=id;if(quickInsert)quickInsert.hidden=id==="insert";for(const [key,{b,pane}] of Object.entries(panels)){
        b.setAttribute("aria-selected",String(key===id));b.tabIndex=key===id?0:-1;pane.hidden=key!==id;
      }
    }
    function group(parent,name){
      const g=document.createElement("div");g.className="editor-group";g.setAttribute("role","group");g.ariaLabel=name;parent.append(g);return g;
    }
    function tool(parent,label,ico,act,visible=false) {
      const b=visible?button(label,ico,act,"editor-labeled"):ib(label,ico,act);
      b.onmousedown=e=>e.preventDefault();parent.append(b);return b;
    }
    const toggles=[];
    function command(g,name,ico,cmd,toggle=false){
      const b=tool(g,name,ico,()=>exec(cmd));
      if(toggle){b.setAttribute("aria-pressed","false");toggles.push([b,cmd]);}return b;
    }
    function select(parent,name,items,onchange) {
      const box=document.createElement("select");box.title=name;box.setAttribute("aria-label",name);
      for(const [value,label] of items){const opt=document.createElement("option");opt.value=value;opt.textContent=label;box.append(opt);}
      box.onchange=()=>onchange(box.value);parent.append(box);return box;
    }
    function color(parent,label,ico,cmd,initial){
      const pair=document.createElement("div");pair.className="editor-ink";parent.append(pair);
      const apply=tool(pair,I18n.translate("{colour} anwenden",{colour:label}),ico,()=>exec(cmd,input.value));
      apply.classList.add("editor-color-apply");apply.style.setProperty("--ink",initial);
      const w=document.createElement("label");w.className="editor-color";w.title=tr("{colour} wählen",{colour:label});w.innerHTML=icon("chevron_down");
      const input=document.createElement("input");input.type="color";input.value=initial;input.ariaLabel=label;
      input.onchange=()=>{apply.style.setProperty("--ink",input.value);exec(cmd,input.value);};
      w.append(input);pair.append(w);
    }
    function elAt(r){const n=r?.startContainer;return n?.nodeType===1?n:n?.parentElement;}
    function link(){
      const range=restore(),node=elAt(range)?.closest("a"),current=node&&editor.contains(node)?node:null;
      const selected=range.toString(), initial=selected || current?.textContent || "";
      const body=modal(current?I18n.translate("Link bearbeiten"):I18n.translate("Link einfügen"),
        I18n.html('<label class="field">Angezeigter Text<input id="editor-link-text"></label><label class="field">Adresse<input required id="editor-link-url" placeholder="https://"></label>'),()=>{
          const href=safeLink($("#editor-link-url").value.trim());if(!href)throw Error(I18n.translate("Bitte eine gültige Web- oder E-Mail-Adresse mit https://, http:// oder mailto: eingeben."));
          const text=$("#editor-link-text").value || href;
          if(current?.isConnected){const r=document.createRange();r.selectNode(current);remembered=r;}
          formDone();
          if(selected&&text===selected&&!current){exec("createLink",href);}
          else{const a=document.createElement("a");a.href=href;a.textContent=text;exec("insertHTML",a.outerHTML);}
        },I18n.translate("Übernehmen"));
      $("#editor-link-text").value=initial;$("#editor-link-url").value=current?.getAttribute("href")||safeLink(selected)||"";
      if(current)body.append(button(I18n.translate("Link entfernen"),"close",()=>{formDone();const r=document.createRange();r.selectNodeContents(current);remembered=r;exec("unlink");}));
      $("#editor-link-url").focus();
    }
    function table(){
      capture();
      modal(I18n.translate("Tabelle einfügen"),I18n.html('<div class="fields2"><label class="field">Zeilen<input type="number" id="editor-rows" min="1" max="20" value="3" required></label><label class="field">Spalten<input type="number" id="editor-cols" min="1" max="10" value="2" required></label></div>'),()=>{
        const rows=Number($("#editor-rows").value),cols=Number($("#editor-cols").value);
        if(!Number.isInteger(rows)||!Number.isInteger(cols)||rows<1||rows>20||cols<1||cols>10)throw Error(I18n.translate("Bitte 1–20 Zeilen und 1–10 Spalten wählen."));
        const tbl=document.createElement("table");tbl.style.cssText="width:100%;border-collapse:collapse";const body=tbl.createTBody();
        for(let y=0;y<rows;y++){const row=body.insertRow();for(let x=0;x<cols;x++){const cell=row.insertCell();cell.style.cssText="border:1px solid #aab7c5;padding:5px 8px";cell.append(document.createElement("br"));}}
        tbl.rows[0].cells[0].dataset.editorCursor="true";formDone();exec("insertHTML",tbl.outerHTML+"<p><br></p>");
        const first=editor.querySelector("[data-editor-cursor]");if(first){first.removeAttribute("data-editor-cursor");const r=document.createRange();r.selectNodeContents(first);r.collapse(true);remembered=r;restore();}
      },I18n.translate("Einfügen"));
    }
    async function imageFile(file){
      if(!file)return;
      const src=await new Promise((resolve,reject)=>{const f=new FileReader();f.onload=()=>resolve(f.result);f.onerror=()=>reject(Error(I18n.translate("Bild lässt sich nicht lesen.")));f.readAsDataURL(file);});
      if(!validImage.test(src))throw Error(I18n.translate("Bitte PNG, JPEG, GIF oder WebP wählen."));
      const img=new Image();img.src=src;
      await img.decode();if(!img.naturalWidth||!img.naturalHeight)throw Error(I18n.translate("Das Bild ist beschädigt oder hat ein unbekanntes Format."));
      img.alt=file.name || I18n.translate("Bild");img.style.cssText="max-width:100%;height:auto";exec("insertHTML",img.outerHTML);
    }
    function draw(){
      capture();
      MailInk.open(plain,({src,width})=>{
        if(plain){
          attachDrawing(src.slice(src.indexOf(",")+1));
          restore();
          return;
        }
        const img=new Image();
        img.src=src;img.alt=tr("Zeichnung")+".png";
        img.width=width;img.style.cssText="max-width:100%;height:auto";
        exec("insertHTML",img.outerHTML);
      });
    }
    function imageDialog(){
      const field=document.createElement("input");field.type="file";field.accept="image/png,image/jpeg,image/gif,image/webp";field.onchange=wrap(()=>imageFile(field.files[0]));field.click();
    }
    function paint(){
      const r=restore(),s=window.getComputedStyle(elAt(r)||editor);
      if(!painter){
        painter={font:s.fontFamily.split(",")[0].replace(/["']/g,""),size:(sizes.findIndex(v=>v>=parseFloat(s.fontSize)*.75)+1)||sizes.length,color:s.color,
          bold:parseInt(s.fontWeight)>=600,italic:s.fontStyle==="italic",underline:s.textDecorationLine.includes("underline")};
        brush.setAttribute("aria-pressed","true");notify(I18n.translate("Zieltext markieren und „Format übertragen“ erneut wählen."));return;
      }
      if(r.collapsed){notify(I18n.translate("Markiere zuerst den Zieltext."));return;}
      const fmt=painter;painter=null;brush.setAttribute("aria-pressed","false");
      exec("fontName",fmt.font);exec("fontSize",String(fmt.size));exec("foreColor",fmt.color);
      for(const name of ["bold","italic","underline"])if(document.queryCommandState(name)!==fmt[name])exec(name);
    }
    function openSmileys(){
      capture();
      if(!remembered){remembered=document.createRange();remembered.selectNodeContents(editor);remembered.collapse(true);}
      smileys.openPicker(symbol => exec("insertText",symbol));
    }
    const smileyButton = parent => tool(parent,I18n.translate("Smilies"),"smile",openSmileys,true);
    function dictateButton(parent) {
      if (typeof MailSpeech !== "undefined") tool(parent,I18n.translate("Diktieren"),"dictate",()=>{
        capture();
        MailSpeech.dictate(editor,restore);
      },true);
    }
    smileys.watchTyping(editor);
    if (plain) {
      editor.contentEditable="plaintext-only";
      const plainTools=group(bar,I18n.translate("Reiner Text"));
      plainTools.className="editor-panel";
      smileyButton(plainTools);
      dictateButton(plainTools);
      WritingTools.reviewButton(editor,plainTools);
      if(!embedded && attachDrawing)tool(plainTools,tr("Zeichnen"),"edit",draw,true);
      plainTools.append(snippet);
      tool(plainTools,I18n.translate("Signatur"),"edit",()=>ComposeTools.signatureMenu(editor,signature(),true,exec,dirty),true);
      followSelection(capture);
      return;
    }
    bar.replaceChildren(tabs);
    const text=addTab("text",I18n.translate("Text formatieren")), insert=addTab("insert",I18n.translate("Einfügen")), more=addTab("more",I18n.translate("Weitere Formate"));
    quickInsert=group(tabs.parentElement || bar,I18n.translate("Direkt einfügen"));quickInsert.className="editor-quick";
    tabs.after(quickInsert);
    tool(quickInsert,I18n.translate("Link"),"link",link,true);tool(quickInsert,I18n.translate("Bild"),"image",imageDialog,true);
    smileyButton(quickInsert);
    dictateButton(quickInsert);
    WritingTools.reviewButton(editor,quickInsert);
    const history=group(more,I18n.translate("Verlauf"));
    command(history,I18n.translate("Rückgängig"),"undo","undo");command(history,I18n.translate("Wiederholen"),"redo","redo");
    const type=group(text,I18n.translate("Schrift"));
    const family=select(type,I18n.translate("Schriftart"),fonts.map(x=>[x,x]),v=>exec("fontName",v));
    const size=select(type,I18n.translate("Schriftgröße"),sizes.map((x,i)=>[String(i+1),x+" pt"]),v=>exec("fontSize",v));
    const format=group(text,I18n.translate("Zeichenformat"));for(const [label,glyph,cmd] of [
      [I18n.translate("Fett"),"bold","bold"],[I18n.translate("Kursiv"),"italic","italic"],[I18n.translate("Unterstrichen"),"underline","underline"]])command(format,label,glyph,cmd,true);
    const extended=group(more,I18n.translate("Weitere Zeichenformate"));for(const [label,glyph,cmd] of [[I18n.translate("Durchgestrichen"),"strike","strikeThrough"],
      [I18n.translate("Tiefgestellt"),"subscript","subscript"],[I18n.translate("Hochgestellt"),"superscript","superscript"]])command(extended,label,glyph,cmd,true);
    color(format,I18n.translate("Schriftfarbe"),"ink","foreColor","#244ba3");color(format,I18n.translate("Texthervorhebung"),"highlight","hiliteColor","#ffdd74");
    const paragraph=group(text,I18n.translate("Absatz"));
    const block=select(paragraph,I18n.translate("Absatzformat"),[["div",I18n.translate("Normal")],["h1",I18n.translate("Überschrift 1")],["h2",I18n.translate("Überschrift 2")],["h3",I18n.translate("Überschrift 3")],["blockquote",I18n.translate("Zitat")],["pre",I18n.translate("Vorformatiert")]],v=>exec("formatBlock",v));
    for(const [label,glyph,cmd] of [[I18n.translate("Linksbündig"),"alignleft","justifyLeft"],[I18n.translate("Zentriert"),"aligncenter","justifyCenter"],[I18n.translate("Rechtsbündig"),"alignright","justifyRight"],[I18n.translate("Blocksatz"),"alignjustify","justifyFull"],[I18n.translate("Aufzählung"),"bullets","insertUnorderedList"],[I18n.translate("Nummerierung"),"numbered","insertOrderedList"],[I18n.translate("Einzug verringern"),"outdent","outdent"],[I18n.translate("Einzug vergrößern"),"indent","indent"]])command(paragraph,label,glyph,cmd,true);
    const styles=group(more,I18n.translate("Formatwerkzeuge"));
    command(styles,I18n.translate("Zeichenformatierung entfernen"),"clearformat","removeFormat");
    const brush=tool(styles,I18n.translate("Format übertragen"),"brush",paint);brush.setAttribute("aria-pressed","false");
    tool(styles,I18n.translate("Standardschrift einstellen"),"rules",()=>{
      const initial=state.prefs.compose_style || fallback;
      modal(I18n.translate("Standardschrift"),I18n.html('<label class="field">Schriftart<select id="base-font"></select></label><label class="field">Größe<select id="base-size"></select></label><label class="field">Schriftfarbe<input type="color" id="base-color"></label>'),async()=>{
        const value={family:$("#base-font").value,points:Number($("#base-size").value),color:$("#base-color").value};
        await call("setting",{key:"compose_style",value});state.prefs.compose_style=value;
        if(seed.type!=="draft"){baseStyle(editor,value);syncBase();dirty();}
        notify(I18n.translate("Standardschrift gespeichert."));
      });
      for(const f of fonts)$("#base-font").add(new Option(f,f));for(const n of sizes)$("#base-size").add(new Option(n+" pt",n));
      $("#base-font").value=initial.family;$("#base-size").value=String(initial.points);$("#base-color").value=initial.color;
    });
    const media=group(insert,I18n.translate("Inhalt einfügen"));
    tool(media,I18n.translate("Link"),"link",link,true);tool(media,I18n.translate("Bild"),"image",imageDialog,true);tool(media,I18n.translate("Tabelle"),"table",table,true);
    if(!embedded)tool(media,tr("Zeichnen"),"edit",draw,true);
    smileyButton(media);
    dictateButton(media);
    tool(media,I18n.translate("Trennlinie"),"line",()=>exec("insertHorizontalRule"),true);
    const blocks=group(insert,I18n.translate("Textbausteine und Signatur"));
    blocks.append(snippet);
    tool(blocks,I18n.translate("Signatur"),"edit",()=>ComposeTools.signatureMenu(editor,signature(),false,exec,dirty),true);
    tool(blocks,tr("Visitenkarte"),"contacts",()=>ComposeTools.businessCard(exec,attachCard),true);
    if(!embedded&&attachCard)tool(blocks,"Freie Zeiten einfügen","calendar",()=>Availability.open(Planner.selectedToday(),null,text=>exec("insertText",text)),true);
    ComposeTools.imageControls(editor,media,tool,dirty);
    function fontControls(style) {
      const name=style.fontFamily.split(",")[0].replace(/["']/g,"").trim().toLowerCase();
      family.value=fonts.find(f=>f.toLowerCase()===name) || fonts[0];
      const points=parseFloat(style.fontSize)*.75;
      const closest=sizes.reduce((a,b)=>Math.abs(a-points)<=Math.abs(b-points)?a:b);
      size.value=String(sizes.indexOf(closest)+1);
    }
    function syncBase(){fontControls(getComputedStyle(editor));}
    function sync(){
      if(!remembered||!editor.contains(selection().anchorNode))return;
      for(const [b,cmd] of toggles)b.setAttribute("aria-pressed",String(document.queryCommandState(cmd)));
      let node=elAt(remembered);
      if(node?.nodeType===1 && node===remembered.startContainer && !remembered.collapsed){
        const child=node.childNodes[remembered.startOffset];if(child?.nodeType===1)node=child;
      }
      fontControls(getComputedStyle(node||editor));
      // Chromium holds a pending typing format before a character exists at a collapsed caret.
      if(remembered.collapsed){
        const face=document.queryCommandValue("fontName").split(",")[0].replace(/["']/g,"").trim();
        const found=fonts.find(f=>f.toLowerCase()===face.toLowerCase());if(found)family.value=found;
      }
      const tag=document.queryCommandValue("formatBlock").toLowerCase();block.value=["h1","h2","h3","blockquote","pre"].includes(tag)?tag:"div";
    }
    syncBase();show(tab);
    followSelection(()=>{capture();sync();});
    editor.addEventListener("click",e=>{if(e.target.closest("a"))e.preventDefault();});
    editor.addEventListener("input",dirty);
    editor.addEventListener("keydown",e=>{
      if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==="k"){e.preventDefault();capture();link();}
      if(e.key==="Escape"&&painter){painter=null;brush.setAttribute("aria-pressed","false");}
      if(e.key==="Tab"){
        const cell=elAt(selection().rangeCount?selection().getRangeAt(0):null)?.closest("td,th");
        if(cell){const cells=[...cell.closest("table").querySelectorAll("td,th")];const next=cells[cells.indexOf(cell)+(e.shiftKey?-1:1)];
          if(next){e.preventDefault();const r=document.createRange();r.selectNodeContents(next);r.collapse(true);remembered=r;restore();}}
      }
    });
    editor.addEventListener("paste",e=>{
      e.preventDefault();capture();const clipboard=e.clipboardData, html=clipboard.getData("text/html");
      if(html){exec("insertHTML",cleanMarkup(html));return;}
      const file=[...clipboard.files].find(x=>x.type.startsWith("image/"));
      if(file)imageFile(file).catch(showError);else exec("insertText",clipboard.getData("text/plain"));
    });
    editor.addEventListener("drop",e=>e.preventDefault());
  }
  return {install,restoreDraft,output,cleanMarkup};
})();
