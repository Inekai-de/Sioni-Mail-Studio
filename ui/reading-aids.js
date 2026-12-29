"use strict";
// Render the guide above the reading pane. It never becomes part of the sender's
// document, selection, clipboard, printed output or a reply.
const ReadingAids=(()=>{
  // Visual reading aid, not a claim of dictionary hyphenation. Group common
  // vowel pairs and consonant clusters for the UI language. Original spelling,
  // links and word boundaries remain in the sender's document.
  function syllables(word){
    if(word.length>96||word.length<3||!/^\p{L}+$/u.test(word))return [word];
    const lang=I18n.code, lower=word.toLocaleLowerCase(I18n.locale);
    if(lang==="de"){
      const split=({nachrichten:"4 3 3",besprechung:"2 3 6",termin:"3 3",kalender:"2 3 3",rechnung:"4 4",anhänge:"2 3 2",überweisung:"1 3 3 4",aufgaben:"3 2 3",information:"2 3 2 4"})[lower];
      if(typeof split==="string"){let i=0;return split.split(" ").map(n=>word.slice(i,i+=Number(n)))}
    }
    if(lower.length!==word.length)return [word];
    const nuclei={
      de:/äu|au|eu|ei|ai|ie|ee|aa|oo|[aeiouäöüy]/gu,
      en:/[aeiouy]+/gu,
      fr:/[aeiouyàâäéèêëîïôöùûüœ]+/gu,
      es:/[iuü][aeoáéó][iu]?|[aeoáéó][iu]|[aeiouáéíóúü]/gu,
      it:/[iu][aeo]|[aeo][iu]|[aeiouàèéìòù]/gu,
      pt:/ões|ão|ãe|[aeouáéó][iu]|[aeiouáéíóúâôêãõàü]/gu
    };
    const sounds=[...lower.matchAll(nuclei[lang]||nuclei.de)];
    if(lang==="en" && sounds.length>1 && lower.endsWith("e") && !/[^aeiou]le$/.test(lower))sounds.pop();
    const out=[];
    let from=0;
    for(let i=1;i<sounds.length;i++){
      const left=sounds[i-1].index+sounds[i-1][0].length,right=sounds[i].index;
      const cluster=lower.slice(left,right);
      const group=lang==="de"?/(?:sch|ch|ck|ph|th|qu|[^\s])$/u:
        /(?:ch|sh|ph|th|qu|ll|rr|gn|nh|lh|[bcdfgpt][lr]|[^\s])$/u;
      const cut=right-(cluster.match(group)?.[0].length||0);
      if(cut>from){out.push(word.slice(from,cut));from=cut;}
    }
    out.push(word.slice(from));
    return out;
  }

  function wordGuide(body,panel,picker,blocksFor){
    const doc=body.ownerDocument,win=doc.defaultView;
    const mode=picker("guide-words",tr("Lesehilfe"),[
      ["off",tr("Aus")],["word",tr("Wortlupe")],["parts",tr("Silben")],["sentence",tr("Satzfokus")]
    ],"off");
    const strip=document.createElement("div"),sample=document.createElement("strong");
    strip.className="guide-word-strip";strip.hidden=true;sample.className="guide-sample";
    const prev=ib(tr("Vorheriges Wort"),"chevron_left",()=>step(-1)),next=ib(tr("Nächstes Wort"),"chevron_right",()=>step(1));
    strip.append(prev,sample,next);
    const marks=["sioni-sentence","sioni-part-a","sioni-part-b","sioni-word"];
    let blocks,index,position,style;
    function clear(){
      for(const name of marks)win.CSS?.highlights?.delete(name);
      sample.replaceChildren();
    }
    function dispose(){
      clear();style?.remove();strip.hidden=true;
      style=blocks=index=position=null;
    }
    // A word can cross several markup runs. Ranges, unlike temporary spans
    // inserted into the mail, don't affect copying, replies, print or search.
    function range(block,start,end){
      function at(n){
        let lo=0,hi=block.parts.length;
        while(lo+1<hi){
          const m=lo+((hi-lo)>>1);
          if(block.parts[m].at<=n)lo=m;else hi=m;
        }
        return block.parts[lo];
      }
      const a=at(start),b=at(end-1),r=doc.createRange();
      r.setStart(a.node,start-a.at);r.setEnd(b.node,end-b.at);
      return r;
    }
    const letters=/[\p{L}\p{M}\p{N}]+/gu;
    function adjacent(pos,delta){
      let block=pos?.block??0;
      for(;block>=0&&block<blocks.length;block+=delta){
        const text=blocks[block].text;
        if(delta>0){
          letters.lastIndex=pos?.block===block?pos.end:0;
          const m=letters.exec(text);
          if(m)return {block,start:m.index,end:letters.lastIndex};
        }else{
          let offset=pos?.block===block?pos.start:text.length;
          while(offset>0&&!/[\p{L}\p{M}\p{N}]/u.test(text[offset-1]))offset--;
          if(!offset)continue;
          const end=offset;
          while(offset>0&&/[\p{L}\p{M}\p{N}]/u.test(text[offset-1]))offset--;
          return {block,start:offset,end};
        }
      }
      return null;
    }
    function paint(pos,scroll=false){
      if(!pos||panel.hidden||AppLock.locked||!body.isConnected)return;
      clear();position=pos;
      const {block,start,end}=pos,row=blocks[block],source=row.text;
      const word=source.slice(start,end),parts=mode.value==="parts"?syllables(word):[word];
      const active=range(row,start,end);
      prev.disabled=!adjacent(pos,-1);next.disabled=!adjacent(pos,1);
      const supports=win.CSS?.highlights && win.Highlight;
      const mark=(n,...ranges)=>{
        if(!supports||!ranges.length)return;
        const h=new win.Highlight(...ranges);
        h.priority=-10+n;
        win.CSS.highlights.set(marks[n],h);
      };
      if(mode.value==="parts"){
        const colors=[[],[]];let cursor=start;
        for(const [i,part] of parts.entries()){
          const span=document.createElement("span");
          span.textContent=part;
          if(i)sample.append("·");
          sample.append(span);
          colors[i%2].push(range(row,cursor,cursor+part.length));cursor+=part.length;
        }
        mark(1,...colors[0]);mark(2,...colors[1]);
      }else{
        sample.textContent=word;
        if(mode.value==="sentence"){
          let a=start,b=end;
          while(a>0 && !/[.!?\n]/.test(source[a-1]))a--;
          while(a<start && /\s/u.test(source[a]))a++;
          while(b<source.length && !/[.!?\n]/.test(source[b]))b++;
          if(b<source.length&&source[b]!=="\n")b++;
          mark(0,range(row,a,b));
        }
        mark(3,active);
      }
      sample.title=sample.textContent;sample.scrollLeft=0;
      if(scroll){
        const rect=active.getBoundingClientRect();
        const outer=doc===document?body.getBoundingClientRect():{top:0,bottom:win.innerHeight};
        if(rect.top<outer.top||rect.bottom>outer.bottom){
          const target=doc===document?body:doc.scrollingElement;
          target.scrollTop+=rect.top-(outer.top+outer.bottom)/2;
        }
      }
    }
    function step(delta){if(blocks&&position)paint(adjacent(position,delta),true);}
    function choose(point,x,y){
      if(!index || !point || !index.has(point.offsetNode))return;
      const {block,at}=index.get(point.offsetNode),row=blocks[block];
      const offset=at+point.offset;
      if(position?.block===block&&offset>position.start&&offset<position.end)return;
      // Only accept hits within a word, never a distant nearest text node
      // while moving over an image or the edge of a table.
      let start=offset,end=offset;
      while(start>0&&/[\p{L}\p{M}\p{N}]/u.test(row.text[start-1]))start--;
      while(end<row.text.length&&/[\p{L}\p{M}\p{N}]/u.test(row.text[end]))end++;
      if(end<=start || (position?.block===block&&position.start===start&&position.end===end))return;
      const rects=range(row,start,end).getClientRects();
      if(Array.from(rects).some(r=>x>=r.left-1&&x<=r.right+1&&y>=r.top-1&&y<=r.bottom+1))paint({block,start,end});
    }
    function update(){
      const last=position;
      dispose();
      if(mode.value==="off"||panel.hidden||AppLock.locked)return;
      blocks=blocksFor(body);index=new WeakMap();
      blocks.forEach(({parts},block)=>parts.forEach(p=>index.set(p.node,{block,at:p.at})));
      strip.hidden=false;
      style=doc.createElement("style");
      style.textContent="@media screen{::highlight(sioni-sentence){color:#152f4c;background-color:#cbe5fd}"+
        "::highlight(sioni-part-a){color:#fff;background-color:#145799}::highlight(sioni-part-b){color:#251b00;background-color:#ffdf80}"+
        "::highlight(sioni-word){color:#251b00;background-color:#ffdf80}}";
      doc.head.append(style);
      const pos=last&&blocks[last.block]?.text.length>=last.end?last:adjacent(null,1);
      if(pos)paint(pos);
      else{sample.textContent=tr("Kein Text verfügbar.");prev.disabled=next.disabled=true;}
    }
    mode.onchange=update;
    return {choose,update,dispose,strip};
  }
  function install(root,body,zoom,findPanel,blocksFor){
    if(!zoom.isConnected)return ()=>{};
    const doc=body.ownerDocument,win=doc.defaultView,html=doc!==document;
    const viewport=html?win.frameElement:body;
    if(!viewport)return ()=>{};
    const panel=document.createElement("div"),overlay=document.createElement("div");
    panel.className="reading-aids";panel.hidden=true;panel.setAttribute("role","group");
    panel.setAttribute("aria-label",tr("Lesemodus"));
    overlay.className="reading-guide";overlay.hidden=true;overlay.setAttribute("aria-hidden","true");
    const toggle=ib(tr("Lesemodus"),"eye",()=>panel.hidden?open():close(true));
    toggle.setAttribute("aria-expanded","false");toggle.classList.add("reading-aids-button");
    const picker=(id,label,options,defaultKey)=>{
      const box=document.createElement("label"),select=document.createElement("select");
      select.className=id;box.textContent=label;select.setAttribute("aria-label",label);
      for(const [key,name] of options)select.add(new Option(name,key));
      select.value=String(defaultKey);box.append(select);panel.append(box);return select;
    };
    const focus=picker("guide-rows",tr("Zeilenfokus"),[[0,tr("Aus")],[1,"1"],[3,"3"],[5,"5"],[7,"7"]],1);
    const width=picker("guide-width",tr("Lesebreite"),[[0,tr("Original")],[55,"55 ch"],[70,"70 ch"],[90,"90 ch"]],0);
    const spacing=picker("guide-spacing",tr("Textabstand"),[[0,tr("Original")],[1,tr("Erweitert")],[2,tr("Weit")],[3,tr("Nur Wortabstand")]],1);
    const guide=wordGuide(body,panel,picker,blocksFor);
    const upper=ib(tr("Eine Zeile zurück"),"chevron_left",()=>step(-1)),lower=ib(tr("Eine Zeile weiter"),"chevron_right",()=>step(1));
    panel.append(upper,lower,ib(tr("Lesemodus schließen"),"close",()=>close(true)),guide.strip);
    findPanel.after(panel);zoom.after(toggle);root.append(overlay);
    let center=0,pitch=24,scope=null,observer,style,widthStyle,raf=0;
    function fit(){
      if(panel.hidden||!root.isConnected||!viewport.isConnected)return;
      const pos=viewport.getBoundingClientRect(),base=root.getBoundingClientRect();
      overlay.hidden=focus.value==="0"||!pos.height;
      upper.disabled=lower.disabled=overlay.hidden;
      if(overlay.hidden)return;
      const rows=+focus.value;
      center=Math.min(Math.max(pitch/2,center||pos.height*.3),Math.max(pitch/2,pos.height-pitch/2));
      Object.assign(overlay.style,{left:pos.left-base.left+"px",top:pos.top-base.top+"px",width:pos.width+"px",height:pos.height+"px"});
      overlay.style.setProperty("--above",Math.max(0,center-rows*pitch/2)+"px");
      overlay.style.setProperty("--below",Math.min(pos.height,center+rows*pitch/2)+"px");
    }
    function step(delta){
      if(overlay.hidden)return;
      const limit=viewport.getBoundingClientRect().height;
      const next=center+pitch*delta;
      if(next<pitch/2||next>limit-pitch/2)(html?win:body).scrollBy(0,delta*pitch);
      else center=next;
      fit();
    }
    function measure(node){
      const css=win.getComputedStyle(node);
      const zoom=html?parseFloat(body.style.zoom)||1:1;
      pitch=Math.max(12,(parseFloat(css.lineHeight)||parseFloat(css.fontSize)*1.25||20)*zoom);
    }
    function move(e){
      if(panel.hidden||(overlay.hidden&&guide.strip.hidden))return;
      cancelAnimationFrame(raf);
      raf=requestAnimationFrame(()=>{
        if(panel.hidden||!root.isConnected||AppLock.locked)return;
        const yOffset=html?0:viewport.getBoundingClientRect().top;
        center=e.clientY-yOffset;
        measure(e.target.nodeType===1?e.target:body);
        let point=doc.caretPositionFromPoint?.(e.clientX,e.clientY);
        if(!point){
          const hit=doc.caretRangeFromPoint?.(e.clientX,e.clientY);
          if(hit)point={offsetNode:hit.startContainer,offset:hit.startOffset};
        }
        guide.choose(point,e.clientX,e.clientY);
        if(overlay.hidden)return;
        if(point?.offsetNode.nodeType===3&&body.contains(point.offsetNode)){
          const range=doc.createRange(),node=point.offsetNode,offset=Math.max(0,Math.min(point.offset,node.length-1));
          range.setStart(node,offset);range.setEnd(node,Math.min(node.length,offset+1));
          const r=range.getBoundingClientRect();
          if(r.height&&Math.abs(e.clientY-r.top-r.height/2)<=pitch)center=r.top+r.height/2-yOffset;
        }
        fit();
      });
    }
    function apply(){
      style?.remove();
      if(spacing.value!=="0"){
        const wide=spacing.value==="2",target=html?"body":".reader .mailtext[data-spacing]";
        if(!html)body.dataset.spacing=spacing.value;
        style=doc.createElement("style");
        style.textContent="@media screen{"+target+", "+target+" :is(p,div,td,li,span,a,blockquote,pre,h1,h2,h3,h4,h5,h6){line-height:"+
          (wide?"2.15":"1.75")+" !important;letter-spacing:"+(wide?".12em":spacing.value==="3"?"normal":".05em")+" !important;word-spacing:"+
          (wide?".24em":spacing.value==="3"?".35em":".1em")+" !important;overflow-wrap:anywhere!important}}";
        doc.head.append(style);
      }else if(!html)delete body.dataset.spacing;
      widthStyle?.remove();
      if(+width.value){
        widthStyle=doc.createElement("style");
        widthStyle.textContent="@media screen{"+(html?"body":".reader .mailtext[data-width132]")+"{max-width:min(100%,"+Number(width.value)+"ch)!important;margin-inline:auto!important;box-sizing:border-box!important;width:100%!important}}";
        if(!html)body.dataset.width132="1";
        doc.head.append(widthStyle);
      }else if(!html)delete body.dataset.width132;
      measure(body);fit();
    }
    function close(refocus=false){
      scope?.abort();scope=null;observer?.disconnect();cancelAnimationFrame(raf);style?.remove();widthStyle?.remove();if(!html)delete body.dataset.width132;guide.dispose();
      if(!html)delete body.dataset.spacing;
      panel.hidden=overlay.hidden=true;toggle.setAttribute("aria-expanded","false");
      if(refocus)toggle.focus({preventScroll:true});
    }
    function open(){
      if(AppLock.locked||!root.isConnected||!panel.hidden)return;
      scope=new AbortController();const opt={signal:scope.signal};
      panel.hidden=false;toggle.setAttribute("aria-expanded","true");
      observer=new ResizeObserver(fit);observer.observe(root);observer.observe(viewport);
      body.addEventListener("pointermove",move,opt);
      const keys=e=>{
        if(panel.hidden||AppLock.locked||document.querySelector("dialog[open]")||e.target.closest?.("input,textarea,[contenteditable=true]"))return;
        if(e.key==="Escape"){e.preventDefault();e.stopImmediatePropagation();close(true);}
        else if(e.altKey&&["ArrowUp","ArrowDown"].includes(e.key)){e.preventDefault();e.stopImmediatePropagation();step(e.key==="ArrowUp"?-1:1);}
      };
      document.addEventListener("keydown",keys,{...opt,capture:true});
      if(html)doc.addEventListener("keydown",keys,{...opt,capture:true});
      focus.onchange=fit;width.onchange=spacing.onchange=apply;center=0;apply();guide.update();
    }
    return ()=>{close();panel.remove();toggle.remove();overlay.remove();};
  }
  return {install};
})();
