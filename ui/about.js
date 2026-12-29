"use strict";

function showAbout() {
  const panel = document.createElement("section");
  panel.className = "about-panel";
  panel.innerHTML = I18n.html(`
    <div class="about-identity">
      <img src="logo.png" alt="" width="72" height="72">
      <div>
        <h3>Sioni Mail Studio</h3>
        <p>E-Mail, Kalender und Kontakte</p>
        <span class="about-version"></span>
      </div>
    </div>
    <dl class="about-facts">
      <div><dt>Lizenzmodell</dt><dd>MIT · kostenlos</dd></div>
      <div><dt>Plattform</dt><dd>Windows x64</dd></div>
      <div><dt>Programmkern</dt><dd>Rust</dd></div>
      <div><dt>Oberfläche</dt><dd>Microsoft Edge WebView2</dd></div>
    </dl>
    <p class="about-usage">Privates Projekt ohne zusätzliche Garantie. Zwingende gesetzliche Rechte bleiben unberührt. Für Drittkomponenten gelten eigene Lizenzen.</p>
    <div class="about-licenses"></div>`);
  panel.querySelector(".about-version").textContent = I18n.translate("Version ") + state.version;
  const licenses = panel.querySelector(".about-licenses");
  for (const [key, title] of [["freeware", I18n.translate("MIT-Lizenz")], ["third-party", I18n.translate("Hinweise zu Drittkomponenten")]]) {
    const details = document.createElement("details");
    details.name = "about-license";
    const summary = document.createElement("summary");
    summary.textContent = title;
    summary.insertAdjacentHTML("beforeend", icon("chevron_right"));
    const content = document.createElement("div");
    content.className = "about-license-text";
    details.append(summary, content);
    licenses.append(details);
    let loading = false;
    let loaded = false;
    details.addEventListener("toggle", async () => {
      if (!details.open || loaded || loading) return;
      loading = true;
      content.setAttribute("aria-busy", "true");
      content.textContent = I18n.translate("Lizenztext wird geladen …");
      try {
        const text = await call("licenseText", {section: key});
        const fragment = document.createDocumentFragment();
        for (const [index, part] of text.trim().split(/\r?\n\s*\r?\n/).entries()) {
          const block = document.createElement(part.startsWith("#") ? "h4" : "p");
          const plain = part.replace(/^#+\s+/, "").replaceAll("`", "");
          // The third-party attributions follow the app's heading and introduction.
          block.textContent = key === "freeware" || index < 2 ? I18n.translate(plain) : plain;
          fragment.append(block);
        }
        content.replaceChildren(fragment);
        loaded = true;
      } catch (error) {
        content.textContent = error.message || I18n.translate("Der Lizenztext konnte nicht geladen werden.");
      } finally {
        loading = false;
        content.removeAttribute("aria-busy");
      }
    });
  }
  modal(I18n.translate("Über die App"), panel);
}
