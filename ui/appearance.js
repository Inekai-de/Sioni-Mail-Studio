"use strict";

const Appearance = (() => {
  const palettes = I18n.table(() => new Map([
    ["dark", I18n.translate("Dunkel")],
    ["silver", I18n.translate("Silbergrau")],
    ["stone", I18n.translate("Steingrau")],
    ["graphite", I18n.translate("Graphit & Perlgrau")],
    ["midnight", I18n.translate("Mitternachtsblau & Eisblau")],
    ["sage", I18n.translate("Schiefer & Salbei")],
    ["ultrablack", I18n.translate("Ultraschwarz")],
    ["amber", I18n.translate("Anthrazit & Bernstein")],
    ["emerald", "Emerald Business"],
    ["copper", "Graphite Copper"],
    ["ocean", "Midnight Blue"],
    ["arctic", "Arctic White"],
    ["porcelain", "Weißgrau"],
  ]));
  const root = document.documentElement;

  function documentTone() {
    if(["amber","copper"].includes(root.dataset.theme)) return "amber";
    return ["ultrablack","ocean"].includes(root.dataset.theme) ? "1" : "0";
  }
  function syncDocument(frame) {
    const page = frame.contentDocument?.documentElement;
    if (page) page.dataset.sioniDark = documentTone();
  }

  function apply(value) {
    root.dataset.theme = palettes.has(value) ? value : "graphite";
    root.querySelectorAll("iframe.mailbody, iframe.feed-frame").forEach(syncDocument);
    SettingsChoice.refresh("ui-theme");
  }

  function choices(parent, save) {
    SettingsChoice.create(parent, {
      id: "ui-theme",
      label: I18n.translate("Farbschema"),
      hint: I18n.translate("Das Farbschema gilt sofort für alle geöffneten Fenster."),
      items: [...palettes].map(([value, name]) => ({value, name})),
      current: () => root.dataset.theme,
      save: async value => { await save(value); apply(value); },
      preview: item => {
        const sample = document.createElement("span");
        sample.className = "theme-sample";
        sample.dataset.preview = item.value;
        return sample;
      },
    });
  }

  return {apply, choices, syncDocument, documentTone};
})();
window.sioniTheme = Appearance.apply;
Appearance.apply(window.SIONI?.theme);
