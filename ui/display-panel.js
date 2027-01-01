"use strict";

// La page « Affichage » : à droite des sons, pour voir chaque changement tout
// de suite. Elle ne fait que lire et changer Display (display.js). Chargée
// avant app.js : ce qui vient de lui ($, call, toast…) n'est utilisé qu'une
// fois la page ouverte.

const displayPanel = document.getElementById("display-panel");
const dp = { tab: null, ask: "", info: "", scroll: 0 };
const DP_COLORS = [["", "Celle du thème"], ["#4dabf7", "Bleu"], ["#4fd6c4", "Turquoise"], ["#8ce05f", "Vert"], ["#ff8f5c", "Orange"], ["#f783ac", "Rose"], ["#b197fc", "Violet"], ["#e9e9e6", "Blanc"]];
const DP_EMOJIS = ["🤣", "🎮", "💬", "🎬", "🎵", "👥", "🔥", "💀", "🎉", "📢", "🐐"];
const DP_SHAPES = { large: "Large", carree: "Carrée", etroite: "Étroite" };
const DP_MOTION = { full: "Complètes", reduced: "Réduites", off: "Coupées" };

{
  const ico = (name) => `<svg class="ico" aria-hidden="true"><use href="#i-${name}"/></svg>`;
  const seg = (k, label, options) =>
    `<div class="dp-seg" role="radiogroup" aria-label="${label}">${Object.entries(options).map(([v, n]) => `<label><input type="radio" name="dp-${k}" data-k="${k}" value="${v}"><span>${n}</span></label>`).join("")}</div>`;
  const range = (k, label, unit = "", step = 1) =>
    `<label class="dp-rng"><span>${label}</span><output data-out="${k}" data-unit="${unit}"></output><input type="range" data-k="${k}" min="${Display.RULES[k][0]}" max="${Display.RULES[k][1]}" step="${step}"></label>`;
  const check = (k, label, small = "") =>
    `<label class="dp-row"><span>${label}${small ? `<small>${small}</small>` : ""}</span><input type="checkbox" class="switch" data-k="${k}"></label>`;
  const fold = (title, sum, body) => `<details name="dp-more"><summary><span>${title}<small data-sum="${sum}"></small></span></summary><div class="dp-in">${body}</div></details>`;
  const sq = (act, icon, title) => `<button type="button" class="dp-sq" data-act="${act}" title="${title}" aria-label="${title}">${ico(icon)}</button>`;

  displayPanel.innerHTML = `
  <header class="dp-head"><div><button type="button" class="dp-back" data-act="settings">← Réglages</button><h2>Affichage</h2></div>
    ${sq("undo", "undo", "Annuler (Ctrl+Z)")}${sq("redo", "redo", "Rétablir (Ctrl+Y)")}${sq("close", "x", "Fermer")}</header>
  <div class="dp-body">
    <h3>Mes affichages</h3><div class="dp-views"></div>
    <div class="dp-acts"><button type="button" data-act="rename">Renommer</button><button type="button" data-act="export">Exporter</button><button type="button" data-act="import">Importer</button><button type="button" data-act="remove">Supprimer</button></div>
    <form class="dp-ask" hidden><label><span></span><input type="text" maxlength="24" autocomplete="off" placeholder="Par exemple : Soirée"></label><div class="dp-acts"><button class="primary">Enregistrer</button><button type="button" data-act="noask">Annuler</button></div></form>
    <p>Chaque changement est gardé dans l'affichage choisi.</p>

    <h3>Thème</h3>
    <div class="dp-themes">${Object.entries(Display.THEMES).map(([id, name]) => `<button type="button" class="dp-theme" data-theme-is="${id}"><span class="look" data-look="${id}"><i></i><i></i><i></i></span><span>${name}</span></button>`).join("")}</div>
    <div data-clair>${seg("clair", "Fond du contraste fort", { false: "Fond noir", true: "Fond blanc" })}</div>
    ${check("follow", "Comme Windows", "Passe au thème Jour quand Windows est en mode clair.")}

    <h3>Couleur principale</h3><div class="dp-cols" data-colors></div><div class="dp-note" data-note></div>

    <h3>Fond</h3>${seg("back", "Fond", { uni: "Uni", degrade: "Dégradé", image: "Image" })}
    <div data-image><div class="dp-acts"><span class="dp-file"><input type="file" accept="image/*" aria-label="Choisir une image de fond">Choisir une image…</span></div><p data-info></p>${range("blur", "Flou")}${range("dim", "Assombrissement", " %")}</div>

    <h3>Taille du texte</h3>${seg("text", "Taille du texte", { 0.9: "Petite", 1: "Normale", 1.15: "Grande", 1.3: "Très grande" })}
    <h3>Espacement</h3>${seg("dens", "Espacement", { compact: "Compact", normal: "Normal", aere: "Aéré" })}
    <h3>Cartes des sons</h3>${seg("fill", "Couleur des cartes", { neutre: "Neutres", teinte: "Teintées", plein: "Colorées" })}${range("size", "Taille des cartes", " px", 10)}
    <h3>Place des onglets</h3>${seg("pos", "Place des onglets", { haut: "En haut", gauche: "À gauche" })}

    <div class="dp-more"><button type="button" data-act="more" aria-expanded="false"><span>Réglages avancés</span><small>Afficher</small></button><div data-more hidden>
      ${fold("Forme et infos des cartes", "cards", `<h4>Forme</h4>${seg("shape", "Forme des cartes", DP_SHAPES)}${range("rad", "Arrondi", " px")}<h4>Visuel du son</h4>${seg("pic", "Visuel du son", { image: "Image", emoji: "Emoji", rien: "Aucun" })}<h4>Infos visibles</h4>${check("dur", "Durée", "Le temps restant s'affiche toujours pendant qu'un son joue.")}${check("key", "Raccourci")}${check("tab", "Onglet", "Sous le nom de chaque son.")}`)}
      ${fold("Disposition", "layout", `<h4>Vue</h4>${seg("view", "Vue", { grid: "Grille", list: "Liste" })}<div data-side>${range("side", "Largeur de la barre de gauche", " px", 10)}</div><h4>Boutons du haut</h4><div class="dp-two">${check("b_ajouter", "Ajouter")}${check("b_envoyer", "Envoyer")}${check("b_ligne", "En ligne")}${check("b_hasard", "Au hasard")}${check("b_vues", "Affichages")}</div><p>Un bouton caché reste trouvable : tape son nom dans la barre de recherche.</p><h4>Onglets tout prêts</h4><div class="dp-two">${check("t_fav", "Favoris")}${check("t_rec", "Récents")}${check("t_top", "Plus joués")}${check("t_key", "Raccourcis")}</div><h4>Autres éléments</h4><div class="dp-two">${check("count", "Nombre de sons")}${check("salon", "Salon")}${check("vol", "Volume Discord")}</div><div class="dp-note">${ico("check")}<span>Toujours visibles : Tout arrêter, Micro et Réglages.</span></div>`)}
      ${fold("Mes onglets, un par un", "tabs", `<p>L'ordre, la couleur, l'icône, la vue et le tri d'un onglet sont les mêmes dans tous tes affichages.</p><div class="dp-tabs"></div><div data-one></div>`)}
      ${fold("Animations et zoom", "motion", `<h4>Animations</h4>${seg("motion", "Animations", DP_MOTION)}<h4>Zoom de toute la fenêtre</h4>${seg("zoom", "Zoom de toute la fenêtre", Object.fromEntries(Display.RULES.zoom.map((z) => [" " + z, Math.round(z * 100) + " %"])))}<p>Aussi avec Ctrl + et Ctrl −.</p>`)}
    </div></div>
  </div>
  <footer class="dp-foot"><button type="button" data-act="reset">Revenir à l'affichage d'origine</button></footer>`;
}

const dpAll = (q) => [...displayPanel.querySelectorAll(q)];
const dpOne = (q) => displayPanel.querySelector(q);
const dpOpen = () => !displayPanel.hidden;

/** Ouvre la page ; `key` : le réglage à montrer (« pos », « zoom »…). */
function openDisplay(key) {
  if (sendOpen) {
    closeSendView();
    renderTabs();
    renderGrid();
  }
  const fresh = !dpOpen();
  displayPanel.hidden = false;
  document.documentElement.classList.add("panel-open");
  syncDisplayPanel();
  if (fresh) dpOne(".dp-body").scrollTop = dp.scroll;
  const control = key && dpOne(`[data-k="${key}"]`);
  if (!control) return dpOne('[data-act="close"]').focus({ preventScroll: true });
  const more = control.closest("[data-more]");
  if (more) {
    showMore(true);
    control.closest("details").open = true;
  }
  const box = control.closest(".dp-seg, .dp-row, .dp-rng");
  box.scrollIntoView({ block: "center" });
  box.classList.add("found");
  setTimeout(() => box.classList.remove("found"), 2000);
  (box.querySelector(":checked") ?? control).focus({ preventScroll: true });
}
function closeDisplay() {
  if (!dpOpen()) return;
  dp.scroll = dpOne(".dp-body").scrollTop;
  dp.ask = "";
  displayPanel.hidden = true;
  document.documentElement.classList.remove("panel-open");
  $("#btn-settings").focus({ preventScroll: true });
}

function showMore(open) {
  const b = dpOne('[data-act="more"]');
  b.setAttribute("aria-expanded", open);
  b.lastElementChild.textContent = open ? "Masquer" : "Afficher";
  dpOne("[data-more]").hidden = !open;
}

/** Remet la page d'accord avec l'affichage en cours. */
function syncDisplayPanel() {
  if (!dpOpen()) return;
  const d = Display.d;
  for (const i of dpAll("[data-k]")) {
    const v = d[i.dataset.k];
    if (i.type === "radio") i.checked = String(v) === i.value.trim();
    else if (i.type === "checkbox") i.checked = v;
    else i.value = v;
  }
  for (const o of dpAll("[data-out]")) o.textContent = d[o.dataset.out] + o.dataset.unit;
  dpOne('[data-act="undo"]').disabled = !Display.canUndo;
  dpOne('[data-act="redo"]').disabled = !Display.canRedo;
  dpOne('[data-act="remove"]').disabled = Display.views.length < 2;

  // Mes affichages
  const views = Display.views.map((v, i) => {
    const b = el("button", { type: "button", className: i === Display.cur ? "on" : "" }, v.n);
    b.dataset.go = i;
    b.setAttribute("aria-pressed", i === Display.cur);
    return b;
  });
  const add = el("button", { type: "button", title: "Garde l'affichage actuel sous un nouveau nom" }, "+ Nouveau");
  add.dataset.act = "new";
  dpOne(".dp-views").replaceChildren(...views, add);
  const form = dpOne(".dp-ask");
  form.hidden = !dp.ask;

  // Thème et couleur
  for (const b of dpAll(".dp-theme")) {
    const on = b.dataset.themeIs === d.theme;
    b.classList.toggle("on", on);
    b.setAttribute("aria-pressed", on);
    if (b.dataset.themeIs === "contraste") b.firstElementChild.dataset.look = d.clair ? "contraste-clair" : "contraste";
  }
  dpOne("[data-clair]").hidden = d.theme !== "contraste" || d.follow;
  dpOne('[data-k="follow"]').closest("label").hidden = d.theme === "jour";
  syncAccent();

  dpOne("[data-image]").hidden = d.back !== "image";
  dpOne("[data-info]").textContent = dp.info || (d.img ? "Ton image est gardée avec cet affichage." : "Choisis une image de ton PC. Une grande image est réduite toute seule.");
  dpOne("[data-side]").hidden = d.pos !== "gauche";

  const infos = [["dur", "durée"], ["key", "raccourci"], ["tab", "onglet"]].filter(([k]) => d[k]).map(([, n]) => n);
  dpOne('[data-sum="cards"]').textContent = `${DP_SHAPES[d.shape]}, ${infos.join(" + ") || "nom seul"}`;
  dpOne('[data-sum="layout"]').textContent = "Vue, boutons du haut, onglets tout prêts, barre du bas";
  dpOne('[data-sum="tabs"]').textContent = "Ordre, couleur, icône, vue et tri";
  dpOne('[data-sum="motion"]').textContent = `${DP_MOTION[d.motion]}, ${Math.round(d.zoom * 100)} %`;
  syncDisplayTabs();
}

function syncAccent() {
  const d = Display.d;
  const c = Display.accentColors();
  const box = dpOne("[data-colors]");
  const own = d.accent && !DP_COLORS.some(([v]) => v === d.accent);
  if (!box.children.length) {
    for (const [v, name] of DP_COLORS) {
      const b = el("button", { type: "button", className: "dp-color", title: name });
      b.dataset.accent = v;
      b.setAttribute("aria-label", name);
      box.append(b);
    }
    const input = el("input", { type: "color", title: "Choisir une autre couleur" });
    input.dataset.own = "";
    box.append(el("label", { className: "dp-own" }, el("i"), "Autre…", input));
  }
  for (const b of box.querySelectorAll("[data-accent]")) {
    const v = b.dataset.accent;
    // « Celle du thème » : la couleur d'origine du thème affiché.
    b.style.setProperty("--x", v || Display.themeAccent());
    b.classList.toggle("on", v === d.accent);
    b.setAttribute("aria-pressed", v === d.accent);
  }
  box.querySelector("i").hidden = !own;
  box.querySelector("i").style.setProperty("--x", d.accent);
  box.querySelector("[data-own]").value = c.fill;

  const note = dpOne("[data-note]");
  const chip = (style) => Object.assign(el("i", {}, "Aa"), { style });
  const n = parseInt(c.fill.slice(1), 16);
  const red = n >> 16 > 170 && ((n >> 8) & 255) < 110 && (n & 255) < 110;
  note.replaceChildren(
    chip(`background:${c.fill};color:${c.on}`),
    chip(`color:${c.ink};box-shadow:inset 0 0 0 2px ${c.ink}`),
    el("span", {}, `${red ? "Attention : ce rouge ressemble au bouton Tout arrêter. " : ""}${c.fixed ? `Corrigée : ta couleur reste sur les boutons, et elle est ${c.dark ? "éclaircie" : "assombrie"} pour les textes et les contours.` : "Lisible partout, rien à corriger."}`),
  );
}

// ---------- Mes onglets, un par un ----------

/** Un changement qui vit dans la soundboard (ordre, couleur, icône), avec de
 *  quoi l'annuler comme le reste. */
async function changeTabs(cmd, args, before) {
  if (!(await call(cmd, args))) return;
  const keep = (a) => {
    const cats = categories();
    if (cmd === "set_tab_style") return cats.includes(a.name) && call(cmd, a);
    // Un onglet créé ou supprimé depuis : on garde ceux qui existent.
    call(cmd, { names: [...a.names.filter((n) => cats.includes(n)), ...cats.filter((n) => !a.names.includes(n))] });
  };
  Display.change(() => {}, { back: () => keep(before), again: () => keep(args) });
}
const styleOf = (name) => ({ name, emoji: tabStyle(name).emoji ?? null, color: tabStyle(name).color ?? null });

/** Appelée aussi par l'appli quand un onglet est créé, renommé ou déplacé. */
function syncDisplayTabs() {
  if (!dpOpen() || !state) return;
  const names = categories();
  const list = dpOne(".dp-tabs");
  const one = dpOne("[data-one]");
  // Garder le bouton utilisé sous le clavier.
  const focus = list.contains(document.activeElement) ? [document.activeElement.dataset.tabAct, document.activeElement.dataset.name] : null;
  if (!names.length) {
    list.replaceChildren(el("p", {}, "Tu n'as pas encore d'onglet : « + Onglet » en crée un."));
    return one.replaceChildren();
  }
  if (!names.includes(dp.tab)) dp.tab = names.includes(currentTab) ? currentTab : names[0];
  const button = (act, name, props, ...kids) => {
    const b = el("button", { type: "button", ...props }, ...kids);
    b.dataset.tabAct = act;
    b.dataset.name = name;
    return b;
  };
  const badge = (name) => {
    const b = tabBadge(name);
    if (b) return b;
    const dot = el("span", { className: "tab-badge dot auto" });
    dot.style.setProperty("--tab-color", tabAutoColor(name));
    return dot;
  };
  list.replaceChildren(
    ...names.map((name, i) => {
      const pick = button("pick", name, { className: "dp-pick" }, badge(name), el("span", {}, name));
      pick.setAttribute("aria-pressed", name === dp.tab);
      return el("div", { className: name === dp.tab ? "on" : "" }, pick,
        button("up", name, { className: "dp-sq", disabled: !i, title: `Monter « ${name} »`, ariaLabel: `Monter ${name}` }, "↑"),
        button("down", name, { className: "dp-sq", disabled: i === names.length - 1, title: `Descendre « ${name} »`, ariaLabel: `Descendre ${name}` }, "↓"));
    }),
  );
  if (focus) [...list.querySelectorAll(`[data-tab-act="${focus[0]}"]`)].find((b) => b.dataset.name === focus[1] && !b.disabled)?.focus();

  const style = styleOf(dp.tab);
  const colors = [["", "Automatique"], ...SWATCHES].map(([c, name]) => {
    const b = button("color", c, { className: "dp-color" + ((style.color ?? "") === c ? " on" : ""), title: name, ariaLabel: name });
    b.style.setProperty("--x", c || "conic-gradient(#ff6b6b, #ffd43b, #69db7c, #4dabf7, #da77f2, #ff6b6b)");
    return b;
  });
  const emojis = ["", ...new Set([...(style.emoji ? [style.emoji] : []), ...DP_EMOJIS])].map((e) =>
    button("emoji", e, { className: (style.emoji ?? "") === e ? "on" : "", title: e || "Aucune icône", ariaLabel: e || "Aucune icône" }, e || "●"));
  const choice = (key, label, options) => {
    const s = el("select", {}, new Option(`Comme partout (${options.find(([v]) => v === Display.d[key])[1]})`, ""), ...options.map(([v, n]) => new Option(n, v)));
    s.dataset.own = key;
    s.value = Display.tabOwn(dp.tab, key);
    return el("label", { className: "dp-row" }, el("span", {}, label), s);
  };
  one.replaceChildren(
    el("h4", {}, `Couleur de « ${dp.tab} »`), el("div", { className: "dp-cols" }, ...colors),
    el("h4", {}, "Icône"), el("div", { className: "dp-emo" }, ...emojis),
    choice("view", "Vue", [["grid", "Grille"], ["list", "Liste"]]),
    choice("sort", "Tri", [...$("#sort").options].map((o) => [o.value, o.textContent])),
  );
}

// ---------- Changer d'affichage en un clic, en haut de la fenêtre ----------

function renderViewSwitch() {
  const views = Display.views;
  const show = Display.d.b_vues && views.length > 1;
  const box = document.getElementById("views-switch");
  const select = document.getElementById("views-select");
  box.hidden = !show || views.length > 3;
  select.hidden = !show;
  select.classList.toggle("few", views.length <= 3);
  box.replaceChildren(
    ...views.map((v, i) => {
      const b = Object.assign(document.createElement("button"), { type: "button", className: i === Display.cur ? "on" : "", textContent: v.n, title: `Passer à l'affichage « ${v.n} »` });
      b.setAttribute("aria-pressed", i === Display.cur);
      b.addEventListener("click", () => Display.go(i));
      return b;
    }),
  );
  select.replaceChildren(...views.map((v, i) => new Option(v.n, i)));
  select.value = Display.cur;
}
document.getElementById("views-select").addEventListener("change", (e) => {
  Display.go(Number(e.target.value));
  e.target.blur();
});
renderViewSwitch();
Display.onChange((changed) => {
  if (changed.has("views") || changed.has("b_vues")) renderViewSwitch();
  if (changed.has("img") || changed.has("views")) dp.info = "";
  syncDisplayPanel();
});

// ---------- Gestes ----------

const DP_ACTIONS = {
  settings: () => openSettings(),
  close: closeDisplay,
  undo: () => Display.step(true),
  redo: () => Display.step(false),
  more: () => showMore(dpOne("[data-more]").hidden),
  new: () => askViewName("new"),
  rename: () => askViewName("rename"),
  noask: () => askViewName(""),
  remove() {
    const { n } = Display.views[Display.cur];
    Display.remove();
    toast(`Affichage « ${n} » supprimé`, false, { label: "Annuler", run: () => Display.step(true) });
  },
  reset() {
    Display.reset();
    toast(`« ${Display.views[Display.cur].n} » est revenu à l'affichage d'origine`, false, { label: "Annuler", run: () => Display.step(true) });
  },
  async export() {
    const { n } = Display.views[Display.cur];
    if ((await invoke("export_display", { name: n, text: await Display.exportText() })) === true) toast(`Affichage « ${n} » exporté`);
  },
  async import() {
    const text = await invoke("import_display");
    if (typeof text === "string") toast(`Affichage « ${await Display.importText(text)} » ajouté`);
  },
};
function askViewName(kind) {
  dp.ask = kind;
  syncDisplayPanel();
  if (!kind) return;
  const form = dpOne(".dp-ask");
  form.querySelector("span").textContent = kind === "new" ? "Nom du nouvel affichage (il part de l'affichage actuel)" : "Nouveau nom";
  const input = form.querySelector("input");
  input.value = kind === "new" ? "" : Display.views[Display.cur].n;
  input.focus();
  input.select();
}
const dpTry = (run) => Promise.resolve().then(run).catch((e) => toast(String(e), true));

displayPanel.addEventListener("submit", (e) => {
  e.preventDefault();
  const name = e.target.querySelector("input").value.trim();
  if (!name) return e.target.querySelector("input").focus();
  const kind = dp.ask;
  dp.ask = "";
  dpTry(() => {
    if (kind === "new") Display.add(name);
    else Display.rename(name);
    syncDisplayPanel();
  });
});
displayPanel.addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b) return;
  const { act, go, themeIs, accent, tabAct, name } = b.dataset;
  if (act) return dpTry(DP_ACTIONS[act]);
  if (go != null) return Display.go(Number(go));
  if (themeIs) return Display.set("theme", themeIs);
  if (accent != null) return Display.set("accent", accent);
  if (tabAct === "pick") {
    dp.tab = name;
    syncDisplayTabs();
    return openTab(name);
  }
  if (tabAct === "up" || tabAct === "down") {
    const names = categories();
    const before = { names: [...names] };
    const i = names.indexOf(name);
    const j = i + (tabAct === "up" ? -1 : 1);
    [names[i], names[j]] = [names[j], names[i]];
    return changeTabs("set_tabs", { names }, before);
  }
  if (tabAct) {
    const before = styleOf(dp.tab);
    return changeTabs("set_tab_style", { ...before, [tabAct]: name || null }, before);
  }
});
displayPanel.addEventListener("input", (e) => {
  const { k, own } = e.target.dataset;
  if (e.target.type === "range") {
    Display.live(k, Number(e.target.value));
    dpOne(`[data-out="${k}"]`).textContent = e.target.value + dpOne(`[data-out="${k}"]`).dataset.unit;
  } else if (own === "") {
    Display.live("accent", e.target.value);
    syncAccent();
  }
});
displayPanel.addEventListener("change", (e) => {
  const t = e.target;
  const { k, own } = t.dataset;
  if (t.type === "range" || t.type === "color") Display.settle();
  else if (t.type === "file") {
    const file = t.files[0];
    t.value = "";
    if (file) dpTry(async () => {
      const r = await Display.addImage(file);
      const mo = (n) => (n / 1048576 >= 0.1 ? `${(n / 1048576).toFixed(1).replace(".", ",")} Mo` : `${Math.ceil(n / 1024)} Ko`);
      Display.change(() => Object.assign(Display.d, { back: "image", img: r.id }));
      dp.info = r.from[0] > r.to[0] ? `Image réduite toute seule : ${r.from[0]} × ${r.from[1]} (${mo(r.from[2])}) devient ${r.to[0]} × ${r.to[1]} (${mo(r.to[2])}).` : `Image prête : ${r.to[0]} × ${r.to[1]} (${mo(r.to[2])}).`;
      syncDisplayPanel();
    });
  } else if (t.type === "checkbox") Display.set(k, t.checked);
  else if (t.type === "radio") Display.set(k, k === "clair" ? t.value === "true" : t.value.trim());
  else if (own) Display.setTab(dp.tab, own, t.value);
});
// Dans la page : Échap arrête d'abord les sons, puis ferme. Ailleurs dans la
// fenêtre, Échap garde son rôle.
displayPanel.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  e.preventDefault();
  e.stopPropagation();
  if (dp.ask) askViewName("");
  else if (playing.length) call("stop_all");
  else closeDisplay();
});
document.addEventListener("keydown", (e) => {
  if (!dpOpen() || !e.ctrlKey || e.altKey || document.querySelector("dialog[open]")) return;
  const key = e.key.toLowerCase();
  const back = key === "z" && !e.shiftKey;
  if (!back && key !== "y" && !(key === "z" && e.shiftKey)) return;
  // Dans un champ de texte, Ctrl+Z annule ce qu'on tape.
  if (e.target.closest?.("input[type=text], input[type=search], textarea")) return;
  e.preventDefault();
  Display.step(back);
});

// ---------- Retrouver un réglage d'affichage ----------

/** Pour « Chercher un réglage » : ce que contient la page, avec ses mots. */
const displayEntries = () =>
  [
    ["theme", "Thème", "nuit jour sombre clair noir abysse moka contraste lisible couleur apparence", "follow"],
    ["follow", "Comme Windows", "thème automatique jour nuit"],
    ["accent", "Couleur principale", "couleur accent jaune", "back"],
    ["back", "Fond", "image personnelle dégradé fond d'écran flou assombrir"],
    ["text", "Taille du texte", "agrandir gros lettres police"],
    ["dens", "Espacement", "compact aéré densité serré"],
    ["fill", "Couleur des cartes", "tuiles teintées colorées"],
    ["size", "Taille des cartes", "tuiles pads grand petit"],
    ["pos", "Place des onglets", "barre à gauche colonne haut"],
    ["shape", "Forme des cartes", "carrée étroite large tuiles arrondi"],
    ["pic", "Visuel du son", "image emoji icône"],
    ["dur", "Infos visibles sur les cartes", "durée raccourci onglet"],
    ["b_ajouter", "Boutons du haut", "cacher masquer ajouter envoyer en ligne hasard"],
    ["t_fav", "Onglets tout prêts", "favoris récents plus joués cacher masquer"],
    ["count", "Éléments à afficher ou cacher", "nombre salon volume barre du bas masquer"],
    ["motion", "Animations", "réduire couper gif clignotement"],
    ["zoom", "Zoom de toute la fenêtre", "taille interface agrandir ctrl"],
  ].map(([key, label, words, at]) => ({ label, where: "Affichage", name: fold(label), text: fold(`${label} ${words} affichage`), run: leaveSettings(() => openDisplay(at ?? key)) }));
