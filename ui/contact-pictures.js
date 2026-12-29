"use strict";
const ContactPictures = (() => {
  const editors = new WeakMap();

  function display(element, url) {
    element.querySelector("img")?.remove();
    if (!url) return;
    const image = document.createElement("img");
    image.alt = "";
    image.decoding = "async";
    image.addEventListener("error", () => image.remove(), {once: true});
    image.src = url;
    element.append(image);
  }

  function gallery() {
    const targets = new WeakMap();
    const pending = new Map();
    const recent = new Map();
    const maxChars = 4 * 1024 * 1024;
    let size = 0;
    function remember(token, url) {
      if (!url || url.length > maxChars || recent.has(token)) return;
      recent.set(token, url);
      size += url.length;
      while (size > maxChars || recent.size > 64) {
        const oldest = recent.keys().next().value;
        size -= recent.get(oldest).length;
        recent.delete(oldest);
      }
    }
    async function load(element, contact, token) {
      let request = pending.get(token);
      if (!request && !recent.has(token)) {
        request = call("contactPhoto", {id: contact.id, key: contact.photo_key})
          .then(url => { remember(token, url); return url; })
          .finally(() => pending.delete(token));
        pending.set(token, request);
      }
      try {
        const url = recent.get(token) || await request;
        // A cached portrait can be ready while its contact card is still being built.
        if (url && targets.get(element)?.token === token) display(element, url);
      } catch {
        // The address or image may have changed while the visible row was loading.
      }
    }
    const observer = new IntersectionObserver(entries => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        observer.unobserve(entry.target);
        const target = targets.get(entry.target);
        if (target) load(entry.target, target.contact, target.token);
      }
    }, {rootMargin: "80px"});
    return {
      reset() { observer.disconnect(); },
      apply(element, contact, eager) {
        const token = contact?.photo_key ? contact.id + "/" + contact.photo_key : "";
        const previous = targets.get(element);
        if (!token && !previous) return;
        if (previous?.token !== token) {
          observer.unobserve(element);
          if (previous) display(element, null);
          if (!token) { targets.delete(element); return; }
          targets.set(element, {contact, token});
        }
        if (element.querySelector("img")) return;
        if (eager) load(element, contact, token);
        else observer.observe(element);
      }
    };
  }

  async function thumbnail(file) {
    if (!file.size || file.size > 32 * 1024 * 1024)
      throw Error(I18n.translate("Bitte ein Bild bis 32 MiB auswählen."));
    const b = new Uint8Array(await file.slice(0, 12).arrayBuffer());
    const starts = (...values) => values.every((v, i) => b[i] === v);
    const text = String.fromCharCode(...b);
    if (!(starts(0xff,0xd8,0xff) || starts(0x89,0x50,0x4e,0x47,13,10,26,10) ||
        text.startsWith("GIF87a") || text.startsWith("GIF89a") || (text.startsWith("RIFF") && text.slice(8)==="WEBP")))
      throw Error(I18n.translate("Bitte ein Foto im Format JPG, PNG, GIF oder WebP auswählen."));
    let bitmap;
    try { bitmap = await createImageBitmap(file, {imageOrientation: "from-image"}); }
    catch { throw Error(I18n.translate("Dieses Bild lässt sich nicht öffnen. Bitte eine andere Bilddatei auswählen.")); }
    try {
      const scale = Math.min(1, 640 / Math.max(bitmap.width, bitmap.height));
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(bitmap.width * scale));
      canvas.height = Math.max(1, Math.round(bitmap.height * scale));
      const ctx = canvas.getContext("2d");
      ctx.fillStyle = "#fff"; ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.imageSmoothingQuality = "high";
      ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      return canvas.toDataURL("image/jpeg", 0.88);
    } finally { bitmap.close(); }
  }

  function bind(body, contact, avatar) {
    const box = body.querySelector(".contact-photo-edit");
    const state = {value: undefined, task: null, generation: 0};
    editors.set(body, state);
    const input = document.createElement("input");
    input.type = "file"; input.accept = "image/jpeg,image/png,image/gif,image/webp,.jpg,.jpeg,.png,.gif,.webp";
    input.hidden = true; input.setAttribute("aria-label", I18n.translate("Bilddatei für das Kontaktfoto"));
    const info = document.createElement("span");
    info.className = "contact-photo-status"; info.setAttribute("role", "status");
    const actions = document.createElement("div"); actions.className = "contact-photo-actions";
    const choose = button(I18n.translate("Foto hinzufügen"), "image", () => input.click());
    choose.classList.add("choose-photo");
    const remove = button(I18n.translate("Foto entfernen"), "trash", () => {
      state.generation++; state.task = null; state.value = null;
      input.value = ""; display(avatar, null); info.textContent = "";
      update(false); choose.focus();
    });
    function update(hasPhoto) {
      const label = hasPhoto ? I18n.translate("Foto ändern") : I18n.translate("Foto hinzufügen");
      choose.title = label; choose.setAttribute("aria-label", label);
      choose.querySelector(".txt").textContent = label;
      remove.hidden = !hasPhoto;
    }
    input.onchange = () => {
      const file = input.files[0]; if (!file) return;
      input.value = "";
      const generation = ++state.generation;
      info.textContent = I18n.translate("Foto wird vorbereitet …");
      state.task = thumbnail(file).then(url => {
        if (state.generation !== generation) return;
        state.value = url; display(avatar, url); update(true); info.textContent = "";
      }).catch(error => {
        if (state.generation === generation) info.textContent = error.message;
      });
    };
    const label = document.createElement("strong"); label.textContent = I18n.translate("Kontaktfoto");
    const controls = document.createElement("div");
    actions.append(choose, remove); controls.append(label, actions, info); box.append(avatar, controls, input);
    update(!!contact.photo_key);
    if (contact.photo_key) call("contactPhoto", {id: contact.id, key: contact.photo_key})
      .then(url => { if (!state.generation && box.isConnected) display(avatar, url); }).catch(() => {});
  }
  async function collect(body, data) {
    const editor = editors.get(body);
    if (!editor) return;
    if (editor.task) await editor.task;
    if (editor.value !== undefined) data.photo_edit = editor.value;
  }
  return {gallery, bind, collect};
})();

