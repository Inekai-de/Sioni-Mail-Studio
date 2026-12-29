"use strict";
const MailInk = (() => {
  // Retain strokes for undo and redo. One fixed drawing surface plus a
  // scratch canvas keeps memory independent of the number of undo steps.
  const scale=2, width=900, height=440;
  function open(plain,insert) {
    const make=(tag,cls)=>{
      const node=document.createElement(tag);
      if(cls)node.className=cls;
      return node;
    };
    const panel=make("div","mail-ink"),tools=make("div","mail-ink-tools");
    const canvas=make("canvas","mail-ink-paper"), layer=make("canvas");
    for(const node of [canvas,layer]){
      node.width=width*scale;
      node.height=height*scale;
    }
    const display=canvas.getContext("2d",{willReadFrequently:true}),base=layer.getContext("2d");
    const history=[],future=[];
    let active=null, mode="pen", frame=0;
    const brushButtons=new Map();
    const color=make("input"), size=make("select");
    color.type="color";color.value="#164b91";color.setAttribute("aria-label",tr("Stiftfarbe"));
    size.setAttribute("aria-label",tr("Strichstärke"));
    for(const n of [1,2,3,5,8,12,20])size.add(new Option(n+" px",n));
    size.value="3";
    function choose(id){
      mode=id;
      for(const [type,b] of brushButtons)b.setAttribute("aria-pressed",String(type===mode));
      color.disabled=mode==="erase";
    }
    const brushes=make("div","mail-ink-brushes");
    brushes.setAttribute("role","group");brushes.setAttribute("aria-label",tr("Zeichenwerkzeuge"));
    for(const [id,title,iconName] of [["pen",tr("Stift"),"edit"],["marker",tr("Textmarker"),"marker"],
      ["arrow",tr("Pfeil"),""],["erase",tr("Radierer"),""]]) {
      const b=button(title,iconName,()=>choose(id));
      b.dataset.ink=id;
      brushes.append(b);brushButtons.set(id,b);
    }
    choose("pen");
    const undo=ib(tr("Rückgängig"),"undo",()=>revise(false));
    const redo=ib(tr("Wiederholen"),"redo",()=>revise(true));
    const clear=ib(tr("Zeichenfläche leeren"),"trash",()=>commit({mode:"clear"}));
    tools.append(brushes,color,size,undo,redo,clear);
    function controls(){
      undo.disabled=!history.length;
      redo.disabled=!future.length;
      clear.disabled=!history.length||history.at(-1)?.mode==="clear";
    }
    function revise(forward) {
      if(active)return;
      const source=forward?future:history;
      if(!source.length)return;
      (forward?history:future).push(source.pop());
      base.clearRect(0,0,layer.width,layer.height);
      for(const stroke of history)paint(base,stroke);
      controls();render();
    }
    function commit(stroke){
      history.push(stroke);future.length=0;
      paint(base,stroke);controls();render();
    }
    function paint(ctx,stroke) {
      if(stroke.mode==="clear"){ctx.clearRect(0,0,layer.width,layer.height);return;}
      const {mode,points,color,weight}=stroke;
      const a=points[0], b=points.at(-1);
      const w=mode==="marker"?weight*4:mode==="erase"?Math.max(14,weight*3):weight;
      ctx.save();
      ctx.scale(scale,scale);
      ctx.strokeStyle=ctx.fillStyle=color;
      ctx.lineWidth=w;ctx.lineJoin="round";ctx.lineCap="round";
      if(mode==="erase")ctx.globalCompositeOperation="destination-out";
      if(mode==="marker")ctx.globalAlpha=.35;
      ctx.beginPath();
      if(points.length===1) {
        ctx.arc(a.x,a.y,w/2,0,Math.PI*2);ctx.fill();
      } else if(mode==="arrow") {
        const angle=Math.atan2(b.y-a.y,b.x-a.x);
        const head=Math.min(Math.hypot(b.x-a.x,b.y-a.y)*.65,Math.max(14,weight*4));
        ctx.moveTo(a.x,a.y);ctx.lineTo(b.x,b.y);
        for(const offset of [-.5,.5]){
          ctx.moveTo(b.x,b.y);
          ctx.lineTo(b.x-head*Math.cos(angle+offset),b.y-head*Math.sin(angle+offset));
        }
        ctx.stroke();
      } else {
        ctx.moveTo(a.x,a.y);
        for(let i=1;i<points.length-1;i++){
          const p=points[i],next=points[i+1];
          ctx.quadraticCurveTo(p.x,p.y,(p.x+next.x)/2,(p.y+next.y)/2);
        }
        ctx.lineTo(b.x,b.y);ctx.stroke();
      }
      ctx.restore();
    }
    function render(){
      cancelAnimationFrame(frame);frame=0;
      display.clearRect(0,0,canvas.width,canvas.height);
      display.drawImage(layer,0,0);
      if(active)paint(display,active);
    }
    function append(ev) {
      const box=canvas.getBoundingClientRect();
      const push=p=>{
        const x=(p.clientX-box.x)*width/box.width, y=(p.clientY-box.y)*height/box.height;
        const prior=active.points.at(-1);
        if(!prior||prior.x!==x||prior.y!==y)active.points.push({x,y});
      };
      for(const p of ev.getCoalescedEvents?.() || [])push(p);
      push(ev);
      if(!frame)frame=requestAnimationFrame(render);
    }
    function cancel(){
      if(!active)return;
      const id=active.id;active=null;
      if(canvas.hasPointerCapture(id))canvas.releasePointerCapture(id);
      render();
    }
    canvas.onpointerdown=e=>{
      if(!e.isPrimary || active || (e.button!==0 && !(e.pointerType==="pen"&&e.button===5)))return;
      e.preventDefault();
      canvas.setPointerCapture(e.pointerId);
      active={id:e.pointerId,mode:e.button===5?"erase":mode,color:color.value,weight:+size.value,points:[]};
      append(e);
    };
    canvas.onpointermove=e=>{if(e.pointerId===active?.id)append(e);};
    canvas.onpointerup=e=>{
      if(e.pointerId!==active?.id)return;
      append(e);
      const stroke=active;active=null;
      commit(stroke);
    };
    canvas.onlostpointercapture=canvas.onpointercancel=e=>{if(active?.id===e.pointerId)cancel();};
    function png() {
      // Trim erased and unused margins without changing the source editor.
      const w=canvas.width,h=canvas.height;
      const data=display.getImageData(0,0,w,h).data;
      let left=w,top=h,right=-1,bottom=-1;
      for(let y=0;y<h;y++)for(let x=0,i=y*w*4+3;x<w;x++,i+=4) {
        if(!data[i])continue;
        left=Math.min(left,x);right=Math.max(right,x);
        top=Math.min(top,y);bottom=Math.max(bottom,y);
      }
      if(right<left)throw Error(tr("Die Zeichenfläche ist leer."));
      const margin=12*scale;
      const out=make("canvas");
      out.width=right-left+1+2*margin;out.height=bottom-top+1+2*margin;
      const ctx=out.getContext("2d");
      ctx.fillStyle="#fff";ctx.fillRect(0,0,out.width,out.height);
      ctx.drawImage(canvas,margin-left,margin-top);
      return {src:out.toDataURL("image/png"),width:Math.ceil(out.width/scale)};
    }
    canvas.setAttribute("aria-label",tr("Zeichenfläche"));canvas.tabIndex=0;
    panel.append(tools,canvas);
    controls();
    modal(tr("Zeichnen"),panel,()=>{
      if(active || AppLock.locked)return false;
      const drawing=png();
      formDone();
      insert(drawing);
    },plain?tr("Als PNG anhängen"):tr("Zeichnung einfügen"));
    const dialog=$("#dialog");
    $("#dialog .cancel").textContent=tr("Abbrechen");
    const lifecycle=new AbortController(), options={signal:lifecycle.signal};
    dialog.addEventListener("keydown",ev=>{
      if(ev.key==="Escape" && active){ev.preventDefault();cancel();return;}
      if(!(ev.ctrlKey||ev.metaKey)||ev.altKey)return;
      const key=ev.key.toLowerCase();
      if(key!=="z"&&key!=="y")return;
      ev.preventDefault();ev.stopPropagation();revise(key==="y"||ev.shiftKey);
    },options);
    window.addEventListener("blur",cancel,options);
    dialog.addEventListener("close",()=>{
      if(dialog.open && panel.isConnected)return;
      lifecycle.abort();
      cancelAnimationFrame(frame);active=null;history.length=future.length=0;
      canvas.width=layer.width=0;
      panel.remove();
    },options);
  }
  return {open};
})();
