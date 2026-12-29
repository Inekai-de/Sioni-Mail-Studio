"use strict";
// Keep the image bytes in the app, never in the window seed, storage or a remote URL.
const MailPictures = (() => {
  let current = null;
  const raster = /^data:image\/(?:png|jpeg|gif|webp);base64,[a-z\d+/]+=*$/i;
  function reset() { if (current) for (const url of current.blobs) URL.revokeObjectURL(url); current = null; }
  function begin(id) {
    current = {id, ticket: crypto.randomUUID(), blobs:[]};
    return current.ticket;
  }
  function forWindow(args) {
    const target = args.seed;
    if (!current || !target || current.id !== target.id ||
        !(args.mode === "print" || (args.mode === "compose" && ["forward","reply","replyAll"].includes(target.type)))) return args;
    return {...args,seed:{...target,pictureTicket:current.ticket}};
  }
  function permitted(m) {
    return m.body_state === "full" && !m.links_blocked && !["junk","trash"].includes(m.folder_kind);
  }
  async function shown(m, source) {
    if (!source?.pictureTicket || source.id !== m.id || !permitted(m)) return {};
    const map = await call("shownPictures",{id:m.id,pictureTicket:source.pictureTicket}) || {};
    const out = {};
    for (const [url,desc] of Object.entries(map)) {
      if (typeof desc === "string") out[url] = desc;
      else {
        const data = await materialize(m.id,source.pictureTicket,url,desc,()=>!AppLock.locked,true);
        if (data) out[url] = data;
      }
    }
    return out;
  }
  async function materialize(id,pictureTicket,url,desc,active,asData=false) {
    if (typeof desc === "string") return desc; // compatible with legacy replies and test bridge
    if (!desc || !["png","jpeg","gif","webp"].includes(desc.mime) ||
        !Number.isSafeInteger(desc.len) || desc.len <= 0) return null;
    const parts = [];
    for (let offset=0;offset<desc.len;) {
      if (!active()) return null;
      const encoded=await call("imageChunk",{id,pictureTicket,url,offset});
      if (!encoded || !active()) return null;
      const decoded=atob(encoded), chunk=Uint8Array.from(decoded,c=>c.charCodeAt(0));
      if (chunk.length!==Math.min(256*1024,desc.len-offset)) return null;
      parts.push(chunk); offset+=chunk.length;
    }
    if (!active()) return null;
    const blob=new Blob(parts,{type:"image/"+desc.mime});
    if (asData) return await new Promise((resolve,reject)=>{
      const r=new FileReader(); r.onload=()=>resolve(r.result); r.onerror=()=>reject(r.error); r.readAsDataURL(blob);
    });
    if (!current || current.ticket!==pictureTicket) return null;
    const src=URL.createObjectURL(blob); current.blobs.push(src); return src;
  }
  function valid(src) {
    if (typeof src !== "string" || 
        !raster.test(src)) return false;
    const start = src.indexOf(",")+1, length = src.length-start;
    const padding = src.endsWith("==") ? 2 : src.endsWith("=") ? 1 : 0;
    if (length % 4 || length/4*3-padding < 1) return false;
    // Rust validates the raster data. Also reject mismatched cache entries
    // before allowing larger images through the print path.
    if (length <= 8*1024*1024) return true;
    let header;
    try { header = atob(src.slice(start, start+16)); } catch { return false; }
    switch (src.slice("data:image/".length,src.indexOf(";"))) {
      case "png": return header.startsWith("\x89PNG\r\n\x1a\n");
      case "jpeg": return header.startsWith("\xff\xd8\xff");
      case "gif": return header.startsWith("GIF87a") || header.startsWith("GIF89a");
      case "webp": return header.startsWith("RIFF") && header.endsWith("WEBP");
      default: return false;
    }
  }
  // The inert template is passed through RichMail.cleanMarkup before the editor sees it.
  // Reuse a displayed resource. For a trusted message opened directly from
  // the list, retrieve any remaining sources with a fresh, checked grant.
  async function resolve(m,source) {
    const loaded=await shown(m,source);
    if (m.auto_images && permitted(m)) {
      const urls=Reader.sanitize(m.body_html,m.cids).urls.filter(url=>!Object.hasOwn(loaded,url));
      if(urls.length){
        const pictureTicket=crypto.randomUUID();
        for(let i=0;i<urls.length;i+=4){
          if(AppLock.locked) throw Error(tr("Die App ist gesperrt."));
          const batch=urls.slice(i,i+4);
          const reply=await call("images",{id:m.id,urls:batch,once:false,pictureTicket,detailed:true,stream:true});
          if(!reply) break;
          for(const url of batch){
            const desc=reply.pictures?.[url];
            if(!desc) continue;
            const data=await materialize(m.id,pictureTicket,url,desc,()=>!AppLock.locked,true);
            if(data) loaded[url]=data;
          }
        }
      }
    }
    if (!Object.keys(loaded).length) return m.body_html;
    const input=document.createElement("template");
    input.innerHTML=m.body_html;
    for (const img of input.content.querySelectorAll("img")) {
      const url=Reader.imageSource(img);
      if (!/^https?:/.test(url) || !Object.hasOwn(loaded,url)) continue;
      const src=loaded[url];
      if (!valid(src)) continue;
      img.setAttribute("src",src);
      for (const key of ["data-src","data-original","srcset","data-srcset"]) img.removeAttribute(key);
    }
    for (const box of input.content.querySelectorAll("[background],[style]")) {
      const css=(box.style.backgroundImage||"").match(/^url\((?:"([^"]+)"|'([^']+)'|([^"'()]+))\)$/i);
      const value=box.getAttribute("background") || (css && (css[1]||css[2]||css[3]));
      if(!value)continue;
      const url=Reader.imageSource({getAttribute:key=>key==="src"?value:null});
      if(!Object.hasOwn(loaded,url)||!valid(loaded[url]))continue;
      box.setAttribute("background",loaded[url]);
      box.style.removeProperty("background-image");
    }
    return input.innerHTML;
  }
  function fill(clean, loaded) {
    const input=document.createElement("template");
    input.innerHTML=clean.markup;

    let backgrounds=0;
    const retry=new Set();
    for (const [marker, attr] of [["data-sioni-image","src"],["data-sioni-background","background"]]) {
      for (const el of input.content.querySelectorAll("["+marker+"]")) {
        const url=clean.urls[Number(el.getAttribute(marker))];
        const src=url && Object.hasOwn(loaded,url) && loaded[url];
        if (valid(src)) {
          if (attr==="src") el.setAttribute(attr,src);
          else el.style.backgroundImage='url("'+src+'")';
        } else {
          if (url && !src) retry.add(url);
          if (attr==="background") backgrounds++;
        }
        el.removeAttribute(marker);
      }
    }
    return {markup:input.innerHTML,backgrounds,retry:[...retry]};
  }
  async function missingImages(doc) {
    const images=Array.from(doc.images);
    // The frame's load event precedes the final decode in some WebView2 versions.
    await Promise.all(images.map(async img=>{
      if (img.hasAttribute("src") && img.decode) {
        try { await img.decode(); } catch { /* Checked via naturalWidth below. */ }
      }
    }));
    let missing = images.filter(i=>!i.complete || !i.naturalWidth || !i.naturalHeight).length;
    // Background pictures do not appear in document.images. Explicitly
    // validate their raster bytes before allowing automatic PDF/print.
    const decoded = new Set();
    for (const el of doc.querySelectorAll?.("[style],[background]") || []) {
      const css = el.style.backgroundImage || "";
      const src = css.match(/^url\(["']?(data:image\/[^"')]+)["']?\)$/i)?.[1] ||
        el.getAttribute("background");
      if (!src || !/^data:image\//i.test(src) || decoded.has(src)) continue;
      decoded.add(src);
      const img = doc.createElement("img");
      img.src = src;
      try { await img.decode(); } catch { missing++; }
    }
    await doc.fonts?.ready;
    return missing;
  }
  return {reset,begin,forWindow,permitted,shown,resolve,fill,missingImages,materialize};
})();
