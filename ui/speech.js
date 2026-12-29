"use strict";
// SAPI runs in the owning Windows window. No browser speech-recognition
// session, remote TTS service, or microphone permission is needed by Sioni.
const MailSpeech = (() => {
  ICONS.dictate = '<rect x="9" y="2" width="6" height="13" rx="3"/><path d="M5 10v1a7 7 0 0 0 14 0v-1M12 18v4m-4 0h8"/>';
  ICONS.readAloud = '<path d="M3 9h4l5-5v16l-5-5H3zM15 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14"/>';
  ICONS.readStop = '<rect x="5" y="5" width="14" height="14" rx="2" fill="currentColor"/>';
  let active = null;

  function dictate(editor, restore) {
    confirmBox(
      I18n.translate("Diktieren"),
      I18n.translate("Die Windows-Spracheingabe (Win + H) benötigt Internet und sendet deine Sprache zur Erkennung an Microsoft. Beende das Diktat über das Mikrofon in der Windows-Leiste."),
      async () => {
        formDone();
        if (!editor.isConnected || AppLock.locked) return;
        stop();
        restore();
        try {
          if (document.activeElement !== editor || !editor.isContentEditable) throw Error();
          await call("startDictation");
        } catch {
          notify(I18n.translate("Diktieren konnte nicht gestartet werden. Klicke ins Textfeld und drücke Win + H."));
        }
      },
      I18n.translate("Windows-Spracheingabe starten"),
    );
  }

  function readableText(root) {
    const body = root.querySelector(".mailbody")?.contentDocument?.body ||
      root.querySelector(".mailtext");
    if (!body || !body.getClientRects().length) return "";
    const selection = body.ownerDocument.getSelection();
    if (selection && !selection.isCollapsed && body.contains(selection.anchorNode) &&
        body.contains(selection.focusNode)) return selection.toString().trim();
    return body.innerText.trim();
  }

  // Read to the end of long messages without blocking the desktop thread.
  // Prefer complete sentences and never split UTF-16 surrogate pairs.
  function* passages(text) {
    let pos = 0;
    while (pos < text.length) {
      let end = Math.min(pos + 2048, text.length);
      if (end < text.length) {
        const part = text.slice(pos, end);
        const sentence = Math.max(part.lastIndexOf(". "), part.lastIndexOf("! "),
          part.lastIndexOf("? "), part.lastIndexOf("\n"));
        const boundary = sentence >= 1024 ? sentence : part.lastIndexOf(" ");
        if (boundary >= 0) end = pos + boundary + 1;
        else if (/[\uD800-\uDBFF]/.test(part.at(-1))) end--;
      }
      const passage = text.slice(pos, end);
      if (passage.trim()) yield passage;
      pos = end;
    }
  }

  function stop() {
    if (!active) return;
    const run = active;
    active = null;
    clearTimeout(run.timer);
    run.paint(false);
    // The native lock handler purges the queue even when JS is suspended.
    if (!AppLock.locked) call("speechStop").catch(() => {});
  }

  function reader(root, valid) {
    const play = I18n.translate("Vorlesen");
    const halt = I18n.translate("Vorlesen beenden");
    const button = ib(play, "readAloud", toggle);
    button.onmousedown = e => e.preventDefault();
    button.setAttribute("aria-pressed", "false");

    function paint(on) {
      button.title = on ? halt : play;
      button.setAttribute("aria-label", button.title);
      button.setAttribute("aria-pressed", String(on));
      button.querySelector(".txt").textContent = button.title;
      button.querySelector(".ico").outerHTML = icon(on ? "readStop" : "readAloud");
    }

    function toggle() {
      if (active?.paint === paint) return stop();
      stop();
      if (AppLock.locked || !valid()) return;
      const text = readableText(root);
      if (!text) return notify(I18n.translate("Kein Text zum Vorlesen verfügbar."));
      const queue = passages(text);
      const run = active = {paint};
      paint(true);

      function current() {
        if (active !== run) return false;
        if (!AppLock.locked && valid() && root.isConnected) return true;
        stop();
        return false;
      }
      async function tick(first) {
        if (!current()) return;
        try {
          const busy = !first && await call("speechPlaying");
          if (!current()) return;
          if (!busy) {
            const next = queue.next();
            if (next.done) return stop();
            await call("speechRead", {text: next.value});
          }
          if (current()) run.timer = setTimeout(tick, 250);
        } catch {
          if (!current()) return;
          stop();
          notify(I18n.translate("Vorlesen fehlgeschlagen. Prüfe die installierten Windows-Stimmen und die Audioausgabe."));
        }
      }
      tick(true);
    }
    return button;
  }
  // The lock dialog takes focus even when background timers are throttled.
  document.addEventListener("focusin", () => { if (active && AppLock.locked) stop(); });
  window.addEventListener("pagehide", stop);
  return {reader, stop, dictate};
})();
