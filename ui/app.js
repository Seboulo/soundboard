"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

let state = null; // { config, devices, warnings, vb_cable_url }
let sendOpen = false; // onglet « Envoyer » affiché à la place des sons

// Les erreurs de l'interface vont dans le journal (« Copier le rapport »).
const logUi = (msg) => invoke("log_ui", { message: String(msg) }).catch(() => {});
window.addEventListener("error", (e) => logUi(`${e.message} (${e.filename?.split("/").pop()}:${e.lineno})`));
window.addEventListener("unhandledrejection", (e) => logUi(e.reason?.stack || e.reason));

// ---------- Utilitaires ----------

const plural = (n, word) => `${n} ${word}${n > 1 ? "s" : ""}`;

/** Message en bas de l'écran, avec un bouton facultatif ({ label, run }). */
function toast(message, isError = false, action = null) {
  const el = $("#toast");
  el.textContent = message;
  if (action) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.textContent = action.label;
    btn.addEventListener("click", () => {
      el.hidden = true;
      action.run();
    });
    el.append(btn);
  }
  el.classList.toggle("error", isError);
  el.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => (el.hidden = true), action ? (action.timeout ?? 8000) : isError ? 6000 : 2500);
}

// Erreur renvoyée par l'appli quand l'ajout a été annulé (youtube::CANCELLED).
const IMPORT_CANCELLED = "Import annulé";

// Un son ajouté pendant qu'un onglet est ouvert y est rangé directement.
const ADD_CMDS = new Set(["pick_sounds", "add_sounds", "add_online", "add_from_url", "add_from_youtube", "accept_gift", "add_played"]);

/** Lance une commande de l'appli et affiche l'état qu'elle renvoie.
 *  Pour un ajout : `opts.tab`, l'onglet où ranger (par défaut celui qui est
 *  ouvert) ; `opts.added` reçoit les sons arrivés ; `opts.onError` prend
 *  l'erreur au lieu de l'afficher. */
async function call(cmd, args, opts = {}) {
  const adds = ADD_CMDS.has(cmd);
  const tab = adds ? (opts.tab !== undefined ? opts.tab : tabCategory()) : null;
  const before = adds && new Set(state.config.sounds.map((s) => s.id));
  // Range les nouveaux sons de cette photo ; renvoie la photo à jour.
  const place = async (snap) => {
    const fresh = (snap?.config?.sounds ?? []).filter((s) => !before.has(s.id));
    opts.added = fresh.map((s) => s.id);
    const ids = fresh.filter((s) => !s.category).map((s) => s.id);
    return tab && ids.length ? invoke("set_category", { ids, category: tab }) : snap;
  };
  try {
    let res = await invoke(cmd, args);
    if (adds && res) {
      if (res.config) res = await place(res);
      else if (res.snapshot) res.snapshot = await place(res.snapshot);
    }
    if (res && res.config) render(res);
    return res;
  } catch (e) {
    // Ajout par lien arrêté avec ✕ : rien à signaler.
    if (String(e) === IMPORT_CANCELLED) return null;
    if (opts.onError) opts.onError(String(e));
    else toast(String(e), true);
    logUi(`${cmd} : ${e}`);
    // L'état a pu changer partiellement (ex. certains fichiers ajoutés).
    if (cmd !== "get_state") {
      const snap = await invoke("get_state");
      render(adds ? await place(snap) : snap);
    }
    return null;
  }
}

const KEY_LABELS = { Control: "Ctrl", Super: "Win" };

/** "Ctrl+Shift+KeyA" → "Ctrl + Shift + A" */
function hotkeyLabel(hotkey) {
  if (!hotkey) return "";
  return hotkey
    .split("+")
    .map((p) =>
      KEY_LABELS[p] ??
      p.replace(/^Key/, "").replace(/^Digit/, "").replace(/^Numpad/, "Num ").replace(/^Arrow/, "")
    )
    .join(" + ");
}

/** Transforme un appui clavier en raccourci compris par le plugin global-shortcut. */
function hotkeyFromEvent(e) {
  if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return undefined;
  const parts = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Super");
  parts.push(e.code);
  return parts.join("+");
}

const TYPING_KEY = /^(Key|Digit)|^(Space|Enter|Backspace|Backquote|Minus|Equal|BracketLeft|BracketRight|Backslash|Semicolon|Quote|Comma|Period|Slash|IntlBackslash)$/;

const TYPING_MSG = "Ajoute Ctrl ou Alt : une touche d'écriture seule serait bloquée dans toutes tes applis (pavé numérique et F1 à F12 OK).";
const SETTING_LABELS = {
  stop_hotkey: "Tout arrêter",
  mute_hotkey: "Couper le micro",
  random_hotkey: "Son au hasard",
  replay_hotkey: "Rejouer 30 s",
  bleep_hotkey: "Bip de censure",
  app_share_hotkey: "Couper le partage d'une appli",
};

function blocksTyping(e, quiet = false) {
  if (e.ctrlKey || e.altKey || e.metaKey || !TYPING_KEY.test(e.code)) return false;
  if (!quiet) toast(TYPING_MSG, true);
  return true;
}

/** Qui utilise déjà ce raccourci (hors `self` : { soundId } ou { setting }) ? */
function hotkeyOwner(hk, self = {}) {
  const sound = state.config.sounds.find((s) => s.hotkey === hk && s.id !== self.soundId);
  if (sound) return `le son « ${sound.name} »`;
  for (const k of Object.keys(SETTING_LABELS)) {
    if (k === self.setting) continue;
    // Dans les réglages ouverts, on compare à ce qui est tapé (pas encore enregistré).
    const field = formSettings?.[k];
    const value = field?.isConnected && dlgSettings.open ? field.dataset.hotkey : state.config.settings[k];
    if (value === hk) return `« ${SETTING_LABELS[k]} »`;
  }
  return null;
}

/** Message affiché juste sous le champ du raccourci (vide = on l'enlève),
 *  avec un bouton facultatif ({ label, run }). */
function hotkeyMessage(input, text, action) {
  const row = input.closest("label") ?? input;
  let msg = row.nextElementSibling?.classList.contains("hotkey-msg") ? row.nextElementSibling : null;
  if (!text) return msg?.remove();
  if (!msg) {
    msg = document.createElement("p");
    msg.className = "hotkey-msg";
    msg.setAttribute("role", "alert");
    row.after(msg);
  }
  msg.textContent = text;
  msg.classList.toggle("ok", !!action?.ok);
  if (!action?.run) return;
  const btn = document.createElement("button");
  btn.type = "button";
  btn.textContent = action.label;
  btn.addEventListener("click", action.run);
  msg.append(" ", btn);
}

/** Raccourci déjà pris : un bouton pour le reprendre. L'ancien ne le perd
 *  qu'en enregistrant (`data-take`). */
function hotkeyConflict(input, hk, owner, self) {
  hotkeyMessage(input, `Déjà utilisé par ${owner}.`, {
    label: self.setting ? "Le prendre quand même" : "Le donner à ce son",
    run: () => {
      input.dataset.take = hk;
      // Dans les réglages, l'autre action est sous les yeux : on la vide tout de suite.
      if (self.setting) {
        for (const k of SETTINGS_HOTKEYS) {
          if (k !== self.setting && formSettings[k].dataset.hotkey === hk) setHotkeyInput(formSettings[k], "");
        }
      }
      hotkeyMessage(input, `C'est noté : ${owner} n'aura plus de raccourci quand tu auras enregistré.`, { ok: true });
      input.focus();
    },
  });
}

function setupHotkeyInput(input, self = () => ({})) {
  input.addEventListener("focus", () => {
    input.classList.add("listening");
    input.placeholder = "Appuie sur une touche…";
  });
  input.addEventListener("blur", () => {
    input.classList.remove("listening");
    input.placeholder = "Clique puis appuie sur une touche";
  });
  input.addEventListener("keydown", (e) => {
    if (e.key === "Tab") return;
    e.preventDefault();
    e.stopPropagation();
    const noMods = !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey;
    if (noMods && (e.key === "Backspace" || e.key === "Delete")) {
      delete input.dataset.take;
      input.dataset.hotkey = "";
      input.value = "";
      hotkeyMessage(input, "");
      return;
    }
    if (noMods && e.key === "Escape") {
      input.blur();
      return;
    }
    const hk = hotkeyFromEvent(e);
    if (!hk) return;
    // Un raccourci global « avale » la touche dans toutes les applis : une
    // lettre seule (ou avec Maj) empêcherait d'écrire dans Discord.
    if (blocksTyping(e, true)) return hotkeyMessage(input, TYPING_MSG);
    delete input.dataset.take;
    input.dataset.hotkey = hk;
    input.value = hotkeyLabel(hk);
    const owner = hotkeyOwner(hk, self());
    if (owner) hotkeyConflict(input, hk, owner, self());
    else hotkeyMessage(input, "");
  });
}

function setHotkeyInput(input, hotkey) {
  delete input.dataset.take;
  input.dataset.hotkey = hotkey ?? "";
  input.value = hotkeyLabel(hotkey);
  hotkeyMessage(input, "");
}

function bindRangeLabels(form) {
  form.querySelectorAll("input[type=range]").forEach((r) => {
    const label = form.querySelector(`.value[data-for="${r.name}"]`);
    // Au-delà du repère 100 % (list="tick-100"), le son est amplifié : on le dit.
    const boost = r.getAttribute("list") === "tick-100";
    const update = () =>
      label && (label.textContent = Math.round(r.value * 100) + " %" + (boost && r.value > 1 ? " · amplifié" : ""));
    r.addEventListener("input", update);
    r.update = update;
  });
}

function fillSelect(select, names, value, emptyLabel) {
  select.replaceChildren();
  if (emptyLabel) select.add(new Option(emptyLabel, ""));
  for (const n of names) select.add(new Option(n, n));
  // Un périphérique débranché reste visible pour ne pas perdre le choix.
  if (value && !names.includes(value)) select.add(new Option(value + " (absent)", value));
  select.value = value ?? "";
}

function enterSaves(dialog) {
  $("form", dialog).addEventListener("keydown", (e) => {
    if (e.key === "Enter" && e.target.tagName === "INPUT" && !e.target.classList.contains("hotkey")) {
      e.preventDefault();
      dialog.close("save");
    }
  });
}

// ---------- Rendu ----------


function render(snapshot) {
  // Une photo plus ancienne que celle affichée (réponses arrivées dans le
  // désordre) ne doit pas faire disparaître un son ajouté entre-temps.
  if (state && snapshot.rev < state.rev) {
    snapshot = { ...snapshot, config: state.config, missing: state.missing, rev: state.rev };
  }
  state = snapshot;
  renderStatus();
  renderDockVolume();
  renderMic();
  renderSurprise();
  renderSchedule();
  renderRoom();
  renderWarnings();
  renderTabs();
  renderGrid();
  if (dlgStats.open) renderStats();
  $("#version").textContent = `Soundboard v${state.version}`;
  fetchMissingImages();
}

function renderMic() {
  const pill = $("#mic-toggle");
  const muted = state.mic_muted;
  pill.hidden = !state.config.settings.mic_enabled;
  // Neutre quand tout va bien, rouge seulement quand le micro est coupé.
  pill.className = "pill" + (muted ? " off" : "");
  setPill(pill, muted ? "mic-off" : "mic", muted ? "Micro coupé" : "Micro");
  const hk = hotkeyLabel(state.config.settings.mute_hotkey);
  pill.title = (muted ? "Rallumer ton micro" : "Couper ton micro (les sons passent toujours)") + (hk ? ` — ${hk}` : "");
}

// ---------- Onglets ----------

const TAB_KEY = "soundboard.tab";
let currentTab = null; // null = « Tous »
try {
  currentTab = localStorage.getItem(TAB_KEY) || null;
} catch {}

/** Onglets dans l'ordre choisi (glisser-déposer), y compris ceux encore vides ;
 *  ceux qui n'ont pas encore de place viennent après, par ordre alphabétique. */
function categories() {
  const mine = (state.config.categories || []).filter(Boolean);
  const used = new Set(state.config.sounds.map((s) => s.category).filter(Boolean));
  const extra = [...used].filter((c) => !mine.includes(c)).sort((a, b) => a.localeCompare(b, "fr"));
  return [...mine, ...extra];
}

// Onglet spécial des derniers sons joués (aucun nom d'onglet ne commence par \u0000).
const RECENT_TAB = "\u0000recent";
// Onglet spécial des sons les plus joués.
const TOP_TAB = "\u0000top";
const TOP_COUNT = 20;
// Onglet spécial des favoris, quel que soit leur onglet.
const FAV_TAB = "\u0000fav";
// Onglet spécial des sons qui ont un raccourci clavier.
const KEY_TAB = "\u0000keys";
const isSpecialTab = (tab) => tab === RECENT_TAB || tab === TOP_TAB || tab === FAV_TAB || tab === KEY_TAB;
const RECENT_KEY = "soundboard.recent";
let recent = [];
try {
  recent = JSON.parse(localStorage.getItem(RECENT_KEY) || "[]");
} catch {}

// Avant la 0.12, les lectures étaient comptées ici : on les confie au
// moteur une seule fois, qui les garde désormais avec les sons.
const PLAYS_KEY = "soundboard.plays";
async function migratePlayCounts() {
  let counts = null;
  try {
    counts = JSON.parse(localStorage.getItem(PLAYS_KEY) || "null");
  } catch {}
  if (!counts || !Object.keys(counts).length) return;
  try {
    render(await invoke("import_play_counts", { counts }));
    localStorage.removeItem(PLAYS_KEY);
  } catch {}
}

function remember(id) {
  recent = [id, ...recent.filter((r) => r !== id)].slice(0, 12);
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(recent));
  } catch {}
  if (currentTab === RECENT_TAB) renderGrid();
}

/** Emoji et couleur choisis pour un onglet ({} s'il n'en a pas). */
const tabStyle = (name) => state.config.tab_styles?.[name] ?? {};
/** Pastille d'un onglet : son emoji sur sa couleur, ou un rond de sa couleur. */
function tabBadge(name) {
  const { emoji, color } = tabStyle(name);
  if (!emoji && !color) return null;
  const el = document.createElement("span");
  el.className = "tab-badge" + (emoji ? "" : " dot");
  if (emoji) el.textContent = emoji;
  if (color) {
    el.classList.add("tinted");
    el.style.setProperty("--tab-color", color);
  }
  el.setAttribute("aria-hidden", "true");
  return el;
}

/** Couleur d'un onglet qui n'en a pas : celle que portent le plus de ses sons. */
function tabAutoColor(name) {
  const seen = new Map();
  let best = "";
  let max = 0;
  for (const s of state.config.sounds) {
    if (s.category !== name || !s.color) continue;
    const n = (seen.get(s.color) || 0) + 1;
    seen.set(s.color, n);
    if (n > max) [best, max] = [s.color, n];
  }
  return best || "var(--muted)";
}

/** Onglet à passer aux commandes (au hasard, export) : « Récents » vaut « Tous ». */
function tabCategory() {
  return isSpecialTab(currentTab) ? null : currentTab;
}

function openTab(value) {
  closeSendView();
  currentTab = value;
  try {
    if (value) localStorage.setItem(TAB_KEY, value);
    else localStorage.removeItem(TAB_KEY);
  } catch {}
  renderTabs();
  renderGrid();
  // La barre des onglets reste visible : on repart du haut du nouvel onglet.
  window.scrollTo({ top: 0 });
}

/** Onglets tout prêts que l'affichage actuel cache. */
const tabHidden = (tab) => !Display.d[{ [FAV_TAB]: "t_fav", [RECENT_TAB]: "t_rec", [TOP_TAB]: "t_top", [KEY_TAB]: "t_key" }[tab]];

function renderTabs() {
  syncDisplayTabs();
  const cats = categories();
  if (isSpecialTab(currentTab) && tabHidden(currentTab)) currentTab = null;
  if (currentTab && !isSpecialTab(currentTab) && !cats.includes(currentTab)) currentTab = null;
  const tab = (label, value, iconName, count) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "tab" + (currentTab === value && !sendOpen ? " active" : "");
    const badge = iconName === "folder" ? tabBadge(value) : null;
    if (badge) {
      b.append(badge);
      b.classList.add(tabStyle(value).emoji ? "has-emoji" : "has-color");
      if (tabStyle(value).color) b.style.setProperty("--tab-color", tabStyle(value).color);
    } else if (iconName === "folder") {
      // Onglet sans couleur choisie : la couleur la plus présente parmi ses sons.
      const dot = document.createElement("span");
      dot.className = "tab-badge dot auto";
      dot.style.setProperty("--tab-color", tabAutoColor(value));
      dot.setAttribute("aria-hidden", "true");
      b.append(dot);
    }
    // Barre réduite : tes onglets montrent leurs 2 premières lettres au lieu du même dossier.
    if (iconName === "folder") {
      const ini = document.createElement("span");
      ini.className = "tab-initial";
      const ch = Array.from(label.trim());
      ini.textContent = (ch[0] || "?").toUpperCase() + (ch[1] && /\p{L}/u.test(ch[1]) ? ch[1].toLowerCase() : "");
      b.append(ini);
    }
    const txt = document.createElement("span");
    txt.className = "tab-name";
    txt.textContent = label;
    b.append(txt);
    // Barre latérale réduite (petite fenêtre) : le nom reste en info-bulle.
    b.setAttribute("aria-label", label);
    if (!b.title) b.title = label;
    if (count != null) {
      const n = document.createElement("span");
      n.className = "tab-count";
      n.textContent = count;
      b.append(n);
    }
    // Un son glissé sur l'onglet y est rangé.
    if (value && !isSpecialTab(value)) {
      b.dataset.cat = value;
      b.title = `${label} · glisse pour changer l'ordre, clic droit : nom, emoji, couleur, supprimer`;
      b.addEventListener("pointerdown", (e) => startTabDrag(e, b, value));
    }
    b.addEventListener("click", () => {
      if (reorder.justDropped) return;
      openTab(value);
    });
    return b;
  };
  // Sans aucun son, les outils de tri et d'affichage ne servent à rien : on les cache.
  const empty = state.config.sounds.length === 0;
  document.body.classList.toggle("no-sounds", empty);
  const special = empty
    ? []
    : [
        tab("Tous", null, null, state.config.sounds.length),
        ...[
          ["Favoris", FAV_TAB, state.config.sounds.filter((s) => s.favorite).length],
          ["Récents", RECENT_TAB],
          ["Les plus joués", TOP_TAB, null, "Tes 20 sons les plus joués"],
          ["Avec raccourci", KEY_TAB, state.config.sounds.filter((s) => s.hotkey).length, "Les sons que tu lances avec une touche du clavier"],
        ]
          .filter(([, value]) => !tabHidden(value))
          .map(([label, value, count, title]) => {
            const b = tab(label, value, null, count);
            if (title) b.title = title;
            return b;
          }),
      ];
  // La bibliothèque d'abord, puis tes onglets, à la suite sur une ligne.
  const count = (c) => state.config.sounds.filter((s) => s.category === c).length;
  // Titre « Mes onglets » : visible seulement quand les onglets sont à gauche.
  const sep = [];
  if (special.length && cats.length) {
    const h = document.createElement("span");
    h.className = "tab-sep";
    h.textContent = "Mes onglets";
    sep.push(h);
  }
  $("#tabs").replaceChildren(...special, ...sep, ...cats.map((c) => tab(c, c, "folder", count(c))));
  renderViewTitle();
  // « Récents » et « Les plus utilisés » ont leur propre ordre : le tri n'y sert à rien.
  $("#sort").hidden = currentTab === RECENT_TAB || currentTab === TOP_TAB;
  $("#categories").replaceChildren(...cats.map((c) => new Option(c)));
  $("#btn-export").title = tabCategory()
    ? `Exporter « ${tabCategory()} » : enregistrer ses sons dans un .zip à partager`
    : "Exporter : enregistrer tous les sons dans un .zip à partager";
}

function renderStatus() {
  const pill = $("#cable-status");
  const s = state.config.settings;
  const ok = s.virtual_device && state.devices.outputs.includes(s.virtual_device);
  pill.className = "pill " + (ok ? "ok" : "ko");
  const dot = document.createElement("span");
  dot.className = "dot";
  const txt = document.createElement("span");
  txt.className = "txt";
  txt.textContent = ok ? "Discord prêt" : "Discord n'entend rien";
  pill.replaceChildren(dot, txt);
  if (!ok) {
    const fix = document.createElement("span");
    fix.className = "fix";
    fix.textContent = "Réparer";
    pill.append(fix);
  }
  pill.title = ok ? "Discord prêt : tes sons partent dans le câble. Clique pour le diagnostic." : "Discord n'entend pas tes sons : clique pour régler ça en trois étapes.";
}

/** Bouton adapté à chaque problème : on va droit à ce qui le corrige. */
/** Relance la soundboard en administrateur (Windows demande la permission). */
async function relaunchAsAdmin() {
  toast("Accepte la demande de Windows : la soundboard va se relancer");
  await call("relaunch_as_admin");
}

function warningAction(w) {
  const settings = (tab) => ({ label: "Régler", run: () => openSettings().then(() => showSettingsTab(tab)) });
  if (w.startsWith("Audio : ")) {
    if (/câble/i.test(w) && !state.devices.vb_cable) return { label: "Installer VB-Cable", run: openWizard };
    return settings(/micro/i.test(w) ? "mic" : "sound");
  }
  if (w.startsWith("Raccourci : ")) return settings("keys");
  if (w.startsWith("Téléphone : ")) return settings("remote");
  if (w.startsWith("Démarrage : ")) return settings("general");
  if (w.startsWith("Réglages : ")) return null;
  if (w.startsWith("Jeu : ")) return { label: "Relancer en administrateur", run: relaunchAsAdmin };
  if (w.startsWith("Sons : ")) return { label: "Les retrouver", run: recoverSounds };
  return { label: "Diagnostic", run: openDiagnostics };
}

// Problèmes masqués par l'utilisateur (reviennent s'ils changent).
const dismissedWarnings = new Set();

function renderWarnings() {
  const el = $("#warnings");
  const list = state.warnings.filter((w) => !dismissedWarnings.has(w));
  el.replaceChildren(
    ...list.map((w) => {
      const row = document.createElement("div");
      row.className = "warning";
      const text = document.createElement("span");
      text.textContent = w;
      row.append(text);
      const action = warningAction(w);
      if (action) {
        const fix = document.createElement("button");
        fix.type = "button";
        fix.textContent = action.label;
        fix.addEventListener("click", action.run);
        row.append(fix);
      }
      const close = document.createElement("button");
      close.type = "button";
      close.className = "ghost";
      close.title = "Masquer";
      close.textContent = "✕";
      close.addEventListener("click", () => {
        dismissedWarnings.add(w);
        renderWarnings();
      });
      row.append(close);
      return row;
    }),
  );
  el.hidden = list.length === 0;
}

/** Icône du jeu d'icônes de index.html. */
function svgIcon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", "ico");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", "#i-" + name);
  svg.append(use);
  return svg;
}

/** Pastille de la barre du bas : une icône puis son texte. */
function setPill(pill, icon, ...text) {
  const label = document.createElement("span");
  label.className = "pill-text";
  label.append(...text);
  pill.replaceChildren(svgIcon(icon), label);
}

const fold = (text) => text.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
// Noms déjà ramenés sans accents : la recherche refait ce calcul pour chaque
// son à chaque frappe. Vidé s'il grossit trop (noms changés).
const foldedNames = new Map();
const foldName = (text) => {
  let f = foldedNames.get(text);
  if (f === undefined) {
    if (foldedNames.size > 5000) foldedNames.clear();
    f = fold(text);
    foldedNames.set(text, f);
  }
  return f;
};

/** Comme replaceChildren, mais sans sortir puis remettre les tuiles qui
 *  restent à leur place (c'était le plus long de chaque lettre cherchée). */
function setChildren(parent, nodes) {
  const keep = new Set(nodes);
  for (const child of [...parent.children]) if (!keep.has(child)) child.remove();
  let cur = parent.firstElementChild;
  for (const node of nodes) {
    if (node === cur) cur = cur.nextElementSibling;
    else parent.insertBefore(node, cur);
  }
}

function renderGrid() {
  applyView();
  const grid = $("#grid");
  const q = fold($("#search").value.trim()).replace(/\s+/g, " ");
  // Sans accents ni majuscules, dans le nom ou l'onglet ; chaque mot tapé
  // doit s'y trouver, dans n'importe quel ordre (« chevre cri »).
  const words = q ? q.split(" ") : [];
  const matches = (s) => !q || words.every((w) => foldName(s.name).includes(w) || foldName(s.category || "").includes(w));
  let sounds;
  if (currentTab === TOP_TAB) {
    sounds = state.config.sounds
      .filter((s) => s.plays > 0)
      .sort((a, b) => b.plays - a.plays)
      .slice(0, TOP_COUNT)
      .filter(matches);
  } else if (currentTab === RECENT_TAB) {
    const byId = new Map(state.config.sounds.map((s) => [s.id, s]));
    sounds = recent.map((id) => byId.get(id)).filter((s) => s && matches(s));
  } else if (currentTab === FAV_TAB) {
    sounds = sortSounds(state.config.sounds.filter((s) => s.favorite && matches(s)));
  } else if (currentTab === KEY_TAB) {
    sounds = sortSounds(state.config.sounds.filter((s) => s.hotkey && matches(s)));
  } else {
    sounds = sortSounds(state.config.sounds.filter((s) => (!currentTab || s.category === currentTab) && matches(s)));
  }
  // Pendant une recherche, le meilleur résultat d'abord : Entrée le joue.
  if (q) sounds = rankSearch(sounds, q, words);
  // Oubli des sons sélectionnés qui n'existent plus.
  for (const id of selection) if (!soundById(id)) selection.delete(id);
  // Pareil pour les tuiles gardées des sons supprimés.
  if (padById.size > state.config.sounds.length) {
    const ids = new Set(state.config.sounds.map((s) => s.id));
    for (const id of padById.keys()) if (!ids.has(id)) padById.delete(id);
  }
  const pads = [];
  // En liste, une ligne d'en-tête comme une playlist.
  if (viewMode() === "list" && sounds.length) pads.push(listHeader());
  // Calculé une fois ici, pas pour chaque tuile (600 sons : 600 × 600 passages).
  const tabCount = categories().length;
  padTabShown = !Display.d.tab && !!((currentTab && !isSpecialTab(currentTab)) || (!currentTab && tabCount));
  // Une recherche montre une seule liste, classée (pas par onglet).
  const groups = !currentTab && tabCount && !q ? soundGroups(sounds, true) : null;
  if (groups) {
    let n = 0;
    for (const g of groups) {
      // Une recherche montre tout, même les groupes repliés.
      const open = !!q || !closedGroups.has(g.key);
      pads.push(groupHeader(g, open));
      if (open && !g.sounds.length) pads.push(emptyGroup(g.key));
      if (open) pads.push(...g.sounds.map((s) => padFor(s, n++)));
      else n += g.sounds.length;
    }
  } else {
    pads.push(...sounds.map(padFor));
  }
  setChildren(grid, pads);
  renderSearchActions(words);
  // Entrée dans la recherche joue ce son : on le montre.
  if (q) $("#grid .pad:not(.missing)")?.classList.add("first-hit");
  renderSelectionBar();
  $("#empty").hidden = state.config.sounds.length > 0;
  renderStartSteps();
  $("#top-empty").hidden = !(currentTab === TOP_TAB && sounds.length === 0 && state.config.sounds.length > 0 && !q);
  $("#tab-empty").hidden = !(currentTab && !isSpecialTab(currentTab) && sounds.length === 0 && !q);
  $("#recent-empty").hidden = !(currentTab === RECENT_TAB && sounds.length === 0 && state.config.sounds.length > 0 && !q);
  $("#fav-empty").hidden = !(currentTab === FAV_TAB && sounds.length === 0 && state.config.sounds.length > 0 && !q);
  $("#key-empty").hidden = !(currentTab === KEY_TAB && sounds.length === 0 && state.config.sounds.length > 0 && !q);
  $("#search-empty").hidden = !(q && sounds.length === 0 && state.config.sounds.length > 0);
  // Une action répond déjà : le « aucun son » se fait discret, sur une ligne.
  $("#search-empty").classList.toggle("quiet", !searchActions.hidden);
  $('#search-empty [data-action="search-online"] span').textContent = `Chercher « ${$("#search").value.trim()} » en ligne`;
  // Rien dans cet onglet, mais peut-être dans un autre : on le propose.
  const elsewhere = q && currentTab && sounds.length === 0 ? state.config.sounds.filter(matches).length : 0;
  const all = $('#search-empty [data-action="search-all"]');
  all.hidden = !elsewhere;
  if (elsewhere) all.lastElementChild.textContent = `Voir ${elsewhere > 1 ? `les ${elsewhere} sons trouvés` : "le son trouvé"} dans Tous`;
  renderPlaying();
  renderViewTitle(sounds.length);
}

/** Grand titre au-dessus des sons : l'onglet ouvert et son nombre de sons. */
let lastShown = 0;
function renderViewTitle(shown = lastShown) {
  lastShown = shown;
  const title = sendOpen ? "Envoyer" : currentTab === RECENT_TAB ? "Récents" : currentTab === TOP_TAB ? "Les plus joués" : currentTab === FAV_TAB ? "Favoris" : currentTab === KEY_TAB ? "Avec raccourci" : currentTab || "Tous";
  const badge = !sendOpen && currentTab && !isSpecialTab(currentTab) ? tabBadge(currentTab) : null;
  $("#view-title").replaceChildren(...(badge ? [badge] : []), title);
  const n = sendOpen || !shown ? null : shown;
  $("#view-count").textContent = n == null ? "" : `${n} son${n > 1 ? "s" : ""}`;
}

// ---------- Groupes de « Tous » ----------

// Dans « Tous » : un groupe repliable par onglet. Les favoris restent dans leur
// onglet (ils ont leur entrée « Favoris » à gauche), les nombres sont donc les mêmes.
const FAV_GROUP = "\u0000fav";
const NO_TAB_GROUP = "\u0000none";
const GROUPS_KEY = "soundboard.closedGroups";
let closedGroups = new Set();
try {
  closedGroups = new Set(JSON.parse(localStorage.getItem(GROUPS_KEY) || "[]"));
} catch {}

/**
 * Classe les résultats d'une recherche : le nom commence par la recherche,
 * puis chaque mot tapé commence un mot du nom, puis le nom contient les
 * mots, puis seulement l'onglet. À égalité, les plus joués d'abord, puis
 * l'ordre habituel.
 */
function rankSearch(sounds, q, words) {
  const rank = (s) => {
    const name = foldName(s.name);
    if (name.startsWith(q)) return 0;
    const parts = name.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
    if (words.every((w) => parts.some((p) => p.startsWith(w)))) return 1;
    if (words.every((w) => name.includes(w))) return 2;
    return 3;
  };
  return sounds
    .map((s, i) => ({ s, i, r: rank(s) }))
    .sort((a, b) => a.r - b.r || (b.s.plays || 0) - (a.s.plays || 0) || a.i - b.i)
    .map((x) => x.s);
}

function soundGroups(sounds, showEmpty) {
  const groups = [];
  const add = (key, label, list, keepEmpty) => (list.length || keepEmpty) && groups.push({ key, label, sounds: list });
  const rest = sounds;
  // Un onglet tout juste créé reste visible pour qu'on puisse y glisser des sons.
  for (const c of categories()) add(c, c, rest.filter((s) => s.category === c), showEmpty);
  add(NO_TAB_GROUP, "Sans onglet", rest.filter((s) => !s.category));
  return groups;
}

function groupHeader(group, open) {
  const head = document.createElement("button");
  head.type = "button";
  head.className = "group-head" + (open ? "" : " closed");
  head.setAttribute("aria-expanded", open);
  // Glisser un son sur le titre le range dans cet onglet.
  if (group.key === NO_TAB_GROUP) head.dataset.cat = "";
  else if (group.key !== FAV_GROUP) head.dataset.cat = group.key;
  const chev = document.createElement("span");
  chev.className = "chev";
  chev.textContent = "▾";
  const name = document.createElement("span");
  name.className = "group-name";
  if (group.key === FAV_GROUP) name.append(svgIcon("star"));
  const badge = head.dataset.cat ? tabBadge(group.key) : null;
  if (badge) name.append(badge);
  else if (head.dataset.cat) {
    // Même pastille que sur l'onglet : la couleur la plus présente parmi ses sons.
    const dot = document.createElement("span");
    dot.className = "tab-badge dot auto";
    dot.style.setProperty("--tab-color", tabAutoColor(group.key));
    name.append(dot);
  }
  name.append(group.label);
  const count = document.createElement("span");
  count.className = "group-count";
  count.textContent = group.sounds.length;
  head.append(chev, name, count);
  head.title = open ? "Replier" : "Déplier";
  if (head.dataset.cat) {
    head.title += " · glisser pour changer l'ordre des onglets · clic droit : nom, emoji, couleur, supprimer";
    head.addEventListener("pointerdown", (e) => startTabDrag(e, head, group.key));
  }
  head.addEventListener("click", () => {
    if (reorder.justDropped) return;
    if (closedGroups.has(group.key)) closedGroups.delete(group.key);
    else closedGroups.add(group.key);
    try {
      localStorage.setItem(GROUPS_KEY, JSON.stringify([...closedGroups]));
    } catch {}
    renderGrid();
  });
  return head;
}

/** Onglet vide dans « Tous » : une zone où déposer des sons. */
function emptyGroup(cat) {
  const zone = document.createElement("div");
  zone.className = "group-empty";
  zone.dataset.cat = cat;
  zone.textContent = "Onglet vide : glisse des sons ici";
  return zone;
}

/** Glisser un onglet (ou un titre de groupe) sur un autre change leur ordre. */
function startTabDrag(e, el, name) {
  if (e.button !== 0) return;
  const x0 = e.clientX;
  const y0 = e.clientY;
  let dragging = false;
  let target = null;
  const move = (ev) => {
    if (!dragging && Math.hypot(ev.clientX - x0, ev.clientY - y0) < 8) return;
    dragging = true;
    el.classList.add("dragging");
    let over = document.elementFromPoint(ev.clientX, ev.clientY)?.closest(".tab[data-cat], .group-head[data-cat]");
    if (!over?.dataset.cat || over.dataset.cat === name) over = null;
    if (target && target !== over) target.classList.remove("drag-over");
    target = over;
    target?.classList.add("drag-over");
  };
  const up = () => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    el.classList.remove("dragging");
    target?.classList.remove("drag-over");
    if (!dragging) return;
    // Le clic qui suit le relâchement ne doit ni ouvrir ni replier.
    reorder.justDropped = true;
    setTimeout(() => (reorder.justDropped = false), 0);
    if (!target) return;
    const order = categories();
    const to = order.indexOf(target.dataset.cat);
    order.splice(order.indexOf(name), 1);
    // Vers la droite : il se pose après la cible ; vers la gauche : avant.
    order.splice(to, 0, name);
    call("set_tabs", { names: order });
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
}

// ---------- Créer, renommer, supprimer un onglet ----------

const dlgTab = $("#dlg-tab");
const formTab = $("form", dlgTab);
let tabEdit = null; // { mode: "new" | "rename" | "delete", name, done }
let tabColor = null; // couleur choisie dans la fenêtre (null : aucune)
enterSaves(dlgTab);

function renderTabLook() {
  emojiPicks($("#tab-emoji-picks"), formTab.tab_emoji);
  const none = document.createElement("button");
  none.type = "button";
  none.className = "swatch swatch-none" + (tabColor ? "" : " on");
  none.title = "Aucune couleur";
  none.setAttribute("aria-label", none.title);
  none.addEventListener("click", () => { tabColor = null; renderTabLook(); });
  $("#tab-swatches").replaceChildren(none, ...swatchButtons((c) => { tabColor = c; renderTabLook(); }, tabColor));
}
formTab.tab_emoji.addEventListener("input", renderTabLook);

/** `done` : appelé avec le nom de l'onglet créé. */
function openTabDialog(mode, name = "", done = null) {
  tabEdit = { mode, name, done };
  $("#tab-look").hidden = mode === "delete";
  formTab.tab_emoji.value = (mode === "rename" && tabStyle(name).emoji) || "";
  tabColor = (mode === "rename" && tabStyle(name).color) || null;
  renderTabLook();
  const n = state.config.sounds.filter((s) => s.category === name).length;
  const pl = n > 1;
  $("h2", dlgTab).textContent = { new: "Nouvel onglet", rename: `Modifier « ${name} »`, delete: `Supprimer « ${name} » ?` }[mode];
  $("#tab-hint").textContent =
    mode === "delete"
      ? n
        ? `${pl ? `Ses ${n} sons ne sont` : "Son son n'est"} pas supprimé${pl ? "s" : ""} : ${pl ? "ils passent" : "il passe"} dans « Sans onglet ».`
        : "Il est vide : aucun son n'est touché."
      : mode === "new" && !done
        ? "Range ensuite tes sons dedans en les glissant sur son nom."
        : "";
  formTab.tab_name.closest("label").hidden = mode === "delete";
  formTab.tab_name.value = mode === "rename" ? name : "";
  const ok = $('button[value="save"]', dlgTab);
  ok.textContent = { new: "Créer", rename: "Enregistrer", delete: "Supprimer" }[mode];
  ok.classList.toggle("danger", mode === "delete");
  dlgTab.returnValue = "";
  dlgTab.showModal();
  if (mode === "delete") ok.focus();
  else formTab.tab_name.select();
}
$('[data-action="cancel"]', dlgTab).addEventListener("click", () => dlgTab.close());
dlgTab.addEventListener("close", async () => {
  if (dlgTab.returnValue !== "save" || !tabEdit) return tabEdit?.done?.(null);
  const { mode, name, done } = tabEdit;
  tabEdit = null;
  const value = formTab.tab_name.value.trim().slice(0, 30);
  const cats = categories();
  const look = { emoji: formTab.tab_emoji.value.trim() || null, color: tabColor };
  const saveLook = (tab) => {
    const old = tabStyle(tab);
    if ((old.emoji ?? null) === look.emoji && (old.color ?? null) === look.color) return true;
    return call("set_tab_style", { name: tab, ...look });
  };
  if (mode === "new") {
    if (!value) return done?.(null);
    if (cats.includes(value)) {
      if (done) return done(value);
      return toast(`L'onglet « ${value} » existe déjà`, true);
    }
    if (!(await call("set_tabs", { names: [...cats, value] }))) return done?.(null);
    await saveLook(value);
    if (done) return done(value);
    toast(`Onglet « ${value} » créé : glisse des sons dessus pour les y ranger`);
  } else if (mode === "rename") {
    // Regroupé avec un autre onglet, il en prend l'habillage.
    if (!cats.includes(value) || value === name) await saveLook(name);
    if (!value || value === name) return;
    if (currentTab === name) {
      currentTab = value;
      try {
        localStorage.setItem(TAB_KEY, value);
      } catch {}
    }
    Display.moveTab(name, value);
    // Un groupe replié le reste sous son nouveau nom.
    if (closedGroups.delete(name)) {
      closedGroups.add(value);
      try {
        localStorage.setItem(GROUPS_KEY, JSON.stringify([...closedGroups]));
      } catch {}
    }
    const merged = cats.includes(value);
    if (await call("rename_tab", { old: name, new: value })) {
      toast(merged ? `« ${name} » regroupé avec « ${value} »` : `Onglet renommé en « ${value} »`);
    }
  } else if (await call("rename_tab", { old: name, new: null })) {
    Display.moveTab(name, null);
    toast(`Onglet « ${name} » supprimé`);
  }
});

// Clic droit sur le fond de la grille ou sur la barre des onglets.
const ctxMenu = $("#ctx-menu");
const closeCtxMenu = () => (ctxMenu.hidden = true);
function ctxItem(icon, label, run, danger) {
  const b = document.createElement("button");
  b.type = "button";
  b.setAttribute("role", "menuitem");
  if (danger) b.className = "danger";
  b.append(svgIcon(icon), label);
  b.addEventListener("click", () => {
    closeCtxMenu();
    run();
  });
  return b;
}
/** Affiche le menu près du point (x, y), sans sortir de la fenêtre. */
function showCtxMenu(items, x, y, { above = false, alignRight = false } = {}) {
  ctxMenu.replaceChildren(...items);
  ctxMenu.hidden = false;
  const { width, height } = ctxMenu.getBoundingClientRect();
  // `alignRight` : x est le bord droit du menu ; `above` : y est son bas.
  if (alignRight) x -= width;
  if (above) y -= height;
  ctxMenu.style.left = Math.max(8, Math.min(x, innerWidth - width - 8)) + "px";
  ctxMenu.style.top = Math.max(8, Math.min(y, innerHeight - height - 8)) + "px";
  $("button, input", ctxMenu).focus();
}
/** Curseur de volume d'un menu, pour un son ou plusieurs d'un coup. */
function volumeRow(sounds, onDone) {
  const row = document.createElement("label");
  row.className = "ctx-volume";
  const head = document.createElement("span");
  head.append(svgIcon("volume"), sounds.length > 1 ? `Volume des ${sounds.length} sons` : "Volume");
  const value = document.createElement("b");
  const range = document.createElement("input");
  range.type = "range";
  range.min = 0;
  range.max = 2;
  range.step = 0.05;
  range.setAttribute("list", "tick-100");
  // Des volumes différents : on part de 100 %, sans rien changer tant qu'on n'y touche pas.
  const same = sounds.every((s) => s.volume === sounds[0].volume);
  range.value = same ? sounds[0].volume : 1;
  const show = (mixed) => (value.textContent = mixed ? "différents" : Math.round(range.value * 100) + " %" + (range.value > 1 ? " · amplifié" : ""));
  show(!same);
  range.addEventListener("input", () => show(false));
  range.addEventListener("change", async () => {
    const volume = Number(range.value);
    const res = await call("edit_sounds", { patches: sounds.map((s) => ({ id: s.id, volume })) });
    if (res) onDone?.(volume);
  });
  head.append(value);
  row.append(head, range);
  return row;
}
/** Menu d'une tuile (« ⋯ » ou clic droit) : les actions courantes sans ouvrir
 *  la fiche. `at` : point du clic droit, sinon sous le bouton. */
function openPadMenu(sound, anchor, at = null) {
  const isPlaying = playing.some((p) => p.id === sound.id);
  const items = [
    ctxItem("pencil", "Modifier…", () => openSoundDialog(sound)),
    ctxItem(isPlaying ? "stop" : "volume", isPlaying ? "Arrêter" : "Jouer", () => (isPlaying ? stopSound(sound.id) : playSound(sound.id))),
    ctxItem("headphones", "Écouter dans mon casque", () =>
      call("preview_sound", { id: sound.id, startMs: sound.start_ms, endMs: sound.end_ms ?? null, cuts: sound.cuts ?? [], volume: sound.volume, fx: sound.fx }),
    ),
    ctxItem("star", sound.favorite ? "Retirer des favoris" : "Mettre en favori", () => call("toggle_favorite", { id: sound.id })),
    ctxItem("send", "Partager à un pote…", () => openShareMenu(sound, anchor)),
    ctxItem("keyboard", sound.hotkey ? "Changer le raccourci" : "Choisir un raccourci", () => {
      const chip = document.querySelector(`#grid .pad[data-id="${CSS.escape(sound.id)}"] .add-key`);
      if (chip) captureHotkey(sound, chip);
      else openSoundDialog(sound);
    }),
  ];
  items.push(ctxItem("image", sound.image ? "Changer d'image…" : "Choisir une image…", () => openImageMenu(sound, anchor, at)));
  items.push(ctxItem("clock", "Programmer à une heure…", () => openSchedule(sound)));
  items.unshift(items.shift(), volumeRow([sound]));
  const isArrival = state.config.settings.arrival_sound === sound.id;
  items.push(
    ctxItem("people", isArrival ? "Ne plus jouer en arrivant dans Discord" : "Jouer en arrivant dans Discord", async () => {
      await saveSettings({ arrival_sound: isArrival ? null : sound.id });
      if (!isArrival) toast(`« ${sound.name} » partira tout seul quand tu rejoins un salon vocal Discord`);
    }),
  );
  const move = (category) => call("update_sound", { sound: { ...sound, category } });
  const others = categories().filter((c) => c !== sound.category);
  if (others.length || sound.category) items.push(document.createElement("hr"));
  for (const c of others) items.push(ctxItem("folder", `Ranger dans « ${c} »`, () => move(c)));
  if (sound.category) items.push(ctxItem("folder", `Sortir de « ${sound.category} »`, () => move(null)));
  items.push(document.createElement("hr"), ctxItem("trash", "Supprimer", () => deleteSound(sound), true));
  const r = anchor.getBoundingClientRect();
  if (at) showCtxMenu(items, at.x, at.y);
  else showCtxMenu(items, r.left, r.bottom + 4);
}
/** « Changer d'image… » : quelques GIF proches du nom, un clic pour choisir. */
function openImageMenu(sound, anchor, at) {
  const hasKey = !!state.config.settings.giphy_key;
  const title = el("div", { className: "room-menu-title" }, `Images pour « ${sound.name} »`);
  const grid = hasKey
    ? el("div", { className: "ctx-images" }, "Recherche…")
    : el("div", { className: "empty-note" }, "Ajoute ta clé GIPHY gratuite dans Réglages → Général pour avoir des propositions.");
  const items = [title, grid, document.createElement("hr")];
  items.push(
    ctxItem("search", "Chercher avec d'autres mots…", () => {
      openSoundDialog(sound);
      $("#image-search").hidden = false;
      $("#image-query").select();
      searchImages();
    }),
  );
  if (sound.image) items.push(ctxItem("trash", "Enlever l'image", () => call("clear_sound_image", { id: sound.id })));
  const place = () => {
    const r = anchor.getBoundingClientRect();
    if (at) showCtxMenu(items, at.x, at.y);
    else showCtxMenu(items, r.left, r.bottom + 4);
  };
  place();
  if (!hasKey) return;
  invoke("suggest_images", { id: sound.id, name: sound.name }).then(
    (found) => {
      if (ctxMenu.hidden || !ctxMenu.contains(grid)) return;
      grid.textContent = found.length ? "" : "Aucune image trouvée avec ce nom.";
      for (const r of found.slice(0, 9)) {
        const b = el("button", { type: "button", title: r.title, role: "menuitem" });
        const img = el("img", { alt: r.title, loading: "lazy", src: r.still || r.anim });
        // Animé au survol seulement : neuf GIF qui tournent ensemble, c'est beaucoup.
        b.addEventListener("pointerenter", () => (img.src = r.anim));
        b.addEventListener("pointerleave", () => (img.src = r.still || r.anim));
        b.append(img);
        b.addEventListener("click", async () => {
          b.classList.add("busy");
          const res = await call("set_sound_image", { id: sound.id, still: r.still, anim: r.anim });
          closeCtxMenu();
          if (res) toast(`Nouvelle image pour « ${sound.name} »`);
        });
        grid.append(b);
      }
      place();
    },
    (e) => {
      if (ctxMenu.contains(grid)) grid.textContent = String(e);
    },
  );
}
/** « Partager à un pote… » : les potes du salon (en un clic), ou un fichier. */
function openShareMenu(sound, anchor) {
  const note = (text) => {
    const d = document.createElement("div");
    d.className = "empty-note";
    d.textContent = text;
    return d;
  };
  const title = document.createElement("div");
  title.className = "room-menu-title";
  title.textContent = `Partager « ${sound.name} » avec…`;
  const items = [title];
  for (const m of room.members) {
    if (m.gift) {
      items.push(ctxItem("people", m.name, () => shareWith(sound, m)));
    } else {
      const b = ctxItem("people", `${m.name} (doit mettre à jour l'appli)`, () => {});
      b.disabled = true;
      items.push(b);
    }
  }
  if (!state.config.settings.room_code) items.push(note("Pour l'envoyer en un clic, mettez le même code de salon dans Réglages → Potes."));
  else if (!room.members.length) items.push(note(room.connected ? "Aucun pote en ligne dans le salon pour l'instant." : "Connexion au salon…"));
  items.push(
    document.createElement("hr"),
    ctxItem("download", "Enregistrer en fichier…", async () => {
      if (await call("export_pack", { category: null, id: sound.id }))
        toast(`« ${sound.name} » enregistré : ton pote n'a qu'à glisser le fichier sur sa soundboard`);
    }),
  );
  const r = anchor.getBoundingClientRect();
  showCtxMenu(items, r.left, r.bottom + 4);
}
async function shareWith(sound, m) {
  toast(`Envoi de « ${sound.name} » à ${m.name}…`);
  if (await call("share_sound", { id: sound.id, to: m.id }))
    toast(`« ${sound.name} » partagé : ${m.name} n'a plus qu'à cliquer sur « Ajouter »`);
}
document.addEventListener("contextmenu", (e) => {
  if (e.target.closest(".pad, dialog, input, textarea, .menu") || !e.target.closest("main, .sg-tabs, #tabs")) return;
  e.preventDefault();
  const cat = e.target.closest("[data-cat]")?.dataset.cat || null;
  const item = ctxItem;
  const items = [item("plus", "Nouvel onglet", () => openTabDialog("new"))];
  if (cat) {
    items.push(
      item("pencil", `Modifier « ${cat} »`, () => openTabDialog("rename", cat)),
      item("trash", `Supprimer « ${cat} »`, () => openTabDialog("delete", cat), true),
    );
  }
  showCtxMenu(items, e.clientX, e.clientY);
});
document.addEventListener("pointerdown", (e) => {
  if (!ctxMenu.hidden && !ctxMenu.contains(e.target)) closeCtxMenu();
});
window.addEventListener("blur", closeCtxMenu);
window.addEventListener("scroll", closeCtxMenu, true);
ctxMenu.addEventListener("keydown", (e) => {
  const items = $$("button", ctxMenu);
  const i = items.indexOf(document.activeElement);
  if (e.key === "Escape") {
    e.stopPropagation();
    closeCtxMenu();
  } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    items[(i + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length].focus();
  }
});

// ---------- Sélection de plusieurs sons ----------

// Ctrl + clic (ou le bouton « Sélectionner ») coche des sons, qu'on range
// ensuite d'un coup dans un onglet.
const selection = new Set();
let selecting = false;

function toggleSelected(id) {
  if (selection.has(id)) selection.delete(id);
  else selection.add(id);
  document.querySelector(`#grid .pad[data-id="${CSS.escape(id)}"]`)?.classList.toggle("selected", selection.has(id));
  renderSelectionBar();
}

function clearSelection() {
  selection.clear();
  selecting = false;
  $$("#grid .pad.selected").forEach((p) => p.classList.remove("selected"));
  renderSelectionBar();
}

function renderSelectionBar() {
  const bar = $("#selection-bar");
  bar.hidden = !selecting && selection.size === 0;
  $("#btn-select").classList.toggle("on", selecting || selection.size > 0);
  $("#grid").classList.toggle("selecting", selecting);
  const n = selection.size;
  $("#selection-count").textContent = n
    ? `${n} son${n > 1 ? "s" : ""} sélectionné${n > 1 ? "s" : ""}`
    : "Clique sur les sons à choisir";
  $("#selection-form").hidden = n === 0;
  $("#selection-tools").hidden = n === 0;
  $("#selection-all").hidden = !$("#grid .pad:not(.selected)");
  if (!n) return;
  const sounds = selectedSounds();
  $('[data-sel="fav"] span', bar).textContent = sounds.every((s) => s.favorite) ? "Retirer des favoris" : "Favori";
  const same = sounds.every((s) => s.color === sounds[0].color);
  $(".sel-dot", bar).style.setProperty("--dot", same ? sounds[0].color : "");
}

const selectedSounds = () => state.config.sounds.filter((s) => selection.has(s.id));

/** Le même changement pour tous les sons sélectionnés. */
const editSelected = (patch) => call("edit_sounds", { patches: selectedSounds().map((s) => ({ id: s.id, ...patch })) });

/** Range des sons dans un onglet (vide : aucun onglet). */
async function moveToCategory(ids, category) {
  const name = category?.trim() || null;
  const res = await call("set_category", { ids, category: name });
  if (!res) return;
  const what = ids.length > 1 ? `${ids.length} sons rangés` : `« ${soundById(ids[0])?.name ?? "Son"} » rangé`;
  toast(name ? `${what} dans « ${name} »` : `${what} sans onglet`);
}

$("#btn-select").addEventListener("click", () => {
  if (selecting || selection.size) clearSelection();
  else {
    selecting = true;
    renderSelectionBar();
  }
});
$("#selection-cancel").addEventListener("click", clearSelection);
$("#selection-all").addEventListener("click", () => {
  for (const pad of $$("#grid .pad")) selection.add(pad.dataset.id);
  renderGrid();
});
const SELECTION_ACTIONS = {
  fav: async (sounds) => {
    const favorite = !sounds.every((s) => s.favorite);
    if (await editSelected({ favorite })) toast(favorite ? `${plural(sounds.length, "son")} en favori` : `${plural(sounds.length, "son")} hors des favoris`);
  },
  color: (sounds, btn) => {
    const box = document.createElement("div");
    box.className = "swatches ctx-swatches";
    const same = sounds.every((s) => s.color === sounds[0].color);
    box.append(...swatchButtons((color) => {
      closeCtxMenu();
      editSelected({ color });
    }, same ? sounds[0].color : null));
    const r = btn.getBoundingClientRect();
    showCtxMenu([box], r.left, r.bottom + 6);
  },
  volume: (sounds, btn) => {
    const r = btn.getBoundingClientRect();
    const done = (v) => toast(`${plural(sounds.length, "son")} à ${Math.round(v * 100)} %`);
    showCtxMenu([volumeRow(sounds, done)], r.left, r.bottom + 6);
  },
  export: async (sounds) => {
    const n = await call("export_pack", { category: null, ids: sounds.map((s) => s.id) });
    if (n) toast(`Pack enregistré (${plural(n, "son")})`);
  },
  delete: async (sounds) => {
    if (sounds.length === 1) return deleteSounds(sounds);
    const v = await ask(`Supprimer ces ${sounds.length} sons ?`, "Tu pourras encore l'annuler juste après.", [
      { label: "Garder", value: "keep" },
      { label: "Supprimer", value: "delete", kind: "danger" },
    ]);
    if (v !== "delete") return;
    clearSelection();
    deleteSounds(sounds);
  },
};
for (const b of $$("#selection-tools [data-sel]")) {
  b.addEventListener("click", () => selection.size && SELECTION_ACTIONS[b.dataset.sel](selectedSounds(), b));
}
$("#selection-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const input = $("#selection-target");
  if (!selection.size) return;
  const ids = [...selection];
  clearSelection();
  await moveToCategory(ids, input.value);
  input.value = "";
});

// Sons en cours, envoyés par le moteur audio ~10 fois par seconde.
let playing = [];

// Sons affichés comme « en cours » au dernier passage : seuls eux et les
// nouveaux sons en cours sont mis à jour, pas toute la grille 10 fois par seconde.
let shownPlaying = new Set();

function renderPlaying() {
  // Stop ne passe au rouge que quand un son joue.
  document.body.classList.toggle("is-playing", playing.length > 0);
  const byId = new Map(playing.map((p) => [p.id, p]));
  const ids = new Set([...shownPlaying, ...byId.keys()]);
  shownPlaying = new Set(byId.keys());
  ids.forEach((id) => {
    const pad = document.querySelector(`#grid .pad[data-id="${CSS.escape(id)}"]`);
    if (!pad) return;
    const p = byId.get(id);
    pad.classList.toggle("playing", !!p);
    const icon = $(".icon.image", pad);
    const sound = icon && soundById(id);
    // L'image animée n'existe que pendant que le son joue : au repos, une
    // vignette fixe (un GIF qui tourne en boucle sur chaque pad occupe le
    // processeur en permanence). Créée une seule fois : remettre la même
    // adresse 10 fois par seconde fait redémarrer le GIF (il « vibre »).
    const animate = p && !reducedMotion() && sound?.image;
    let anim = icon && $("img.anim", icon);
    if (animate && !anim) {
      anim = document.createElement("img");
      anim.className = "anim";
      anim.alt = "";
      anim.draggable = false;
      anim.src = fileSrc(sound.image);
      icon.append(anim);
    } else if (!animate && anim) {
      anim.remove();
    }
    let ratio = 0;
    if (p && p.duration_ms) {
      ratio = p.looping ? (p.elapsed_ms % p.duration_ms) / p.duration_ms : Math.min(1, p.elapsed_ms / p.duration_ms);
    }
    pad.style.setProperty("--progress", ratio);
    const leftText = p ? timeLeft(p) : "";
    if (pad._left !== leftText) (pad._leftEl ??= $(".left", pad)).textContent = pad._left = leftText;
  });
  renderNow();
  renderDock();
}

const stopSound = (id) => invoke("stop_sound", { id }).catch((e) => toast(String(e), true));

// Barre « En cours » : une étiquette par son, avec le temps restant et ✕.
// Les sons très courts n'y passent pas (elle clignoterait à chaque clic).
const nowBar = $("#now-bar");
const nowChips = new Map(); // id → { el, time, text }
const NOW_AFTER_MS = 500;
const NOW_MIN_MS = 1500;
/** Titres des sons joués par des potes (ils ne sont pas dans la soundboard). */
const friendTitles = new Map();

function nowName(id) {
  const s = soundById(id);
  if (s) return `${s.emoji || autoEmoji(s.name) || "♪"} ${s.name}`;
  if (id === "__tts") return "💬 Texte lu";
  return `👥 ${friendTitles.get(id) ?? "Son d'un pote"}`;
}

function renderNow() {
  const shown = playing.filter(
    (p) => p.id !== PREVIEW_ID && (nowChips.has(p.id) || p.looping || (p.elapsed_ms >= NOW_AFTER_MS && !(p.duration_ms && p.duration_ms < NOW_MIN_MS))),
  );
  const ids = new Set(shown.map((p) => p.id));
  for (const [id, chip] of nowChips) {
    if (ids.has(id)) continue;
    chip.el.remove();
    nowChips.delete(id);
  }
  for (const p of shown) {
    let chip = nowChips.get(p.id);
    if (!chip) {
      const el = document.createElement("div");
      el.className = "now-chip";
      const name = document.createElement("span");
      name.className = "now-name";
      name.textContent = nowName(p.id);
      name.title = name.textContent;
      const time = document.createElement("span");
      time.className = "now-time";
      const stop = document.createElement("button");
      stop.type = "button";
      stop.append(svgIcon("x"));
      stop.title = "Arrêter ce son seulement";
      stop.setAttribute("aria-label", `Arrêter ${name.textContent}`);
      stop.addEventListener("click", () => stopSound(p.id));
      el.append(name, time, stop);
      const color = soundById(p.id)?.color;
      if (color) el.style.setProperty("--pad-color", color);
      nowBar.append(el);
      nowChips.set(p.id, (chip = { el, time, text: "" }));
    }
    const text = p.looping ? "en boucle" : p.duration_ms ? formatDuration(Math.max(0, p.duration_ms - p.elapsed_ms)) : "";
    // Rien n'est redessiné tant que la seconde affichée ne change pas.
    if (text !== chip.text) chip.time.textContent = chip.text = text;
  }
  nowBar.hidden = nowChips.size === 0;
}

// ---------- Images et emojis automatiques ----------

const { convertFileSrc } = window.__TAURI__.core;
const fileSrc = (path) => convertFileSrc(path);
const soundById = (id) => state.config.sounds.find((s) => s.id === id);

// Vignettes des pads : chaque image est décodée une fois, réduite à la
// taille du pad (une photo de 4000 px gardée entière pèse ~50 Mo de
// mémoire), puis dessinée sur un canvas fixe. Un GIF n'y montre que sa
// première image et ne tourne donc pas en boucle.
const THUMB = 192;
const thumbs = new Map();
function thumbOf(path) {
  let t = thumbs.get(path);
  if (!t) {
    t = new Promise((resolve, reject) => {
      const im = new Image();
      im.decoding = "async";
      im.onload = () => {
        const w = im.naturalWidth, h = im.naturalHeight;
        const side = Math.min(w, h);
        // Recadrée au centre comme `object-fit: cover`.
        createImageBitmap(im, (w - side) / 2, (h - side) / 2, side, side, {
          resizeWidth: Math.min(THUMB, side),
          resizeHeight: Math.min(THUMB, side),
          resizeQuality: "high",
        }).then(resolve, reject);
      };
      im.onerror = reject;
      im.src = fileSrc(path);
    });
    t.catch(() => thumbs.delete(path));
    thumbs.set(path, t);
  }
  return t;
}
function stillCanvas(path) {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = THUMB;
  thumbOf(path).then(
    (bmp) => {
      canvas.width = bmp.width;
      canvas.height = bmp.height;
      canvas.getContext("2d").drawImage(bmp, 0, 0);
    },
    () => {
      // Navigateur sans createImageBitmap ou image illisible : l'image telle quelle.
      const img = document.createElement("img");
      img.alt = "";
      img.draggable = false;
      img.src = fileSrc(path);
      canvas.replaceWith(img);
    },
  );
  return canvas;
}

// Les sons ajoutés reçoivent une image GIPHY si une clé est réglée (une
// seule tentative par son et par lancement).
const imageTried = new Set();
let autoImageRunning = false;
async function fetchMissingImages() {
  if (autoImageRunning || !state.config.settings.giphy_key) return;
  const ids = state.config.sounds.filter((s) => !s.image && !imageTried.has(s.id)).map((s) => s.id);
  if (!ids.length) return;
  ids.forEach((id) => imageTried.add(id));
  autoImageRunning = true;
  try {
    await invoke("auto_images", { ids });
  } catch (e) {
    toast(String(e), true);
  } finally {
    autoImageRunning = false;
  }
}

// ---------- Tri et affichage ----------

// Choisis dans Réglages › Affichage, ou ici avec « Grille / Liste » et le tri.
// Un onglet peut avoir les siens : ils passent alors avant ceux de l'affichage.
const ownTab = () => (currentTab && !isSpecialTab(currentTab) ? currentTab : null);
const sortMode = () => Display.own(ownTab(), "sort");
const viewMode = () => Display.own(ownTab(), "view");
function setViewOrSort(key, value) {
  if (Display.tabOwn(ownTab(), key)) Display.setTab(ownTab(), key, value);
  else Display.set(key, value);
}

/** Durée jouée (découpe comprise) en millisecondes, ou null si inconnue. */
function playDuration(sound) {
  const total = sound.analysis?.duration_ms;
  if (total == null) return null;
  const end = Math.min(sound.end_ms ?? total, total);
  const cut = (sound.cuts ?? []).reduce((t, c) => t + Math.max(0, Math.min(c.to_ms, end) - Math.max(c.from_ms, sound.start_ms)), 0);
  const ms = Math.max(0, end - sound.start_ms - cut);
  return ms / (sound.fx?.speed ?? 1);
}

function formatDuration(ms) {
  const s = Math.round(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

function hue(color) {
  const n = parseInt(String(color).slice(1), 16);
  if (Number.isNaN(n)) return 0;
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => v / 255);
  const max = Math.max(r, g, b);
  const d = max - Math.min(r, g, b);
  if (!d) return 0;
  const h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return (h * 60 + 360) % 360;
}

function sortSounds(list) {
  const index = new Map(state.config.sounds.map((s, i) => [s.id, i]));
  const mine = (a, b) => index.get(a.id) - index.get(b.id);
  const by = {
    manual: mine,
    favorites: (a, b) => b.favorite - a.favorite || mine(a, b),
    name: (a, b) => a.name.localeCompare(b.name, "fr", { sensitivity: "base", numeric: true }),
    plays: (a, b) => (b.plays || 0) - (a.plays || 0) || mine(a, b),
    // Les sons d'avant la 0.11 n'ont pas de date : les derniers de la liste
    // sont les plus récents.
    added: (a, b) => (b.added_at || 0) - (a.added_at || 0) || mine(b, a),
    duration: (a, b) => (playDuration(a) ?? Infinity) - (playDuration(b) ?? Infinity) || mine(a, b),
    color: (a, b) => hue(a.color) - hue(b.color) || mine(a, b),
  }[sortMode()] || mine;
  return [...list].sort(by);
}

/** Le glisser-déposer ne sert qu'aux ordres choisis à la main. */
function canReorder() {
  return !isSpecialTab(currentTab) && ["manual", "favorites"].includes(sortMode());
}

function applyView() {
  const list = viewMode() === "list";
  const grid = $("#grid");
  grid.classList.toggle("list", list);
  // Petites tuiles : pas la place pour trois boutons au survol, l'étoile
  // passe dans le menu « ⋯ ».
  grid.classList.toggle("compact", Display.d.size < 130);
  $(".sg-tabs .size").hidden = list;
  $("#pad-size").value = Display.d.size;
  $("#sort").value = sortMode();
  for (const b of $$(".sg-tools .view-toggle button")) b.classList.toggle("on", (b.dataset.view === "list") === list);
}

$("#sort").addEventListener("change", (e) => setViewOrSort("sort", e.target.value));
for (const b of $$(".sg-tools .view-toggle button")) b.addEventListener("click", () => setViewOrSort("view", b.dataset.view));
applyView();

function listHeader() {
  const head = document.createElement("div");
  head.className = "list-head";
  for (const [cls, text] of [["num", "#"], ["title", "Titre"], ["key", "Raccourci"], ["dur", "Durée"], ["tools", ""]]) {
    const cell = document.createElement("span");
    cell.className = cls;
    cell.textContent = text;
    head.append(cell);
  }
  return head;
}

// Tuiles déjà construites, reprises telles quelles tant que le son n'a pas
// changé : chaque lettre tapée dans la recherche refaisait toutes les tuiles
// (plus d'un dixième de seconde par lettre avec 600 sons).
let padCache = new WeakMap();
// Une nouvelle photo de l'état apporte de nouveaux objets pour les mêmes
// sons : la tuile d'un son resté identique est reprise elle aussi. Sinon un
// favori coché ou un volume changé refaisait toute la grille.
const padById = new Map(); // id → { sig, entry }
const padSig = (sound) => JSON.stringify(sound) + (state.missing?.includes(sound.id) ? "!" : "");
/** Onglet déjà dit par l'onglet ouvert ou le groupe : pas répété sur la tuile. */
let padTabShown = false;
function padFor(sound, index) {
  let hit = padCache.get(sound);
  let sig = null;
  if (!hit) {
    sig = padSig(sound);
    const same = padById.get(sound.id);
    if (same && same.sig === sig) padCache.set(sound, (hit = same.entry));
  }
  if (hit && hit.tabShown === padTabShown && !hit.pad.querySelector(".listening")) {
    const { pad, num } = hit;
    pad.classList.remove("first-hit", "drag-over", "preparing");
    // Sortie de la grille pendant qu'elle jouait : renderPlaying ne l'a pas
    // vue s'arrêter. Si elle joue encore, on n'y touche pas (son image
    // animée repartirait du début).
    if (pad.classList.contains("playing") && !playing.some((p) => p.id === sound.id)) {
      pad.classList.remove("playing");
      pad.querySelector("img.anim")?.remove();
      pad.style.setProperty("--progress", 0);
    }
    pad.classList.toggle("selected", selection.has(sound.id));
    // Numéro de ligne (vue en liste) : la place a pu changer.
    if (num.textContent !== String(index + 1)) num.textContent = index + 1;
    return pad;
  }
  const pad = padElement(sound, index);
  const entry = { pad, num: pad.querySelector(".num"), tabShown: padTabShown };
  padCache.set(sound, entry);
  padById.set(sound.id, { sig: sig ?? padSig(sound), entry });
  return pad;
}

/** Noir ou blanc : ce qui se lit le mieux sur la couleur d'un son. */
const inks = new Map();
function inkOn(color) {
  if (!inks.has(color)) inks.set(color, /^#[0-9a-f]{6}$/i.test(color) && Display.contrast(color, "#ffffff") > Display.contrast(color, "#15171a") ? "#ffffff" : "#15171a");
  return inks.get(color);
}

function padElement(sound, index) {
  const pad = document.createElement("button");
  pad.type = "button";
  pad.className = "pad" + (selection.has(sound.id) ? " selected" : "");
  pad.dataset.id = sound.id;
  pad.style.setProperty("--pad-color", sound.color);
  pad.style.setProperty("--pad-ink", inkOn(sound.color));

  const icon = document.createElement("span");
  const emoji = sound.emoji || autoEmoji(sound.name);
  if (sound.image_still && Display.d.pic === "image") {
    // Image fixe au repos, animée pendant que le son joue (voir renderPlaying).
    icon.className = "icon image";
    icon.append(stillCanvas(sound.image_still));
  } else {
    icon.className = "icon" + (emoji ? " emoji" : " note");
    // Sans emoji : une note dans la couleur du son (des initiales se
    // répétaient : « S », « S », « S »…).
    if (emoji) icon.textContent = emoji;
    else icon.append(svgIcon("note"));
  }
  const eq = document.createElement("span");
  eq.className = "eq";
  eq.append(...[0, 1, 2, 3].map(() => document.createElement("i")));
  const name = document.createElement("span");
  name.className = "name" + (sound.name.split(/\s+/).some((w) => w.length > 12) ? " long-word" : "");
  name.textContent = sound.name;
  // Numéro, catégorie et durée : visibles seulement en liste.
  const num = document.createElement("span");
  num.className = "num";
  num.textContent = index + 1;
  const meta = document.createElement("span");
  meta.className = "meta";
  // Pas d'onglet répété quand l'onglet ouvert ou le groupe le dit déjà.
  meta.textContent = padTabShown ? "" : sound.category || "";
  const label = document.createElement("span");
  label.className = "label";
  label.append(name, meta);
  const dur = document.createElement("span");
  dur.className = "dur";
  const duration = playDuration(sound);
  dur.textContent = duration != null ? formatDuration(duration) : "";
  // Temps restant, à la place de la durée pendant que le son joue.
  const left = document.createElement("span");
  left.className = "left";
  const key = document.createElement("span");
  key.className = "key";
  if (sound.background || sound.looping) {
    const loop = document.createElement("b");
    loop.textContent = sound.background ? "♪ fond" : "↻ boucle";
    key.append(loop);
  }
  let addKey = null;
  if (sound.hotkey) {
    const kbd = document.createElement("kbd");
    // « Ctrl+2 » plutôt que « Ctrl + 2 » : tient sur les petites tuiles.
    // « ⇧ » pour Maj, comme sur la touche ; un raccourci long prend la place
    // de la durée (le compte à rebours, lui, passe avant quand le son joue).
    kbd.textContent = hotkeyLabel(sound.hotkey).replaceAll(" + ", "+").replace("Shift", "⇧");
    if (kbd.textContent.length > 6) {
      key.classList.add("long");
      // Petites tuiles : seule la dernière touche tient (« …V »).
      kbd.dataset.short = "…" + kbd.textContent.split("+").pop();
    }
    key.append(kbd);
  } else {
    // Visible au survol : poser un raccourci sans ouvrir la fiche.
    addKey = document.createElement("span");
    addKey.className = "add-key";
    addKey.textContent = "+ Raccourci";
    addKey.title = "Choisir une touche pour jouer ce son de n'importe où";
    key.append(addKey);
  }
  const edit = document.createElement("span");
  edit.className = "edit";
  edit.append(svgIcon("pencil"));
  edit.title = "Modifier";
  const more = document.createElement("span");
  more.className = "edit more";
  more.append(svgIcon("more"));
  more.title = "Plus d'actions";
  const fav = document.createElement("span");
  fav.className = "fav" + (sound.favorite ? " on" : "");
  fav.append(svgIcon("star"));
  fav.title = sound.favorite ? "Retirer des favoris" : "Épingler en haut (favori)";
  const progress = document.createElement("span");
  progress.className = "progress";
  pad.append(num, eq, icon, label, key, dur, left, fav, edit, more, progress);

  const missing = state.missing?.includes(sound.id);
  if (missing) {
    pad.classList.add("missing");
    const warn = document.createElement("span");
    warn.className = "missing-tag";
    warn.textContent = "Fichier manquant";
    key.replaceChildren(warn);
  }
  const keyHint = sound.hotkey ? `, raccourci ${hotkeyLabel(sound.hotkey)}` : "";
  pad.setAttribute("aria-label", `${sound.name}${missing ? ", fichier manquant" : ""}${keyHint}`);
  pad.title = missing ? "Le fichier de ce son a disparu : clique pour en choisir un autre" : "";
  // Nom coupé (« … ») : on le montre en entier au survol, avec le raccourci
  // que les boutons du survol cachent sur les tuiles.
  if (!missing) {
    pad.addEventListener("mouseenter", () => {
      const cut = name.scrollHeight > name.clientHeight + 1 || name.scrollWidth > name.clientWidth + 1;
      const hk = sound.hotkey && !pad.closest(".list") ? `Raccourci : ${hotkeyLabel(sound.hotkey)}` : "";
      pad.title = [cut ? sound.name : "", hk].filter(Boolean).join("\n");
    });
  }

  pad.addEventListener("click", (e) => {
    if (reorder.justDropped) return;
    if (selecting || e.ctrlKey || e.metaKey) return toggleSelected(sound.id);
    if (more.contains(e.target)) return openPadMenu(sound, more);
    if (edit.contains(e.target)) return openSoundDialog(sound);
    if (fav.contains(e.target)) return call("toggle_favorite", { id: sound.id });
    if (addKey?.contains(e.target)) return captureHotkey(sound, addKey);
    if (missing) return replaceSoundFile(sound);
    flash(sound.id);
    playSound(sound.id); // joue, ou arrête s'il est déjà en cours
  });
  pad.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    // Menu, comme partout ailleurs ; touche « menu » du clavier : sous la tuile.
    openPadMenu(sound, more, e.clientX || e.clientY ? { x: e.clientX, y: e.clientY } : null);
  });

  pad.addEventListener("pointerdown", (e) => startReorder(e, pad, sound));
  return pad;
}

/** « + Raccourci » : la prochaine touche appuyée devient le raccourci du son. */
function captureHotkey(sound, chip) {
  chip.classList.add("listening");
  chip.textContent = "Touche ?";
  toast("Appuie sur la touche du raccourci (Échap pour annuler)");
  const done = () => {
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("pointerdown", cancel, true);
    chip.classList.remove("listening");
    chip.textContent = "+ Raccourci";
  };
  const cancel = (e) => {
    if (e.target !== chip) done();
  };
  const onKey = (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") return done();
    const hk = hotkeyFromEvent(e);
    if (!hk) return; // touche de modification seule : on attend la suite
    if (blocksTyping(e)) return; // on attend une autre combinaison
    done();
    const owner = hotkeyOwner(hk, { soundId: sound.id });
    const give = (takeHotkey) =>
      call("update_sound", { sound: { ...sound, hotkey: hk }, takeHotkey }).then(
        (res) => res && toast(`« ${sound.name} » : ${hotkeyLabel(hk)}`),
      );
    if (!owner) return give(false);
    $("#toast").hidden = true; // « Appuie sur la touche » n'a plus lieu d'être
    ask(`${hotkeyLabel(hk)} est déjà pris`, `Pour l'instant, c'est le raccourci de ${owner.replace(/^le son /, "")}. Si tu le donnes à « ${sound.name} », ${owner} n'en aura plus.`, [
      { label: "Annuler", value: "no" },
      { label: "Le donner à ce son", value: "take", kind: "primary" },
    ]).then((v) => v === "take" && give(true));
  };
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("pointerdown", cancel, true);
}

/** Joue un son ; si ses effets mettent du temps à se calculer, le pad
 *  affiche « préparation… » pour montrer que le clic a bien été pris. */
async function playSound(id) {
  const padOf = () => document.querySelector(`#grid .pad[data-id="${CSS.escape(id)}"]`);
  const timer = setTimeout(() => padOf()?.classList.add("preparing"), 150);
  try {
    await call("play_sound", { id });
  } finally {
    clearTimeout(timer);
    padOf()?.classList.remove("preparing");
  }
}

async function replaceSoundFile(sound) {
  const res = await call("replace_sound_file", { id: sound.id });
  if (res) toast(`« ${sound.name} » a un nouveau fichier`);
}

// Réorganisation à la souris : on glisse un pad sur un autre. Le glisser-déposer
// HTML5 n'est pas utilisable sous Windows tant que le dépôt de fichiers est actif.
const reorder = { justDropped: false };

function startReorder(e, pad, sound) {
  if (e.button !== 0 || e.ctrlKey || e.metaKey) return;
  const x0 = e.clientX;
  const y0 = e.clientY;
  let dragging = false;
  let target = null;

  const move = (ev) => {
    if (!dragging && Math.hypot(ev.clientX - x0, ev.clientY - y0) < 8) return;
    dragging = true;
    pad.style.opacity = "0.5";
    // Sur un pad : changer l'ordre. Sur un onglet ou un titre de groupe : y ranger le son.
    let over = document.elementFromPoint(ev.clientX, ev.clientY)?.closest("[data-cat], #grid .pad");
    if (over?.classList.contains("pad") && (over === pad || !canReorder())) over = null;
    if (target && target !== over) target.classList.remove("drag-over");
    target = over;
    target?.classList.add("drag-over");
  };
  const up = (ev) => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", up);
    pad.style.opacity = "";
    target?.classList.remove("drag-over");
    // Geste interrompu par Windows (tactile, autre fenêtre) : rien n'est rangé.
    if (!dragging || ev.type === "pointercancel") return;
    // Le clic qui suit le relâchement ne doit pas jouer le son.
    reorder.justDropped = true;
    setTimeout(() => (reorder.justDropped = false), 0);
    if (target?.dataset.cat != null) {
      // Un son sélectionné emmène toute la sélection.
      const ids = selection.has(sound.id) ? [...selection] : [sound.id];
      if (selection.has(sound.id)) clearSelection();
      moveToCategory(ids, target.dataset.cat);
    } else if (target) {
      const other = soundById(target.dataset.id);
      const to = state.config.sounds.findIndex((s) => s.id === target.dataset.id);
      call("move_sound", { id: sound.id, to }).then((res) => {
        // Dans « Tous », déposé dans le groupe d'un autre onglet : il y passe.
        if (res && !currentTab && other && other.category !== sound.category) {
          moveToCategory([sound.id], other.category ?? "");
        }
      });
    }
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("pointercancel", up);
}

function flash(id) {
  if (reducedMotion()) return;
  const pad = document.querySelector(`.pad[data-id="${CSS.escape(id)}"]`);
  if (!pad) return;
  pad.classList.add("flash");
  setTimeout(() => pad.classList.remove("flash"), 250);
}

// ---------- Dialogue « Modifier le son » ----------

const dlgSound = $("#dlg-sound");
const formSound = $("form", dlgSound);

/** « Musique de fond » : toujours en boucle et jamais coupée. Décochée, les
 *  deux cases reprennent ce qu'elles étaient. */
function syncBackground(e) {
  const on = formSound.background.checked;
  for (const box of [formSound.looping, formSound.keep_playing]) {
    if (!e) delete box.dataset.before;
    else if (on) box.dataset.before = box.checked ? "1" : "";
    else if ("before" in box.dataset) box.checked = box.dataset.before === "1";
    if (on) box.checked = true;
    box.disabled = on;
  }
}
formSound.background.addEventListener("change", syncBackground);
let editing = null;
setupHotkeyInput(formSound.hotkey, () => ({ soundId: editing?.id }));
bindRangeLabels(formSound);
enterSaves(dlgSound);

function openSoundDialog(sound) {
  editing = sound;
  formSound.sound_name.value = sound.name;
  setHotkeyInput(formSound.hotkey, sound.hotkey);
  formSound.volume.value = sound.volume;
  formSound.volume.update();
  formSound.color.value = sound.color;
  markSwatch();
  formSound.category.value = sound.category ?? "";
  formSound.looping.checked = !!sound.looping;
  formSound.keep_playing.checked = !!sound.keep_playing;
  formSound.background.checked = !!sound.background;
  syncBackground();
  formSound.emoji.value = sound.emoji ?? "";
  formSound.magic_word.value = sound.magic_word ?? "";
  renderMagicWordHint();
  renderEmojiPicks();
  renderImagePreview();
  $("#image-search").hidden = true;
  $("#image-results").replaceChildren();
  $("#image-query").value = sound.name;
  setFx(sound.fx);
  // Effets repliés tant qu'il n'y en a pas : la fenêtre reste courte.
  fxBox.open = true;
  dlgSound.returnValue = "";
  dlgSound.showModal();
  openTrim(sound);
  soundAtOpen = JSON.stringify(editedSound());
}

// ---------- Image du son ----------

function renderImagePreview() {
  const box = $("#image-preview");
  box.replaceChildren();
  const current = soundById(editing.id) ?? editing;
  if (current.image) {
    const img = document.createElement("img");
    img.alt = "";
    img.src = fileSrc(current.image);
    box.append(img);
  } else {
    box.textContent = formSound.emoji.value || autoEmoji(current.name) || "🖼️";
  }
  $('[data-action="image-clear"]', dlgSound).disabled = !current.image;
}

async function imageAction(cmd, args) {
  const id = editing.id;
  try {
    render(await invoke(cmd, { id, ...args }));
    renderImagePreview();
  } catch (e) {
    toast(String(e), true);
  }
}

async function searchImages() {
  const results = $("#image-results");
  const query = $("#image-query").value.trim() || editing.name;
  results.replaceChildren();
  results.textContent = "Recherche…";
  let found = [];
  try {
    // Le nom du son tel quel : la recherche des images automatiques (nom
    // nettoyé, les plus proches d'abord) ; sinon les mots tapés.
    found = query === editing.name ? await invoke("suggest_images", { id: editing.id, name: query }) : await invoke("search_images", { query });
  } catch (e) {
    results.textContent = String(e);
    return;
  }
  results.textContent = found.length ? "" : "Aucune image trouvée : essaie d'autres mots (en anglais).";
  for (const r of found) {
    const b = document.createElement("button");
    b.type = "button";
    b.title = r.title;
    const img = document.createElement("img");
    img.alt = r.title;
    img.loading = "lazy";
    img.src = r.anim;
    b.append(img);
    b.addEventListener("click", async () => {
      b.classList.add("busy");
      await imageAction("set_sound_image", { still: r.still, anim: r.anim });
      b.classList.remove("busy");
    });
    results.append(b);
  }
}

$('[data-action="image-search"]', dlgSound).addEventListener("click", () => {
  const box = $("#image-search");
  box.hidden = !box.hidden;
  if (!box.hidden) {
    if (!state.config.settings.giphy_key) {
      $("#image-results").textContent = "Ajoute ta clé GIPHY dans les réglages (⚙ → Général) pour chercher des GIF.";
      return;
    }
    searchImages();
  }
});
$('[data-action="image-go"]', dlgSound).addEventListener("click", searchImages);
$("#image-query").addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    e.stopPropagation();
    searchImages();
  }
});
$('[data-action="image-file"]', dlgSound).addEventListener("click", () => imageAction("pick_sound_image"));
$('[data-action="image-clear"]', dlgSound).addEventListener("click", () => imageAction("clear_sound_image"));

const EMOJIS = ["😂", "🤣", "😱", "💀", "🔥", "💥", "👏", "🎉", "📯", "🥁", "🎺", "🎵", "🚨", "🐐", "🤡", "👀", "🍆", "💨", "😡", "🙏"];

/** Emojis proposés pour le champ `input` ; un second clic l'enlève. */
function emojiPicks(box, input) {
  box.replaceChildren(
    ...EMOJIS.map((e) => {
      const b = document.createElement("button");
      b.type = "button";
      b.textContent = e;
      b.classList.toggle("active", e === input.value);
      b.addEventListener("click", () => {
        input.value = input.value === e ? "" : e;
        emojiPicks(box, input);
      });
      return b;
    })
  );
}
const renderEmojiPicks = () => emojiPicks($("#emoji-picks"), formSound.emoji);
formSound.emoji.addEventListener("input", () => {
  renderEmojiPicks();
  renderImagePreview();
});

// ---------- Découpe (forme d'onde) ----------

const canvas = $("#wave");
// view : partie de l'onde affichée (zoom) ; focus : poignée réglée au clavier.
// cuts : passages enlevés au milieu ({ from, to } en ms). Poignées : "start",
// "end", ou "c<n>f" / "c<n>t" (début / fin du passage enlevé n), "c<n>m"
// (passage enlevé déplacé d'un bloc).
const trim = { duration: 0, start: 0, end: 0, cuts: [], peaks: [], drag: null, grab: 0, view: [0, 0], focus: "start" };
const MAX_ZOOM = 32;

function fmtTime(ms) {
  const s = ms / 1000;
  const t = s < 60 ? s.toFixed(2) + " s" : `${Math.floor(s / 60)} min ${(s % 60).toFixed(1).padStart(4, "0")} s`;
  return t.replace(".", ",");
}

async function openTrim(sound) {
  const box = $(".trim", dlgSound);
  trim.duration = sound.analysis?.duration_ms ?? 0;
  box.hidden = !trim.duration;
  if (!trim.duration) return resetHistory();
  trim.start = sound.start_ms ?? 0;
  trim.end = Math.min(sound.end_ms ?? trim.duration, trim.duration);
  trim.cuts = (sound.cuts ?? []).map((c) => ({ from: c.from_ms, to: c.to_ms }));
  trim.peaks = [];
  trim.view = [0, trim.duration];
  trim.focus = "start";
  resetHistory();
  drawTrim();
  try {
    trim.peaks = await invoke("get_waveform", { id: sound.id });
  } catch (e) {
    trim.peaks = [];
  }
  drawTrim();
}

function drawTrim() {
  const ctx = canvas.getContext("2d");
  // Dessin net à la taille réelle de l'onde (et de l'écran).
  const dpr = window.devicePixelRatio || 1;
  const cw = Math.round(canvas.clientWidth * dpr), chh = Math.round(canvas.clientHeight * dpr);
  if (cw > 0 && chh > 0 && (canvas.width !== cw || canvas.height !== chh)) {
    canvas.width = cw;
    canvas.height = chh;
  }
  const { width: w, height: h } = canvas;
  const u = dpr; // 1 px d'écran
  const css = getComputedStyle(document.documentElement);
  const v = (name) => css.getPropertyValue(name).trim();
  ctx.clearRect(0, 0, w, h);
  const [v0, v1] = trim.view;
  const x = (ms) => ((ms - v0) / (v1 - v0)) * w;
  const xs = x(trim.start);
  const xe = x(trim.end);
  const color = editing?.color || v("--accent");
  const pad = 8 * u; // marge en haut et en bas pour le cadre
  const mid = h / 2;

  // Forme d'onde : des barres arrondies espacées, à la couleur du son dans
  // la partie gardée, grises ailleurs et dans les passages enlevés.
  const n = trim.peaks.length;
  if (n) {
    const step = 4 * u;
    const bw = 2.5 * u;
    for (let px = 0; px < w; px += step) {
      const ms0 = v0 + (px / w) * (v1 - v0);
      const ms1 = v0 + ((px + step) / w) * (v1 - v0);
      const i0 = Math.max(0, Math.floor((ms0 / trim.duration) * n));
      const i1 = Math.min(n, Math.max(i0 + 1, Math.ceil((ms1 / trim.duration) * n)));
      let peak = 0;
      for (let k = i0; k < i1; k++) peak = Math.max(peak, trim.peaks[k] || 0);
      const bh = Math.max(2 * u, peak * (h - pad * 2 - 6 * u));
      const ms = (ms0 + ms1) / 2;
      const kept = ms >= trim.start && ms <= trim.end && !trim.cuts.some((c) => ms >= c.from && ms < c.to);
      ctx.fillStyle = kept ? color : v("--wave-off");
      ctx.beginPath();
      ctx.roundRect(px, mid - bh / 2, bw, bh, bw / 2);
      ctx.fill();
    }
  } else {
    ctx.fillStyle = v("--muted");
    ctx.font = `${13 * u}px -apple-system, "Segoe UI", sans-serif`;
    ctx.textAlign = "center";
    ctx.fillText("Chargement de la forme d'onde…", w / 2, mid + 4 * u);
    ctx.textAlign = "start";
  }

  const keyboard = document.activeElement === canvas;
  const focusRing = (which) => keyboard && trim.focus === which;

  // Passages enlevés : voile rouge léger, coins arrondis, petites poignées.
  const danger = v("--danger");
  trim.cuts.forEach((c, i) => {
    const a = x(c.from), b = x(c.to);
    if (b < 0 || a > w) return;
    ctx.save();
    ctx.globalAlpha = 0.12;
    ctx.fillStyle = danger;
    ctx.beginPath();
    ctx.roundRect(a, pad, b - a, h - pad * 2, 6 * u);
    ctx.fill();
    ctx.restore();
    for (const [hx, which] of [[a, `c${i}f`], [b, `c${i}t`]]) {
      ctx.fillStyle = danger;
      ctx.beginPath();
      ctx.roundRect(hx - 1.5 * u, pad, 3 * u, h - pad * 2, 1.5 * u);
      ctx.fill();
      // Pastille ronde au milieu, plus grosse quand elle a le focus clavier.
      const r = (focusRing(which) ? 7 : 5.5) * u;
      ctx.beginPath();
      ctx.arc(hx, mid, r, 0, Math.PI * 2);
      ctx.fillStyle = danger;
      ctx.fill();
      ctx.beginPath();
      ctx.arc(hx, mid, r - 2.5 * u, 0, Math.PI * 2);
      ctx.fillStyle = "#fff";
      ctx.fill();
    }
    if (b - a > 30 * u) {
      ctx.fillStyle = danger;
      ctx.font = `600 ${11 * u}px -apple-system, "Segoe UI", sans-serif`;
      ctx.textAlign = "center";
      ctx.fillText("enlevé", (a + b) / 2, pad + 14 * u);
      ctx.textAlign = "start";
    }
  });

  // Cadre de la partie gardée, façon découpe de vidéo : un contour à la
  // couleur d'accent et deux poignées épaisses avec un trait blanc.
  const accent = v("--accent");
  const grip = 12 * u;
  ctx.strokeStyle = accent;
  ctx.lineWidth = 2.5 * u;
  ctx.beginPath();
  ctx.roundRect(xs + grip / 2, pad / 2 + u, Math.max(0, xe - xs - grip), h - pad - 2 * u, 2 * u);
  ctx.stroke();
  for (const [hx, which, side] of [[xs, "start", 1], [xe, "end", -1]]) {
    const gx = side > 0 ? hx : hx - grip;
    ctx.fillStyle = accent;
    ctx.globalAlpha = focusRing(which) || trim.focus === which && trim.drag ? 1 : 0.92;
    ctx.beginPath();
    ctx.roundRect(gx, pad / 2, grip, h - pad, side > 0 ? [6 * u, 0, 0, 6 * u] : [0, 6 * u, 6 * u, 0]);
    ctx.fill();
    ctx.globalAlpha = 1;
    ctx.fillStyle = "#fff";
    ctx.beginPath();
    ctx.roundRect(gx + grip / 2 - 1.25 * u, mid - 9 * u, 2.5 * u, 18 * u, 1.25 * u);
    ctx.fill();
    if (focusRing(which)) {
      ctx.strokeStyle = accent;
      ctx.globalAlpha = 0.35;
      ctx.lineWidth = 4 * u;
      ctx.beginPath();
      ctx.roundRect(gx - 3 * u, pad / 2 - 3 * u, grip + 6 * u, h - pad + 6 * u, 8 * u);
      ctx.stroke();
      ctx.globalAlpha = 1;
    }
  }

  // Curseur de lecture : un trait fin et une pastille.
  const now = typeof playheadMs === "function" ? playheadMs() : null;
  if (now !== null) {
    const px = x(now);
    ctx.fillStyle = v("--text");
    ctx.beginPath();
    ctx.roundRect(px - u, pad, 2 * u, h - pad * 2, u);
    ctx.fill();
    ctx.beginPath();
    ctx.arc(px, pad, 4 * u, 0, Math.PI * 2);
    ctx.fill();
  }
  const zoom = trim.duration / (v1 - v0);
  $("#trim-info").textContent =
    (now !== null ? `▶ ${fmtTime(now)}  ·  ` : "") +
    `${fmtTime(trim.start)} → ${fmtTime(trim.end)}  ·  ${fmtTime(keptMs())}` +
    (trim.cuts.length ? `  ·  ${trim.cuts.length} passage${trim.cuts.length > 1 ? "s" : ""} enlevé${trim.cuts.length > 1 ? "s" : ""}` : "") +
    (zoom > 1.01 ? `  ·  zoom × ${Math.round(zoom)}` : "");
  zoomOutBtn.disabled = zoom <= 1.01;
  zoomInBtn.disabled = zoom >= MAX_ZOOM - 0.01;
}

// ---------- Zoom sur l'onde ----------

const zoomInBtn = $('[data-action="zoom-in"]', dlgSound);
const zoomOutBtn = $('[data-action="zoom-out"]', dlgSound);

/** Affiche `span` ms autour de `center` (en restant dans le son). */
function setWaveView(center, span) {
  span = Math.min(trim.duration, Math.max(trim.duration / MAX_ZOOM, span));
  let from = Math.max(0, center - span / 2);
  from = Math.min(from, trim.duration - span);
  trim.view = [from, from + span];
  drawTrim();
}

function zoomBy(factor, center) {
  const [v0, v1] = trim.view;
  setWaveView(center ?? (v0 + v1) / 2, (v1 - v0) / factor);
}

/** Fait défiler l'onde zoomée pour garder la poignée réglée à l'écran. */
function keepVisible(ms) {
  const [v0, v1] = trim.view;
  const span = v1 - v0;
  if (ms < v0) setWaveView(ms + span / 2 - span * 0.1, span);
  else if (ms > v1) setWaveView(ms - span / 2 + span * 0.1, span);
}

zoomInBtn.addEventListener("click", () => zoomBy(2, handleMs(trim.focus)));
zoomOutBtn.addEventListener("click", () => zoomBy(0.5));
// Ctrl + molette : zoom là où est la souris ; molette de côté ou Maj +
// molette : défilement de l'onde zoomée. La molette seule fait défiler la
// fenêtre comme d'habitude.
canvas.addEventListener(
  "wheel",
  (e) => {
    if (!trim.duration) return;
    const [v0, v1] = trim.view;
    if (e.ctrlKey) {
      e.preventDefault();
      zoomBy(e.deltaY < 0 ? 1.5 : 1 / 1.5, msAt(e));
    } else if (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
      if (v1 - v0 >= trim.duration) return;
      e.preventDefault();
      const d = (e.shiftKey ? e.deltaY : e.deltaX) || e.deltaX;
      setWaveView((v0 + v1) / 2 + (d / canvas.clientWidth) * (v1 - v0), v1 - v0);
    }
  },
  { passive: false },
);

function msAt(e) {
  const r = canvas.getBoundingClientRect();
  const ratio = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
  const [v0, v1] = trim.view;
  return Math.round(v0 + ratio * (v1 - v0));
}

const MIN_TRIM_MS = 50;

/** Durée gardée : du début à la fin, moins les passages enlevés. */
function keptMs() {
  return trim.end - trim.start - trim.cuts.reduce((t, c) => t + Math.max(0, Math.min(c.to, trim.end) - Math.max(c.from, trim.start)), 0);
}

function handleMs(id) {
  if (id === "start" || id === "end") return trim[id];
  const c = trim.cuts[parseInt(id.slice(1), 10)];
  if (!c) return trim.start;
  return id.endsWith("f") ? c.from : id.endsWith("t") ? c.to : (c.from + c.to) / 2;
}

/** Passages enlevés rangés, gardés entre le début et la fin, fusionnés
 * quand ils se touchent ; trop courts (< 20 ms) : oubliés. */
function cleanCuts() {
  const list = trim.cuts
    .map((c) => ({ from: Math.max(trim.start, Math.min(c.from, c.to)), to: Math.min(trim.end, Math.max(c.from, c.to)) }))
    .filter((c) => c.to - c.from >= 20)
    .sort((a, b) => a.from - b.from);
  const out = [];
  for (const c of list) {
    const last = out[out.length - 1];
    if (last && c.from <= last.to) last.to = Math.max(last.to, c.to);
    else out.push(c);
  }
  trim.cuts = out;
}

canvas.addEventListener("pointerdown", (e) => {
  if (!trim.duration) return;
  const ms = msAt(e);
  const [v0, v1] = trim.view;
  const px = (ms2) => ((ms2 - v0) / (v1 - v0)) * canvas.clientWidth;
  const at = px(ms);
  // Un bord de passage enlevé à moins de 8 px ; sinon un clic dedans le
  // déplace d'un bloc ; sinon la poignée de début ou de fin la plus proche.
  let pick = null;
  let best = 8;
  trim.cuts.forEach((c, i) => {
    for (const [v, id] of [[c.from, `c${i}f`], [c.to, `c${i}t`]]) {
      const d = Math.abs(px(v) - at);
      if (d <= best) [best, pick] = [d, id];
    }
  });
  if (!pick) {
    const i = trim.cuts.findIndex((c) => ms > c.from && ms < c.to);
    if (i >= 0) {
      pick = `c${i}m`;
      trim.grab = ms - trim.cuts[i].from;
    }
  }
  // Clic dans la partie gardée, loin des poignées : on écoute à partir de là.
  const near = (v) => Math.abs(px(v) - at) <= 14;
  if (!pick && ms > trim.start && ms < trim.end && !near(trim.start) && !near(trim.end)) {
    canvas.focus({ preventScroll: true });
    startPreview(ms);
    return;
  }
  trim.drag = pick ?? (Math.abs(ms - trim.start) <= Math.abs(ms - trim.end) ? "start" : "end");
  trim.focus = trim.drag.endsWith("m") ? trim.drag.slice(0, -1) + "f" : trim.drag;
  canvas.focus({ preventScroll: true });
  canvas.setPointerCapture(e.pointerId);
  if (!pick?.endsWith("m")) moveHandle(ms);
});
// Double-clic sur un passage enlevé : il revient.
canvas.addEventListener("dblclick", (e) => {
  const ms = msAt(e);
  const i = trim.cuts.findIndex((c) => ms >= c.from && ms <= c.to);
  if (i < 0) return;
  trim.cuts.splice(i, 1);
  trim.focus = "start";
  drawTrim();
  commitEdit();
});
canvas.addEventListener("pointermove", (e) => {
  if (trim.drag) return moveHandle(msAt(e));
  if (!trim.duration) return;
  // Le curseur dit ce que fera le clic : régler une poignée, déplacer un
  // passage enlevé, ou écouter d'ici.
  const ms = msAt(e);
  const [v0, v1] = trim.view;
  const px = (v) => ((v - v0) / (v1 - v0)) * canvas.clientWidth;
  const at = px(ms);
  const edges = [trim.start, trim.end, ...trim.cuts.flatMap((c) => [c.from, c.to])];
  canvas.style.cursor = edges.some((v) => Math.abs(px(v) - at) <= 14) || ms <= trim.start || ms >= trim.end
    ? "ew-resize"
    : trim.cuts.some((c) => ms > c.from && ms < c.to) ? "grab" : "pointer";
});
canvas.addEventListener("pointerup", () => {
  if (!trim.drag) return;
  trim.drag = null;
  finishCutEdit();
});

/** Après un réglage : passages enlevés remis en ordre, puis une étape d'historique. */
function finishCutEdit() {
  const focused = trim.focus.startsWith("c") ? trim.cuts[parseInt(trim.focus.slice(1), 10)] : null;
  cleanCuts();
  const i = focused ? trim.cuts.findIndex((c) => c.from <= focused.from && c.to >= focused.to) : -1;
  if (trim.focus.startsWith("c")) trim.focus = i >= 0 ? `c${i}${trim.focus.endsWith("t") ? "t" : "f"}` : "start";
  drawTrim();
  commitEdit();
}

function moveHandle(ms) {
  const id = trim.drag;
  if (id === "start") trim.start = Math.min(ms, trim.end - MIN_TRIM_MS);
  else if (id === "end") trim.end = Math.max(ms, trim.start + MIN_TRIM_MS);
  else {
    const c = trim.cuts[parseInt(id.slice(1), 10)];
    if (!c) return;
    if (id.endsWith("f")) c.from = Math.max(trim.start, Math.min(ms, c.to - 20));
    else if (id.endsWith("t")) c.to = Math.min(trim.end, Math.max(ms, c.from + 20));
    else {
      const len = c.to - c.from;
      c.from = Math.max(trim.start, Math.min(ms - trim.grab, trim.end - len));
      c.to = c.from + len;
    }
  }
  trim.start = Math.max(0, trim.start);
  trim.end = Math.min(trim.duration, trim.end);
  drawTrim();
}

// Enlève un passage au milieu : posé là où en est l'écoute, sinon au milieu
// de ce qui est affiché, puis réglé avec ses deux poignées rouges.
$('[data-action="add-cut"]', dlgSound).addEventListener("click", () => {
  if (!trim.duration) return;
  const [v0, v1] = trim.view;
  const span = Math.max(200, Math.min((v1 - v0) * 0.15, keptMs() / 3));
  const now = typeof playheadMs === "function" ? playheadMs() : null;
  const lo = Math.max(trim.start, v0), hi = Math.min(trim.end, v1);
  let from = Math.round((now ?? (lo + hi) / 2) - span / 2);
  from = Math.max(trim.start, Math.min(from, trim.end - span));
  if (keptMs() - span < MIN_TRIM_MS * 2) return toast("Le son est trop court pour en enlever un passage.");
  trim.cuts.push({ from, to: Math.round(from + span) });
  trim.focus = `c${trim.cuts.length - 1}f`;
  finishCutEdit();
  canvas.focus({ preventScroll: true });
  drawTrim();
  toast("Passage enlevé : règle-le avec les poignées rouges (double-clic dessus pour le remettre).");
});

$('[data-action="reset-trim"]', dlgSound).addEventListener("click", () => {
  trim.start = 0;
  trim.end = trim.duration;
  trim.cuts = [];
  trim.focus = "start";
  trim.view = [0, trim.duration];
  drawTrim();
  commitEdit();
});

// Flèches : la poignée choisie bouge de 0,1 s (Maj : 0,01 s). Tab ou
// Début/Fin passent d'une poignée à l'autre.
canvas.addEventListener("keydown", (e) => {
  if (!trim.duration || e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
    const step = (e.key === "ArrowLeft" ? -1 : 1) * (e.shiftKey ? 10 : 100);
    trim.drag = trim.focus;
    moveHandle(handleMs(trim.focus) + step);
    trim.drag = null;
    keepVisible(handleMs(trim.focus));
  } else if (e.key === "Home" || e.key === "End") {
    trim.focus = e.key === "Home" ? "start" : "end";
    keepVisible(trim[trim.focus]);
    drawTrim();
  } else if (e.key === "Tab" && handleOrder().indexOf(trim.focus) !== (e.shiftKey ? 0 : handleOrder().length - 1)) {
    // Tab passe d'une poignée à la suivante, dans l'ordre du son.
    const order = handleOrder();
    trim.focus = order[Math.max(0, order.indexOf(trim.focus)) + (e.shiftKey ? -1 : 1)];
    keepVisible(handleMs(trim.focus));
    drawTrim();
  } else if ((e.key === "Delete" || e.key === "Backspace") && trim.focus.startsWith("c")) {
    trim.cuts.splice(parseInt(trim.focus.slice(1), 10), 1);
    trim.focus = "start";
    drawTrim();
    commitEdit();
  } else return;
  e.preventDefault();
});
canvas.addEventListener("keyup", (e) => {
  if (e.key === "ArrowLeft" || e.key === "ArrowRight") finishCutEdit();
});

function handleOrder() {
  return ["start", ...trim.cuts.flatMap((_, i) => [`c${i}f`, `c${i}t`]), "end"];
}
canvas.addEventListener("focus", () => drawTrim());
// La fiche change de largeur : l'onde est redessinée à sa nouvelle taille.
if (window.ResizeObserver) new ResizeObserver(() => trim.duration && drawTrim()).observe(canvas);
canvas.addEventListener("blur", () => drawTrim());

// Coupe le silence au début et à la fin du passage gardé (marge de 30 ms
// avant le son, 80 ms après pour ne pas manger la fin qui s'éteint).
$('[data-action="trim-silence"]', dlgSound).addEventListener("click", () => {
  const n = trim.peaks.length;
  if (!n || !trim.duration) return;
  const per = trim.duration / n;
  const i0 = Math.floor(trim.start / per);
  const i1 = Math.min(n, Math.ceil(trim.end / per));
  const loudest = trim.peaks.slice(i0, i1).reduce((m, v) => Math.max(m, v), 0);
  const floor = Math.max(0.004, loudest * 0.03);
  let a = i0;
  while (a < i1 && trim.peaks[a] < floor) a++;
  let b = i1 - 1;
  while (b > a && trim.peaks[b] < floor) b--;
  if (a >= i1) return toast("Ce passage n'est que du silence.");
  const start = Math.max(trim.start, Math.round(a * per - 30));
  const end = Math.min(trim.end, Math.round((b + 1) * per + 80));
  if (start - trim.start < 20 && trim.end - end < 20) return toast("Pas de blanc à couper.");
  trim.start = start;
  trim.end = Math.max(end, start + MIN_TRIM_MS);
  drawTrim();
  commitEdit();
});

// Double-clic sur un curseur : retour à sa valeur normale.
dlgSound.addEventListener("dblclick", (e) => {
  const el = e.target;
  if (el.type !== "range") return;
  const normal = el.dataset.fx ? FX_DEFAULT[el.dataset.fx] : el.name === "volume" ? 1 : null;
  if (normal == null || Number(el.value) === normal) return;
  el.value = normal;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
});

const PREVIEW_ID = "__preview";
const previewBtn = $('[data-action="preview"]', dlgSound);
// Curseur de lecture : le moteur donne l'avancement ~10 fois par seconde,
// on l'interpole entre deux mises à jour pour un mouvement fluide.
const playhead = { from: 0, elapsed: 0, at: 0, active: false, frame: 0 };

previewBtn.addEventListener("click", () => {
  if (!editing) return;
  if (playhead.active) {
    invoke("stop_preview");
    return;
  }
  startPreview();
});

/** Pré-écoute du passage gardé, depuis `from` (ms dans le fichier) si donné. */
function startPreview(from) {
  playhead.fx = currentFx();
  playhead.elapsed = 0;
  playhead.at = performance.now();
  // À l'envers, le son part toujours de la fin du passage.
  playhead.from = typeof from === "number" && !playhead.fx.reverse ? Math.round(from) : trim.start;
  call("preview_sound", {
    id: editing.id,
    startMs: playhead.from,
    endMs: trim.end >= trim.duration ? null : trim.end,
    cuts: trimValues().cuts,
    volume: Number(formSound.volume.value),
    fx: playhead.fx,
  });
}

function updatePlayhead(status) {
  const p = status.find((s) => s.id === PREVIEW_ID);
  const wasActive = playhead.active;
  playhead.active = !!p && dlgSound.open;
  previewBtn.textContent = playhead.active ? "■ Arrêter" : "▶ Écouter";
  if (!playhead.active) {
    cancelAnimationFrame(playhead.frame);
    if (wasActive) drawTrim();
    return;
  }
  playhead.elapsed = p.elapsed_ms;
  playhead.at = performance.now();
  if (!wasActive) animatePlayhead();
}

/** Position dans le fichier d'origine (la vitesse et l'envers comptent). */
function playheadMs() {
  if (!playhead.active) return null;
  const fx = playhead.fx ?? FX_DEFAULT;
  let moved = (playhead.elapsed + (performance.now() - playhead.at)) * fx.speed;
  // Les passages enlevés sont sautés : le curseur saute avec.
  let ms;
  if (fx.reverse) {
    ms = trim.end - moved;
    for (const c of [...trim.cuts].reverse()) if (ms < c.to) ms -= c.to - c.from;
  } else {
    ms = (playhead.from ?? trim.start) + moved;
    for (const c of trim.cuts) if (c.to > (playhead.from ?? trim.start) && ms >= c.from) ms += c.to - Math.max(c.from, playhead.from ?? trim.start);
  }
  return Math.min(Math.max(ms, trim.start), trim.end);
}

function animatePlayhead() {
  drawTrim();
  if (playhead.active) playhead.frame = requestAnimationFrame(animatePlayhead);
}

function trimValues() {
  if (!trim.duration) return { start_ms: editing.start_ms ?? 0, end_ms: editing.end_ms ?? null, cuts: editing.cuts ?? [] };
  cleanCuts();
  return {
    start_ms: trim.start,
    end_ms: trim.end >= trim.duration ? null : trim.end,
    cuts: trim.cuts.map((c) => ({ from_ms: Math.round(c.from), to_ms: Math.round(c.to) })),
  };
}

dlgSound.addEventListener("close", () => {
  if (playhead.active) invoke("stop_preview");
  if (dlgSound.returnValue !== "save" || !editing) return;
  const sound = editedSound();
  call("update_sound", { sound, takeHotkey: !!sound.hotkey && formSound.hotkey.dataset.take === sound.hotkey });
});

/** Le son tel qu'il serait enregistré avec ce qui est affiché. */
function editedSound() {
  return {
    ...editing,
    name: formSound.sound_name.value.trim() || editing.name,
    hotkey: formSound.hotkey.dataset.hotkey || null,
    volume: Number(formSound.volume.value),
    color: formSound.color.value,
    category: formSound.category.value.trim() || null,
    looping: formSound.looping.checked,
    keep_playing: formSound.keep_playing.checked,
    background: formSound.background.checked,
    emoji: formSound.emoji.value.trim() || null,
    magic_word: formSound.magic_word.value.trim() || null,
    fx: currentFx(),
    ...trimValues(),
  };
}

// Question posée dans le style de l'appli (au lieu de la fenêtre de Windows).
// Chaque bouton dit ce qu'il fait ; Échap ou clic à côté = le premier choix
// (toujours le plus prudent). Renvoie la valeur du bouton cliqué.
function ask(title, text, buttons) {
  const dlg = $("#dlg-ask");
  $("h2", dlg).textContent = title;
  $(".ask-text", dlg).textContent = text || "";
  $(".ask-text", dlg).hidden = !text;
  const row = $(".actions", dlg);
  const safe = buttons[0].value;
  row.replaceChildren(...buttons.map((b, i) => {
    const el = document.createElement("button");
    el.type = "submit";
    el.value = b.value;
    el.textContent = b.label;
    if (b.kind) el.className = b.kind;
    if (i === 0) el.autofocus = true;
    return el;
  }));
  dlg.returnValue = "";
  return new Promise((resolve) => {
    dlg.addEventListener("close", () => resolve(dlg.returnValue || safe), { once: true });
    dlg.onclick = (e) => { if (e.target === dlg) dlg.close(safe); };
    dlg.showModal();
  });
}

// Couleur du pad : les teintes de l'appli en pastilles, la dernière pour en choisir une autre.
const SWATCHES = [["#ff6b6b", "Rouge"], ["#ffa94d", "Orange"], ["#ffd43b", "Jaune"], ["#69db7c", "Vert"], ["#38d9a9", "Menthe"], ["#4dabf7", "Bleu"], ["#748ffc", "Indigo"], ["#da77f2", "Violet"], ["#f783ac", "Rose"], ["#adb5bd", "Gris"]];
function swatchButtons(pick, current = null) {
  return SWATCHES.map(([c, name]) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "swatch" + (c === current ? " on" : "");
    b.style.background = c;
    b.title = name;
    b.setAttribute("aria-label", name);
    b.dataset.color = c;
    b.addEventListener("click", () => pick(c));
    return b;
  });
}
$("#swatches").replaceChildren(...swatchButtons((c) => { formSound.color.value = c; markSwatch(); }));
function markSwatch() {
  const v = (formSound.color.value || "").toLowerCase();
  let found = false;
  for (const b of $$("#swatches .swatch")) { const on = b.dataset.color === v; b.classList.toggle("on", on); found ||= on; }
  const other = $(".swatch-other");
  other.classList.toggle("on", !found);
  other.style.setProperty("--other", found ? "transparent" : v);
}
formSound.color.addEventListener("input", markSwatch);

// Échap ferme sans enregistrer : on demande avant de perdre des changements
// (le bouton Annuler, lui, est un choix clair et ne demande rien).
let soundAtOpen = "";
dlgSound.addEventListener("cancel", (e) => {
  if (!editing || JSON.stringify(editedSound()) === soundAtOpen) return;
  e.preventDefault();
  ask("Abandonner les modifications ?", "Ce que tu as changé sur ce son sera perdu.", [
    { label: "Continuer à modifier", value: "stay" },
    { label: "Abandonner", value: "drop", kind: "danger" },
  ]).then((v) => { if (v === "drop") dlgSound.close(); });
});

$('[data-action="delete"]', dlgSound).addEventListener("click", () => {
  if (!editing) return;
  dlgSound.close("delete");
  deleteSound(editing);
});

/** Sons présents dans le dossier de l'app mais plus dans la liste. */
async function recoverSounds() {
  const v = await ask("Remettre ces sons dans ta soundboard ?", "Ils reprennent leur nom et leur onglet quand l'appli s'en souvient, sinon ils arrivent dans l'onglet « Retrouvés ».", [
    { label: "Plus tard", value: "later" },
    { label: "Supprimer ces fichiers", value: "drop", kind: "danger" },
    { label: "Les remettre", value: "keep" },
  ]);
  if (v !== "keep" && v !== "drop") return;
  const res = await call("recover_sounds", { keep: v === "keep" });
  if (!res) return;
  const [n, snap] = res;
  render(snap);
  if (v === "keep") toast(n > 1 ? `${n} sons remis dans ta soundboard` : n ? "1 son remis dans ta soundboard" : "Aucun son lisible à remettre");
  else toast("Fichiers supprimés");
}

const deleteSound = (sound) => deleteSounds([sound]);
/** Supprime des sons ; « Annuler » les ramène tous à leur place. */
async function deleteSounds(sounds) {
  const res = await call("remove_sounds", { ids: sounds.map((s) => s.id) });
  if (!res) return;
  const what = sounds.length > 1 ? `${sounds.length} sons supprimés` : `« ${sounds[0].name} » supprimé`;
  toast(what, false, { label: "Annuler", run: () => call("restore_sound", { id: sounds[0].id }) });
}

// ---------- Effets du son ----------

const FX_DEFAULT = { speed: 1, pitch: 0, reverse: false, tone: "normal", echo: 0, fade_in_ms: 0, fade_out_ms: 0 };
const FX_PRESETS = {
  chipmunk: { pitch: 7, speed: 1.15 },
  demon: { pitch: -7 },
  slow: { speed: 0.7 },
  fast: { speed: 1.5 },
  cave: { echo: 0.6 },
  radio: { tone: "radio" },
  wall: { tone: "muffled" },
  bass: { tone: "bass" },
  reverse: { reverse: true },
};
const fxBox = $(".fx", dlgSound);
const fxInputs = [...fxBox.querySelectorAll("[data-fx]")];

function fmtFx(key, v) {
  if (key === "speed") return `× ${Number(v).toFixed(2).replace(/0$/, "").replace(".", ",")}`;
  if (key === "pitch") return v == 0 ? "normale" : `${v > 0 ? "+" : ""}${v} demi-ton${Math.abs(v) > 1 ? "s" : ""}`;
  if (key === "echo") return v == 0 ? "aucun" : Math.round(v * 100) + " %";
  return v == 0 ? "aucun" : (v / 1000).toFixed(1).replace(".", ",") + " s";
}

function currentFx() {
  const fx = { ...FX_DEFAULT };
  for (const el of fxInputs) {
    const k = el.dataset.fx;
    fx[k] = el.type === "checkbox" ? el.checked : el.tagName === "SELECT" ? el.value : Number(el.value);
  }
  return fx;
}

function setFx(fx) {
  fx = { ...FX_DEFAULT, ...(fx ?? {}) };
  for (const el of fxInputs) {
    const v = fx[el.dataset.fx];
    if (el.type === "checkbox") el.checked = !!v;
    else el.value = v;
  }
  refreshFx();
}

function refreshFx() {
  const fx = currentFx();
  for (const span of fxBox.querySelectorAll("[data-fxv]")) span.textContent = fmtFx(span.dataset.fxv, fx[span.dataset.fxv]);
  const active = [];
  for (const b of fxBox.querySelectorAll("[data-preset]")) {
    const preset = FX_PRESETS[b.dataset.preset];
    const on = Object.entries(preset).every(([k, v]) => fx[k] === v);
    b.classList.toggle("active", on);
    if (on) active.push(b.textContent.trim());
  }
  // Le bouton actif dit déjà l'effet : la ligne « Effet en cours » ne sert
  // que pour des curseurs réglés à la main (vide = masquée, voir style.css).
  const isDefault = Object.entries(FX_DEFAULT).every(([k, v]) => fx[k] === v);
  const state = $("#fx-state");
  state.textContent = isDefault || active.length ? "" : "réglages perso";
  fxBox.querySelector('[data-action="fx-reset"]').classList.toggle("active", isDefault);
  state.classList.toggle("on", !isDefault);
}

for (const el of fxInputs) {
  el.addEventListener("input", refreshFx);
  el.addEventListener("change", commitEdit);
}

fxBox.addEventListener("click", (e) => {
  const b = e.target.closest("[data-preset]");
  if (!b) return;
  const preset = FX_PRESETS[b.dataset.preset];
  const fx = currentFx();
  // Un effet actif se retire au second clic ; sinon il s'ajoute aux autres.
  const on = b.classList.contains("active");
  for (const [k, v] of Object.entries(preset)) fx[k] = on ? FX_DEFAULT[k] : v;
  setFx(fx);
  commitEdit();
});

$('[data-action="fx-reset"]', dlgSound).addEventListener("click", () => {
  setFx(FX_DEFAULT);
  commitEdit();
});

// ---------- Annuler / rétablir dans l'éditeur ----------

const editHistory = { stack: [], at: 0 };
const undoBtn = $('[data-action="undo"]', dlgSound);
const redoBtn = $('[data-action="redo"]', dlgSound);

function editState() {
  return JSON.stringify({ start: trim.start, end: trim.end, cuts: trim.cuts, volume: formSound.volume.value, fx: currentFx() });
}

function resetHistory() {
  editHistory.stack = [editState()];
  editHistory.at = 0;
  updateHistoryButtons();
}

function updateHistoryButtons() {
  undoBtn.disabled = editHistory.at <= 0;
  redoBtn.disabled = editHistory.at >= editHistory.stack.length - 1;
}

/** Enregistre l'état courant comme une étape (si quelque chose a changé). */
function commitEdit() {
  const now = editState();
  if (now === editHistory.stack[editHistory.at]) return;
  editHistory.stack.length = editHistory.at + 1;
  editHistory.stack.push(now);
  if (editHistory.stack.length > 100) editHistory.stack.shift();
  editHistory.at = editHistory.stack.length - 1;
  updateHistoryButtons();
  // La pré-écoute en cours repart avec le nouveau réglage.
  if (playhead.active) startPreview();
}

function stepHistory(delta) {
  const at = editHistory.at + delta;
  if (at < 0 || at >= editHistory.stack.length) return;
  editHistory.at = at;
  const st = JSON.parse(editHistory.stack[at]);
  trim.start = st.start;
  trim.end = st.end;
  trim.cuts = st.cuts ?? [];
  if (trim.focus.startsWith("c")) trim.focus = "start";
  formSound.volume.value = st.volume;
  formSound.volume.update();
  setFx(st.fx);
  drawTrim();
  updateHistoryButtons();
  if (playhead.active) startPreview();
}

undoBtn.addEventListener("click", () => stepHistory(-1));
redoBtn.addEventListener("click", () => stepHistory(1));
formSound.volume.addEventListener("change", commitEdit);

dlgSound.addEventListener("keydown", (e) => {
  if (!(e.ctrlKey || e.metaKey)) return;
  // Dans un champ texte, Ctrl+Z garde son rôle normal.
  const t = e.target;
  if (t.tagName === "INPUT" && !["range", "checkbox"].includes(t.type) && !t.readOnly) return;
  const key = e.key.toLowerCase();
  if (key === "z" && !e.shiftKey) stepHistory(-1);
  else if (key === "y" || (key === "z" && e.shiftKey)) stepHistory(1);
  else return;
  e.preventDefault();
});

// ---------- Dialogue « Réglages » ----------

const dlgSettings = $("#dlg-settings");
const formSettings = $("form", dlgSettings);
const SETTINGS_HOTKEYS = Object.keys(SETTING_LABELS);
for (const k of SETTINGS_HOTKEYS) setupHotkeyInput(formSettings[k], () => ({ setting: k }));
bindRangeLabels(formSettings);
enterSaves(dlgSettings);

/** « Son d'arrivée » : aucun, ou un des sons (par ordre alphabétique). */
function fillArrivalSelect(chosen) {
  const sounds = [...state.config.sounds].sort((a, b) => a.name.localeCompare(b.name, "fr"));
  formSettings.arrival_sound.replaceChildren(
    new Option("Aucun", ""),
    ...sounds.map((x) => new Option(x.emoji ? `${x.emoji} ${x.name}` : x.name, x.id)),
  );
  formSettings.arrival_sound.value = sounds.some((x) => x.id === chosen) ? chosen : "";
}

/** Relit les périphériques audio (lent sous Windows, donc seulement ici). */
async function refreshDevices() {
  try {
    render(await invoke("refresh_devices"));
  } catch {}
}

function fillDeviceSelects(chosen) {
  const d = state.devices;
  fillSelect(formSettings.monitor_device, d.outputs, chosen.monitor_device, `Par défaut (${d.default_output ?? "aucun"})`);
  fillSelect(formSettings.virtual_device, d.outputs, chosen.virtual_device, "Aucun (sons uniquement dans le casque)");
  fillSelect(formSettings.mic_device, d.inputs, chosen.mic_device, `Par défaut (${d.default_input ?? "aucun"})`);
}

// Les réglages s'ouvrent tout de suite avec la liste des périphériques déjà
// connue (tenue à jour toutes les 3 s) ; la liste fraîche, lente à obtenir
// de Windows, arrive juste après sans perdre ce qui a été choisi.
async function openSettings() {
  settingsTouched = false;
  const s = state.config.settings;
  fillDeviceSelects(s);
  formSettings.mic_enabled.checked = s.mic_enabled;
  formSettings.denoise_mode.value = !s.noise_suppression ? "off" : s.strong_denoise ? "strong" : "light";
  formSettings.voice_gate.checked = s.voice_gate;
  formSettings.gate_auto.checked = s.gate_auto ?? true;
  formSettings.far_voices.value = s.far_voices ?? "normal";
  formSettings.voice_leveler.checked = s.voice_leveler ?? true;
  updateGateRows();
  for (const k of ["mic_volume", "master_volume", "monitor_volume", "gate_threshold"]) {
    formSettings[k].value = s[k];
    formSettings[k].update();
  }
  formSettings.stop_previous.checked = s.stop_previous;
  formSettings.normalize.checked = s.normalize;
  formSettings.loudness_target.value = String(nearestTarget(s.loudness_target));
  formSettings.launch_at_startup.checked = s.launch_at_startup;
  formSettings.close_to_tray.checked = s.close_to_tray;
  for (const k of SETTINGS_HOTKEYS) setHotkeyInput(formSettings[k], s[k]);
  fillArrivalSelect(s.arrival_sound);
  formSettings.magic_words.checked = !!s.magic_words;
  formSettings.listen_for_images.checked = !!s.listen_for_images;
  formSettings.keys_free_in_games.checked = !!s.keys_free_in_games;
  invoke("magic_status").then(renderMagicStatus).catch(() => {});
  formSettings.phone_enabled.checked = s.phone_enabled;
  formSettings.phone_port.value = s.phone_port;
  renderPhoneInfo();
  formSettings.voice_effect.value = s.voice_effect ?? "none";
  formSettings.voice_eq.value = s.voice_eq ?? "natural";
  $("#calib").hidden = true;
  formSettings.freesound_key.value = s.freesound_key ?? "";
  formSettings.giphy_key.value = s.giphy_key ?? "";
  fillFriendsSettings(s);
  updateNormalizeRow();
  dlgSettings.returnValue = "";
  dlgSettings.showModal();
  startMeter();
  invoke("refresh_devices").then((snap) => {
    // Rien de neuf : pas besoin de redessiner toute la grille derrière.
    if (JSON.stringify(snap.devices) === JSON.stringify(state.devices)) return;
    render(snap);
    if (!dlgSettings.open) return;
    const f = formSettings;
    fillDeviceSelects({
      monitor_device: f.monitor_device.value || null,
      virtual_device: f.virtual_device.value || null,
      mic_device: f.mic_device.value || null,
    });
  }).catch(() => {});
}

function nearestTarget(v) {
  const options = [-31, -28, -25];
  return options.reduce((best, o) => (Math.abs(o - v) < Math.abs(best - v) ? o : best), -28);
}

// Réglages avancés : cachés par défaut, le choix est gardé sur ce PC.
const advToggle = $('[data-action="advanced"]', dlgSettings);
function applyAdvanced(on) {
  dlgSettings.classList.toggle("show-advanced", on);
  advToggle.checked = on;
}
try { applyAdvanced(localStorage.getItem("soundboard.advanced") === "1"); } catch { applyAdvanced(false); }
advToggle.addEventListener("change", () => {
  applyAdvanced(advToggle.checked);
  try { localStorage.setItem("soundboard.advanced", advToggle.checked ? "1" : "0"); } catch {}
});

// Onglets des réglages (le dernier ouvert est retenu).
function showSettingsTab(tab) {
  for (const b of $$(".set-nav [data-tab]", dlgSettings)) b.classList.toggle("on", b.dataset.tab === tab);
  for (const p of $$("[data-pane]", dlgSettings)) p.hidden = p.dataset.pane !== tab;
  try { localStorage.setItem("soundboard.settingsTab", tab); } catch {}
}
for (const b of $$(".set-nav [data-tab]", dlgSettings)) {
  b.addEventListener("click", () => {
    setSearch.value = "";
    renderSettingSearch();
    showSettingsTab(b.dataset.tab);
  });
}
// « Affichage » s'ouvre à côté des sons : la fenêtre des réglages se ferme, en
// gardant ce qui vient d'y être changé.
let settingsTouched = false;
for (const type of ["input", "change"]) dlgSettings.addEventListener(type, (e) => (settingsTouched ||= !!e.target.name));
$('[data-action="display-page"]', dlgSettings).addEventListener("click", () => {
  dlgSettings.close(settingsTouched ? "save" : "go");
  openDisplay();
});
try { showSettingsTab(localStorage.getItem("soundboard.settingsTab") || "sound"); } catch {}

// ---------- Chercher un réglage ----------

const setSearch = $("#set-search");
const setResults = $("#set-results");
// Mots qu'on tape sans qu'ils soient écrits dans le réglage.
const SETTING_WORDS = {
  monitor_device: "casque écouteurs haut-parleur périphérique",
  virtual_device: "vb-cable cable micro virtuel",
  master_volume: "fort faible",
  monitor_volume: "fort faible écouteurs",
  duck_enabled: "ducking baisse automatique",
  voice_effect: "robot aigu grave écho modifier voix",
  denoise_mode: "bruit clavier souris ventilateur",
  voice_gate: "gate silence couper",
  stop_hotkey: "stop pause couper les sons",
  bleep_hotkey: "biper gros mot",
  app_share_hotkey: "spotify musique partager appli couper",
  room_accept: "salon amis autoriser",
  clips_mode: "vidéo image gif meme",
  clips_place: "extrait vidéo place coin position écran haut bas gauche droite",
  clips_size: "extrait vidéo taille grand petit agrandir",
  phone_enabled: "télécommande android qr code wifi mobile",
  launch_at_startup: "démarrer windows ouverture",
  close_to_tray: "croix fermer quitter",
};

/** Tous les réglages : leur nom, leur rubrique et le texte où chercher. */
function settingEntries() {
  return $$("[data-pane] .set-row, [data-pane] .set-field, [data-pane] .set-card > .hint a", dlgSettings).flatMap((el) => {
    const pane = el.closest("[data-pane]");
    const control = el.matches("a") ? el : $("input, select, button", el);
    if (el.closest("[hidden]:not([data-pane])")) return [];
    // Le nom sans sa valeur (« 80 % ») ni le contenu des listes.
    const own = [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent).join(" ");
    const label = ($(".txt b", el)?.textContent ?? (el.matches("a") ? el.textContent : own)).replace(/\s+/g, " ").trim();
    if (!label) return [];
    let head = el.closest(".set-card") ?? el;
    while (head && head.tagName !== "H3") head = head.previousElementSibling;
    const tab = $(`.set-nav [data-tab="${pane.dataset.pane}"]`, dlgSettings).textContent.trim();
    const section = head?.textContent.trim() ?? "";
    const words = SETTING_WORDS[control?.name || ""] ?? "";
    const options = $$("option", el).length < 12 ? $$("option", el).map((o) => o.textContent).join(" ") : "";
    return [{ el, control, label, tab: pane.dataset.pane, where: section && section !== tab ? `${tab} › ${section}` : tab, name: fold(label), text: fold([label, $("small", el)?.textContent, section, tab, words, options].join(" ")) }];
  });
}

function renderSettingSearch() {
  const q = fold(setSearch.value.trim());
  dlgSettings.classList.toggle("searching", !!q);
  setResults.hidden = !q;
  if (!q) return setResults.replaceChildren();
  const words = q.split(/\s+/);
  const hits = [...settingEntries(), ...displayEntries()]
    .filter((s) => words.every((w) => s.text.includes(w)))
    // D'abord ceux dont le nom contient ce qu'on tape.
    .sort((a, b) => words.every((w) => b.name.includes(w)) - words.every((w) => a.name.includes(w)));
  const rows = hits.map((s) => {
    const b = document.createElement("button");
    b.type = "button";
    const name = document.createElement("b");
    name.textContent = s.label;
    const where = document.createElement("small");
    where.textContent = s.where;
    b.append(name, where);
    b.addEventListener("click", () => (s.run ?? goToSetting)(s));
    return b;
  });
  if (!rows.length) {
    const none = document.createElement("p");
    none.className = "hint";
    none.textContent = `Aucun réglage pour « ${setSearch.value.trim()} ».`;
    rows.push(none);
  }
  setResults.replaceChildren(...rows);
}

/** Ouvre la bonne rubrique, montre le réglage et le fait remarquer. */
function goToSetting({ el, control, tab }) {
  setSearch.value = "";
  renderSettingSearch();
  if (el.closest(".advanced")) applyAdvanced(true);
  showSettingsTab(tab);
  el.scrollIntoView({ block: "center" });
  // Pas les champs de raccourci : ils prendraient la prochaine touche.
  if (control && !control.classList.contains("hotkey")) control.focus({ preventScroll: true });
  el.classList.remove("found");
  void el.offsetWidth; // relance l'animation
  el.classList.add("found");
  setTimeout(() => el.classList.remove("found"), 2000);
}

// ---------- Aide et liste des fonctions ----------
// Deux rubriques des réglages : « Aide » répond aux questions courantes,
// « Fonctions » liste tout ce que l'appli sait faire, avec un bouton qui y mène.

/** Ferme les réglages (sans enregistrer, comme « Annuler ») puis ouvre l'endroit. */
const leaveSettings = (run) => () => {
  dlgSettings.close("go");
  run();
};
/** Montre un réglage précis, ou à défaut sa rubrique. */
const seeSetting = (tab, label) => () => {
  const found = label && settingEntries().find((s) => s.tab === tab && s.label === label);
  if (found) goToSetting(found);
  else showSettingsTab(tab);
};
const OPEN = "Ouvrir";
const SEE = "Voir le réglage";
const FEATURES = [
  ["Jouer des sons", [
    ["Jouer un son", "Clique sa tuile, ou appuie sur son raccourci, même en plein jeu. Un deuxième clic l'arrête."],
    ["Tout arrêter", "Le bouton « Tout arrêter » de la barre du bas, ou la touche choisie dans Raccourcis.", SEE, seeSetting("keys", "Tout arrêter")],
    ["Écouter un son sans l'envoyer dans Discord", "Clic droit sur le son, puis « Écouter dans mon casque »."],
    ["Volume dans Discord", "Le curseur de la barre du bas règle le volume de tous les sons chez tes potes, tout de suite."],
    ["Volume d'un seul son", "Clic droit sur le son : le curseur change son volume, et tu l'entends en direct."],
    ["Jouer en boucle, musique de fond", "Dans la fiche du son (clic droit, « Modifier… ») : « Jouer en boucle » et « Ne jamais être coupé par les autres sons »."],
    ["Un son au hasard", "Bouton « ⋯ » de la barre du bas, ou un raccourci.", SEE, seeSetting("keys", "Son au hasard")],
    ["Mode Surprise", "Des sons partent tout seuls de temps en temps, parmi ceux que tu choisis.", OPEN, leaveSettings(() => openSurprise())],
    ["Sons programmés", "Un son part tout seul à l'heure que tu choisis.", OPEN, leaveSettings(() => openSchedule())],
    ["Rejouer les 30 dernières secondes", "Fait un son de ce qui vient de se dire : ta voix, tes sons et tes potes. Bouton « ⋯ » du bas ou raccourci.", SEE, seeSetting("sound", "Garder les 30 dernières secondes")],
    ["Son d'arrivée", "Un son joué quand tu arrives dans un salon Discord : clic droit sur le son, « Jouer en arrivant dans Discord ».", SEE, seeSetting("sound", "Son d'arrivée")],
  ]],
  ["Ajouter des sons", [
    ["Des fichiers", "« Ajouter » en haut, ou glisse des MP3, WAV, OGG… dans la fenêtre.", OPEN, leaveSettings(() => addFiles("pick_sounds"))],
    ["Depuis un lien", "YouTube, TikTok, Instagram, X ou Spotify : copie le lien puis Ctrl+V dans la fenêtre, ou « Ajouter », « Un lien ».", OPEN, leaveSettings(() => addMenuItems()[1].click())],
    ["Chercher en ligne", "Des milliers de sons prêts à jouer, à écouter avant de les ajouter.", OPEN, leaveSettings(() => $("#btn-online").click())],
    ["Enregistrer avec le micro", "Ta voix, une minute au plus, à découper ensuite.", OPEN, leaveSettings(() => $("#btn-record").click())],
    ["Texte lu à voix haute", "Tape une phrase : une voix de Windows la lit, tout de suite ou gardée en son.", OPEN, leaveSettings(() => $("#btn-tts").click())],
    ["Importer un pack", "Un fichier .zip de sons donné par un pote.", OPEN, leaveSettings(() => $("#btn-import").click())],
    ["Suivre le pack d'un pote", "Colle son lien : ses nouveaux sons arrivent tout seuls dans un onglet à son nom.", OPEN, leaveSettings(() => $("#btn-follow").click())],
    ["Images automatiques", "Chaque son reçoit un emoji d'après son nom, et un GIF qui lui ressemble si tu as mis ta clé GIPHY gratuite. Un son ajouté par lien prend l'image de la vidéo. « Refaire » relance la recherche pour celles trouvées toutes seules.", SEE, seeSetting("general", "Illustrer les sons sans image")],
    ["Écouter les paroles des sons", "Quand le nom ne suffit pas, l'appli écoute ce qui est dit dans le son pour lui trouver un GIF. Éteint au départ.", SEE, seeSetting("general", "Écouter les paroles des sons")],
  ]],
  ["Ranger et retrouver", [
    ["Chercher", "Tape n'importe où dans la fenêtre. Entrée joue le premier son trouvé. La barre trouve aussi les actions (« lien », « micro », « stat »…)."],
    ["Onglets", "« + Onglet » crée un onglet. Glisse un son dessus pour l'y ranger. Clic droit sur un onglet pour son nom, son emoji et sa couleur.", "Nouvel onglet", leaveSettings(() => openTabDialog("new"))],
    ["Onglets dans une barre à gauche", "En colonne sur le côté, avec leur nom en entier. Glisse son bord droit pour changer sa largeur.", SEE, leaveSettings(() => openDisplay("pos"))],
    ["Favoris, Récents, Les plus joués, Avec raccourci", "Les premiers onglets, toujours là. L'étoile d'un son le met dans les favoris."],
    ["Grille ou liste, tri, taille des tuiles", "À droite des onglets. La taille des tuiles est dans le « ⋯ » juste à côté."],
    ["Plusieurs sons d'un coup", "Ctrl + clic sur les sons, puis favori, couleur, volume, onglet, export ou suppression en une fois.", "Sélectionner", leaveSettings(() => $("#btn-select").click())],
    ["Changer l'ordre", "Glisse une tuile sur une autre (avec le tri « Mon ordre »)."],
    ["Statistiques et tri", "Tes sons les plus joués, et ceux jamais joués à supprimer d'un coup.", OPEN, leaveSettings(() => openStats())],
    ["Enlever les sons en double", "Garde un seul exemplaire de chaque son. Aussi dans le « ⋯ » de la barre du bas quand il y en a.", "Chercher", leaveSettings(() => removeDuplicates())],
    ["Annuler une suppression", "Juste après avoir supprimé, le message en bas propose « Annuler »."],
  ]],
  ["Modifier un son", [
    ["La fiche du son", "Clic droit, « Modifier… » : nom, emoji, image, couleur, onglet, raccourci, volume et effets. « Enregistrer » garde, « Annuler » oublie."],
    ["Découper", "Dans la fiche : glisse les deux poignées pour couper le début et la fin, ou enlève un passage au milieu."],
    ["Changer l'image", "Clic droit, « Changer d'image… » : neuf GIF proches du nom, un clic suffit (avec ta clé GIPHY gratuite). Une image de ton PC se choisit dans la fiche."],
    ["Donner un raccourci", "Clic droit sur le son, « Choisir un raccourci », puis appuie sur la touche. Le pavé numérique évite les conflits avec les jeux."],
  ]],
  ["Ta voix et ton micro", [
    ["Couper mon micro", "Le bouton « Micro » de la barre du bas, ou un raccourci. Tes sons passent toujours.", SEE, seeSetting("keys", "Couper / rallumer mon micro")],
    ["Réduction des bruits", "Enlève le clavier, la souris et le ventilateur de ta voix.", SEE, seeSetting("mic", "Réduction des bruits")],
    ["Tester et calibrer ma voix", "L'appli écoute ta voix et règle le micro toute seule.", SEE, seeSetting("mic", "Tester et calibrer ma voix")],
    ["Effet sur ta voix", "Robot, aiguë, grave ou écho.", SEE, seeSetting("mic", "Effet sur ta voix")],
    ["Mot magique", "Dis un mot au micro et son son part tout seul.", SEE, seeSetting("mic", "🪄 Lancer un son en disant son mot magique")],
    ["Bip de censure", "Tant que la touche est tenue, ta voix est remplacée par un bip.", SEE, seeSetting("keys", "Bip de censure")],
  ]],
  ["Discord", [
    ["Vérifier que Discord t'entend", "En bas à droite : « Discord prêt », ou « Discord n'entend rien » avec le bouton « Réparer »."],
    ["Diagnostic", "Vérifie VB-Cable, le micro, Discord et les raccourcis, et dit quoi régler.", "Lancer", () => openDiagnostics()],
    ["Assistant de configuration", "« Tout préparer » installe VB-Cable et règle ton micro pour Discord en un clic, puis vérifie avec toi.", OPEN, () => $('[data-action="wizard"]', dlgSettings).click()],
    ["Écouter comme Discord", "Tu entends dans ton casque ce que tes potes reçoivent.", SEE, seeSetting("sound", "🎧 Écouter comme Discord")],
    ["Partager une appli", "Le son de Spotify ou d'un jeu part dans le salon Discord, avec son volume et son niveau automatique. Bouton « ⋯ » de la barre du bas.", OPEN, leaveSettings(() => $("#share-pill").click())],
    ["Laisser les touches au jeu", "Dans un jeu en plein écran, tes raccourcis ne lancent plus de son et la touche sert au jeu.", SEE, seeSetting("keys", "Dans un jeu, laisser les touches au jeu")],
  ]],
  ["Avec tes potes", [
    ["Salon entre potes", "Le même code pour tout le monde. « Copier l'invitation » donne un message à coller dans Discord.", SEE, seeSetting("friends")],
    ["Jouer un son chez un pote", "Le bouton du salon, dans la barre du bas, choisit chez qui tes sons sont joués."],
    ["Envoyer un extrait", "Un GIF, une image ou une vidéo sur l'écran de tes potes. Tu peux coller une capture d'écran (Ctrl+V) ou glisser un fichier. Pour une vidéo, choisis le passage, et enlève un morceau au milieu si tu veux.", OPEN, leaveSettings(() => openClipDialog())],
    ["Place et taille des extraits reçus", "Choisis le coin de l'écran et la taille. « Essayer » montre le résultat tout de suite.", SEE, seeSetting("friends", "Où et en quelle taille")],
    ["Donner un son à un pote", "Clic droit sur le son, « Partager à un pote… » : il l'ajoute en un clic."],
    ["Exporter un pack", "Les sons de l'onglet dans un .zip : « ⋯ » à droite des onglets, « Exporter »."],
    ["Partager un onglet par lien", "Tes potes reçoivent tes nouveaux sons tout seuls. Ouvre l'onglet, puis « ⋯ » à droite des onglets.", SEE, seeSetting("friends", "Onglets que je partage")],
    ["Volume de chaque pote", "Règle à quel point tu entends les sons de chacun.", SEE, seeSetting("friends", "Volume de chaque pote")],
    ["Baisser les sons quand un pote parle", "Tes sons se font discrets le temps qu'il parle.", SEE, seeSetting("sound", "Baisser les sons quand un pote parle")],
    ["Ne pas déranger", "Les sons et les extraits des potes attendent. Bouton « ⋯ » de la barre du bas."],
  ]],
  ["Téléphone", [
    ["Jouer les sons depuis mon téléphone", "Scanne le QR code, sur le même Wi-Fi. Une appli Android garde aussi tes sons dans le téléphone.", SEE, seeSetting("remote", "Jouer les sons depuis mon téléphone")],
    ["Modifier un son depuis l'appli Android", "Appui long sur un son : le couper au doigt, régler son volume et ses effets, l'écouter sur le téléphone, puis « Enregistrer ». Le PC doit être allumé."],
    ["Envoyer une vidéo depuis le téléphone", "Choisis le passage au doigt sur la barre de temps, et regarde-le avant d'envoyer."],
  ]],
  ["L'appli", [
    ["Changer l'affichage", "Six thèmes, ta couleur, une image de fond, la taille du texte, la forme des cartes et ce qui reste visible. Chaque changement se voit tout de suite et s'annule.", OPEN, leaveSettings(() => openDisplay())],
    ["Plusieurs affichages", "« Normal », « Jeu », « Rangement » ou les tiens : passe de l'un à l'autre en un clic en haut de la fenêtre, exporte-les ou donne-les à un pote.", OPEN, leaveSettings(() => openDisplay())],
    ["Taille de toute la fenêtre", "Ctrl + et Ctrl -, et Ctrl 0 pour revenir à 100 %.", SEE, leaveSettings(() => openDisplay("zoom"))],
    ["Démarrer avec Windows, rester près de l'horloge", "Les raccourcis marchent fenêtre fermée. Clic droit sur l'icône près de l'horloge pour quitter vraiment.", SEE, seeSetting("general", "Lancer au démarrage de Windows")],
    ["Sauvegarder et restaurer", "Tous tes sons et réglages dans un seul fichier, pour changer de PC.", SEE, seeSetting("general", "Sauvegarder toute ma soundboard")],
    ["Mises à jour", "Un bandeau apparaît quand une version sort. « Quoi de neuf » montre ce qui a changé.", "Quoi de neuf", () => showNews(state.version, false)],
    ["Raccourcis de la fenêtre", "Ctrl+F, Ctrl+O, F2, flèches… la liste complète.", SEE, seeSetting("keys", "Chercher un son")],
  ]],
];
const HELP = [
  ["Pour commencer", [
    ["Comment régler Discord ?", "« Tout préparer », dans l'assistant, installe VB-Cable et règle ton micro. Réponds « Oui » quand Windows demande l'autorisation. S'il faut redémarrer, l'appli se rouvre toute seule et finit.", "Ouvrir l'assistant", () => $('[data-action="wizard"]', dlgSettings).click()],
    ["Comment ajouter un son ?", "Clique « Ajouter » en haut et choisis des fichiers, un lien ou la recherche en ligne. Tu peux aussi glisser des fichiers dans la fenêtre, ou copier un lien YouTube et faire Ctrl+V.", "Chercher un son en ligne", leaveSettings(() => $("#btn-online").click())],
    ["Comment lancer un son avec une touche ?", "Clic droit sur le son, « Choisir un raccourci », puis appuie sur la touche voulue. Elle marche même quand un jeu est devant. Le pavé numérique évite de gêner tes jeux."],
    ["Comment ranger mes sons ?", "Crée un onglet avec « + Onglet », puis glisse tes sons dessus. Pour en ranger plusieurs, Ctrl + clic sur chacun puis « Ranger dans »."],
    ["Comment jouer des sons avec mes potes ?", "Dans Réglages, Potes, donnez-vous le même code de salon. « Copier l'invitation » prépare un message à leur envoyer.", "Voir le salon", seeSetting("friends")],
    ["Où sont passés les boutons de l'ancienne version ?", "Ajouter, Envoyer et Réglages sont en haut. Le micro, le volume, « Tout arrêter » et l'état de Discord sont dans la barre du bas. Le reste est dans son « ⋯ ». La liste complète est dans « Fonctions ».", "Voir les fonctions", () => showSettingsTab("features")],
  ]],
  ["En cas de souci", [
    ["Mes potes n'entendent pas mes sons", "Regarde en bas à droite. Si c'est écrit « Discord n'entend rien », clique « Réparer ». Dans Discord, le micro doit être « CABLE Output ». Le diagnostic vérifie tout et dit quoi régler.", "Lancer le diagnostic", () => openDiagnostics()],
    ["Mes potes n'entendent plus ma voix", "Vérifie que le bouton « Micro » de la barre du bas n'est pas coupé, et que « Envoyer ma voix dans Discord avec les sons » est coché.", SEE, seeSetting("mic", "Envoyer ma voix dans Discord avec les sons")],
    ["Un raccourci ne marche pas dans un jeu", "Si le jeu tourne en administrateur, l'appli te propose de se relancer en administrateur : accepte. Regarde aussi si « Dans un jeu, laisser les touches au jeu » est coché.", SEE, seeSetting("keys", "Dans un jeu, laisser les touches au jeu")],
    ["Mes sons sont trop forts ou trop faibles", "Pour tous les sons : le curseur « Volume dans Discord » en bas. Pour un seul : clic droit dessus. « Égaliser le volume des sons » met tous les sons au même niveau.", SEE, seeSetting("sound", "Égaliser le volume des sons")],
    ["La musique que je partage est trop faible", "Pendant le partage, clique sur sa pastille en bas : « Niveau automatique » la remonte toute seule, et le curseur va jusqu'à 200 %."],
    ["Les extraits de mes potes cachent mon jeu", "Change leur place et leur taille, et clique « Essayer » pour voir. Tu peux aussi demander à les accepter un par un, ou les refuser.", SEE, seeSetting("friends", "Où et en quelle taille")],
    ["J'ai des sons en double", "L'appli garde un seul exemplaire de chacun. Un pack ouvert deux fois ne crée plus de doublons.", "Chercher les doublons", leaveSettings(() => removeDuplicates())],
    ["VB-Cable ne s'installe pas", "Redémarre d'abord ton PC. S'il manque toujours, rouvre l'assistant : « Ouvrir l'installeur » montre la fenêtre officielle, puis clique sur Install Driver.", "Ouvrir l'assistant", () => $('[data-action="wizard"]', dlgSettings).click()],
    ["Un lien ne s'ajoute pas", "La vidéo est peut-être privée, retirée, ou dure plus de 20 minutes. Réessaie une fois : l'outil de téléchargement se met à jour tout seul."],
    ["La mise à jour ne s'installe pas", "Quitte vraiment l'appli (clic droit sur son icône près de l'horloge, « Quitter »), puis relance-la et refais « Mettre à jour »."],
    ["Je veux tout vérifier d'un coup", "Le diagnostic contrôle VB-Cable, le micro, Discord et les raccourcis. Son bouton « Copier le rapport » donne un texte à envoyer pour demander de l'aide.", "Lancer le diagnostic", () => openDiagnostics()],
  ]],
];
function renderHelpPanes() {
  const row = ([name, how, label, run]) => {
    const r = el("div", { className: "set-row" }, el("span", { className: "txt" }, el("b", {}, name), el("small", {}, how)));
    if (run) {
      const b = el("button", { type: "button" }, label);
      b.addEventListener("click", run);
      r.append(b);
    }
    return r;
  };
  // Fonctions : un champ pour filtrer, puis une carte par thème.
  const filter = el("input", { type: "search", id: "feat-filter", placeholder: "Chercher une fonction", autocomplete: "off" });
  filter.setAttribute("aria-label", "Chercher une fonction");
  const none = el("p", { className: "hint", hidden: true }, "Aucune fonction ne correspond. Essaie un autre mot.");
  const groups = FEATURES.map(([title, items]) => {
    const rows = items.map((it) => ({ node: row(it), text: fold(it[0] + " " + it[1]) }));
    const head = el("h3", {}, title);
    const card = el("div", { className: "set-card" }, ...rows.map((r) => r.node));
    return { head, card, rows };
  });
  filter.addEventListener("input", () => {
    const words = fold(filter.value.trim()).split(/\s+/).filter(Boolean);
    let shown = 0;
    for (const g of groups) {
      let any = false;
      for (const r of g.rows) {
        r.node.hidden = !words.every((w) => r.text.includes(w));
        any ||= !r.node.hidden;
      }
      g.head.hidden = g.card.hidden = !any;
      shown += any;
    }
    none.hidden = shown > 0;
  });
  // Entrée ne doit pas enregistrer les réglages ; Échap vide d'abord le champ.
  filter.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" && !(e.key === "Escape" && filter.value)) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      filter.value = "";
      filter.dispatchEvent(new Event("input"));
    }
  });
  // Rouverts, les réglages montrent de nouveau toute la liste.
  dlgSettings.addEventListener("close", () => {
    if (!filter.value) return;
    filter.value = "";
    filter.dispatchEvent(new Event("input"));
  });
  const count = FEATURES.reduce((n, [, items]) => n + items.length, 0);
  $('[data-pane="features"]', dlgSettings).replaceChildren(
    el("p", { className: "help-lead" }, `Tout ce que la soundboard sait faire, en ${count} lignes. Un bouton t'emmène au bon endroit.`),
    el("label", { className: "feat-filter" }, svgIcon("search"), filter),
    none,
    ...groups.flatMap((g) => [g.head, g.card]),
  );
  // Aide : des questions qui se déplient.
  $('[data-pane="help"]', dlgSettings).replaceChildren(
    el("p", { className: "help-lead" }, "Clique une question pour voir la réponse."),
    ...HELP.flatMap(([title, items]) => [
      el("h3", {}, title),
      el("div", { className: "set-card help-card" }, ...items.map(([q, a, label, run]) => {
        const answer = el("div", { className: "help-a" }, el("p", {}, a));
        if (run) {
          const b = el("button", { type: "button" }, label);
          b.addEventListener("click", run);
          answer.append(b);
        }
        return el("details", { className: "help-q" }, el("summary", {}, q), answer);
      })),
    ]),
  );
}
renderHelpPanes();

setSearch.addEventListener("input", renderSettingSearch);
setSearch.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    // Entrée ouvre le premier trouvé, sans enregistrer les réglages.
    e.preventDefault();
    e.stopPropagation();
    $("button", setResults)?.click();
  } else if (e.key === "Escape" && setSearch.value) {
    e.preventDefault();
    e.stopPropagation();
    setSearch.value = "";
    renderSettingSearch();
  }
});
dlgSettings.addEventListener("close", () => {
  setSearch.value = "";
  renderSettingSearch();
});

// Le volume ne se règle plus quand l'égalisation est coupée.
function updateNormalizeRow() {
  formSettings.loudness_target.disabled = !formSettings.normalize.checked;
}
formSettings.normalize.addEventListener("change", updateNormalizeRow);

// Indicateur du micro : le moteur envoie le niveau tant que les réglages sont ouverts.
const meter = $("#mic-meter");

function startMeter() {
  updateThresholdMark();
  $("[data-level]", meter).style.width = "0%";
  $("[data-voice]", meter).style.width = "0%";
  const s = state.config.settings;
  $("[data-state]", meter).textContent = s.mic_enabled
    ? "Parle pour tester ton micro…"
    : "Ta voix n'est pas envoyée (« Envoyer ma voix » est désactivé).";
  meter.classList.remove("open", "closed");
  invoke("set_meter", { on: true });
}

function updateThresholdMark() {
  $("[data-threshold]", meter).style.left = formSettings.gate_threshold.value * 100 + "%";
  $("[data-threshold]", meter).hidden = formSettings.gate_auto.checked;
}

// En automatique, le seuil ne sert plus : la porte suit le bruit de la pièce.
function updateGateRows() {
  const on = formSettings.voice_gate.checked;
  formSettings.gate_auto.disabled = !on;
  formSettings.far_voices.disabled = !on;
  formSettings.gate_threshold.disabled = !on || formSettings.gate_auto.checked;
  updateThresholdMark();
}
formSettings.voice_gate.addEventListener("change", updateGateRows);
formSettings.gate_auto.addEventListener("change", updateGateRows);
formSettings.gate_threshold.addEventListener("input", updateThresholdMark);

listen("mic-level", ({ payload: m }) => {
  if (!dlgSettings.open) return;
  $("[data-level]", meter).style.width = m.level * 100 + "%";
  $("[data-voice]", meter).style.width = m.voice * 100 + "%";
  meter.classList.toggle("open", m.open);
  meter.classList.toggle("closed", !m.open);
  $("[data-state]", meter).textContent = state.mic_muted
    ? "🔇 Micro coupé par le raccourci"
    : m.open
      ? "● Ta voix passe"
      : formSettings.gate_auto.checked
        ? "○ Micro fermé : bruit de fond ignoré automatiquement"
        : "○ Micro fermé (pas de voix détectée)";
});

// QR code de la page du téléphone (seulement quand c'est activé et enregistré).
async function renderPhoneInfo() {
  const box = $("#phone-info");
  box.hidden = true;
  if (!state.config.settings.phone_enabled) return;
  let info = null;
  try {
    info = await invoke("get_phone_info");
  } catch (e) {
    toast(String(e), true);
  }
  if (!info) return;
  // SVG produit par l'app elle-même (bibliothèque qrcode).
  $("#phone-qr").innerHTML = info.qr_svg;
  $("#phone-url").textContent = info.url;
  $("#phone-public").hidden = !info.public_network;
  box.hidden = false;
}

formSettings.phone_enabled.addEventListener("change", () => {
  if (formSettings.phone_enabled.checked && !state.config.settings.phone_enabled) {
    $("#phone-info").hidden = true;
    toast("Clique sur « Enregistrer » : le QR code à scanner s'affichera juste après");
  }
});

$('[data-action="phone-token"]', dlgSettings).addEventListener("click", async () => {
  const res = await call("regenerate_phone_token");
  if (res) {
    renderPhoneInfo();
    toast("Nouveau code : rescanne le QR code sur ton téléphone");
  }
});

$('[data-action="diagnose-settings"]', dlgSettings).addEventListener("click", openDiagnostics);
$('[data-action="listen-settings"]', dlgSettings).addEventListener("click", () => setListening(!listening));
dlgSettings.addEventListener("close", () => listening && !dlgDiag.open && setListening(false));
$('[data-action="hear-myself"]', dlgSettings).addEventListener("click", () => setHearing(!hearing));
$('[data-action="calibrate"]', dlgSettings).addEventListener("click", calibrateVoice);
$('[data-action="open-recordings"]', dlgSettings).addEventListener("click", () => call("open_recordings"));
dlgSettings.addEventListener("close", () => hearing && setHearing(false));

$('[data-action="giphy-key"]', dlgSettings).addEventListener("click", (e) => {
  e.preventDefault();
  call("open_giphy_key_page");
});

/** « Écouter les paroles » coché mais pas encore enregistré : compte déjà pour la recherche lancée. */
async function keepListenChoice() {
  const on = formSettings.listen_for_images.checked;
  if (on !== !!state.config.settings.listen_for_images) await saveSettings({ listen_for_images: on });
}

$('[data-action="auto-images"]', dlgSettings).addEventListener("click", async (e) => {
  const button = e.currentTarget;
  if (!state.config.settings.giphy_key) {
    toast("Colle ta clé GIPHY puis enregistre avant d'illustrer tes sons.", true);
    return;
  }
  button.disabled = true;
  button.textContent = "Recherche…";
  try {
    await keepListenChoice();
    const n = await invoke("auto_images", { ids: null });
    toast(n ? `${n} son${n > 1 ? "s" : ""} illustré${n > 1 ? "s" : ""}` : "Tous tes sons ont déjà une image, ou aucun GIF ne leur ressemble.");
  } catch (err) {
    toast(String(err), true);
  } finally {
    button.disabled = false;
    button.textContent = "Illustrer";
  }
});

// Avancement (et premier téléchargement) sur le bouton qui a lancé la recherche.
listen("images-status", ({ payload }) => {
  const buttons = dlgSettings.querySelectorAll('[data-action="auto-images"], [data-action="redo-images"]');
  const busy = [...buttons].find((b) => b.disabled);
  if (busy) busy.textContent = payload;
  // « Changer d'image… » attend aussi le premier téléchargement.
  const grid = ctxMenu.hidden ? null : ctxMenu.querySelector(".ctx-images");
  if (grid && !grid.children.length && payload.startsWith("Première fois")) grid.textContent = payload;
});

$('[data-action="redo-images"]', dlgSettings).addEventListener("click", async (e) => {
  const button = e.currentTarget;
  if (!state.config.settings.giphy_key) {
    toast("Colle ta clé GIPHY puis enregistre avant de refaire les images.", true);
    return;
  }
  const count = await call("redo_images_count");
  if (!count) return;
  const { auto, unknown } = count;
  if (!auto && !unknown) {
    toast("Aucune image trouvée toute seule à refaire.");
    return;
  }
  const plural = (n, word) => `${n} ${word}${n > 1 ? "s" : ""}`;
  let choice;
  if (unknown) {
    choice = await ask(
      "Refaire les images automatiques ?",
      `${plural(unknown, "image")} GIPHY ${unknown > 1 ? "datent" : "date"} d'avant cette version : l'appli ne sait pas si tu ${unknown > 1 ? "les as choisies" : "l'as choisie"} toi-même. Si aucun GIF ne ressemble au son, il reprend son emoji. Les images venues de ton PC ou d'un extrait ne bougent jamais.`,
      [
        { label: "Annuler", value: "no" },
        ...(auto ? [{ label: auto > 1 ? `Seulement les ${auto} automatiques` : "Seulement l'automatique", value: "auto" }] : []),
        { label: auto ? `Refaire les ${auto + unknown}` : `Les refaire`, value: "all" },
      ],
    );
  } else {
    choice = await ask("Refaire les images automatiques ?", `${plural(auto, "image")} trouvée${auto > 1 ? "s" : ""} toute${auto > 1 ? "s" : ""} seule${auto > 1 ? "s" : ""} ${auto > 1 ? "seront cherchées" : "sera cherchée"} à nouveau. Si aucun GIF ne ressemble au son, il reprend son emoji.`, [
      { label: "Annuler", value: "no" },
      { label: "Refaire", value: "auto" },
    ]);
  }
  if (choice === "no") return;
  button.disabled = true;
  button.textContent = "Recherche…";
  try {
    await keepListenChoice();
    const { done, cleared } = await invoke("redo_auto_images", { unknown: choice === "all" });
    const parts = [];
    if (done) parts.push(`${plural(done, "image")} refaite${done > 1 ? "s" : ""}`);
    if (cleared) parts.push(`${plural(cleared, "son")} sans GIF ressemblant : emoji à la place`);
    toast(parts.join(", ") || "Rien n'a pu être refait : les images restent comme avant.");
  } catch (err) {
    toast(String(err), true);
  } finally {
    button.disabled = false;
    button.textContent = "Refaire";
  }
});

$('[data-action="freesound-key"]', dlgSettings).addEventListener("click", (e) => {
  e.preventDefault();
  call("open_freesound_key_page");
});

// Fenêtre cachée près de l'horloge, réglages ouverts : le niveau du micro
// n'est plus envoyé dix fois par seconde à une page que personne ne voit.
document.addEventListener("visibilitychange", () => {
  if (dlgSettings.open) invoke("set_meter", { on: !document.hidden }).catch(() => {});
});

dlgSettings.addEventListener("close", () => {
  invoke("set_meter", { on: false });
  if (dlgSettings.returnValue !== "save") return;
  const f = formSettings;
  // Téléphone tout juste activé : on rouvre les réglages sur le QR code.
  const phoneJustOn = f.phone_enabled.checked && !state.config.settings.phone_enabled;
  // Raccourcis repris à des sons (« Le prendre quand même »).
  const takeHotkeys = SETTINGS_HOTKEYS.filter((k) => f[k].dataset.hotkey && f[k].dataset.take === f[k].dataset.hotkey).map((k) => f[k].dataset.hotkey);
  saveSettings({
    monitor_device: f.monitor_device.value || null,
    virtual_device: f.virtual_device.value || null,
    mic_device: f.mic_device.value || null,
    mic_enabled: f.mic_enabled.checked,
    mic_volume: Number(f.mic_volume.value),
    noise_suppression: f.denoise_mode.value !== "off",
    strong_denoise: f.denoise_mode.value === "strong",
    voice_gate: f.voice_gate.checked,
    gate_auto: f.gate_auto.checked,
    far_voices: f.far_voices.value,
    voice_leveler: f.voice_leveler.checked,
    gate_threshold: Number(f.gate_threshold.value),
    master_volume: Number(f.master_volume.value),
    monitor_volume: Number(f.monitor_volume.value),
    stop_previous: f.stop_previous.checked,
    normalize: f.normalize.checked,
    loudness_target: Number(f.loudness_target.value),
    launch_at_startup: f.launch_at_startup.checked,
    close_to_tray: f.close_to_tray.checked,
    stop_hotkey: f.stop_hotkey.dataset.hotkey || null,
    mute_hotkey: f.mute_hotkey.dataset.hotkey || null,
    phone_enabled: f.phone_enabled.checked,
    phone_port: Math.min(65535, Math.max(1024, Number(f.phone_port.value) || 7878)),
    random_hotkey: f.random_hotkey.dataset.hotkey || null,
    voice_effect: f.voice_effect.value,
    voice_eq: f.voice_eq.value,
    freesound_key: f.freesound_key.value.trim() || null,
    giphy_key: f.giphy_key.value.trim() || null,
    replay_hotkey: f.replay_hotkey.dataset.hotkey || null,
    bleep_hotkey: f.bleep_hotkey.dataset.hotkey || null,
    app_share_hotkey: f.app_share_hotkey.dataset.hotkey || null,
    keys_free_in_games: f.keys_free_in_games.checked,
    arrival_sound: f.arrival_sound.value || null,
    magic_words: f.magic_words.checked,
    listen_for_images: f.listen_for_images.checked,
    replay_enabled: f.replay_enabled.checked,
    duck_enabled: f.duck_enabled.checked,
    duck_level: Number(f.duck_level.value),
    room_code: f.room_code.value.trim().toUpperCase(),
    room_name: f.room_name.value.trim(),
    room_accept: f.room_accept.checked,
    clips_mode: f.clips_mode.value,
    clips_place: f.clips_place.value,
    clips_size: f.clips_size.value,
  }, takeHotkeys).then(() => {
    if (phoneJustOn && state.config.settings.phone_enabled) openSettings().then(() => showSettingsTab("remote"));
  });
});

$('[data-action="wizard"]', dlgSettings).addEventListener("click", () => {
  dlgSettings.close("wizard");
  openWizard();
});

async function saveSettings(patch, takeHotkeys = []) {
  const settings = { ...state.config.settings, ...patch };
  const res = await call("update_settings", { settings, takeHotkeys });
  if (res && res.warnings.length === 0) toast("Réglages enregistrés");
}

// ---------- Assistant ----------

const dlgWizard = $("#dlg-wizard");
const steps = [...dlgWizard.querySelectorAll("section")];
let step = 0;

function showStep(i) {
  step = Math.max(0, Math.min(steps.length - 1, i));
  steps.forEach((s, j) => (s.hidden = j !== step));
  watchCable(step === 0);
  wizardMeter(step === 1);
  if (step === 0) renderWizardCable();
  if (step === 2) renderDiscordAuto();
  if (step === 3) verifySetup();
  if (step === 1) fillWizardDevices();
}

function fillWizardDevices() {
  const s = state.config.settings;
  const d = state.devices;
  // On ne propose pas le câble virtuel comme casque.
  const outputs = d.outputs.filter((n) => n !== d.vb_cable);
  fillSelect($("[name=monitor_device]", steps[1]), outputs, s.monitor_device, `Par défaut (${d.default_output ?? "aucun"})`);
  fillSelect($("[name=mic_device]", steps[1]), d.inputs.filter((n) => !n.includes("CABLE Output")), s.mic_device, `Par défaut (${d.default_input ?? "aucun"})`);
}

function renderWizardCable() {
  const el = $("[data-cable]", dlgWizard);
  const found = state.devices.vb_cable;
  // Câble là et déjà micro par défaut de Windows : plus rien à préparer.
  const ready = !!found && cableIsDefault();
  const busy = prepare === "install" || prepare === "search" || prepare === "discord";
  el.className = "status " + (found ? "ok" : "ko");
  el.textContent =
    prepare === "install"
      ? "Installation de VB-Cable… réponds « Oui » quand Windows demande l'autorisation."
      : prepare === "search"
        ? "Je cherche VB-Cable…"
        : prepare === "discord"
          ? "Réglage du micro pour Discord…"
          : found
            ? `✓ VB-Cable est installé (${found}).${ready ? " Tu peux passer à la suite." : " Il reste à régler ton micro pour Discord."}`
            : prepare === "restart"
              ? "Installation terminée, il faut redémarrer ton PC. La soundboard se rouvrira toute seule et finira les réglages. Enregistre d'abord ce que tu as en cours."
              : prepare === "missing"
                ? "VB-Cable n'apparaît pas encore. Si tu n'as pas redémarré depuis l'installation, redémarre ton PC. Sinon, clique sur « Ouvrir l'installeur », puis sur Install Driver."
                : "VB-Cable n'est pas encore détecté sur ce PC.";
  const installed = prepare === "restart" || prepare === "missing";
  // Déjà installé : on cache la marche à suivre pour l'installer.
  $("[data-install]", dlgWizard).hidden = !!found || installed;
  $('[data-action="open-vb"]', dlgWizard).hidden = !!found || installed;
  const go = $('[data-action="prepare"]', dlgWizard);
  go.hidden = ready || (installed && !found);
  go.disabled = busy;
  $('[data-action="restart"]', dlgWizard).hidden = !!found || !installed;
  $('[data-action="vb-window"]', dlgWizard).hidden = !!found || !installed;
  // Un seul bouton bleu : la suite logique.
  $("[data-next]", steps[0]).classList.toggle("primary", ready);
}

const cableIsDefault = () => /CABLE Output/.test(state.devices.default_input ?? "");

// « Tout préparer » : télécharge et installe VB-Cable sans sa fenêtre, puis
// règle le micro pour Discord. S'il faut redémarrer, l'app se rouvre toute
// seule (voir `vbcable.rs`) et reprend ici.
// null, "install", "search", "restart", "missing" ou "discord".
let prepare = null;
function setPrepare(v) {
  prepare = v;
  renderWizardCable();
}

async function prepareAll() {
  if (!state.devices.vb_cable) {
    setPrepare("install");
    if (!(await installVbCable(true))) return setPrepare(null);
    if (!(await findCable(4))) return waitForCable("restart");
  }
  await finishPrepare();
}

async function installVbCable(silent) {
  let ok = true;
  await call("install_vb_cable", { silent }, {
    onError: (e) => {
      ok = false;
      toast(e, true);
    },
  });
  return ok;
}

// Windows met un instant à montrer le câble (plus long juste après l'allumage).
async function findCable(tries) {
  setPrepare("search");
  for (let i = 0; i < tries && dlgWizard.open; i++) {
    if (i) await new Promise((r) => setTimeout(r, 1500));
    await refreshDevices();
    if (state.devices.vb_cable) return true;
  }
  return false;
}

// Le câble peut encore arriver sans redémarrer : `watchCable` continue alors.
function waitForCable(why) {
  setPrepare(why);
  watchCable(step === 0);
}

async function finishPrepare() {
  watchCable(false);
  setPrepare("discord");
  let error = null;
  await call("setup_discord", undefined, { onError: (e) => (error = e) });
  await refreshDevices();
  setPrepare(null);
  if (!dlgWizard.open) return;
  showStep(1);
  const el = $("[data-prepared]", dlgWizard);
  el.hidden = false;
  el.className = "status " + (error ? "ko" : "ok");
  el.textContent = error
    ? `VB-Cable est installé, mais le micro n'a pas pu être réglé pour Discord : ${error}. Choisis ton micro ici, puis « Régler pour moi » à l'étape suivante.`
    : "✓ VB-Cable est installé et ton micro est réglé pour Discord. Vérifie ton casque et ton micro, puis continue.";
}

// Après le redémarrage (ou à la réouverture) : on reprend où on en était.
async function resumePrepare() {
  await openWizard();
  if (await findCable(12)) return finishPrepare();
  if (dlgWizard.open) waitForCable("missing");
  else prepare = null;
}

async function openWizard() {
  await refreshDevices();
  $("[data-prepared]", dlgWizard).hidden = true;
  if (!dlgWizard.open) dlgWizard.showModal();
  showStep(0);
}

// Étape 3 : « Régler pour moi » met CABLE Output en micro par défaut de
// Windows (Discord le suit tant qu'il est sur « Par défaut ») et coupe la
// baisse du son de Windows. Le reste se règle dans Discord.
function renderDiscordAuto() {
  // D'après Windows (le micro par défaut a pu être changé à la main depuis).
  const done = cableIsDefault();
  const el = $("[data-discord]", dlgWizard);
  el.className = done ? "status ok" : "hint";
  el.textContent = done
    ? "✓ CABLE Output est le micro par défaut de Windows : Discord le prend tout seul s'il est sur « Par défaut ». Windows ne baisse plus le son pendant les appels. Il reste Krisp et le gain automatique, ci-dessous."
    : "« Régler pour moi » met CABLE Output comme micro par défaut de Windows (l'app garde ton vrai micro) : Discord le prend tout seul. Les autres applis qui utilisent le micro par défaut recevront aussi ta voix avec les sons.";
  $('[data-action="discord-setup"]', dlgWizard).hidden = done;
  $('[data-action="discord-setup"]', dlgWizard).classList.toggle("primary", !done);
  $('[data-action="discord-undo"]', dlgWizard).hidden = !state.config.settings.discord_undo;
  $('[data-action="verify"]', dlgWizard).classList.toggle("primary", done);
  $("[data-discord-input]", dlgWizard).textContent = done
    ? "« Par défaut » marche aussi maintenant. Si tu avais choisi ton vrai micro, remets « Par défaut »."
    : "C'est par là que passent ta voix et les sons.";
}

// Étape 1 : VB-Cable est repéré tout seul dès qu'il est installé (sans
// cliquer sur « Vérifier à nouveau »).
let cableTimer = null;
function watchCable(on) {
  clearInterval(cableTimer);
  cableTimer = null;
  if (!on || state.devices.vb_cable) return;
  cableTimer = setInterval(async () => {
    if (!dlgWizard.open || step !== 0) return watchCable(false);
    await refreshDevices();
    if (state.devices.vb_cable) {
      watchCable(false);
      // Attendu par « Tout préparer » : on finit les réglages.
      if (prepare === "restart" || prepare === "missing") finishPrepare();
      else renderWizardCable();
    }
  }, 3000);
}

// Étape 2 : la barre du micro bouge quand on parle. Le micro choisi est pris
// tout de suite, pour que la barre suive le bon.
const wMeter = $("[data-wizard-meter]", dlgWizard);
let wMeterHeard = false;
let wMeterTimer = null;
function wizardMeter(on) {
  clearTimeout(wMeterTimer);
  invoke("set_meter", { on: on || dlgSettings.open }).catch(() => {});
  if (!on) return;
  wMeterHeard = false;
  $("[data-level]", wMeter).style.width = "0%";
  wMeter.classList.remove("open", "closed");
  $("[data-state]", wMeter).textContent = "Parle : la barre doit bouger.";
  wMeterTimer = setTimeout(() => {
    if (!wMeterHeard) $("[data-state]", wMeter).textContent = "Toujours rien ? Vérifie que ton micro est branché, ou choisis-en un autre ci-dessus.";
  }, 6000);
}
listen("mic-level", ({ payload: m }) => {
  if (!dlgWizard.open || step !== 1) return;
  $("[data-level]", wMeter).style.width = m.level * 100 + "%";
  if (m.level > 0.05 && !wMeterHeard) {
    wMeterHeard = true;
    clearTimeout(wMeterTimer);
    wMeter.classList.add("open");
    $("[data-state]", wMeter).textContent = "✓ Ton micro marche.";
  }
});
for (const name of ["monitor_device", "mic_device"]) {
  $(`[name=${name}]`, steps[1]).addEventListener("change", async (e) => {
    await call("update_settings", { settings: { ...state.config.settings, [name]: e.target.value || null }, takeHotkeys: [] });
    if (name === "mic_device") wizardMeter(true);
  });
}
dlgWizard.addEventListener("close", () => {
  watchCable(false);
  wizardMeter(false);
});

dlgWizard.addEventListener("cancel", (e) => {
  // Échap ferme l'assistant sans le marquer terminé : il reviendra au prochain lancement.
  e.preventDefault();
  dlgWizard.close();
});
dlgWizard.querySelectorAll("[data-next]").forEach((b) => b.addEventListener("click", () => showStep(step + 1)));
dlgWizard.querySelectorAll("[data-prev]").forEach((b) => b.addEventListener("click", () => showStep(step - 1)));
$('[data-action="open-vb"]', dlgWizard).addEventListener("click", () => call("open_vb_cable_page"));
$('[data-action="prepare"]', dlgWizard).addEventListener("click", prepareAll);
$('[data-action="restart"]', dlgWizard).addEventListener("click", () => call("restart_windows"));
// En secours : la fenêtre officielle de l'installeur.
$('[data-action="vb-window"]', dlgWizard).addEventListener("click", async (e) => {
  const btn = e.currentTarget;
  btn.disabled = true;
  if (await installVbCable(false)) toast("Installeur ouvert : clique sur Install Driver, puis redémarre ton PC.");
  btn.disabled = false;
});
$('[data-action="discord-setup"]', dlgWizard).addEventListener("click", async (e) => {
  const btn = e.currentTarget;
  btn.disabled = true;
  if (await call("setup_discord")) {
    await refreshDevices();
    // « Vérifier » enregistre l'étape 2 : elle doit garder le vrai micro noté.
    fillWizardDevices();
    renderDiscordAuto();
    call("open_discord_voice");
  }
  btn.disabled = false;
});
$('[data-action="discord-undo"]', dlgWizard).addEventListener("click", async () => {
  if (await call("undo_discord")) {
    await refreshDevices();
    fillWizardDevices();
    renderDiscordAuto();
    toast("Micro par défaut de Windows remis comme avant.");
  }
});
$('[data-action="discord-open"]', dlgWizard).addEventListener("click", () => call("open_discord_voice"));
// L'étape 3 enregistre les choix, puis l'étape 4 lance le Diagnostic dessus.
$('[data-action="verify"]', dlgWizard).addEventListener("click", async () => {
  const d = state.devices;
  await call("update_settings", {
    settings: {
      ...state.config.settings,
      monitor_device: $("[name=monitor_device]", steps[1]).value || null,
      mic_device: $("[name=mic_device]", steps[1]).value || null,
      virtual_device: state.config.settings.virtual_device || d.vb_cable || null,
      setup_done: true,
    },
    takeHotkeys: [],
  });
  showStep(3);
});
$('[data-action="verify-again"]', dlgWizard).addEventListener("click", verifySetup);
// Bip test : deux notes dans le câble (et le casque), par-dessus ta voix.
$('[data-action="test-chime"]', dlgWizard).addEventListener("click", async () => {
  const msg = $("[data-chime-msg]", dlgWizard);
  let ok = true;
  await call("test_chime", undefined, { onError: (e) => { ok = false; toast(e, true); } });
  if (ok) msg.textContent = "Bip envoyé. Tes potes l'ont entendu ? Sinon, vérifie que Discord est bien sur « CABLE Output » (ou « Par défaut »).";
});
$('[data-action="finish"]', dlgWizard).addEventListener("click", () => dlgWizard.close());

async function verifySetup() {
  const verdict = $("[data-verdict]", dlgWizard);
  verdict.className = "wizard-verdict";
  verdict.textContent = "Vérification…";
  const problems = await fillChecks($("[data-checks]", dlgWizard), { compact: true, leave: () => dlgWizard.close() });
  if (problems === null) {
    verdict.textContent = "La vérification n'a pas pu se faire. Tu peux la relancer depuis Réglages > Général > Diagnostic.";
    return;
  }
  verdict.classList.add(problems ? "ko" : "ok");
  verdict.textContent = problems
    ? `${plural(problems, "point")} à régler pour que tes potes entendent bien tes sons :`
    : "✓ Tout est prêt : tes sons et ta voix partent bien dans le câble. Joue un son dans un salon Discord pour l'entendre avec tes potes.";
}

// ---------- Affichage ----------
// Les réglages et leur page sont dans display.js et display-panel.js. Ici :
// ce que l'appli doit redessiner quand ils changent.

const ZOOMS = Display.RULES.zoom;
const reducedMotion = Display.reduced;
const clampSideW = (w) => Math.round(Math.min(Display.RULES.side[1], Math.max(Display.RULES.side[0], Number(w) || Display.BASE.side)));
function applyDisplay(changed = new Set()) {
  $("#side-tabs-lbl").textContent = Display.d.pos === "gauche" ? "Onglets en haut" : "Onglets à gauche";
  if (dlgSound.open) drawTrim();
  if (!state) return;
  // Image ou emoji : les tuiles gardées ne sont plus bonnes.
  if (changed.has("pic")) {
    padCache = new WeakMap();
    padById.clear();
  }
  const touched = (...keys) => keys.some((k) => changed.has(k));
  if (touched("t_fav", "t_rec", "t_top", "t_key", "tabs")) renderTabs();
  if (touched("pic", "tab", "view", "sort", "size", "tabs", "t_fav", "t_rec", "t_top", "t_key")) renderGrid();
  if (touched("motion")) {
    dockShown.id = null;
    for (const img of $$("#grid img.anim")) img.remove();
    renderPlaying();
  }
}
Display.onChange(applyDisplay);
document.addEventListener("keydown", (e) => {
  if (!e.ctrlKey || e.altKey) return;
  const i = Math.max(0, ZOOMS.indexOf(Display.d.zoom));
  let next = null;
  if (e.key === "+" || e.key === "=") next = ZOOMS[Math.min(ZOOMS.length - 1, i + 1)];
  else if (e.key === "-") next = ZOOMS[Math.max(0, i - 1)];
  else if (e.key === "0") next = "1";
  if (next == null) return;
  e.preventDefault();
  Display.set("zoom", next);
  toast(`Taille : ${Math.round(Number(next) * 100)} %`);
});
applyDisplay();

// ---------- Sauvegarde complète ----------

$('[data-action="backup-export"]', dlgSettings).addEventListener("click", async () => {
  const n = await call("export_backup");
  if (n != null) toast(`Sauvegarde enregistrée (${n} son${n > 1 ? "s" : ""})`);
});
$('[data-action="backup-import"]', dlgSettings).addEventListener("click", async () => {
  if (await restoreBackup()) dlgSettings.close();
});

async function restoreBackup(path) {
  const ok = await ask("Restaurer cette sauvegarde ?", "Elle remplace tous tes sons et réglages actuels. Pense à sauvegarder ceux d'aujourd'hui avant si tu veux les garder.", [
    { label: "Annuler", value: "no" },
    { label: "Remplacer", value: "yes", kind: "danger" },
  ]);
  if (ok !== "yes") return false;
  const res = await call("import_backup", { path });
  if (!res) return false;
  // L'affichage gardé dans la sauvegarde revient aussi, avec son image de fond.
  await Display.loadFile(true);
  toast(`Sauvegarde restaurée (${res.config.sounds.length} sons)`);
  return true;
}

// ---------- Clavier ----------

// Flèches pour passer d'un pad à l'autre, Entrée ou Espace pour jouer,
// F2 pour modifier, Suppr pour supprimer (avec « Annuler »).
$("#grid").addEventListener("keydown", (e) => {
  const pad = e.target.closest?.(".pad");
  if (!pad || e.ctrlKey || e.altKey || e.metaKey) return;
  const pads = $$("#grid .pad");
  const i = pads.indexOf(pad);
  const sound = soundById(pad.dataset.id);
  let next = null;
  if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
    next = pads[i + (e.key === "ArrowRight" ? 1 : -1)];
  } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    // Même colonne sur la ligne voisine (en liste : pad suivant / précédent).
    const x = pad.offsetLeft;
    const dir = e.key === "ArrowDown" ? 1 : -1;
    for (let j = i + dir; j >= 0 && j < pads.length; j += dir) {
      if (pads[j].offsetTop !== pad.offsetTop && Math.abs(pads[j].offsetLeft - x) < 4) {
        next = pads[j];
        break;
      }
    }
    next ??= pads[i + dir];
  } else if (e.key === "Home") next = pads[0];
  else if (e.key === "End") next = pads[pads.length - 1];
  else if (e.key === "F2" && sound) {
    e.preventDefault();
    return openSoundDialog(sound);
  } else if (e.key === "Delete" && sound) {
    e.preventDefault();
    // Une touche Suppr pressée par mégarde ne doit pas faire disparaître un son.
    return ask(`Supprimer « ${sound.name} » ?`, "Tu pourras encore l'annuler juste après.", [
      { label: "Garder", value: "keep" },
      { label: "Supprimer", value: "delete", kind: "danger" },
    ]).then((v) => v === "delete" && deleteSound(sound));
  }
  if (next) {
    e.preventDefault();
    next.focus();
  }
});

// Boutons avec seulement une icône : on leur donne un nom lisible par
// les lecteurs d'écran (celui de l'infobulle).
function labelIconButtons(root = document) {
  for (const b of $$("button[title]:not([aria-label])", root)) {
    if (!b.textContent.trim()) b.setAttribute("aria-label", b.title);
  }
}
labelIconButtons();
new MutationObserver(() => labelIconButtons()).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["title"] });

// ---------- Diagnostic ----------

const dlgDiag = $("#dlg-diag");
const DIAG_ICONS = { ok: "✓", warn: "!", error: "✕", info: "i" };
let listening = false;

async function setListening(on) {
  try {
    await invoke("listen_cable", { on });
    listening = on;
  } catch (e) {
    listening = false;
    toast(String(e), true);
  }
  // Le moteur coupe « M'écouter » quand on écoute le câble.
  if (listening) hearing = false;
  renderListenButtons();
}

// « M'écouter » : ta voix traitée renvoyée dans ton casque.
let hearing = false;
const EQ_NAMES = { natural: "Naturelle", warm: "Chaude", clear: "Claire", custom: "Sur mesure" };

// Test de voix : le moteur enregistre 10 s d'un coup, l'écran guide la
// personne (silence puis parole) pendant ce temps.
async function calibrateVoice() {
  const box = $("#calib");
  const step = $("[data-step]", box);
  const advice = $("[data-advice]", box);
  const actions = $("[data-actions]", box);
  const button = $('[data-action="calibrate"]', dlgSettings);
  box.hidden = false;
  actions.hidden = true;
  advice.replaceChildren();
  button.disabled = true;
  const started = Date.now();
  const tick = () => {
    const t = (Date.now() - started) / 1000;
    step.textContent =
      t < 5 ? `🤫 Silence, ne parle pas… ${Math.ceil(5 - t)}`
      : t < 10 ? `🗣️ Parle normalement, comme sur Discord… ${Math.ceil(10 - t)}`
      : "Analyse…";
  };
  tick();
  const timer = setInterval(tick, 200);
  try {
    const r = await invoke("calibrate_voice");
    const db = (v) => `${Math.round(v)} dB`;
    step.textContent = `✅ Micro réglé. Bruit de la pièce ${db(r.noise_db)}, ta voix ${db(r.speech_db)}, crêtes ${db(r.peak_db)}. Couleur : ${EQ_NAMES[r.eq]}.`;
    for (const line of r.advice) {
      const li = document.createElement("li");
      li.textContent = line;
      advice.append(li);
    }
    actions.hidden = false;
    formSettings.voice_eq.value = r.eq;
    render(await invoke("get_state"));
    // Le micro a redémarré avec les nouveaux réglages.
    hearing = false;
    renderListenButtons();
  } catch (e) {
    step.textContent = `❌ ${e}`;
  } finally {
    clearInterval(timer);
    button.disabled = false;
  }
}

async function setHearing(on) {
  try {
    await invoke("hear_myself", { on });
    hearing = on;
  } catch (e) {
    hearing = false;
    toast(String(e), true);
  }
  if (hearing) listening = false;
  renderListenButtons();
}

function renderListenButtons() {
  for (const b of $$('[data-action="listen"], [data-action="listen-settings"]')) {
    b.textContent = listening ? "■ Arrêter l'écoute" : "Écouter le câble";
    b.classList.toggle("primary", listening);
  }
  const b = $('[data-action="hear-myself"]');
  b.textContent = hearing ? "■ Arrêter" : "M'écouter";
  b.classList.toggle("primary", hearing);
}

async function runDiagnostics() {
  const problems = await fillChecks($("#diag-list"), { leave: () => dlgDiag.close() });
  if (problems === null) return;
  $("h2", dlgDiag).textContent = problems ? `🩺 Diagnostic : ${problems} point${problems > 1 ? "s" : ""} à régler` : "🩺 Diagnostic : tout est bon";
}

/** Lance les vérifications et les affiche dans `list` ; renvoie le nombre de
 *  problèmes (null si ça a échoué). `compact` (assistant) : les points qui vont
 *  bien tiennent sur une ligne, et seules les infos avec un réglage à faire
 *  restent. `leave` ferme la fenêtre avant d'ouvrir un réglage. */
async function fillChecks(list, { compact = false, leave }) {
  list.replaceChildren();
  list.textContent = "Vérification…";
  let checks = [];
  try {
    checks = await invoke("run_diagnostics");
    render(await invoke("get_state"));
  } catch (e) {
    list.textContent = String(e);
    return null;
  }
  // Les problèmes d'abord.
  const order = { error: 0, warn: 1, info: 2, ok: 3 };
  checks.sort((a, b) => order[a.status] - order[b.status]);
  list.textContent = "";
  const fine = checks.filter((c) => c.status === "ok");
  if (compact) checks = checks.filter((c) => c.status === "error" || c.status === "warn" || (c.status === "info" && (c.action?.startsWith("settings:") || c.action === "cable48")));
  if (compact && fine.length) {
    checks.push({ status: "ok", title: `${plural(fine.length, "point")} vérifié${fine.length > 1 ? "s" : ""}`, detail: fine.map((c) => c.title).join(", ") });
  }
  for (const c of checks) {
    if (c.action === "listen") continue;
    const row = document.createElement("div");
    row.className = "check " + c.status;
    const icon = document.createElement("span");
    icon.className = "check-icon";
    icon.textContent = DIAG_ICONS[c.status] ?? "•";
    const txt = document.createElement("div");
    txt.className = "txt";
    const b = document.createElement("b");
    b.textContent = c.title;
    txt.append(b);
    if (c.detail) {
      const small = document.createElement("small");
      small.textContent = c.detail;
      txt.append(small);
    }
    row.append(icon, txt);
    const fix = diagAction(c.action, leave);
    if (fix) row.append(fix);
    list.append(row);
  }
  return checks.filter((c) => c.status === "error" || c.status === "warn").length;
}

function diagAction(action, leave) {
  if (!action) return null;
  const b = document.createElement("button");
  b.type = "button";
  if (action === "cable48") {
    b.textContent = "Régler";
    b.addEventListener("click", async () => {
      b.disabled = true;
      let ok = true;
      await call("set_cable_48k", undefined, { onError: (e) => { ok = false; toast(e, true); } });
      if (ok) {
        toast("Le câble est réglé en 48000 Hz.");
        b.closest(".check")?.remove();
      }
      b.disabled = false;
    });
  } else if (action === "vbcable") {
    b.textContent = "Installer";
    b.addEventListener("click", () => {
      leave();
      openWizard();
    });
  } else if (action === "wizard") {
    b.textContent = "Assistant";
    b.addEventListener("click", () => {
      leave();
      openWizard();
    });
  } else if (action === "measure") {
    b.textContent = "Mesurer";
    b.addEventListener("click", async () => {
      const small = b.closest(".check")?.querySelector("small");
      b.disabled = true;
      b.textContent = "Mesure…";
      const res = await call("measure_delay", undefined, { onError: (e) => small && (small.textContent = `Mesure impossible : ${e}`) });
      b.disabled = false;
      b.textContent = "Refaire";
      if (res && small) {
        const spread = res.max_ms - res.min_ms > 5 ? ` (de ${res.min_ms} à ${res.max_ms} ms)` : "";
        small.textContent = `${res.median_ms} ms${spread}. ${res.verdict}`;
      }
    });
  } else if (action === "admin") {
    b.textContent = "Relancer en administrateur";
    b.addEventListener("click", relaunchAsAdmin);
  } else if (action.startsWith("settings:")) {
    b.textContent = "Régler";
    b.addEventListener("click", () => {
      leave();
      openSettings();
      showSettingsTab(action.slice(9));
    });
  } else {
    return null;
  }
  return b;
}

function openDiagnostics() {
  if (dlgSettings.open) dlgSettings.close();
  dlgDiag.showModal();
  runDiagnostics();
}

$('[data-action="rerun"]', dlgDiag).addEventListener("click", runDiagnostics);
$('[data-action="report"]', dlgDiag).addEventListener("click", async () => {
  try {
    await navigator.clipboard.writeText(await invoke("diagnostic_report"));
    toast("Rapport copié : colle-le dans ton message (Ctrl + V)");
  } catch (e) {
    toast(String(e), true);
  }
});
$('[data-action="close"]', dlgDiag).addEventListener("click", () => dlgDiag.close());
$('[data-action="listen"]', dlgDiag).addEventListener("click", () => setListening(!listening));
dlgDiag.addEventListener("close", () => listening && setListening(false));

// ---------- Mode Surprise ----------

const dlgSurprise = $("#dlg-surprise");
const formSurprise = $("form", dlgSurprise);

function renderSurprise() {
  const pill = $("#surprise-toggle");
  const s = state.config.settings;
  pill.classList.toggle("on", !!state.surprise_on);
  pill.querySelector(".lbl").textContent = state.surprise_on ? "Surprise activée" : "Surprise";
  pill.title = state.surprise_on
    ? `Un son au hasard toutes les ${s.surprise_min_minutes} à ${s.surprise_max_minutes} min. Clique pour régler ou arrêter.`
    : "Des sons qui partent tout seuls, au hasard";
}

function surpriseCount() {
  const boxes = $$("#surprise-list input");
  const n = boxes.filter((b) => b.checked).length;
  $("#surprise-count").textContent =
    n === 0 ? "Aucun coché : tous les sons peuvent sortir." : `${n} son${n > 1 ? "s" : ""} sur ${boxes.length}`;
}

function openSurprise() {
  const s = state.config.settings;
  const chosen = new Set(s.surprise_sounds || []);
  formSurprise.on.checked = state.surprise_on;
  formSurprise.min.value = s.surprise_min_minutes;
  formSurprise.max.value = s.surprise_max_minutes;
  const list = $("#surprise-list");
  list.replaceChildren(
    ...state.config.sounds.map((snd) => {
      const row = document.createElement("label");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.value = snd.id;
      box.checked = chosen.has(snd.id);
      const dot = document.createElement("span");
      dot.className = "dot";
      dot.style.setProperty("--pad-color", snd.color);
      const name = document.createElement("span");
      name.className = "name";
      name.textContent = (snd.emoji ? snd.emoji + " " : "") + snd.name;
      row.append(box, dot, name);
      return row;
    }),
  );
  if (!state.config.sounds.length) list.textContent = "Ajoute d'abord quelques sons.";
  surpriseCount();
  dlgSurprise.returnValue = "";
  dlgSurprise.showModal();
}

$("#surprise-list").addEventListener("change", surpriseCount);
for (const [action, checked] of [["all", true], ["none", false]]) {
  $(`[data-action="${action}"]`, dlgSurprise).addEventListener("click", () => {
    $$("#surprise-list input").forEach((b) => (b.checked = checked));
    surpriseCount();
  });
}
$('[data-action="cancel"]', dlgSurprise).addEventListener("click", () => dlgSurprise.close());
dlgSurprise.addEventListener("close", async () => {
  if (dlgSurprise.returnValue !== "save") return;
  const minutes = (v, d) => Math.min(1440, Math.max(1, Math.round(Number(v)) || d));
  let min = minutes(formSurprise.min.value, 10);
  let max = minutes(formSurprise.max.value, 60);
  if (max < min) [min, max] = [max, min];
  const settings = {
    ...state.config.settings,
    surprise_min_minutes: min,
    surprise_max_minutes: max,
    surprise_sounds: $$("#surprise-list input").filter((b) => b.checked).map((b) => b.value),
  };
  if (!(await call("update_settings", { settings }))) return;
  const on = formSurprise.on.checked;
  // Relancer aussi quand c'était déjà en marche : le nouvel intervalle s'applique tout de suite.
  if (on || state.surprise_on) await call("set_surprise", { on });
  toast(on ? `Mode Surprise activé : un son toutes les ${min} à ${max} min` : "Réglages enregistrés");
});
$("#surprise-toggle").addEventListener("click", openSurprise);

// ---------- Sons programmés ----------

const dlgSchedule = $("#dlg-schedule");
const formSchedule = $("form", dlgSchedule);
let scheduleSound = null;

const pad2 = (n) => String(n).padStart(2, "0");
/** « demain à 00:00 », « jeu. 1 janv. à 00:00 » (secondes seulement si elles comptent). */
function scheduleLabel(ms) {
  const d = new Date(ms);
  const time = `${pad2(d.getHours())}:${pad2(d.getMinutes())}` + (d.getSeconds() ? ":" + pad2(d.getSeconds()) : "");
  const today = new Date();
  const tomorrow = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1);
  if (d.toDateString() === today.toDateString()) return `aujourd'hui à ${time}`;
  if (d.toDateString() === tomorrow.toDateString()) return `demain à ${time}`;
  const day = d.toLocaleDateString("fr-FR", { weekday: "short", day: "numeric", month: "short" });
  return `${day} à ${time}`;
}
/** Heure choisie dans la fenêtre (heure du PC), en millisecondes. */
function scheduleInputMs() {
  const [y, mo, d] = formSchedule.date.value.split("-").map(Number);
  const [h, mi, sec = 0] = formSchedule.time.value.split(":").map(Number);
  if (!y || !mo || !d || Number.isNaN(h) || Number.isNaN(mi) || formSchedule.time.value === "") return NaN;
  return new Date(y, mo - 1, d, h, mi, sec).getTime();
}
function setScheduleInput(date) {
  formSchedule.date.value = `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}`;
  formSchedule.time.value = `${pad2(date.getHours())}:${pad2(date.getMinutes())}:${pad2(date.getSeconds())}`;
  scheduleWhen();
}
/** Sous le nom du son : dans combien de temps il partira. */
function scheduleWhen() {
  const ms = scheduleInputMs();
  const left = ms - Date.now();
  let text;
  if (Number.isNaN(ms)) text = "Choisis le jour et l'heure.";
  else if (left <= 0) text = "Cette heure est déjà passée.";
  else {
    const min = Math.floor(left / 60000);
    const h = Math.floor(min / 60);
    const days = Math.floor(h / 24);
    text =
      "Part dans " +
      (days >= 1 ? `${days} j ${h % 24} h` : h >= 1 ? `${h} h ${pad2(min % 60)}` : min >= 1 ? `${min} min` : "moins d'une minute");
  }
  $("#schedule-when").textContent = text;
}
const quickTimes = {
  newyear: () => new Date(new Date().getFullYear() + 1, 0, 1, 0, 0, 0),
  midnight: () => {
    const n = new Date();
    return new Date(n.getFullYear(), n.getMonth(), n.getDate() + 1, 0, 0, 0);
  },
  5: () => {
    const d = new Date(Date.now() + 5 * 60000);
    d.setSeconds(0, 0);
    return d;
  },
};
$$(".schedule-quick button", dlgSchedule).forEach((b) =>
  b.addEventListener("click", () => setScheduleInput(quickTimes[b.dataset.at]())),
);
formSchedule.date.addEventListener("input", scheduleWhen);
formSchedule.time.addEventListener("input", scheduleWhen);

function renderSchedule() {
  const list = state.config.settings.scheduled || [];
  const pill = $("#schedule-pill");
  pill.hidden = !list.length;
  if (dlgSchedule.open) renderScheduleList();
  if (!list.length) return;
  const first = list[0];
  const name = state.config.sounds.find((s) => s.id === first.sound_id)?.name || "un son";
  pill.querySelector(".lbl").textContent = list.length > 1 ? `${list.length} sons programmés` : "Son programmé";
  pill.title = `Prochain : « ${name} » ${scheduleLabel(first.at_ms)}. Clique pour voir ou annuler.`;
}
function renderScheduleList() {
  const list = state.config.settings.scheduled || [];
  $("#schedule-list-wrap").hidden = !list.length;
  $("#schedule-list").replaceChildren(
    ...list.map((item) => {
      const snd = state.config.sounds.find((s) => s.id === item.sound_id);
      const row = document.createElement("div");
      row.className = "sched-row";
      const dot = document.createElement("span");
      dot.className = "dot";
      if (snd) dot.style.setProperty("--pad-color", snd.color);
      const name = document.createElement("span");
      name.className = "name";
      name.textContent = snd ? (snd.emoji ? snd.emoji + " " : "") + snd.name : "Son supprimé";
      const when = document.createElement("span");
      when.className = "when";
      when.textContent = scheduleLabel(item.at_ms);
      const del = document.createElement("button");
      del.type = "button";
      del.className = "ghost icon";
      del.title = "Annuler ce son programmé";
      del.append(svgIcon("x"));
      del.addEventListener("click", () => call("unschedule_sound", { id: item.id }));
      row.append(dot, name, when, del);
      return row;
    }),
  );
}
/** Sans son : seulement la liste des sons déjà programmés (bouton de la barre). */
function openSchedule(sound = null) {
  scheduleSound = sound;
  $("#schedule-new").hidden = !sound;
  formSchedule.date.disabled = formSchedule.time.disabled = !sound;
  $('[value="save"]', dlgSchedule).hidden = !sound;
  $("h2", dlgSchedule).textContent = sound ? "Programmer un son" : "Sons programmés";
  if (sound) {
    $("#schedule-sound").textContent = (sound.emoji ? sound.emoji + " " : "") + sound.name;
    // En décembre, on propose tout de suite minuit au Nouvel An.
    setScheduleInput(new Date().getMonth() === 11 ? quickTimes.newyear() : quickTimes.midnight());
  }
  renderScheduleList();
  dlgSchedule.showModal();
}
$('[data-action="cancel"]', dlgSchedule).addEventListener("click", () => dlgSchedule.close());
formSchedule.addEventListener("submit", async (e) => {
  e.preventDefault();
  if (!scheduleSound) return;
  const at = scheduleInputMs();
  if (Number.isNaN(at) || at <= Date.now()) return scheduleWhen();
  if (!(await call("schedule_sound", { soundId: scheduleSound.id, atMs: at }))) return;
  dlgSchedule.close();
  toast(`« ${scheduleSound.name} » partira tout seul ${scheduleLabel(at)}`);
});
$("#schedule-pill").addEventListener("click", () => openSchedule());
listen("scheduled-played", ({ payload }) => toast(`« ${payload} » est parti à l'heure prévue`));


// ---------- Statistiques ----------

const dlgStats = $("#dlg-stats");

function formatLong(ms) {
  const min = Math.round(ms / 60000);
  if (ms < 60000) return `${Math.round(ms / 1000)} s`;
  if (min < 60) return `${min} min`;
  return `${Math.floor(min / 60)} h ${String(min % 60).padStart(2, "0")}`;
}

function statBars(box, rows, unit) {
  box.replaceChildren();
  const max = Math.max(1, ...rows.map((r) => r.value));
  for (const r of rows) {
    const row = document.createElement("div");
    row.className = "stat-row";
    row.style.setProperty("--pad-color", r.color || "var(--muted)");
    const name = document.createElement("span");
    name.className = "stat-name";
    name.textContent = r.label;
    const bar = document.createElement("span");
    bar.className = "stat-bar";
    const fill = document.createElement("i");
    fill.style.width = (r.value / max) * 100 + "%";
    bar.append(fill);
    const value = document.createElement("span");
    value.className = "stat-value";
    value.textContent = `${r.value} ${unit}`;
    row.append(name, bar, value);
    box.append(row);
  }
  if (!rows.length) box.textContent = "Joue quelques sons pour voir apparaître ton classement.";
}

function renderStats() {
  const sounds = state.config.sounds;
  const total = sounds.reduce((n, s) => n + (s.plays || 0), 0);
  const time = sounds.reduce((n, s) => n + (s.played_ms || 0), 0);
  const top = [...sounds].filter((s) => s.plays).sort((a, b) => b.plays - a.plays);
  // Un son programmé ou avec un mot magique attend son tour : on ne le propose pas au tri.
  const waiting = new Set((state.config.settings.scheduled || []).map((x) => x.sound_id));
  const never = sounds.filter((s) => !s.plays && !s.magic_word && !waiting.has(s.id));
  const tiles = [
    ["Sons", sounds.length],
    ["Lectures", total],
    ["Temps joué", formatLong(time)],
    ["Préféré", top[0] ? top[0].name : "—"],
  ];
  $("#stats-tiles").replaceChildren(
    ...tiles.map(([label, value]) => {
      const t = document.createElement("div");
      t.className = "stat-tile";
      const v = document.createElement("b");
      v.textContent = value;
      const l = document.createElement("span");
      l.textContent = label;
      t.append(v, l);
      return t;
    })
  );
  statBars($("#stats-top"), top.slice(0, 10).map((s) => ({ label: s.name, value: s.plays, color: s.color })), "×");
  $("#stats-never-count").textContent = never.length ? `(${never.length})` : "";
  // Les plus anciens d'abord : ce sont eux qu'on a le plus de chances d'avoir oubliés.
  never.sort((a, b) => (a.added_at || 0) - (b.added_at || 0));
  const chips = $("#stats-never");
  const ids = new Set(never.map((s) => s.id));
  for (const id of tidy.picked) if (!ids.has(id)) tidy.picked.delete(id);
  if (!never.length) tidy.on = false;
  chips.classList.toggle("tidy", tidy.on);
  chips.replaceChildren(
    ...never.map((s) => {
      const c = document.createElement("button");
      c.type = "button";
      c.className = "chip";
      c.textContent = s.name;
      if (tidy.on) {
        c.setAttribute("aria-pressed", String(tidy.picked.has(s.id)));
        c.title = "Cocher ou décocher ce son";
      } else {
        c.title = "Ouvrir la fiche du son (pour l'écouter, le renommer ou le supprimer)";
      }
      c.addEventListener("click", () => {
        if (!tidy.on) {
          dlgStats.close();
          openSoundDialog(s);
          return;
        }
        if (tidy.picked.has(s.id)) tidy.picked.delete(s.id);
        else tidy.picked.add(s.id);
        tidy.msg = null;
        renderStats();
      });
      return c;
    })
  );
  if (!never.length) chips.textContent = "Tous tes sons ont été joués au moins une fois. 👏";
  renderTidyBar(never);
  const cats = new Map();
  for (const s of sounds) {
    const k = s.category || "Sans onglet";
    cats.set(k, (cats.get(k) || 0) + (s.plays || 0));
  }
  statBars(
    $("#stats-cats"),
    [...cats].filter(([, v]) => v).sort((a, b) => b[1] - a[1]).map(([label, value]) => ({ label, value })),
    "×"
  );
}

// « Faire le tri » : cocher des sons jamais joués et les supprimer d'un coup.
const tidy = { on: false, picked: new Set(), msg: null, undoId: null };
const tidyBar = $("#stats-tidy");

function renderTidyBar(never) {
  $('[data-action="tidy"]', dlgStats).hidden = tidy.on || !never.length;
  tidyBar.hidden = !tidy.on && !tidy.msg;
  const n = tidy.picked.size;
  const msg = $("#stats-tidy-msg");
  msg.replaceChildren(tidy.msg || (n ? `${plural(n, "son")} coché${n > 1 ? "s" : ""}` : "Coche les sons à supprimer"));
  if (tidy.msg && tidy.undoId) {
    const undo = document.createElement("button");
    undo.type = "button";
    undo.className = "ghost stats-link";
    undo.textContent = "Annuler";
    undo.addEventListener("click", async () => {
      const id = tidy.undoId;
      tidy.undoId = null;
      tidy.msg = null;
      if (!(await call("restore_sound", { id }))) renderStats();
    });
    msg.append(" ", undo);
  }
  for (const b of $$(":scope > button", tidyBar)) b.hidden = !tidy.on;
  const all = $('[data-action="tidy-all"]', tidyBar);
  all.textContent = n && n === never.length ? "Tout décocher" : "Tout cocher";
  const del = $('[data-action="tidy-delete"]', tidyBar);
  del.disabled = !n;
  del.textContent = n ? `Supprimer ${plural(n, "son")}` : "Supprimer";
}

function resetTidy(on) {
  Object.assign(tidy, { on, msg: null, undoId: null });
  tidy.picked.clear();
  renderStats();
}
$('[data-action="tidy"]', dlgStats).addEventListener("click", () => resetTidy(true));
$('[data-action="tidy-done"]', dlgStats).addEventListener("click", () => resetTidy(false));
$('[data-action="tidy-all"]', dlgStats).addEventListener("click", () => {
  const never = state.config.sounds.filter((s) => !s.plays);
  if (tidy.picked.size === never.length) tidy.picked.clear();
  else for (const s of never) tidy.picked.add(s.id);
  renderStats();
});
$('[data-action="tidy-delete"]', dlgStats).addEventListener("click", async () => {
  const ids = [...tidy.picked];
  if (!ids.length) return;
  if (ids.length > 1) {
    const v = await ask(`Supprimer ces ${ids.length} sons ?`, "Tu pourras encore l'annuler juste après.", [
      { label: "Garder", value: "keep" },
      { label: "Supprimer", value: "delete", kind: "danger" },
    ]);
    if (v !== "delete") return;
  }
  const name = state.config.sounds.find((s) => s.id === ids[0])?.name;
  Object.assign(tidy, {
    on: false,
    msg: ids.length > 1 ? `${ids.length} sons supprimés.` : `« ${name} » supprimé.`,
    undoId: ids[0],
  });
  tidy.picked.clear();
  if (!(await call("remove_sounds", { ids }))) resetTidy(false);
});

function openStats() {
  resetTidy(false);
  dlgStats.showModal();
}

$('[data-action="close"]', dlgStats).addEventListener("click", () => dlgStats.close());
$('[data-action="reset"]', dlgStats).addEventListener("click", async () => {
  const ok = await ask("Remettre les statistiques à zéro ?", "Le compteur de lectures de chaque son repart de zéro.", [
    { label: "Annuler", value: "no" },
    { label: "Remettre à zéro", value: "yes", kind: "danger" },
  ]);
  if (ok !== "yes") return;
  try {
    render(await invoke("reset_stats"));
    renderStats();
  } catch (e) {
    toast(String(e), true);
  }
});

// ---------- Barre du haut ----------

$("#btn-add").addEventListener("click", () => addFiles("pick_sounds"));

// Écran vide : les 3 étapes, cochées au fur et à mesure (l'assistant fait le détail).
function renderStartSteps() {
  const s = state.config.settings;
  const done = {
    cable: !!state.devices.vb_cable,
    discord: !!state.devices.vb_cable && !!s.virtual_device && !!s.setup_done,
    sound: state.config.sounds.length > 0,
    room: !!s.room_code,
  };
  for (const li of $$("#empty [data-step]")) {
    const ok = done[li.dataset.step];
    li.classList.toggle("done", ok);
    $(".mark", li).textContent = ok ? "✓" : String([...li.parentNode.children].indexOf(li) + 1);
    const btn = $("button", li);
    if (btn) btn.hidden = ok;
  }
}
for (const b of $$('#empty [data-action="start-wizard"]')) b.addEventListener("click", () => openWizard());
$('#empty [data-action="start-add"]').addEventListener("click", () => addFiles("pick_sounds"));
$('#empty [data-action="start-online"]').addEventListener("click", () => $("#btn-online").click());
$('#empty [data-action="start-import"]').addEventListener("click", () => importPack());
$('#empty [data-action="start-follow"]').addEventListener("click", () => openFollow());
$('#empty [data-action="start-room"]').addEventListener("click", async () => {
  await openSettings();
  showSettingsTab("friends");
  formSettings.room_code.focus();
});
$("#btn-stop").addEventListener("click", () => call("stop_all"));
$("#btn-settings").addEventListener("click", openSettings);
$("#cable-status").addEventListener("click", () => (state.devices.vb_cable ? openDiagnostics() : openWizard()));
$("#btn-stats").addEventListener("click", openStats);
// Fenêtre cachée (barre des tâches, près de l'horloge) : une lettre tapée par
// mégarde dans la recherche ne doit pas masquer des sons à la réouverture.
document.addEventListener("visibilitychange", () => {
  const search = $("#search");
  if (document.hidden && search.value && document.activeElement !== search) {
    search.value = "";
    renderGrid();
  }
});
$("#search").addEventListener("input", () => {
  // Chercher un son ramène aux sons.
  if (sendOpen) { closeSendView(); renderTabs(); }
  renderGrid();
});
$("#search").addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    if (!e.target.value) return e.target.blur();
    e.target.value = "";
    renderGrid();
  } else if (e.key === "Enter") {
    // Entrée joue le premier son trouvé.
    const pad = $("#grid .pad.first-hit");
    if (!pad) {
      // Aucun son trouvé : Entrée lance la première action proposée.
      const action = $("#search-actions button");
      if (action) {
        e.preventDefault();
        action.click();
      }
      return;
    }
    e.preventDefault();
    flash(pad.dataset.id);
    playSound(pad.dataset.id);
  } else if (e.key === "ArrowDown") {
    const pad = $("#grid .pad");
    if (pad) {
      e.preventDefault();
      pad.focus();
    }
  }
});
// Ctrl+O : ajouter des sons. Ctrl+, : réglages. Ctrl+F : la recherche. Ctrl+Tab / Ctrl+Maj+Tab : onglet suivant / précédent.
// Échap, quand il n'y a rien d'autre à fermer : arrête les sons comme « Stop ».
document.addEventListener("keydown", (e) => {
  if (e.defaultPrevented || e.altKey || e.metaKey || document.querySelector("dialog[open]")) return;
  if (e.ctrlKey && !e.shiftKey && e.key === ",") {
    e.preventDefault();
    openSettings();
  } else if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "o") {
    e.preventDefault();
    addFiles("pick_sounds");
  } else if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "f") {
    e.preventDefault();
    const q = sendOpen ? formClip.q : $("#search");
    q.focus();
    q.select();
  } else if (e.ctrlKey && e.key === "Tab") {
    const tabs = $$("#tabs .tab");
    if (tabs.length < 2) return;
    e.preventDefault();
    const i = tabs.findIndex((b) => b.classList.contains("active"));
    tabs[(i + (e.shiftKey ? tabs.length - 1 : 1)) % tabs.length].click();
  } else if (e.key === "Escape" && !e.ctrlKey && !e.shiftKey && playing.length && !selecting && !selection.size) {
    if (e.target.closest?.("input, textarea, select, [contenteditable]")) return;
    e.preventDefault();
    call("stop_all");
  } else if (e.key === "Escape" && !e.ctrlKey && !e.shiftKey && sendOpen && !selecting && !selection.size) {
    // Dans « Envoyer », Échap ramène aux sons (un premier Échap vide d'abord le champ où on tape).
    if (e.target.closest?.("input, textarea")?.value || e.target.closest?.("select, [contenteditable]")) return;
    e.preventDefault();
    closeSendView();
    renderTabs();
    renderGrid();
  }
});
// Taper une lettre n'importe où lance la recherche, sans cliquer dedans.
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && (selecting || selection.size) && !document.querySelector("dialog[open]")) {
    return clearSelection();
  }
  if (e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey || e.key.length !== 1 || e.key === " ") return;
  if (document.querySelector("dialog[open]")) return;
  if (e.target.closest?.("input, textarea, select, [contenteditable]")) return;
  // Onglet « Envoyer » : on tape dans sa recherche à lui.
  if (sendOpen) {
    if (sendStep !== "pick") return;
    e.preventDefault();
    formClip.q.focus();
    formClip.q.value += e.key;
    return formClip.q.dispatchEvent(new Event("input"));
  }
  const search = $("#search");
  e.preventDefault();
  search.focus();
  search.value += e.key;
  renderGrid();
});
$("#mic-toggle").addEventListener("click", () => call("set_mic_muted", { muted: !state.mic_muted }));
listen("mic-muted", ({ payload }) => {
  state.mic_muted = payload;
  renderMic();
});

$("#top-online").addEventListener("click", () => $("#btn-online").click());
$("#top-random").addEventListener("click", () => $("#btn-random").click());
$("#btn-random").addEventListener("click", async () => {
  if (!state.config.sounds.some((s) => !tabCategory() || s.category === tabCategory())) {
    return toast("Aucun son dans cet onglet", true);
  }
  const id = await call("play_random", { category: tabCategory() });
  if (id) flash(id);
});

$("#btn-export").addEventListener("click", async () => {
  const n = await call("export_pack", { category: tabCategory() });
  if (n) toast(n > 1 ? `Pack enregistré (${n} sons)` : "Pack enregistré (1 son)");
});

$("#btn-import").addEventListener("click", () => importPack());

// Barre des onglets collée sous la barre du haut : sa position sert aux titres
// de groupe, qui restent visibles juste en dessous pendant le défilement.
{
  const root = document.documentElement;
  const sync = () => {
    const top = $(".sg-top").offsetHeight;
    root.style.setProperty("--topbar-h", top + "px");
    root.style.setProperty("--sticky-h", top + $(".sg-tabs").offsetHeight + "px");
    root.style.setProperty("--dock-h", $("#dock").offsetHeight + "px");
  };
  new ResizeObserver(sync).observe($(".sg-tabs"));
  new ResizeObserver(sync).observe($(".sg-top"));
  new ResizeObserver(sync).observe($("#dock"));
  sync();
}

// Menu « ⋯ » de la barre des onglets : sélection, export et import.
const tabMoreBtn = $("#btn-more");
const tabMoreMenu = $("#more-menu");
function setTabMoreMenu(open) {
  // Le partage par lien concerne un onglet à toi : pas « Tous », « Favoris », « Récents »…
  $("#btn-publish").hidden = !tabCategory();
  tabMoreMenu.hidden = !open;
  tabMoreBtn.setAttribute("aria-expanded", String(open));
  tabMoreBtn.classList.toggle("on", open);
  if (open) $("button", tabMoreMenu).focus();
}
tabMoreBtn.addEventListener("click", () => setTabMoreMenu(tabMoreMenu.hidden));
{
  const grip = $("#side-resize");
  const resize = (w) => Display.set("side", clampSideW(w));
  grip.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    grip.setPointerCapture(e.pointerId);
    grip.classList.add("dragging");
    const move = (ev) => Display.live("side", clampSideW(ev.clientX));
    const up = (ev) => {
      grip.removeEventListener("pointermove", move);
      grip.removeEventListener("pointerup", up);
      grip.removeEventListener("pointercancel", up);
      grip.classList.remove("dragging");
      Display.live("side", clampSideW(ev.clientX));
      Display.settle();
    };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("pointerup", up);
    grip.addEventListener("pointercancel", up);
  });
  grip.addEventListener("dblclick", () => resize(Display.BASE.side));
  grip.addEventListener("keydown", (e) => {
    const step = e.key === "ArrowRight" ? 20 : e.key === "ArrowLeft" ? -20 : 0;
    if (!step) return;
    e.preventDefault();
    e.stopPropagation();
    resize(Display.d.side + step);
  });
}
const swapTabsSide = () => Display.set("pos", Display.d.pos === "gauche" ? "haut" : "gauche");
$("#btn-side-tabs").addEventListener("click", () => {
  swapTabsSide();
  toast(Display.d.pos === "gauche" ? "Onglets à gauche. Pour les remettre en haut : ⋯" : "Onglets en haut");
});
// Une action choisie referme le menu.
tabMoreMenu.addEventListener("click", (e) => e.target.closest("button") && setTabMoreMenu(false));
document.addEventListener("pointerdown", (e) => {
  if (!tabMoreMenu.hidden && !e.target.closest(".more")) setTabMoreMenu(false);
});
tabMoreMenu.addEventListener("keydown", (e) => {
  const items = $$("button", tabMoreMenu);
  const i = items.indexOf(document.activeElement);
  if (e.key === "Escape") {
    e.stopPropagation();
    setTabMoreMenu(false);
    tabMoreBtn.focus();
  } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    items[(i + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length].focus();
  }
});

// ---------- Signal : menus « Ajouter » et « Plus », barre du bas ----------

/** Ligne de menu sur deux lignes : ce que ça fait, puis une précision. */
function menuItem(icon, label, sub, run) {
  const b = ctxItem(icon, "", run);
  b.classList.add("two");
  b.append(el("span", { className: "mi-txt" }, el("b", {}, label), ...(sub ? [el("small", {}, sub)] : [])));
  return b;
}
/** Ouvre un menu sous (ou au-dessus d') un bouton, bord droit aligné. */
function menuUnder(btn, items, above = false) {
  const r = btn.getBoundingClientRect();
  showCtxMenu(items, r.right, above ? r.top - 8 : r.bottom + 6, { above, alignRight: true });
}

// « Ajouter » : toutes les façons de faire entrer un son.
const addMenuBtn = $("#btn-add-menu");
function addMenuItems() {
  return [
    menuItem("folder", "Des fichiers", "MP3, WAV, OGG… ou glisse-les dans la fenêtre (Ctrl+O)", () => addFiles("pick_sounds")),
    menuItem("link", "Un lien", "YouTube, TikTok, Instagram, X, Spotify (ou Ctrl+V dans la fenêtre)", () => {
      $("#btn-online").click();
      $("#link-form textarea").focus();
    }),
    menuItem("globe", "Chercher en ligne", "Des milliers de sons prêts à jouer", () => $("#btn-online").click()),
    menuItem("mic", "Enregistrer avec le micro", "Ta voix ou ce que tu entends", () => $("#btn-record").click()),
    menuItem("speech", "Texte lu à voix haute", "Tape une phrase, elle devient un son", () => $("#btn-tts").click()),
    document.createElement("hr"),
    menuItem("download", "Un pack de sons", "Un fichier .zip partagé par un pote", () => $("#btn-import").click()),
    menuItem("inbox", "Suivre le pack d'un pote", "Ses nouveaux sons arrivent tout seuls", () => $("#btn-follow").click()),
  ];
}
addMenuBtn.addEventListener("click", () => (ctxMenu.hidden ? menuUnder(addMenuBtn, addMenuItems()) : closeCtxMenu()));

// « Plus », en bas : ce qui part dans Discord en dehors des sons, et le reste.
const dockMoreBtn = $("#btn-dock-more");
function dockMenuItems() {
  const s = state.config.settings;
  const live = share.active && share.state === "live";
  const scheduled = (s.scheduled || []).length;
  const items = [
    menuItem("volume", "Partager une appli", share.active ? (live ? `En direct : ${share.app}` : `En attente de ${share.app}`) : "Spotify, un jeu, une vidéo : tes potes entendent son son", () => $("#share-pill").click()),
    menuItem("rewind", "Rejouer les 30 dernières secondes", "Ce qui vient de se dire, renvoyé dans Discord", () => $("#btn-replay").click()),
    document.createElement("hr"),
    menuItem("shuffle", "Un son au hasard", tabCategory() ? `Dans « ${tabCategory()} »` : "Parmi tous tes sons", () => $("#btn-random").click()),
    menuItem("dice", "Mode Surprise", state.surprise_on ? "Activé : des sons partent tout seuls" : "Des sons qui partent tout seuls, au hasard", () => openSurprise()),
    menuItem("clock", "Sons programmés", scheduled ? `${scheduled} en attente` : "Un son qui part tout seul à l'heure choisie", () => openSchedule()),
  ];
  if (s.room_code) {
    items.push(
      document.createElement("hr"),
      menuItem("people", "Salon entre potes", room.connected ? `${room.members.length} en ligne : choisis chez qui jouer` : "Connexion…", () => $("#room-pill").click()),
      menuItem("moon", "Ne pas déranger", dndOn ? "Activé : rien de tes potes ne passe chez toi" : "Plus aucun son ni extrait de tes potes chez toi", () => dndBtn.click()),
    );
  }
  const dups = duplicateSounds().length;
  if (dups) items.push(document.createElement("hr"), menuItem("trash", "Enlever les sons en double", `${plural(dups, "son")} en trop (un pack ouvert deux fois ?)`, () => removeDuplicates()));
  items.push(document.createElement("hr"), menuItem("chart", "Statistiques", "Tes sons les plus joués, et le tri de ceux jamais joués", () => openStats()));
  return items;
}
dockMoreBtn.addEventListener("click", () => (ctxMenu.hidden ? menuUnder(dockMoreBtn, dockMenuItems(), true) : closeCtxMenu()));

/** Temps restant d'un son en cours : « −3,2 » sous une minute, « −1:23 » au-delà. */
function timeLeft(p) {
  if (!p.duration_ms) return "";
  const ms = p.looping ? p.duration_ms - (p.elapsed_ms % p.duration_ms) : Math.max(0, p.duration_ms - p.elapsed_ms);
  if (ms >= 60000) return "−" + formatDuration(ms);
  // Animations coupées : les secondes seulement.
  return "−" + (Display.d.motion === "off" ? String(Math.ceil(ms / 1000)) : (ms / 1000).toFixed(1).replace(".", ","));
}

// Barre du bas : le dernier son lancé, son temps restant, et combien d'autres
// jouent avec lui. Rien n'est redessiné tant que le texte ne change pas.
const dockNow = $("#dock-now");
const dockParts = { badge: $(".dock-badge", dockNow), name: $(".dock-name", dockNow), sub: $(".dock-sub", dockNow), time: $(".dock-time", dockNow) };
const dockShown = { id: null, sub: "", time: "" };
function renderDock() {
  const live = playing.filter((p) => p.id !== PREVIEW_ID);
  // Le plus récent : celui qui a le moins avancé.
  const p = live.reduce((a, b) => (a && a.elapsed_ms <= b.elapsed_ms ? a : b), null);
  const id = p?.id ?? null;
  if (id !== dockShown.id) {
    dockShown.id = id;
    dockNow.classList.toggle("idle", !p);
    const sound = p && soundById(id);
    const label = p ? nowName(id) : "";
    // nowName commence par l'emoji : il va dans la pastille, le nom à côté.
    const cut = label.indexOf(" ");
    // Le son a une image : elle prend la pastille (animée pendant qu'il
    // joue, fixe si les animations sont réduites), sinon son emoji.
    const image = sound?.image && (reducedMotion() ? sound.image_still || sound.image : sound.image);
    dockParts.badge.classList.toggle("has-image", !!image);
    if (image && !reducedMotion()) {
      const img = Object.assign(document.createElement("img"), { alt: "", draggable: false, src: fileSrc(image) });
      dockParts.badge.replaceChildren(img);
    } else if (image) {
      dockParts.badge.replaceChildren(stillCanvas(image));
    } else {
      dockParts.badge.textContent = p ? label.slice(0, cut) : "";
    }
    dockParts.name.textContent = p ? label.slice(cut + 1) : "Rien ne joue";
    dockNow.style.setProperty("--pad-color", sound?.color || "var(--muted)");
  }
  let sub = "Clique un son ou appuie sur sa touche";
  if (p) {
    const others = live.length - 1;
    const target = room.members.find((m) => m.id === room.target);
    sub = others ? `Et ${others} autre${others > 1 ? "s" : ""} son${others > 1 ? "s" : ""} en même temps` : p.looping ? "En boucle" : target ? `Joué chez ${target.name}` : "Joué dans Discord";
  }
  if (sub !== dockShown.sub) dockParts.sub.textContent = dockShown.sub = sub;
  const time = p ? timeLeft(p) : "";
  if (time !== dockShown.time) {
    dockShown.time = time;
    // Les chiffres gardent tous la même largeur (le compte à rebours ne
    // tremble pas) ; les deux-points et la virgule, eux, restent serrés.
    dockParts.time.replaceChildren(
      ...time.split(/([:,])/).map((part, i) => (i % 2 ? Object.assign(document.createElement("i"), { textContent: part }) : part)),
    );
  }
  let ratio = 0;
  if (p && p.duration_ms) ratio = p.looping ? (p.elapsed_ms % p.duration_ms) / p.duration_ms : Math.min(1, p.elapsed_ms / p.duration_ms);
  dockNow.style.setProperty("--progress", ratio);
}

// Volume des sons dans Discord, réglable sans ouvrir les réglages ni couper
// les sons en cours.
const dockVolume = $("#dock-volume");
function renderDockVolume() {
  if (document.activeElement !== dockVolume) dockVolume.value = state.config.settings.master_volume;
  $("#dock-volume-value").textContent = Math.round(dockVolume.value * 100) + " %";
}
dockVolume.addEventListener("input", () => {
  const volume = Number(dockVolume.value);
  state.config.settings.master_volume = volume;
  $("#dock-volume-value").textContent = Math.round(volume * 100) + " %";
  invoke("set_discord_volume", { volume }).catch((e) => toast(String(e), true));
});
// La souris relâchée, le curseur rend la main : les touches rejouent des sons.
dockVolume.addEventListener("change", () => dockVolume.blur());

// La barre de recherche trouve aussi les actions (« lien », « micro », « stat »…).
const SEARCH_ACTIONS = [
  ["plus", "Ajouter des fichiers", "ajouter fichier mp3 wav importer", () => addFiles("pick_sounds")],
  ["link", "Ajouter depuis un lien", "lien youtube tiktok instagram spotify url coller", () => addMenuItems()[1].click()],
  ["globe", "Chercher un son en ligne", "en ligne internet myinstants freesound telecharger", () => $("#btn-online").click()],
  ["mic", "Enregistrer avec le micro", "enregistrer micro voix", () => $("#btn-record").click()],
  ["speech", "Texte lu à voix haute", "texte voix lire tts parler", () => $("#btn-tts").click()],
  ["download", "Importer un pack de sons", "pack zip importer", () => $("#btn-import").click()],
  ["inbox", "Suivre le pack d'un pote", "suivre pack pote abonnement", () => $("#btn-follow").click()],
  ["send", "Envoyer un extrait à un pote", "envoyer extrait gif image video pote", () => openClipDialog()],
  ["volume", "Partager une appli", "partager appli spotify musique jeu", () => $("#share-pill").click()],
  ["rewind", "Rejouer les 30 dernières secondes", "rejouer 30 secondes replay", () => $("#btn-replay").click()],
  ["shuffle", "Un son au hasard", "hasard aleatoire random", () => $("#btn-random").click()],
  ["dice", "Mode Surprise", "surprise hasard tout seul", () => openSurprise()],
  ["clock", "Sons programmés", "programmer heure minuit plus tard", () => openSchedule()],
  ["chart", "Statistiques", "statistiques stats plus joues tri", () => openStats()],
  ["trash", "Enlever les sons en double", "double doublon doublons deux fois pack nettoyer", () => removeDuplicates()],
  ["check", "Sélectionner plusieurs sons", "selectionner plusieurs ranger supprimer", () => $("#btn-select").click()],
  ["upload", "Exporter en pack", "exporter pack zip partager", () => $("#btn-export").click()],
  ["folder", "Nouvel onglet", "onglet nouveau creer ranger", () => openTabDialog("new")],
  ["mic", "Réglages du micro", "micro bruit voix calibrer reglage", () => openSettings().then(() => showSettingsTab("mic"))],
  ["keyboard", "Raccourcis clavier", "raccourci touche clavier reglage", () => openSettings().then(() => showSettingsTab("keys"))],
  ["folder", "Onglets à gauche ou en haut", "barre laterale gauche cote colonne onglets haut menu", swapTabsSide],
  ["palette", "Changer l'affichage", "affichage theme couleur fond image texte taille cartes nuit jour contraste animations apparence", () => openDisplay()],
  ["sliders", "Réglages", "reglages parametres options", () => openSettings()],
].map(searchAction);
function searchAction([icon, label, words, run]) {
  return { icon, label, run, words: fold(label + " " + words).split(/[^\p{L}\p{N}]+/u).filter(Boolean) };
}
// « affichage jeu » : passer à un affichage enregistré.
let viewActions = [];
function listViewActions() {
  viewActions = Display.views.map((v, i) => searchAction(["palette", `Affichage « ${v.n} »`, "", () => Display.go(i)]));
}
listViewActions();
Display.onChange((changed) => changed.has("views") && listViewActions());
const searchActions = $("#search-actions");
/** Actions qui répondent à ce qui est tapé (au plus 4), au-dessus des sons :
 *  chaque mot tapé doit commencer un mot de l'action (« mi » trouve « micro »,
 *  pas « image »). */
function renderSearchActions(words) {
  const hits = words.length && words.join("").length >= 2 ? [...SEARCH_ACTIONS, ...viewActions].filter((a) => words.every((w) => a.words.some((p) => p.startsWith(w)))).slice(0, 4) : [];
  searchActions.hidden = !hits.length;
  searchActions.replaceChildren(
    ...hits.map((a) => {
      const b = el("button", { type: "button" }, svgIcon(a.icon), a.label);
      b.addEventListener("click", () => {
        $("#search").value = "";
        renderGrid();
        a.run();
      });
      return b;
    }),
  );
}

async function importPack(path) {
  const res = await call("import_pack", { path });
  if (!res) return;
  render(res.snapshot);
  const added = res.added > 1 ? `${res.added} sons ajoutés` : `${res.added} son ajouté`;
  // Le même pack ouvert deux fois : ses sons ne sont pas remis en double.
  const already = res.skipped ? `${plural(res.skipped, "son")} déjà là, pas mis en double` : "";
  if (res.errors.length) toast(`${added}${already ? ` (${already})` : ""}. Problèmes :\n${res.errors.join("\n")}`, true);
  else if (!res.added && res.skipped) toast("Ce pack est déjà dans ta soundboard : rien n'a été mis en double");
  else toast(already ? `${added} · ${already}` : added);
}

/** Sons en double : même fichier, même nom, même découpe (un pack ouvert deux
 *  fois). On garde celui qui sert (raccourci, son d'arrivée, mot magique,
 *  heure programmée, Surprise, favori), sinon le plus joué, sinon le premier. */
function duplicateSounds() {
  const groups = new Map();
  for (const s of state.config.sounds) {
    if (!s.pack_key) continue;
    const k = JSON.stringify([s.pack_key, s.name, s.start_ms, s.end_ms, s.cuts, s.fx]);
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(s);
  }
  const s0 = state.config.settings;
  const used = new Set([s0.arrival_sound, ...(s0.scheduled ?? []).map((x) => x.sound_id), ...(s0.surprise_sounds ?? [])]);
  const extra = [];
  for (const g of groups.values()) {
    if (g.length < 2) continue;
    const score = (s) => (s.hotkey ? 8e9 : 0) + (used.has(s.id) || s.magic_word ? 4e9 : 0) + (s.favorite ? 2e9 : 0) + Math.min(s.plays || 0, 1e9);
    const keep = g.reduce((a, b) => (score(b) > score(a) ? b : a));
    extra.push(...g.filter((s) => s !== keep));
  }
  return extra;
}

async function removeDuplicates() {
  const extra = duplicateSounds();
  if (!extra.length) return toast("Aucun son en double");
  const v = await ask(
    `Enlever ${plural(extra.length, "son")} en double ?`,
    "Un exemplaire de chaque son reste à sa place. Tu pourras encore l'annuler juste après.",
    [
      { label: "Garder", value: "keep" },
      { label: "Enlever", value: "delete", kind: "danger" },
    ],
  );
  if (v !== "delete") return;
  const res = await call("remove_sounds", { ids: extra.map((s) => s.id) });
  if (res) toast(`${plural(extra.length, "son")} en double enlevé${extra.length > 1 ? "s" : ""}`, false, { label: "Annuler", run: () => call("restore_sound", { id: extra[0].id }) });
}

// ---------- Taille des pads ----------

// Le même réglage que Réglages › Affichage › « Taille des cartes ».
const sizeInput = $("#pad-size");
sizeInput.addEventListener("input", () => {
  Display.live("size", Number(sizeInput.value));
  $("#grid").classList.toggle("compact", Display.d.size < 130);
});
sizeInput.addEventListener("change", () => Display.settle());

// ---------- Ajout par lien ----------

const LINK_RE = /^https?:\/\/\S+$/i;
/** Les liens d'un texte collé (un par ligne, ou séparés par des espaces), sans doublon. */
const linksIn = (text) => [...new Set(text.split(/\s+/).filter((t) => LINK_RE.test(t)))];
/** Le texte n'est-il fait que de liens ? (Un message qui en cite un n'est pas un ajout.) */
const onlyLinks = (text) => !!text.trim() && text.trim().split(/\s+/).every((t) => LINK_RE.test(t));

const YOUTUBE_RE = /^https?:\/\/((www|m|music)\.)?(youtube\.com|youtu\.be)\//i;
// Reel (ou vidéo) Instagram public : son récupéré comme pour YouTube.
const INSTAGRAM_RE = /^https?:\/\/((www|m)\.)?instagram\.com\/(reels?|p|tv)\/|^https?:\/\/instagr\.am\//i;
// Vidéo TikTok (lien complet ou court) et message X avec une vidéo : pareil.
const TIKTOK_RE = /^https?:\/\/(((www|m)\.)?tiktok\.com\/(@[^/]+\/video|t)\/|(vm|vt)\.tiktok\.com\/)/i;
const X_RE = /^https?:\/\/((www|mobile)\.)?(x|twitter)\.com\/[^/]+\/status\//i;
// Le son de Spotify est protégé : on lit le titre et l'artiste du morceau,
// et on le cherche sur YouTube.
const SPOTIFY_RE = /^https?:\/\/(open\.spotify\.com|([a-z0-9-]+\.)?spotify\.link|spotify\.app\.link)\//i;

// ---------- Avancement d'un ajout par lien, et ✕ pour l'annuler ----------

const importBar = $("#import-bar");
const importJobs = new Set();
let importBase = ""; // texte affiché pendant le téléchargement
// Liens ajoutés à la suite : combien en tout, et combien sont finis.
const importWave = { total: 0, done: 0 };
let importTurn = Promise.resolve(); // chaque lien attend la fin du précédent

// Dans la fenêtre « Ajouter » ouverte, la barre se met sous le champ du lien
// (une fenêtre ouverte cache tout ce qui est derrière) ; sinon, en bas à droite.
function placeImportBar() {
  const dlg = $("#dlg-online");
  if (dlg.open) $("#link-form").after(importBar);
  else if (importBar.parentElement !== document.body) document.body.append(importBar);
  importBar.classList.toggle("inline", dlg.open);
}
new MutationObserver(placeImportBar).observe($("#dlg-online"), { attributes: true, attributeFilter: ["open"] });

/** `pct` : avancement de 0 à 100, ou null quand on ne le connaît pas encore. */
function importShow(label, pct = null) {
  if (label) importBase = label;
  const done = pct !== null && pct >= 100;
  const rank = importWave.total > 1 ? `${Math.min(importWave.done + 1, importWave.total)} sur ${importWave.total} · ` : "";
  $(".import-label", importBar).textContent = rank + (done ? "Préparation du son…" : importBase);
  importBar.classList.toggle("waiting", pct === null || done);
  importBar.style.setProperty("--p", pct ?? 0);
  $(".import-pct", importBar).textContent = pct === null || done ? "" : `${pct} %`;
}

// Un ajout commence : la barre s'affiche. `job.stopped` se résout sur ✕.
function importStart(label) {
  const job = { cancelled: false };
  job.stopped = new Promise((resolve) => (job.stop = resolve));
  importJobs.add(job);
  importWave.total++;
  // Un autre lien est en cours : le texte affiché reste le sien.
  importShow(importJobs.size > 1 ? null : label);
  placeImportBar();
  importBar.hidden = false;
  return job;
}
function importEnd(job) {
  if (importJobs.delete(job)) importWave.done++;
  if (!importJobs.size) importReset();
}
function importReset() {
  importBar.hidden = true;
  importWave.total = importWave.done = 0;
}

$(".import-cancel", importBar).addEventListener("click", () => {
  for (const job of importJobs) {
    job.cancelled = true;
    job.stop(false);
  }
  importJobs.clear();
  importReset();
  invoke("cancel_link_import").catch(() => {});
  if (!$("#dlg-online").open) toast("Ajout annulé");
});

listen("link-progress", ({ payload }) => {
  if (importJobs.size) importShow(null, payload);
});

/** Ajoute le son de chaque lien, l'un après l'autre, dans l'onglet `tab`.
 *  Un seul lien : comme avant, une vidéo s'ouvre sur la découpe. Plusieurs :
 *  on les nomme et on les range ensemble à la fin. Renvoie vrai si au moins
 *  un son est arrivé. */
async function addLinks(urls, tab = tabCategory()) {
  const many = urls.length > 1;
  const errors = [];
  const got = await Promise.all(urls.map((url) => addFromLink(url, tab, many ? (e) => errors.push(`${shortLink(url)} : ${e}`) : null)));
  // Tout ce qui est arrivé, même avant un ✕ ou dans une liste commencée.
  const ids = got.flat();
  if (many && (ids.length || errors.length)) {
    if (ids.length) showAdded(ids, errors);
    else toast(`Aucun son récupéré.\n${errors.join("\n")}`, true);
  }
  return ids.length > 0;
}
const shortLink = (url) => url.replace(/^https?:\/\/(www\.)?/i, "").slice(0, 40);

// Ajoute le son d'un lien ; renvoie les sons arrivés. Sur ✕, rend la main
// tout de suite : l'appli arrête le téléchargement de son côté.
// `onError` : le lien fait partie d'un lot, rien ne s'ouvre à la fin.
function addFromLink(url, tab, onError) {
  const job = importStart("Téléchargement du son…");
  Object.assign(job, { tab, onError });
  const run = async () => {
    if (job.cancelled) return [];
    importShow("Téléchargement du son…");
    if (YOUTUBE_RE.test(url)) return addFromYoutube(url, "YouTube", job);
    if (INSTAGRAM_RE.test(url)) return addFromYoutube(url, "Instagram", job);
    if (TIKTOK_RE.test(url)) return addFromYoutube(url, "TikTok", job);
    if (X_RE.test(url)) return addFromYoutube(url, "X", job);
    if (SPOTIFY_RE.test(url)) return addFromSpotify(url, job);
    const opts = { tab, onError };
    const res = await call("add_from_url", { url }, opts);
    if (res && !job.cancelled && !onError) showAdded(opts.added);
    return res ? opts.added : [];
  };
  const work = importTurn.then(run).finally(() => importEnd(job));
  importTurn = work.catch(() => {});
  return Promise.race([work, job.stopped.then(() => [])]);
}

// Les vidéos sont longues : on ouvre la découpe juste après l'ajout.
async function addFromYoutube(url, site, job) {
  importShow(`Récupération du son sur ${site}…`);
  const res = await call("add_from_youtube", { url }, { tab: job.tab, onError: job.onError });
  if (!res) return [];
  render(res.snapshot);
  if (job.cancelled || job.onError) return [res.id]; // ✕ juste après l'arrivée, ou lot de liens
  const sound = soundById(res.id);
  if (!sound) return [];
  if (otherDialogOpen()) {
    // Une autre fiche est ouverte : on ne la remplace pas.
    toast("Son ajouté", false, { label: "Découper", run: () => openSoundDialog(soundById(res.id) ?? sound) });
  } else {
    toast("Son ajouté : garde le passage qui t'intéresse avec la découpe");
    dlgOnline.close();
    openSoundDialog(sound);
  }
  return [res.id];
}
async function addFromSpotify(url, job) {
  importShow("Lecture du morceau Spotify…");
  try {
    const q = await invoke("spotify_query", { url });
    if (job.cancelled) return [];
    importShow(`Recherche de « ${q} » sur YouTube…`);
    const [hit] = await invoke("clip_search_videos", { query: q, start: 1 });
    if (job.cancelled) return [];
    if (!hit) throw `« ${q} » introuvable sur YouTube`;
    return addFromYoutube(hit.url, "YouTube", job);
  } catch (err) {
    if (!job.cancelled) (job.onError ?? ((e) => toast(e, true)))(String(err));
    return [];
  }
}
// Étapes annoncées par l'appli (installation de yt-dlp, nouvel essai…) :
// dans la barre pendant un ajout, sinon en message.
listen("youtube-status", ({ payload }) => (importJobs.size ? importShow(payload) : toast(payload)));

// Ctrl+V d'un lien n'importe où dans la fenêtre (hors champ de texte).
document.addEventListener("paste", (e) => {
  // Une image collée (capture d'écran) part vers « Envoyer », même depuis un champ de texte.
  // Word et Excel joignent une image au texte copié : là, c'est le texte qu'on veut coller.
  const image = !e.clipboardData?.getData("text/plain") && [...(e.clipboardData?.files ?? [])].find((f) => PASTED_IMAGE[f.type]);
  if (image && !document.querySelector("dialog[open]")) {
    e.preventDefault();
    return pasteClipImage(image);
  }
  if (e.target.closest?.("input, textarea") || document.querySelector("dialog[open]")) return;
  const text = e.clipboardData?.getData("text")?.trim() ?? "";
  const code = invitedCode(text);
  if (code) {
    e.preventDefault();
    joinFromInvitation(code);
  } else if (LINK_RE.test(text) && sendOpen) {
    // Onglet « Envoyer » : le lien devient un extrait, pas un son.
    e.preventDefault();
    setSendStep("pick");
    formClip.q.value = text;
    formClip.q.dispatchEvent(new Event("input"));
    fetchClipLink(text);
  } else if (onlyLinks(text)) {
    e.preventDefault();
    addLinks(linksIn(text));
  }
});

// Champ des liens : il grandit avec le nombre de lignes, Entrée ajoute.
const linkInput = $("#link-form").link;
const fitLinkInput = () => (linkInput.rows = Math.min(5, linkInput.value.split("\n").length));
linkInput.addEventListener("input", fitLinkInput);
linkInput.addEventListener("keydown", (e) => {
  if (e.key !== "Enter" || e.shiftKey) return;
  e.preventDefault();
  $("#link-form").requestSubmit();
});
$("#link-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const input = linkInput;
  const urls = linksIn(input.value);
  if (!urls.length) return toast("Colle un lien qui commence par http:// ou https://", true);
  const btn = $("#link-form button");
  btn.disabled = true;
  btn.textContent = "…";
  const ok = await addLinks(urls, $("#online-tab").value || null);
  btn.disabled = false;
  btn.textContent = "Ajouter";
  if (ok) input.value = "";
  fitLinkInput();
});

// ---------- Sons tout juste ajoutés : onglet, nom et emoji ----------

const NEW_TAB = "\u0000new";
/** Liste des onglets, avec « Nouvel onglet… » au bout. */
function fillTabSelect(select, value) {
  select.replaceChildren(
    new Option("Sans onglet", ""),
    ...categories().map((c) => new Option(tabStyle(c).emoji ? `${tabStyle(c).emoji} ${c}` : c, c)),
    new Option("＋ Nouvel onglet…", NEW_TAB),
  );
  select.value = value ?? "";
  select.dataset.last = select.value;
}
for (const select of [$("#online-tab"), $("#added-tab")]) {
  select.addEventListener("change", () => {
    if (select.value !== NEW_TAB) return void (select.dataset.last = select.value);
    openTabDialog("new", "", (name) => fillTabSelect(select, name ?? select.dataset.last));
  });
}

/** Une fenêtre autre que « En ligne » est ouverte : on ne passe pas devant. */
const otherDialogOpen = () => $$("dialog[open]").some((d) => d !== dlgOnline);

const dlgAdded = $("#dlg-added");
let addedIds = [];
enterSaves(dlgAdded);

/** Après un ajout : propose le rangement, ou l'annonce si une fenêtre est ouverte. */
function showAdded(ids, errors = []) {
  if (!ids?.length) return;
  if (otherDialogOpen()) {
    const text = `${plural(ids.length, "son")} ajouté${ids.length > 1 ? "s" : ""}`;
    return toast(errors.length ? `${text}, ${plural(errors.length, "lien")} raté${errors.length > 1 ? "s" : ""}` : text, false, { label: "Nommer et ranger", run: () => showAdded(ids, errors) });
  }
  dlgOnline.close();
  openAdded(ids, errors);
}

function openAdded(ids, errors = []) {
  const sounds = ids.map(soundById).filter(Boolean);
  if (!sounds.length) return;
  addedIds = sounds.map((s) => s.id);
  $("h2", dlgAdded).textContent = sounds.length > 1 ? `${sounds.length} sons ajoutés` : "Son ajouté";
  const err = $("#added-errors");
  err.hidden = !errors.length;
  err.textContent = errors.length ? `Pas récupéré${errors.length > 1 ? "s" : ""} :\n${errors.join("\n")}` : "";
  fillTabSelect($("#added-tab"), sounds[0].category);
  $("#added-list").replaceChildren(...sounds.map(addedRow));
  dlgAdded.returnValue = "";
  dlgAdded.showModal();
  const first = $("#added-list .added-name");
  first.focus();
  first.select();
}

function addedRow(sound) {
  const row = document.createElement("div");
  row.className = "added-row";
  row.dataset.id = sound.id;
  const emoji = document.createElement("input");
  emoji.className = "emoji-input added-emoji";
  emoji.maxLength = 16;
  emoji.value = sound.emoji ?? "";
  emoji.placeholder = autoEmoji(sound.name) || "🙂";
  emoji.title = "Emoji de la tuile";
  emoji.setAttribute("aria-label", `Emoji de ${sound.name}`);
  // Les emojis proposés s'ouvrent sous la ligne qu'on règle.
  const picks = document.createElement("div");
  picks.className = "emoji-picks";
  picks.hidden = true;
  emoji.addEventListener("focus", () => {
    for (const p of $$("#added-list .emoji-picks")) p.hidden = p !== picks;
    emojiPicks(picks, emoji);
  });
  emoji.addEventListener("input", () => emojiPicks(picks, emoji));
  const name = document.createElement("input");
  name.className = "added-name";
  name.maxLength = 80;
  name.value = sound.name;
  name.setAttribute("aria-label", "Nom du son");
  name.addEventListener("focus", () => (picks.hidden = true));
  name.addEventListener("input", () => (emoji.placeholder = autoEmoji(name.value) || "🙂"));
  const play = document.createElement("button");
  play.type = "button";
  play.className = "icon ghost";
  play.textContent = "▶";
  play.title = "Écouter dans ton casque";
  play.setAttribute("aria-label", play.title);
  play.addEventListener("click", () => {
    const s = soundById(sound.id);
    if (s) call("preview_sound", { id: s.id, startMs: s.start_ms, endMs: s.end_ms ?? null, cuts: s.cuts ?? [], volume: s.volume, fx: s.fx });
  });
  row.append(emoji, name, play, picks);
  return row;
}

$('[data-action="cancel"]', dlgAdded).addEventListener("click", () => dlgAdded.close());
dlgAdded.addEventListener("close", async () => {
  invoke("stop_preview").catch(() => {});
  if (dlgAdded.returnValue !== "save") return;
  const category = $("#added-tab").value;
  const patches = $$("#added-list .added-row").map((row) => ({
    id: row.dataset.id,
    name: $(".added-name", row).value,
    emoji: $(".added-emoji", row).value.trim(),
    category,
  }));
  if (await call("edit_sounds", { patches })) toast(category ? `Rangé dans « ${category} »` : "Enregistré");
});

/** Fichiers du PC (choisis ou glissés sur la fenêtre). */
async function addFiles(cmd, args) {
  const opts = {};
  await call(cmd, args, opts);
  showAdded(opts.added);
}

// ---------- Nouvelle version ----------

const banner = $("#update-banner");
// Avancement du téléchargement en cours (null s'il n'y en a pas).
let updateProgress = null;
listen("update-progress", ({ payload }) => updateProgress?.(payload));
// Télécharge et installe la nouvelle version ; `onStatus` affiche l'avancement.
async function installUpdate(info, onStatus) {
  onStatus(`Téléchargement de la version ${info.version}, l'app va redémarrer toute seule.`);
  updateProgress = ({ percent, done }) => {
    const how = percent == null ? `${(done / 1e6).toFixed(1)} Mo` : `${percent} %`;
    onStatus(percent === 100 ? `Installation de la version ${info.version}… l'app va redémarrer toute seule.` : `Téléchargement de la version ${info.version} : ${how}`);
  };
  try {
    await invoke("install_update");
    return true;
  } catch (e) {
    // Version publiée sans mise à jour intégrée, ou pas de connexion.
    onStatus(`Mise à jour impossible : ${e}`);
    return false;
  } finally {
    updateProgress = null;
  }
}
async function checkUpdate() {
  let info = null;
  try {
    info = await invoke("check_update");
  } catch {
    return; // Pas de connexion : on réessaiera au prochain lancement.
  }
  if (!info) return;
  const text = $("span", banner);
  text.textContent = `Une nouvelle version (${info.version}) est disponible. Tes sons et réglages sont gardés.`;
  banner.hidden = false;
  $('[data-action="download"]', banner).onclick = () => call("open_release_page", { url: info.url });
  const install = $('[data-action="install"]', banner);
  install.onclick = async () => {
    install.disabled = true;
    install.textContent = "Mise à jour…";
    if (!(await installUpdate(info, (m) => (text.textContent = m)))) {
      install.disabled = false;
      install.textContent = "Mettre à jour";
    }
  };
}

// Bouton des réglages : vérifie à la demande, puis installe si une version est là.
const updateStatus = $("#update-status");
const updateBtn = $('[data-action="check-update"]', dlgSettings);
let currentVersion = "";
window.__TAURI__.app.getVersion().then((v) => {
  currentVersion = v;
  updateStatus.textContent = `Version actuelle : ${v}`;
});
let pendingUpdate = null;
updateBtn.addEventListener("click", async () => {
  updateBtn.disabled = true;
  if (pendingUpdate) {
    updateBtn.textContent = "Mise à jour…";
    if (!(await installUpdate(pendingUpdate, (m) => (updateStatus.textContent = m)))) {
      updateBtn.disabled = false;
      updateBtn.textContent = "Réessayer";
    }
    return;
  }
  updateBtn.textContent = "Recherche…";
  try {
    pendingUpdate = await invoke("check_update");
    updateStatus.textContent = pendingUpdate
      ? `Version ${pendingUpdate.version} disponible (tu as la ${currentVersion}).`
      : `Tu as la dernière version (${currentVersion}).`;
    updateBtn.textContent = pendingUpdate ? "Mettre à jour" : "Rechercher";
  } catch (e) {
    updateStatus.textContent = `Pas de connexion à GitHub : ${e}`;
    updateBtn.textContent = "Réessayer";
  }
  updateBtn.disabled = false;
});
$('[data-action="dismiss"]', banner).addEventListener("click", () => (banner.hidden = true));

// ---------- Fichiers glissés depuis l'Explorateur ----------

const overlay = $("#drop-overlay");
listen("tauri://drag-enter", () => {
  $("p", overlay).textContent = sendOpen ? "Lâche l'image ou la vidéo pour l'envoyer" : "Lâche tes fichiers pour les ajouter";
  overlay.hidden = false;
});
listen("tauri://drag-leave", () => (overlay.hidden = true));
listen("tauri://drag-drop", async (event) => {
  overlay.hidden = true;
  const all = event.payload?.paths ?? [];
  // Un .zip glissé : pack de sons ou sauvegarde complète, reconnu tout seul.
  const zips = all.filter((p) => /\.zip$/i.test(p));
  const paths = all.filter((p) => !/\.zip$/i.test(p));
  for (const zip of zips) {
    const kind = await invoke("zip_kind", { path: zip });
    if (kind === "pack") await importPack(zip);
    else if (kind === "backup") await restoreBackup(zip);
    else toast("Ce .zip n'est ni un pack de sons ni une sauvegarde de la soundboard", true);
  }
  if (paths.length === 0) return;
  // Sur la page « Envoyer », le fichier glissé devient l'extrait. Ailleurs,
  // une image seule y mène aussi : elle ne peut pas être un son.
  if (sendOpen) {
    const media = paths.find((p) => CLIP_FILE_RE.test(p));
    if (!media) return toast("Ici, glisse une image, un GIF ou une vidéo (MP4, WebM)", true);
    return dropClipFile(media);
  }
  if (paths.every((p) => IMAGE_FILE_RE.test(p)) && !document.querySelector("dialog[open]")) return dropClipFile(paths[0]);
  addFiles("add_sounds", { paths });
});

// ---------- Événements venant des raccourcis globaux ----------

listen("sound-triggered", (event) => flash(event.payload));

// ---------- Mot magique ----------

let magicStatus = { state: "off", text: "", unknown: [] };
function renderMagicStatus(status) {
  magicStatus = status;
  const el = $("#magic-status");
  const unknown = status.unknown.length
    ? ` Mots inconnus (leur son ne partira pas) : ${status.unknown.map((w) => `« ${w} »`).join(", ")}. Choisis un mot français courant.`
    : "";
  el.textContent = formSettings.magic_words.checked ? status.text + unknown : "";
  el.classList.toggle("error", status.state === "error");
  renderMagicWordHint();
}
/** Les mots comme la reconnaissance les écrit (même règle que magic.rs). */
function magicWords(text) {
  return text.toLowerCase().replace(/[’`]/g, "'").split(/[\s,.!?;:"«»]+/).map((w) => w.replace(/^['-]+|['-]+$/g, "")).filter(Boolean);
}
/** Sous le champ du son : mot en double, où l'allumer, mot inconnu, ou un conseil. */
function renderMagicWordHint() {
  const el = $("#magic-word-hint");
  if (!el) return;
  const words = magicWords(formSound.magic_word.value);
  const unknown = words.filter((w) => magicStatus.unknown.includes(w));
  const twin = words.length && state?.config.sounds.find((x) => x.id !== editing?.id && magicWords(x.magic_word ?? "").join(" ") === words.join(" "));
  el.textContent = twin
    ? `« ${twin.name} » a déjà ce mot magique : un seul des deux partira.`
    : !state?.config.settings.magic_words
      ? "Dis ce mot au micro pour lancer le son. À allumer dans Réglages › Micro."
      : unknown.length
        ? `La reconnaissance ne connaît pas « ${unknown.join(" ")} » : choisis un autre mot.`
        : "Choisis un mot que tu ne dis jamais en parlant, sinon le son partira tout seul.";
}
formSound.magic_word.addEventListener("input", renderMagicWordHint);
listen("magic-status", ({ payload }) => renderMagicStatus(payload));
listen("magic-heard", ({ payload }) => toast(`🪄 « ${payload.word} » : ${payload.name}`));
listen("playing", (event) => {
  const before = new Set(playing.map((p) => p.id));
  playing = event.payload ?? [];
  playing.filter((p) => !before.has(p.id) && p.id !== PREVIEW_ID).forEach((p) => remember(p.id));
  // Fenêtre cachée ou réduite (en jeu) : rien à redessiner 10 fois par seconde.
  if (!document.hidden) showPlaying();
});
function showPlaying() {
  updatePlayhead(playing);
  renderPlaying();
}
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) showPlaying();
});
// Analyse des anciens sons terminée en arrière-plan.
listen("state-changed", async () => render(await invoke("get_state")));
// Une image vient d'être trouvée pour un son.
listen("snapshot", ({ payload }) => render(payload));

// ---------- Recherche en ligne ----------

const dlgOnline = $("#dlg-online");
const onlineForm = $("#online-form");
const results = $("#online-results");
const moreBtn = $("#online-more");
const online = { query: "", page: 1, source: "myinstants", turn: 0, seen: new Set(), audio: new Audio(), playingBtn: null };
const CREDITS = {
  myinstants: "Sons proposés par myinstants.com",
  freesound: "Sons proposés par freesound.org (vérifie la licence avant de les partager)",
};

try {
  online.source = localStorage.getItem("soundboard.source") || "myinstants";
} catch {}

// Volume des écoutes de la recherche en ligne (ne touche pas aux sons de la soundboard).
const volumeInput = $("#online-volume");
function applyOnlineVolume() {
  online.audio.volume = Number(volumeInput.value);
  $("#online-volume-value").textContent = Math.round(volumeInput.value * 100) + " %";
}
try {
  const saved = localStorage.getItem("soundboard.onlineVolume");
  volumeInput.value = saved !== null ? saved : 0.5;
} catch {
  volumeInput.value = 0.5;
}
applyOnlineVolume();
volumeInput.addEventListener("input", () => {
  applyOnlineVolume();
  try {
    localStorage.setItem("soundboard.onlineVolume", volumeInput.value);
  } catch {}
});

function setSource(source) {
  online.source = source;
  try {
    localStorage.setItem("soundboard.source", source);
  } catch {}
  document.querySelectorAll("#online-source button").forEach((b) => b.classList.toggle("active", b.dataset.source === source));
  $("#online-credit").textContent = CREDITS[source];
  stopOnlinePreview();
  results.replaceChildren();
  moreBtn.hidden = true;
  online.turn += 1;
  if (source === "freesound" && !state.config.settings.freesound_key) {
    const msg = document.createElement("div");
    msg.className = "empty-msg";
    msg.append("Pour chercher sur Freesound, il faut une clé gratuite. ");
    const link = document.createElement("a");
    link.href = "#";
    link.textContent = "Comment l'obtenir ?";
    link.addEventListener("click", (e) => {
      e.preventDefault();
      dlgOnline.close();
      openSettings().then(() => formSettings.freesound_key.focus());
    });
    msg.append(link);
    results.append(msg);
    return;
  }
  if (online.query) {
    online.page = 1;
    searchOnline();
  }
}
document.querySelectorAll("#online-source button").forEach((b) => b.addEventListener("click", () => setSource(b.dataset.source)));

$("#btn-online").addEventListener("click", () => {
  setSource(online.source);
  fillTabSelect($("#online-tab"), tabCategory());
  dlgOnline.showModal();
  onlineForm.q.focus();
  onlineForm.q.select();
});
$('[data-action="close"]', dlgOnline).addEventListener("click", () => dlgOnline.close());
// Recherche sans résultat dans mes sons : on la relance sur internet.
$('#search-empty [data-action="search-all"]').addEventListener("click", () => openTab(null));
$('#search-empty [data-action="search-online"]').addEventListener("click", () => {
  $("#btn-online").click();
  onlineForm.q.value = $("#search").value.trim();
  onlineForm.requestSubmit();
});
dlgOnline.addEventListener("close", stopOnlinePreview);

onlineForm.addEventListener("submit", (e) => {
  e.preventDefault();
  online.query = onlineForm.q.value.trim();
  online.page = 1;
  results.replaceChildren();
  searchOnline();
});
moreBtn.addEventListener("click", () => {
  online.page += 1;
  searchOnline();
});

/** Au-delà, on n'attend plus : mieux vaut proposer de réessayer. */
const ONLINE_WAIT_MS = 20000;

async function searchOnline() {
  // Une nouvelle recherche remplace celle en cours, dont la réponse est ignorée.
  const turn = (online.turn += 1);
  $(".online-wait", results)?.remove();
  if (!online.query) return;
  moreBtn.hidden = true;
  const loading = document.createElement("div");
  loading.className = "empty-msg online-wait";
  loading.textContent = "Recherche…";
  results.append(loading);
  let items = [];
  let timer = 0;
  try {
    const late = new Promise((_, reject) => {
      timer = setTimeout(() => reject("Le site met trop de temps à répondre."), ONLINE_WAIT_MS);
    });
    const search = invoke("search_online", { source: online.source, query: online.query, page: online.page });
    items = await Promise.race([search, late]);
  } catch (e) {
    if (turn !== online.turn) return;
    const retry = document.createElement("button");
    retry.type = "button";
    retry.textContent = "Réessayer";
    retry.addEventListener("click", searchOnline);
    loading.replaceChildren(String(e) + " ", retry);
    return;
  } finally {
    clearTimeout(timer);
  }
  if (turn !== online.turn) return;
  loading.remove();
  if (online.page === 1) online.seen.clear();
  // Un site qui redonne la même page ne doit pas faire une liste sans fin.
  items = items.filter((i) => !online.seen.has(i.url));
  items.forEach((i) => online.seen.add(i.url));
  if (items.length === 0 && online.page === 1) {
    const msg = document.createElement("div");
    msg.className = "empty-msg";
    msg.textContent = "Aucun son trouvé. Essaie un autre mot, en anglais par exemple.";
    results.append(msg);
  }
  results.append(...items.map(resultRow));
  moreBtn.hidden = items.length === 0;
}

function resultRow(item) {
  const row = document.createElement("div");
  row.className = "row";
  const play = document.createElement("button");
  play.type = "button";
  play.textContent = "▶";
  play.title = "Écouter (dans tes haut-parleurs seulement)";
  const name = document.createElement("span");
  name.className = "name";
  name.textContent = item.name;
  name.title = item.name;
  const add = document.createElement("button");
  add.type = "button";
  add.textContent = "+ Ajouter";
  row.append(play, name, add);

  play.addEventListener("click", () => toggleOnlinePreview(item, play));
  add.addEventListener("click", async () => {
    add.disabled = true;
    add.textContent = "…";
    const opts = { tab: $("#online-tab").value || null };
    const res = await call("add_online", { name: item.name, url: item.url }, opts);
    add.textContent = res ? "✓ Ajouté" : "+ Ajouter";
    add.disabled = !!res;
    if (!res || !opts.added?.length) return;
    const edit = document.createElement("button");
    edit.type = "button";
    edit.className = "icon ghost";
    edit.append(svgIcon("pencil"));
    edit.title = "Changer son nom, son emoji ou son onglet";
    edit.setAttribute("aria-label", edit.title);
    edit.addEventListener("click", () => openAdded(opts.added));
    add.after(edit);
  });
  return row;
}

function toggleOnlinePreview(item, btn) {
  const wasThis = online.playingBtn === btn;
  stopOnlinePreview();
  if (wasThis) return;
  online.audio.src = item.url;
  online.audio.play().catch((e) => toast("Lecture impossible : " + e.message, true));
  online.playingBtn = btn;
  btn.textContent = "■";
  online.audio.onended = stopOnlinePreview;
}

function stopOnlinePreview() {
  online.audio.pause();
  if (online.playingBtn) online.playingBtn.textContent = "▶";
  online.playingBtn = null;
}


// ---------- 2.0 : rejouer, enregistrer, texte → voix ----------

/** Un son vient d'être créé : on le montre et on propose de le découper. */
function offerTrim(id, message) {
  const sound = state.config.sounds.find((s) => s.id === id);
  if (!sound) return toast(message);
  flash(id);
  toast(message, false, { label: "Découper", run: () => openSoundDialog(sound) });
}

async function saveReplay() {
  toast("Enregistrement des 30 dernières secondes…");
  const res = await call("save_replay");
  if (!res) return;
  render(res.snapshot);
  offerTrim(res.id, "Extrait ajouté : garde le passage qui t'intéresse");
}
$("#btn-replay").addEventListener("click", saveReplay);
listen("replay-saved", ({ payload }) => offerTrim(payload, "Extrait des 30 dernières secondes ajouté"));
listen("replay-error", ({ payload }) => toast(String(payload), true));

const dlgRecord = $("#dlg-record");
const rec = { on: false, started: 0, timer: 0 };
function recUi() {
  const btn = $('[data-action="rec"]', dlgRecord);
  btn.classList.toggle("on", rec.on);
  btn.setAttribute("aria-label", rec.on ? "Arrêter et garder" : "Commencer l'enregistrement");
  $("[data-rec-state]", dlgRecord).textContent = rec.on
    ? "Parle… Appuie sur le carré pour arrêter et garder le son."
    : "Appuie sur le bouton rouge pour commencer.";
  const secs = rec.on ? Math.floor((Date.now() - rec.started) / 1000) : 0;
  $(".rec-time", dlgRecord).textContent = `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
  // Une minute au plus : on s'arrête tout seul.
  if (rec.on && secs >= 60) stopRecording(true);
}
async function stopRecording(keep) {
  if (!rec.on) return;
  rec.on = false;
  clearInterval(rec.timer);
  recUi();
  const res = await call("mic_record_stop", { keep });
  if (!keep || !res) return;
  dlgRecord.close();
  render(res.snapshot);
  offerTrim(res.id, "Enregistrement ajouté");
}
$('[data-action="rec"]', dlgRecord).addEventListener("click", async () => {
  if (rec.on) return stopRecording(true);
  try {
    await invoke("mic_record_start");
  } catch (e) {
    return toast(String(e), true);
  }
  rec.on = true;
  rec.started = Date.now();
  rec.timer = setInterval(recUi, 250);
  recUi();
});
$('[data-action="close"]', dlgRecord).addEventListener("click", () => dlgRecord.close());
dlgRecord.addEventListener("close", () => stopRecording(false));
$("#btn-record").addEventListener("click", () => {
  if (!state.config.settings.mic_enabled) return toast("Active d'abord « Envoyer ma voix dans Discord » dans les réglages (Micro)", true);
  recUi();
  dlgRecord.showModal();
});

const dlgTts = $("#dlg-tts");
const formTts = $("form", dlgTts);
bindRangeLabels(formTts);
formTts.rate.update = () => ($('.value[data-for="rate"]', dlgTts).textContent = `× ${Number(formTts.rate.value).toFixed(1)}`);
formTts.rate.addEventListener("input", formTts.rate.update);
let ttsVoices = null;
const ttsPrefs = () => {
  try { return JSON.parse(localStorage.getItem("soundboard.tts") || "{}"); } catch { return {}; }
};
$("#btn-tts").addEventListener("click", async () => {
  const prefs = ttsPrefs();
  if (!ttsVoices) ttsVoices = (await call("tts_voices")) || [];
  formTts.voice.replaceChildren(...ttsVoices.map((v) => new Option(`${v.name} (${v.language})`, v.id)));
  if (!ttsVoices.length) formTts.voice.add(new Option("Voix par défaut de Windows", ""));
  if (prefs.voice && ttsVoices.some((v) => v.id === prefs.voice)) formTts.voice.value = prefs.voice;
  formTts.rate.value = prefs.rate ?? 1;
  formTts.rate.update();
  dlgTts.showModal();
  formTts.text.focus();
});
function ttsArgs() {
  const args = { text: formTts.text.value, voice: formTts.voice.value || null, rate: Number(formTts.rate.value) };
  try { localStorage.setItem("soundboard.tts", JSON.stringify({ voice: args.voice, rate: args.rate })); } catch {}
  return args;
}
$('[data-action="say"]', dlgTts).addEventListener("click", async (e) => {
  e.currentTarget.disabled = true;
  await call("tts_say", ttsArgs());
  e.currentTarget.disabled = false;
});
$('[data-action="create"]', dlgTts).addEventListener("click", async (e) => {
  const btn = e.currentTarget;
  btn.disabled = true;
  const res = await call("tts_create", ttsArgs());
  btn.disabled = false;
  if (!res) return;
  dlgTts.close();
  formTts.text.value = "";
  render(res.snapshot);
  offerTrim(res.id, "Pad créé");
});
$('[data-action="close"]', dlgTts).addEventListener("click", () => dlgTts.close());
formTts.text.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) $('[data-action="say"]', dlgTts).click();
});

// ---------- 2.0 : packs partagés par lien ----------

const dlgFollow = $("#dlg-follow");
const formFollow = $("form", dlgFollow);
function openFollow() {
  formFollow.reset();
  dlgFollow.returnValue = "";
  dlgFollow.showModal();
}
$("#btn-follow").addEventListener("click", openFollow);
$('[data-action="close"]', dlgFollow).addEventListener("click", () => dlgFollow.close());
dlgFollow.addEventListener("close", async () => {
  if (dlgFollow.returnValue !== "follow") return;
  toast("Téléchargement du pack…");
  const res = await call("subscribe_pack", { url: formFollow.url.value.trim(), name: formFollow.name.value.trim() || null });
  if (!res) return;
  render(res.snapshot);
  const sub = state.config.settings.subscriptions.find((s) => s.url === formFollow.url.value.trim());
  toast(`${res.added} son${res.added > 1 ? "s" : ""} ajouté${res.added > 1 ? "s" : ""} dans « ${sub?.name ?? "l'onglet du pack"} ». Les nouveaux arriveront tout seuls.`);
});
listen("packs-updated", ({ payload: [added, removed] }) => {
  const parts = [];
  if (added) parts.push(`${added} nouveau${added > 1 ? "x" : ""} son${added > 1 ? "s" : ""}`);
  if (removed) parts.push(`${removed} retiré${removed > 1 ? "s" : ""}`);
  toast(`Packs de tes potes : ${parts.join(", ")}`);
});

const dlgPublish = $("#dlg-publish");
let publishTab = null;
function showPublishDone(category) {
  const pub = state.config.settings.published.find((p) => p.category === category);
  $('[data-step="pick"]', dlgPublish).hidden = !!pub;
  $('[data-step="done"]', dlgPublish).hidden = !pub;
  if (pub) $("[data-path]", dlgPublish).textContent = pub.path;
  if (pub?.error) toast(`Pack pas encore écrit : ${pub.error}`, true);
}
async function publish(folder) {
  const res = await call("publish_tab", { category: publishTab, folder });
  if (res) showPublishDone(publishTab);
}
$("#btn-publish").addEventListener("click", async () => {
  publishTab = tabCategory();
  if (!publishTab) return toast("Ouvre d'abord l'onglet à partager (pas « Tous »)", true);
  $("[data-tab-name]", dlgPublish).textContent = publishTab;
  const folders = (await call("cloud_folders")) || [];
  const list = $("#cloud-list");
  list.replaceChildren(
    ...folders.map((f) => {
      const b = document.createElement("button");
      b.type = "button";
      const name = document.createElement("b");
      name.textContent = f.name;
      const path = document.createElement("small");
      path.textContent = f.path;
      b.append(name, path);
      b.addEventListener("click", () => publish(f.path));
      return b;
    }),
  );
  if (!folders.length) list.textContent = "Aucun OneDrive, Dropbox ou Google Drive trouvé sur ce PC : choisis un dossier synchronisé.";
  showPublishDone(publishTab);
  dlgPublish.showModal();
});
$('[data-action="other"]', dlgPublish).addEventListener("click", () => publish(null));
$('[data-action="reveal"]', dlgPublish).addEventListener("click", () => call("reveal_published", { category: publishTab }));
$('[data-action="close"]', dlgPublish).addEventListener("click", () => dlgPublish.close());

function linkItem(title, sub, isError, buttons) {
  const row = document.createElement("div");
  row.className = "link-item";
  const txt = document.createElement("span");
  txt.className = "txt";
  const b = document.createElement("b");
  b.textContent = title;
  const small = document.createElement("small");
  small.textContent = sub;
  small.title = sub;
  small.classList.toggle("err", isError);
  txt.append(b, small);
  row.append(txt);
  for (const [label, run] of buttons) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.textContent = label;
    btn.addEventListener("click", run);
    row.append(btn);
  }
  return row;
}

function ago(secs) {
  if (!secs) return "jamais vérifié";
  const min = Math.round((Date.now() / 1000 - secs) / 60);
  return min < 1 ? "vérifié à l'instant" : min < 60 ? `vérifié il y a ${min} min` : `vérifié il y a ${Math.round(min / 60)} h`;
}

/** Potes en ligne, puis ceux dont le volume a été changé (pas les bloqués). */
function friendsWithVolume() {
  const s = state.config.settings;
  const blocked = new Set((s.room_blocked ?? []).map((b) => b.id));
  const volumes = s.friend_volumes ?? [];
  const online = room.members.map((m) => ({ id: m.id, name: m.name, online: true }));
  const away = volumes.filter((v) => !room.members.some((m) => m.id === v.id)).map((v) => ({ id: v.id, name: v.name || "Pote", online: false }));
  return [...online, ...away].filter((f) => !blocked.has(f.id)).map((f) => ({ ...f, volume: volumes.find((v) => v.id === f.id)?.volume ?? 1 }));
}

/** Un pote avec son curseur de volume. Le réglage s'applique tout de suite. */
function friendRow(friend, buttons = []) {
  const row = linkItem(friend.name, friend.online ? "En ligne" : "Hors ligne", false, buttons);
  row.classList.add("friend-row");
  const box = document.createElement("label");
  box.className = "volume-row friend-volume";
  const range = document.createElement("input");
  range.type = "range";
  range.min = 0;
  range.max = 1.5;
  range.step = 0.05;
  range.value = friend.volume;
  range.setAttribute("aria-label", `Volume de ${friend.name}`);
  range.title = "Ses sons et ses extraits chez toi";
  const value = document.createElement("span");
  value.className = "value";
  const show = () => (value.textContent = Number(range.value) ? Math.round(range.value * 100) + " %" : "muet");
  show();
  range.addEventListener("input", show);
  range.addEventListener("change", () => call("set_friend_volume", { id: friend.id, name: friend.name, volume: Number(range.value) }));
  box.append(range, value);
  $(".txt", row).after(box);
  return row;
}

function renderBlockList() {
  const blocked = state.config.settings.room_blocked ?? [];
  const isBlocked = (id) => blocked.some((b) => b.id === id);
  const toggle = (id, name, on) => async () => {
    const res = await call("set_friend_blocked", { id, name, blocked: on });
    if (res) {
      toast(on ? `${name} est bloqué : plus de sons ni d'extraits de sa part` : `${name} est débloqué`);
      renderBlockList();
    }
  };
  const rows = [
    ...friendsWithVolume().map((f) => friendRow(f, [["Bloquer", toggle(f.id, f.name, true)]])),
    ...blocked.map((b) => linkItem(`🚫 ${b.name || "Pote"}`, "Bloqué", false, [["Débloquer", toggle(b.id, b.name, false)]])),
  ];
  if (!rows.length) {
    const note = document.createElement("p");
    note.className = "hint";
    note.textContent = "Tes potes en ligne apparaîtront ici.";
    rows.push(note);
  }
  $("#block-list").replaceChildren(...rows);
}

function renderLinkLists() {
  renderBlockList();
  const s = state.config.settings;
  $("#subs-list").replaceChildren(
    ...s.subscriptions.map((sub) =>
      linkItem(sub.name || "Pack de potes", sub.error ? `⚠ ${sub.error}` : `${ago(sub.last_check)} · ${sub.url}`, !!sub.error, [
        ["Ne plus suivre", async () => {
          const choice = await ask(`Ne plus suivre « ${sub.name || "Pack de potes"} » ?`, "Tu ne recevras plus ses nouveaux sons. Que faire de ceux que tu as déjà ?", [
            { label: "Annuler", value: "no" },
            { label: "Garder les sons", value: "keep" },
            { label: "Supprimer les sons", value: "remove", kind: "danger" },
          ]);
          if (choice === "no") return;
          const remove = choice === "remove";
          await call("unsubscribe_pack", { url: sub.url, removeSounds: remove });
          renderLinkLists();
        }],
      ]),
    ),
  );
  $("#pubs-list").replaceChildren(
    ...s.published.map((p) =>
      linkItem(p.category, p.error ? `⚠ ${p.error}` : p.path, !!p.error, [
        ["Ouvrir le dossier", () => call("reveal_published", { category: p.category })],
        ["Arrêter", async () => {
          await call("unpublish_tab", { category: p.category });
          renderLinkLists();
        }],
      ]),
    ),
  );
}
$('[data-action="follow"]', dlgSettings).addEventListener("click", openFollow);
$('[data-action="sync"]', dlgSettings).addEventListener("click", async () => {
  const res = await call("sync_packs");
  if (!res) return;
  renderLinkLists();
  if (res.errors.length) toast(res.errors.join("\n"), true);
  else toast(res.added + res.removed ? `${res.added} ajouté(s), ${res.removed} retiré(s)` : "Tout est à jour");
});

// ---------- 2.0 : salon entre potes ----------

let room = { on: false, connected: false, members: [], target: null };
/** Sons partagés par des potes, en attente de « Ajouter ». */
let gifts = [];
const roomPill = $("#room-pill");
const roomMenu = $("#room-menu");

function renderRoom() {
  renderDnd();
  const wrap = $(".room-wrap");
  wrap.hidden = !state.config.settings.room_code;
  const target = room.members.find((m) => m.id === room.target);
  roomPill.className = "pill" + (target ? " away" : "") + (room.connected ? "" : " offline");
  setPill(
    roomPill,
    "people",
    target ? `Joue chez ${target.name}` : room.connected ? `Salon · ${room.members.length}` : "Salon…",
    ...(gifts.length ? [" · ", svgIcon("gift"), String(gifts.length)] : []),
  );
  roomPill.title = target
    ? `Tes sons partent chez ${target.name} (dans Discord par son micro). Clique pour revenir chez toi.`
    : room.connected
      ? "Salon entre potes : choisis chez qui jouer tes sons"
      : "Connexion au salon…";
  const st = $("#room-state");
  if (st) {
    st.textContent = !state.config.settings.room_code
      ? ""
      : room.connected
        ? room.members.length
          ? `Connecté · en ligne : ${room.members.map((m) => m.name).join(", ")}`
          : "Connecté · aucun pote en ligne pour l'instant"
        : "Connexion au salon…";
  }
}

function setRoomMenu(open) {
  roomMenu.hidden = !open;
  roomPill.setAttribute("aria-expanded", String(open));
  if (!open) return;
  const item = (label, id) => {
    const b = document.createElement("button");
    b.type = "button";
    b.setAttribute("role", "menuitemradio");
    b.setAttribute("aria-checked", String(room.target === id));
    b.classList.toggle("on", room.target === id);
    b.textContent = (room.target === id ? "✓ " : "") + label;
    b.addEventListener("click", async () => {
      setRoomMenu(false);
      room = (await call("set_room_target", { target: id })) || room;
      renderRoom();
      const t = room.members.find((m) => m.id === room.target);
      toast(t ? `Tes sons partent maintenant chez ${t.name}` : "Tes sons sont de nouveau joués chez toi");
    });
    return b;
  };
  const title = document.createElement("div");
  title.className = "room-menu-title";
  title.textContent = "Jouer mes sons…";
  const items = [title, item("Chez moi", null), ...room.members.map((m) => item(`Chez ${m.name}`, m.id))];
  if (!room.members.length) {
    const note = document.createElement("div");
    note.className = "empty-note";
    note.textContent = room.connected
      ? "Aucun pote en ligne : ils doivent mettre le même code dans Réglages → Potes."
      : "Connexion au salon…";
    items.push(note);
  }
  if (gifts.length) {
    const t = document.createElement("div");
    t.className = "room-menu-title";
    t.textContent = "Sons partagés avec toi";
    items.push(document.createElement("hr"), t);
    for (const g of gifts) {
      const row = document.createElement("div");
      row.className = "gift-row";
      const add = document.createElement("button");
      add.type = "button";
      add.setAttribute("role", "menuitem");
      add.textContent = `🎁 « ${g.title} » de ${g.from}`;
      add.title = "Ajouter ce son à ta soundboard";
      add.addEventListener("click", () => {
        setRoomMenu(false);
        answerGift(g, true);
      });
      const no = document.createElement("button");
      no.type = "button";
      no.className = "gift-no";
      no.textContent = "✕";
      no.title = "Non merci";
      no.setAttribute("aria-label", `Refuser « ${g.title} »`);
      no.addEventListener("click", () => {
        answerGift(g, false);
        if (gifts.length) setRoomMenu(true);
        else setRoomMenu(false);
      });
      row.append(add, no);
      items.push(row);
    }
  }
  const clipBtn = document.createElement("button");
  clipBtn.type = "button";
  clipBtn.setAttribute("role", "menuitem");
  const playedBtn = ctxItem("clock", "Sons joués chez moi…", () => {
    setRoomMenu(false);
    openPlayed();
  });
  playedBtn.className = "room-clip";
  items.push(playedBtn);
  clipBtn.className = "";
  clipBtn.textContent = "🎬 Envoyer un extrait…";
  clipBtn.addEventListener("click", () => {
    setRoomMenu(false);
    openClipDialog();
  });
  items.push(clipBtn);
  roomMenu.replaceChildren(...items);
}
roomPill.addEventListener("click", () => setRoomMenu(roomMenu.hidden));
document.addEventListener("pointerdown", (e) => {
  if (!roomMenu.hidden && !e.target.closest(".room-wrap")) setRoomMenu(false);
});
roomMenu.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.stopPropagation();
    setRoomMenu(false);
    roomPill.focus();
  }
});
listen("room", ({ payload }) => {
  room = payload;
  renderRoom();
  if (!roomMenu.hidden) setRoomMenu(true);
  if (dlgSettings.open) renderBlockList();
  if (sendOpen) fillSendTargets();
});
// Sons partagés par des potes : « Ajouter » dans la bulle, ou plus tard
// depuis le menu 👥.
async function answerGift(g, keep) {
  gifts = gifts.filter((x) => x.id !== g.id);
  renderRoom();
  const res = await call("accept_gift", { id: g.id, keep });
  if (res?.snapshot) {
    render(res.snapshot);
    toast(`« ${g.title} » ajouté à ta soundboard`);
  }
}
listen("room-gift", ({ payload: g }) => {
  gifts = [...gifts.filter((x) => x.id !== g.id), g];
  renderRoom();
  if (!roomMenu.hidden) setRoomMenu(true);
  if (dndOn) return;
  toast(`${g.from} te partage « ${g.title} »${g.have ? " (tu l'as déjà)" : ""}`, false, {
    label: "Ajouter",
    run: () => answerGift(g, true),
    timeout: 20000,
  });
});
listen("room-played", ({ payload: [who, title, id] }) => {
  if (id) friendTitles.set(id, `${title} (${who})`);
  toast(`${who} a joué « ${title} » chez toi`);
  if (dlgPlayed.open) renderPlayed();
});

// ---------- Derniers sons joués chez moi par les potes ----------

const dlgPlayed = $("#dlg-played");
$('[data-action="close"]', dlgPlayed).addEventListener("click", () => dlgPlayed.close());
$('[data-action="played"]', dlgSettings).addEventListener("click", openPlayed);

/** « à l'instant », « il y a 5 min », « à 21:04 », « hier à 21:04 », « le 3 déc. à 21:04 ». */
function whenText(secs) {
  const at = new Date(secs * 1000);
  const min = Math.floor((Date.now() - at) / 60000);
  if (min < 1) return "à l'instant";
  if (min < 60) return `il y a ${min} min`;
  const hour = at.toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });
  const midnight = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate());
  const days = Math.round((midnight(new Date()) - midnight(at)) / 86400000);
  if (days <= 0) return `à ${hour}`;
  if (days === 1) return `hier à ${hour}`;
  return `le ${at.toLocaleDateString("fr-FR", { day: "numeric", month: "short" })} à ${hour}`;
}

async function renderPlayed() {
  const friends = friendsWithVolume();
  $("#played-volumes-title").hidden = !friends.length;
  $("#played-volumes").replaceChildren(...friends.map((f) => friendRow(f)));
  let list = [];
  try {
    list = await invoke("room_history");
  } catch (e) {
    toast(String(e), true);
  }
  const rows = (Array.isArray(list) ? list : []).map((p) => {
    const row = linkItem(p.title || "Son sans nom", `${p.from} · ${whenText(p.at)}`, false, []);
    if (p.have || !p.available) {
      const note = document.createElement("span");
      note.className = "played-note";
      note.textContent = p.have ? "✓ Déjà chez toi" : "Plus disponible";
      if (!p.have) note.title = "Le fichier a été effacé depuis : demande à ton pote de le rejouer";
      row.append(note);
      return row;
    }
    const add = document.createElement("button");
    add.type = "button";
    add.textContent = "Ajouter chez moi";
    add.addEventListener("click", async () => {
      add.disabled = true;
      const res = await call("add_played", { id: p.id });
      if (res?.snapshot) {
        render(res.snapshot);
        renderPlayed();
      } else add.disabled = false;
    });
    row.append(add);
    return row;
  });
  if (!rows.length) {
    const note = document.createElement("p");
    note.className = "hint";
    note.textContent = "Rien pour l'instant : les sons que tes potes lancent chez toi apparaîtront ici.";
    rows.push(note);
  }
  $("#played-list").replaceChildren(...rows);
}

function openPlayed() {
  $("#played-list").replaceChildren();
  dlgPlayed.showModal();
  renderPlayed();
}
listen("room-sent", ({ payload }) => {
  const t = room.members.find((m) => m.id === room.target);
  toast(`« ${payload} » envoyé chez ${t?.name ?? "ton pote"}`);
});
listen("room-error", ({ payload }) => toast(String(payload), true));
// Veille, pilote redémarré… : l'audio s'est rouvert tout seul.
listen("audio-restarted", ({ payload }) => toast(`Son relancé : Windows avait coupé le ${payload}`));
// « Ne pas déranger » : rien ne s'affiche ni ne joue de la part des potes.
// Les extraits sont gardés dans l'historique ; coupé au prochain lancement.
const dndBtn = $("#dnd-toggle");
let dndOn = false;
function renderDnd() {
  dndBtn.hidden = !state?.config.settings.room_code;
  dndBtn.className = "pill dnd" + (dndOn ? " on" : "");
  setPill(dndBtn, "moon", dndOn ? "Ne pas déranger : activé" : "Ne pas déranger");
  dndBtn.setAttribute("aria-pressed", String(dndOn));
  dndBtn.title = dndOn
    ? "Les sons et les extraits de tes potes ne passent plus. Les extraits t'attendent dans Envoyer → Historique. Clique pour couper."
    : "Pour une partie sérieuse : plus aucun son ni extrait de tes potes chez toi (les extraits sont gardés dans l'historique)";
}
dndBtn.addEventListener("click", async () => {
  dndOn = !!(await invoke("clip_dnd", { on: !dndOn }).catch(() => dndOn));
  renderDnd();
  toast(dndOn ? "🌙 Ne pas déranger : tes potes ne peuvent plus rien jouer ni afficher chez toi" : "Ne pas déranger coupé");
});
invoke("clip_dnd", {}).then((on) => {
  dndOn = on === true;
  renderDnd();
}).catch(() => {});
listen("clip-quiet", ({ payload: [who] }) => toast(`🌙 ${who} t'a envoyé un extrait : il t'attend dans Envoyer → Historique`));
listen("clip-received", ({ payload: [who, title] }) => toast(`🎬 ${who} t'envoie un extrait${title ? ` : « ${title} »` : ""}`));

// ---------- Onglet « Envoyer » : extrait sur l'écran d'un pote ----------
// 1. Choisir (une recherche pour les GIF et les vidéos, un lien, un fichier,
// l'historique), 2. ajuster (texte, passage, son), 3. envoyer : la barre du
// bas reste visible, avec l'état de l'envoi.

const dlgClip = $("#dlg-clip");
const formClip = $("form", dlgClip);
const clipImg = $("img.clip-preview", dlgClip);
const clipVideo = $("video.clip-preview", dlgClip);
const clipGifs = $(".clip-gif-strip", dlgClip);
const clipVideos = $(".clip-videos", dlgClip);
const searchBtn = $('.send-q [data-action="search"]');
const sendBtn = $('[data-action="send"]', dlgClip);
const sendStatus = $(".send-status", dlgClip);
let clipMedia = null;
let sendStep = "pick";
let clipSource = "search";
// Texte en gros : place (« haut » ou en bas) et taille (« petit » ou grand).
const memeStyle = { pos: "", size: "" };
const clipStyle = () => [memeStyle.pos, memeStyle.size].filter(Boolean).join(" ");

function clipUi() {
  clipImg.hidden = clipMedia?.kind !== "image";
  clipVideo.hidden = clipMedia?.kind !== "video";
  // Une vidéo garde son propre son.
  $("[data-for-image]", dlgClip).hidden = clipMedia?.kind === "video";
  dlgClip.querySelectorAll("[data-for-video]").forEach((el) => (el.hidden = clipMedia?.kind !== "video"));
  const hasSound = clipMedia?.kind === "video" || (clipMedia?.kind === "image" && !!formClip.sound.value);
  $("[data-for-sound]", dlgClip).hidden = !hasSound;
  $(".clip-listen > span", dlgClip).replaceChildren(
    clipMedia?.kind === "video" ? "Son de la vidéo " : "Son avec l'image ",
    Object.assign(document.createElement("span"), { className: "value", textContent: clipMedia?.kind === "video" ? `${Math.round(Number(formClip.cvol.value) * 100)} %` : "" }),
  );
  dlgClip.classList.toggle("no-media", !clipMedia);
  if (!sendBtn.classList.contains("busy")) sendBtn.disabled = !clipMedia;
  sendBtn.title = clipMedia ? "" : "Choisis d'abord un GIF, une image ou une vidéo";
  $('[data-action="preview"]', dlgClip).disabled = !clipMedia;
  const meme = $(".meme-text", dlgClip);
  meme.textContent = clipMedia ? formClip.title.value.trim() : "";
  meme.classList.toggle("top", memeStyle.pos === "haut");
  meme.classList.toggle("small", memeStyle.size === "petit");
  $(".meme-style", dlgClip).hidden = !formClip.title.value.trim();
  // Vidéo : le son s'écoute avec ▶ sous l'image.
  listenBtn.hidden = clipMedia?.kind === "video";
  $("[data-listen-hint]", dlgClip).textContent =
    clipMedia?.kind === "video" ? "Volume du son chez ton pote. ▶ sous la vidéo : tu l'entends dans ton casque, comme lui." : "Tu l'entends dans ton casque, comme ton pote l'entendra.";
}
function setSendStep(step) {
  if (step === "send") step = clipMedia ? "adjust" : "pick";
  if (step === "adjust" && !clipMedia) step = "pick";
  sendStep = step;
  dlgClip.querySelectorAll(".send-step").forEach((el) => (el.hidden = el.dataset.step !== step));
  dlgClip.dataset.now = step;
  $("#send-title").textContent = step === "pick" ? "Qu'est-ce que tu envoies ?" : "Vérifie, puis envoie";
  $("#send-lead").textContent =
    step === "pick"
      ? "Un GIF, une image ou une vidéo s'affiche sur l'écran de tes potes, avec le son."
      : clipMedia?.kind === "video"
        ? "Choisis le passage, ajoute un texte si tu veux, puis envoie."
        : "Ajoute un texte ou un son si tu veux, puis envoie.";
  if (step === "pick") {
    stopClipListen();
    clipVideo.pause();
  }
  clipUi();
}
$('[data-action="home"]', dlgClip).addEventListener("click", () => {
  closeSendView();
  renderTabs();
  renderGrid();
});
$('[data-action="back"]', dlgClip).addEventListener("click", () => {
  setSendStep("pick");
  formClip.q.focus();
});
function setClipSource(source) {
  clipSource = source;
  dlgClip.querySelectorAll("#clip-source [data-source]").forEach((b) => b.classList.toggle("active", b.dataset.source === source));
  dlgClip.querySelectorAll("[data-pane]").forEach((p) => (p.hidden = p.dataset.pane !== source));
  if (source === "history") renderClipHistory();
}
dlgClip.querySelectorAll("#clip-source [data-source]").forEach((b) => b.addEventListener("click", () => setClipSource(b.dataset.source)));

function showClipMedia(picked, startS = 0, cuts = []) {
  stopClipListen();
  setClipCuts(cuts);
  clipMedia = picked;
  const src = fileSrc(picked.path);
  if (picked.kind === "video") {
    clipImg.removeAttribute("src");
    clipVideo.src = src;
    clipVideo.currentTime = startS;
    loadClipWaveform(picked);
  } else {
    clipVideo.removeAttribute("src");
    clipImg.src = src;
  }
  clipTrimFrom = startS;
  formClip.start.value = String(startS);
  setSendStatus("");
  setSendStep("adjust");
  window.scrollTo({ top: 0 });
}
function fillSendTargets(to) {
  const keep = to ?? formClip.to.value ?? room.target ?? "";
  formClip.to.replaceChildren(
    new Option(`Tout le salon (${room.members.length} en ligne)`, ""),
    new Option("Tout le salon et moi (pour vérifier que ça marche)", "*moi"),
    ...room.members.map((m) => new Option(m.name, m.id)),
  );
  formClip.to.value = [...formClip.to.options].some((o) => o.value === keep) ? keep : "";
  renderSendChips();
}
// « À qui ? » : un bouton par choix, plus lisible qu'une liste déroulante.
function sendToLabel(v = formClip.to.value) {
  if (v === "*moi") return "au salon et à moi";
  const name = room.members.find((m) => m.id === v)?.name;
  return name ? `à ${name}` : "à tout le salon";
}
function renderSendChips() {
  const now = formClip.to.value;
  const chip = (value, text, title) => {
    const b = el("button", { type: "button", className: "send-chip" + (value === now ? " on" : ""), title }, text);
    b.setAttribute("role", "radio");
    b.setAttribute("aria-checked", String(value === now));
    b.addEventListener("click", () => {
      formClip.to.value = value;
      renderSendChips();
    });
    return b;
  };
  const n = room.members.length;
  $(".send-chips", dlgClip).replaceChildren(
    chip("", `Tout le salon${n ? ` · ${n}` : ""}`, n ? "Chacun le voit et l'entend chez soi" : "Aucun pote en ligne pour l'instant"),
    ...room.members.map((m) => chip(m.id, m.name, `Seulement ${m.name} : le son passe aussi dans Discord par son micro`)),
    chip("*moi", "Le salon et moi", "Tu le vois aussi chez toi : pratique pour vérifier que ça marche"),
  );
  if (!sendBtn.classList.contains("busy")) sendBtn.textContent = `Envoyer ${sendToLabel()}`;
}
function fillSendSounds() {
  const keep = formClip.sound.value;
  const sounds = [...state.config.sounds].sort((a, b) => a.name.localeCompare(b.name, "fr"));
  formClip.sound.replaceChildren(new Option("Pas de son", ""), ...sounds.map((s) => new Option(`${s.emoji ? s.emoji + " " : ""}${s.name}`, s.id)));
  formClip.sound.value = keep;
}
function sendRoomUi() {
  const noRoom = !state.config.settings.room_code;
  $(".send-noroom", dlgClip).hidden = !noRoom;
  dlgClip.classList.toggle("no-room", noRoom);
}
// Ouvre l'onglet « Envoyer » (à la place des sons).
function openClipDialog(to) {
  const first = !sendOpen;
  sendOpen = true;
  document.body.classList.add("send-mode");
  $("#tab-send").classList.add("active");
  dlgClip.hidden = false;
  renderTabs();
  sendRoomUi();
  fillSendSounds();
  fillSendTargets(to ?? (first ? room.target ?? "" : undefined));
  setClipSource(clipSource);
  setSendStep(sendStep);
  window.scrollTo({ top: 0 });
  renderClipRecents();
  renderClipFavs();
  // Les résultats gardés ont été dessinés au lancement, avant que les réglages
  // soient là (la note « ajoute ta clé GIPHY » restait affichée à tort).
  if (vSearch.q) { renderGifs(); renderVideos(); }
  if (sendStep === "pick" && state.config.settings.room_code) formClip.q.focus();
}
// Retour aux sons : on garde l'extrait en cours pour y revenir.
function closeSendView() {
  if (!sendOpen) return;
  sendOpen = false;
  stopClipListen();
  clipVideo.pause();
  document.body.classList.remove("send-mode");
  $("#tab-send").classList.remove("active");
  dlgClip.hidden = true;
}
// Le bouton « Envoyer » ouvre l'écran, et le referme si on y est déjà.
$("#tab-send").addEventListener("click", () => {
  if (!sendOpen) return openClipDialog();
  closeSendView();
  renderTabs();
  renderGrid();
});
// Le logo ramène à l'accueil : tous les sons, recherche vidée, en haut de la liste.
function goHome() {
  $("#search").value = "";
  clearSelection();
  openTab(null);
  $("#btn-home").blur();
}
$("#btn-home").addEventListener("click", goHome);
$("#btn-new-tab").addEventListener("click", () => openTabDialog("new"));
$('[data-action="room-settings"]', dlgClip).addEventListener("click", () => openSettings().then(() => showSettingsTab("friends")));
formClip.addEventListener("submit", (e) => e.preventDefault());

const tileObserver = new IntersectionObserver((entries) => {
  for (const e of entries) {
    if (!e.isIntersecting) continue;
    e.target.src = e.target.dataset.src;
    tileObserver.unobserve(e.target);
  }
});
// Vignette d'un extrait envoyé ou reçu : un clic le remet tel quel.
function clipTile(r, caption) {
  const b = document.createElement("button");
  b.type = "button";
  b.title = [caption, r.title ? `« ${r.title} »` : r.kind === "video" ? "Vidéo" : "Image"].filter(Boolean).join(" · ");
  if (r.kind === "video") {
    const v = document.createElement("video");
    v.muted = true;
    v.preload = "metadata";
    // L'image de la vidéo n'est lue que quand la vignette devient visible.
    v.dataset.src = `${fileSrc(r.path)}#t=${(r.start_s || 0) + 0.5}`;
    tileObserver.observe(v);
    const tag = document.createElement("span");
    tag.className = "tag";
    tag.textContent = "▶";
    b.append(v, tag);
  } else {
    const img = document.createElement("img");
    img.loading = "lazy";
    img.decoding = "async";
    img.src = fileSrc(r.path);
    img.alt = "";
    b.append(img);
  }
  if (caption || r.title) {
    const name = document.createElement("span");
    name.className = "name";
    name.textContent = caption || r.title;
    b.append(name);
  }
  // Clic droit sur une vidéo : en faire un son sans passer par l'étape 2.
  if (r.kind === "video") {
    b.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      e.stopPropagation();
      showCtxMenu([
        ctxItem("volume", "En faire un son", () => clipToSound({ media: r.path, startS: r.start_s || 0, endS: r.end_s ?? 0, cuts: r.cuts ?? [], name: r.title || "" })),
        ctxItem("pencil", "Ouvrir pour l'ajuster", () => b.click()),
      ], e.clientX, e.clientY);
    });
  }
  b.addEventListener("click", () => {
    clipTrimEnd = r.kind === "video" ? r.end_s ?? null : null;
    setMemeStyle(r.style);
    formClip.title.value = r.title || "";
    formClip.cvol.value = String(r.volume ?? 1);
    if (r.kind === "image") formClip.sound.value = r.sound_id || "";
    showClipMedia({ path: r.path, kind: r.kind }, r.start_s || 0, r.cuts);
  });
  return b;
}
// Place et taille du texte d'un extrait repris de l'historique.
function setMemeStyle(style) {
  const words = String(style || "").split(/\s+/);
  memeStyle.pos = words.includes("haut") ? "haut" : "";
  memeStyle.size = words.includes("petit") ? "petit" : "";
  dlgClip.querySelectorAll("[data-meme]").forEach((g) =>
    g.querySelectorAll("button").forEach((x) => x.classList.toggle("active", x.dataset.v === memeStyle[g.dataset.meme])),
  );
}
// « Mes extraits » : les préférés, gardés à part pour les renvoyer en un clic.
let clipFavs = [];
const favOf = (r) => clipFavs.find((f) => f.path === r.path || f.origin === r.path);
async function toggleClipFav(r) {
  try {
    clipFavs = await invoke("clip_favorite", { path: r.path, on: !favOf(r) });
  } catch (err) {
    return toast(String(err), true);
  }
  renderClipFavs(clipFavs);
  if (clipSource === "history") renderClipHistory();
}
// Vignette avec son étoile (et « Envoyer » pour un extrait gardé).
function clipCard(r, caption, quick = false) {
  const card = document.createElement("div");
  card.className = "clip-card";
  const on = !!favOf(r);
  const star = document.createElement("button");
  star.type = "button";
  star.className = "clip-star" + (on ? " on" : "");
  star.textContent = on ? "★" : "☆";
  star.title = on ? "Retirer de « Mes extraits »" : "Garder dans « Mes extraits »";
  star.setAttribute("aria-pressed", String(on));
  star.addEventListener("click", () => toggleClipFav(r));
  card.append(clipTile(r, caption), star);
  if (quick) {
    const go = document.createElement("button");
    go.type = "button";
    go.className = "clip-go";
    go.append(svgIcon("send"), "Envoyer");
    go.title = "L'envoyer tout de suite, tel quel, à la personne choisie en bas";
    go.addEventListener("click", () => {
      const video = r.kind === "video";
      sendClip({
        media: r.path,
        soundId: video ? null : r.sound_id || null,
        title: r.title || "",
        startS: video ? r.start_s || 0 : null,
        endS: video ? r.end_s ?? null : null,
        volume: video ? r.volume ?? 1 : null,
        style: r.title ? r.style || "" : "",
        cuts: video ? r.cuts ?? [] : [],
      });
    });
    card.append(go);
  }
  return card;
}
async function renderClipFavs(list) {
  clipFavs = list ?? (await invoke("clip_favorites").catch(() => []));
  if (!Array.isArray(clipFavs)) clipFavs = [];
  $(".clip-favs", dlgClip).hidden = !clipFavs.length;
  $(".clip-favs-list", dlgClip).replaceChildren(...clipFavs.map((r) => clipCard(r, r.title || "", true)));
}
const fmtWhen = (at) => (at ? new Date(at * 1000).toLocaleString("fr-FR", { weekday: "short", hour: "2-digit", minute: "2-digit" }) : "");
// Les derniers extraits envoyés, en vignettes en haut : un clic pour renvoyer.
async function renderClipRecents() {
  const recents = (await invoke("clip_recents").catch(() => [])).slice(0, 8);
  const box = $(".clip-recents", dlgClip);
  box.hidden = !recents.length;
  $(".clip-recents-list", dlgClip).replaceChildren(...recents.map((r) => clipTile(r)));
}
// « Historique » : les 20 derniers envoyés et reçus.
async function renderClipHistory() {
  const h = await invoke("clip_history").catch(() => ({ sent: [], received: [] }));
  for (const [key, list] of Object.entries(h)) {
    const box = $(`[data-list="${key}"]`, dlgClip);
    if (!box) continue;
    if (!list.length) {
      const note = document.createElement("p");
      note.className = "hint";
      note.textContent = key === "sent" ? "Rien envoyé pour l'instant." : "Rien reçu pour l'instant.";
      box.replaceChildren(note);
      continue;
    }
    box.replaceChildren(...list.map((r) => clipCard(r, [r.from ? `de ${r.from}` : "", fmtWhen(r.at)].filter(Boolean).join(" · "))));
  }
}
$('[data-action="preview"]', dlgClip).addEventListener("click", () => {
  if (!clipMedia) return;
  const cuts = clipCuts();
  if (!cuts) return;
  stopClipListen();
  const video = clipMedia.kind === "video";
  if (cuts.length) setSendStatus("Préparation de l'aperçu…", "busy");
  invoke("clip_preview", {
    media: clipMedia.path,
    soundId: video ? null : formClip.sound.value || null,
    title: formClip.title.value,
    startS: video ? Number(formClip.start.value) || 0 : null,
    endS: video ? Number(formClip.end.value) || null : null,
    volume: video ? Number(formClip.cvol.value) : null,
    style: clipStyle(),
    cuts,
  }).catch((err) => toast(String(err), true)).finally(() => cuts.length && setSendStatus(""));
});
$("#btn-clip").addEventListener("click", () => openClipDialog());
// Image collée : rangée par l'appli, puis prête à envoyer. Une grosse capture
// (plus de 2 Mo) est passée en JPEG pour partir vite chez les potes.
const PASTED_IMAGE = { "image/png": "png", "image/jpeg": "jpg", "image/gif": "gif", "image/webp": "webp" };
async function pasteClipImage(file) {
  openClipDialog();
  if (!state.config.settings.room_code) return;
  setSendStatus("Image collée : préparation…", "busy");
  try {
    let blob = file;
    let ext = PASTED_IMAGE[file.type];
    if (blob.size > 2 * 1024 * 1024 && ext !== "gif") {
      const bitmap = await createImageBitmap(blob);
      const canvas = Object.assign(document.createElement("canvas"), { width: bitmap.width, height: bitmap.height });
      canvas.getContext("2d").drawImage(bitmap, 0, 0);
      blob = await new Promise((done) => canvas.toBlob(done, "image/jpeg", 0.9));
      ext = "jpg";
    }
    const data = Array.from(new Uint8Array(await blob.arrayBuffer()));
    const picked = await invoke("clip_from_paste", { data, ext });
    formClip.title.value = "";
    showClipMedia(picked);
  } catch (err) {
    setSendStatus(`✗ ${err}`, "err");
  }
}
// Fichier glissé : une image, un GIF ou une vidéo devient l'extrait à envoyer.
const CLIP_FILE_RE = /\.(png|jpe?g|gif|webp|mp4|webm)$/i;
const IMAGE_FILE_RE = /\.(png|jpe?g|gif|webp)$/i;
async function dropClipFile(path) {
  openClipDialog();
  if (!state.config.settings.room_code) return;
  const picked = await call("clip_from_file", { path });
  if (picked) {
    formClip.title.value = "";
    showClipMedia(picked);
  }
}
$('[data-action="pick"]', dlgClip).addEventListener("click", async () => {
  const picked = await call("pick_clip_media");
  if (picked) {
    formClip.title.value = "";
    showClipMedia(picked);
  }
});
// Lien YouTube : « ?t=42 » ou « &t=1m30s » donne le début.
function linkStart(url) {
  try {
    const t = new URL(url).searchParams.get("t") || "";
    const m = t.match(/^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s?)?$/);
    return m ? (Number(m[1] || 0) * 3600 + Number(m[2] || 0) * 60 + Number(m[3] || 0)) : 0;
  } catch {
    return 0;
  }
}
const isLink = (v) => /^https?:\/\/\S+$/i.test(v.trim());
// Un lien Spotify se cherche (titre + artiste) au lieu d'être récupéré.
const fetchLabel = () => (isLink(formClip.q.value) && !SPOTIFY_RE.test(formClip.q.value.trim()) ? "Récupérer" : "Chercher");
formClip.q.addEventListener("input", () => {
  searchBtn.textContent = fetchLabel();
});
// Une seule récupération à la fois (yt-dlp).
let clipFetching = false;
let clipFetchTile = null;
listen("clip-progress", ({ payload }) => {
  const text = `Récupération… ${payload} %`;
  if (clipFetchTile) clipFetchTile.dataset.progress = text;
  else if (clipFetching) searchBtn.textContent = text;
});
// `startS` : début du passage voulu ; `cut` : vidéo longue, seul ce passage
// est récupéré (le fichier commence alors à 0).
async function fetchClipLink(url, tile, startS = linkStart(url), cut = false) {
  if (!tile && SPOTIFY_RE.test(url)) return searchSpotify(url);
  if (clipFetching) return toast("Une vidéo est déjà en cours de récupération, patiente un instant", true);
  clipFetching = true;
  clipFetchTile = tile || null;
  if (tile) { tile.dataset.progress = "Récupération…"; tile.classList.add("loading"); }
  else { searchBtn.disabled = true; searchBtn.textContent = "Récupération…"; }
  try {
    const picked = await invoke("clip_from_link", { url, startS, cut });
    formClip.title.value = "";
    formClip.title.placeholder = picked.title || "Ex. : QUAND KEVIN RATE SON TIR";
    if (sendOpen) showClipMedia(picked, picked.cut ? 0 : startS);
  } catch (err) {
    toast(String(err), true);
    // La raison reste affichée sous les vidéos (le message disparaît vite).
    if (tile) resultNote("video", `« ${tile.title.split("\n")[0]} » : ${err}`);
  } finally {
    clipFetching = false;
    searchBtn.disabled = false;
    searchBtn.textContent = fetchLabel();
    tile?.classList.remove("loading", "on");
    if (tile) delete tile.dataset.progress;
    clipFetchTile = null;
  }
}

// Une recherche pour tout : les GIF (GIPHY, rapides) arrivent d'abord, les
// vidéos YouTube ensuite. La dernière recherche est gardée, même après
// redémarrage, pour ne pas avoir à la retaper.
const VSEARCH_KEY = "soundboard.clipSearch";
let vSearch = { q: "", results: [], gifs: [] };
let searchSeq = 0;
function saveVSearch() {
  try { localStorage.setItem(VSEARCH_KEY, JSON.stringify(vSearch)); } catch {}
}
function resultBox(kind) {
  return $(`.send-results[data-res="${kind}"]`, dlgClip);
}
function resultNote(kind, text, action) {
  const note = $("[data-note]", resultBox(kind));
  note.replaceChildren(text);
  if (action) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "link-btn";
    b.textContent = action.label;
    b.addEventListener("click", action.run);
    note.append(" ", b);
  }
  note.hidden = !text;
}
function videoTile(r) {
  const b = document.createElement("button");
  b.type = "button";
  b.setAttribute("role", "option");
  b.title = (r.duration_s ?? 0) > CUT_FROM_S ? `${r.title}\nTu choisiras le moment du passage (40 s récupérées)` : r.title;
  const img = document.createElement("img");
  img.src = r.thumb;
  img.alt = "";
  img.loading = "lazy";
  const name = document.createElement("span");
  name.className = "name";
  name.textContent = r.title;
  b.append(img, name);
  if (r.duration_s != null) {
    const tag = document.createElement("span");
    tag.className = "tag";
    tag.textContent = `${Math.floor(r.duration_s / 60)}:${String(r.duration_s % 60).padStart(2, "0")}`;
    b.append(tag);
  }
  b.addEventListener("click", () => {
    if (clipFetching) return toast("Une vidéo est déjà en cours de récupération, patiente un instant", true);
    clipVideos.querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b));
    // Plus d'une minute : on demande où commence le passage, et on ne
    // récupère que lui (rapide, et jamais trop lourd).
    if ((r.duration_s ?? 0) > CUT_FROM_S) return askClipStart(r, b);
    fetchClipLink(r.url, b, 0);
  });
  return b;
}
const CUT_FROM_S = 60;
const fmtClock = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
// « 1:30 », « 90 » ou « 1h02:03 » → secondes (null si illisible).
function parseClock(v) {
  const m = v.trim().replace(/h/i, ":").match(/^(?:(\d+):)?(?:(\d+):)?(\d+(?:[.,]\d+)?)$/);
  if (!m) return null;
  const parts = [m[1], m[2], m[3]].filter((x) => x != null).map((x) => Number(x.replace(",", ".")));
  return parts.reduce((t, x) => t * 60 + x, 0);
}
const clipAsk = $(".clip-ask", dlgClip);
let clipAskFor = null;
function askClipStart(r, tile) {
  clipAskFor = { r, tile };
  $("[data-ask-title]", clipAsk).textContent = r.title;
  $("[data-ask-len]", clipAsk).textContent = fmtClock(r.duration_s);
  formClip.from.value = "0:00";
  clipAsk.hidden = false;
  clipAsk.scrollIntoView({ block: "nearest", behavior: "smooth" });
  formClip.from.focus();
  formClip.from.select();
}
function closeClipAsk() {
  clipAsk.hidden = true;
  clipAskFor?.tile.classList.remove("on");
  clipAskFor = null;
}
function confirmClipStart() {
  if (!clipAskFor) return;
  const at = parseClock(formClip.from.value);
  const len = clipAskFor.r.duration_s ?? Infinity;
  if (at == null || at < 0 || at >= len) {
    toast(`Écris un moment entre 0:00 et ${fmtClock(len)}, par exemple 1:30`, true);
    return formClip.from.focus();
  }
  const { r, tile } = clipAskFor;
  clipAsk.hidden = true;
  clipAskFor = null;
  fetchClipLink(r.url, tile, at, true);
}
$('[data-action="ask-ok"]', dlgClip).addEventListener("click", confirmClipStart);
$('[data-action="ask-cancel"]', dlgClip).addEventListener("click", closeClipAsk);
function gifTile(r) {
  const b = document.createElement("button");
  b.type = "button";
  b.setAttribute("role", "option");
  b.title = r.title || "GIF";
  const img = document.createElement("img");
  img.src = r.anim;
  img.alt = r.title || "GIF";
  img.loading = "lazy";
  b.append(img);
  b.addEventListener("click", async () => {
    if (b.classList.contains("loading")) return;
    b.dataset.progress = "Récupération…";
    b.classList.add("loading");
    try {
      const picked = await invoke("clip_from_gif", { url: r.big || r.anim });
      formClip.title.value = "";
      formClip.title.placeholder = "Ex. : QUAND KEVIN RATE SON TIR";
      if (sendOpen) showClipMedia(picked);
    } catch (err) {
      toast(String(err), true);
    }
    b.classList.remove("loading");
    delete b.dataset.progress;
  });
  return b;
}
function renderGifs(loading = false) {
  const box = resultBox("gif");
  box.hidden = !vSearch.q;
  $("[data-count]", box).textContent = vSearch.gifs.length ? `· ${vSearch.gifs.length}` : "";
  clipGifs.replaceChildren(...vSearch.gifs.map(gifTile));
  if (!state?.config?.settings?.giphy_key) {
    resultNote("gif", "Pour chercher des GIF, ajoute ta clé GIPHY gratuite.", {
      label: "Ajouter la clé",
      run: () => openSettings().then(() => showSettingsTab("general")),
    });
  } else resultNote("gif", loading ? "Recherche des GIF…" : vSearch.gifs.length ? "" : "Aucun GIF trouvé.");
}
function renderVideos(loading = false) {
  const box = resultBox("video");
  box.hidden = !vSearch.q;
  $("[data-count]", box).textContent = vSearch.results.length ? `· ${vSearch.results.length}` : "";
  const tiles = vSearch.results.map(videoTile);
  // YouTube ne renvoie que 12 vidéos à la fois : on peut en demander d'autres.
  if (!loading && vSearch.results.length % 12 === 0 && vSearch.results.length && vSearch.results.length < 96) {
    const more = document.createElement("button");
    more.type = "button";
    more.className = "more";
    more.textContent = "Plus de vidéos";
    more.addEventListener("click", () => searchVideos(vSearch.q, true, more));
    tiles.push(more);
  }
  clipVideos.replaceChildren(...tiles);
  resultNote("video", loading && !vSearch.results.length ? "Recherche des vidéos… (quelques secondes)" : !loading && !vSearch.results.length ? "Aucune vidéo trouvée." : "");
}
function renderSearchHint() {
  $('[data-hint="start"]', dlgClip).hidden = !!vSearch.q;
}
async function searchGifs(q, seq) {
  if (!state.config.settings.giphy_key) return renderGifs();
  renderGifs(true);
  let found = [];
  try {
    found = await invoke("search_images", { query: q });
  } catch (err) {
    if (seq === searchSeq) resultNote("gif", String(err));
    return;
  }
  if (seq !== searchSeq) return;
  vSearch.gifs = found.slice(0, 40);
  saveVSearch();
  renderGifs();
}
async function searchVideos(q, more = false, moreBtn = null, seq = searchSeq) {
  if (moreBtn) { moreBtn.disabled = true; moreBtn.textContent = "Recherche…"; }
  else renderVideos(true);
  try {
    const found = await invoke("clip_search_videos", { query: q, start: vSearch.results.length + 1 });
    if (seq !== searchSeq) return;
    const seen = new Set(vSearch.results.map((r) => r.url));
    vSearch.results.push(...found.filter((r) => !seen.has(r.url)));
    saveVSearch();
  } catch (err) {
    if (seq !== searchSeq) return;
    renderVideos();
    return resultNote("video", String(err));
  }
  const scroll = clipVideos.scrollTop;
  renderVideos();
  clipVideos.scrollTop = scroll;
}
// Lien Spotify : la recherche se fait avec le titre et l'artiste du morceau.
async function searchSpotify(url) {
  searchBtn.disabled = true;
  searchBtn.textContent = "Lecture du lien…";
  try {
    formClip.q.value = await invoke("spotify_query", { url });
  } catch (err) {
    toast(String(err), true);
    return;
  } finally {
    searchBtn.disabled = false;
    searchBtn.textContent = fetchLabel();
  }
  runSendSearch();
}
async function runSendSearch() {
  const v = formClip.q.value.trim();
  if (!v) return formClip.q.focus();
  if (isLink(v)) return fetchClipLink(v);
  setClipSource("search");
  closeClipAsk();
  const seq = ++searchSeq;
  vSearch = { q: v, results: [], gifs: [] };
  renderSearchHint();
  searchBtn.disabled = true;
  searchBtn.textContent = "Recherche…";
  await Promise.all([searchGifs(v, seq), searchVideos(v, false, null, seq)]);
  if (seq !== searchSeq) return;
  searchBtn.disabled = false;
  searchBtn.textContent = "Chercher";
}
try {
  const saved = JSON.parse(localStorage.getItem(VSEARCH_KEY) || "null");
  if (saved?.q && Array.isArray(saved.results)) {
    // Une recherche gardée abîmée ne doit rien casser : on ne reprend que ce qui ressemble à un résultat.
    const ok = (list, key) => (Array.isArray(list) ? list.filter((r) => r && typeof r === "object" && typeof r[key] === "string") : []);
    vSearch = { q: String(saved.q), results: ok(saved.results, "url"), gifs: ok(saved.gifs, "anim") };
    formClip.q.value = saved.q;
  }
} catch {}
// Au lancement, l'état de l'appli n'est pas encore chargé : une erreur ici
// arrêtait tout le reste du script (recherche, envoi, retour aux sons).
try {
  renderSearchHint();
  if (vSearch.q) { renderGifs(); renderVideos(); }
} catch (err) {
  console.error(err);
}
searchBtn.addEventListener("click", runSendSearch);
// Entrée dans un champ : lance l'action.
formClip.addEventListener("keydown", (e) => {
  if (e.key !== "Enter" || e.target.tagName !== "INPUT") return;
  e.preventDefault();
  if (e.target.name === "q") runSendSearch();
  else if (e.target.name === "from") confirmClipStart();
  else if (e.target.name === "title" && clipMedia) sendBtn.click();
});
formClip.title.addEventListener("input", clipUi);
dlgClip.querySelectorAll("[data-meme] button").forEach((b) =>
  b.addEventListener("click", () => {
    const group = b.parentElement;
    memeStyle[group.dataset.meme] = b.dataset.v;
    group.querySelectorAll("button").forEach((x) => x.classList.toggle("active", x === b));
    clipUi();
  }),
);
formClip.sound.addEventListener("change", () => { stopClipListen(); clipUi(); });
formClip.cvol.addEventListener("input", clipUi);
formClip.cvol.addEventListener("change", () => { if (clipListening) clipListen(); });
// « Écouter » : joue le son dans le casque, tel que le pote l'entendra.
let clipListening = false;
let clipListenTimer = 0;
const listenBtn = $('[data-action="listen"]', dlgClip);
// Vidéo : lecture de l'image et du son ensemble (voir « Découpe »).
let tlPlaying = false;
const tlPlayBtn = $('[data-action="tl-play"]', dlgClip);
function stopClipListen() {
  if (tlPlaying) return tlPause();
  if (clipListening) invoke("stop_preview");
  clipListening = false;
  clearTimeout(clipListenTimer);
  listenBtn.textContent = "▶ Écouter";
}
async function clipListen() {
  // Vidéo : le son suit la lecture (▶ sous l'image).
  if (clipMedia?.kind === "video") return void (tlPlaying && tlAudio());
  try {
    await invoke("clip_listen", {
      media: clipMedia.path,
      soundId: clipMedia.kind === "image" ? formClip.sound.value || null : null,
      startS: Number(formClip.start.value) || 0,
      endS: clipMedia.kind === "video" ? Number(formClip.end.value) : null,
      volume: Number(formClip.cvol.value),
    });
    clipListening = true;
    listenBtn.textContent = "■ Arrêter";
    clearTimeout(clipListenTimer);
    clipListenTimer = setTimeout(() => { clipListening = false; listenBtn.textContent = "▶ Écouter"; }, 30_500);
    if (clipMedia.kind === "video") {
      clipVideo.currentTime = Number(formClip.start.value) || 0;
      clipVideo.play().catch(() => {});
    }
  } catch (err) {
    stopClipListen();
    toast(String(err), true);
  }
}
listenBtn.addEventListener("click", () => (clipListening ? stopClipListen() : clipListen()));

// ---------- Découpe de la vidéo : barre de temps, début et fin, 30 s au plus ----------
// Sous la vidéo : une règle graduée, la forme du son, le passage choisi
// (deux poignées) et un curseur qui montre où en est la lecture. ▶ joue
// l'image et le son ensemble (le son dans le casque, comme chez le pote).
const CLIP_MAX_S = 30;
const TL_THUMB = 12; // largeur d'une poignée (px), comme dans style.css
const TL_RULER = 16; // hauteur de la règle graduée (px)
let clipTrimFrom = 0;
let clipTrimEnd = null;
// Temps à la française (virgule), comme dans l'éditeur de son.
const fmtS = (s) => `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0").replace(".", ",")}`;
const tlBox = $(".clip-range", dlgClip);
const tlCanvas = $(".tl-canvas", dlgClip);
const tlHead = $(".tl-head", dlgClip);
// dur : durée de la vidéo ; view : partie montrée par la barre (zoom) ;
// loop : la lecture tourne sur le passage ; audioEnd : fin du son demandé ;
// cuts : passages enlevés au milieu ({ from, to }, en secondes dans la vidéo).
const tl = { dur: 0, view: [0, CLIP_MAX_S], peaks: [], zoom: "all", loop: true, audioEnd: 0, audioSeq: 0, cuts: [], cutDrag: null };
const r1 = (x) => Math.round(x * 10) / 10;
const trimA = () => Number(formClip.start.value);
const trimB = () => Number(formClip.end.value);
// Le centre d'une poignée va de 6 px à (largeur − 6 px) : la règle, la forme
// du son et le curseur suivent la même échelle.
function tlX(t) {
  const [v0, v1] = tl.view;
  return TL_THUMB / 2 + ((t - v0) / Math.max(0.001, v1 - v0)) * (tlBox.clientWidth - TL_THUMB);
}
function tlT(x) {
  const [v0, v1] = tl.view;
  const t = v0 + ((x - TL_THUMB / 2) / Math.max(1, tlBox.clientWidth - TL_THUMB)) * (v1 - v0);
  return Math.min(tl.dur || v1, Math.max(0, t));
}
// ---- Passages enlevés au milieu (facultatif) ----
const CUT_MIN_S = 0.1;
const KEPT_MIN_S = 0.5;
/** Passages enlevés qui comptent : rangés, dans le passage, fusionnés. */
function cutsIn(a, b, cuts = tl.cuts) {
  const out = [];
  const inside = cuts.map((c) => ({ from: Math.max(a, c.from), to: Math.min(b, c.to) })).filter((c) => c.to - c.from >= 0.02);
  for (const c of inside.sort((x, y) => x.from - y.from)) {
    const last = out[out.length - 1];
    if (last && c.from <= last.to) last.to = Math.max(last.to, c.to);
    else out.push(c);
  }
  return out;
}
function keptS() {
  const a = trimA(), b = trimB();
  return b - a - cutsIn(a, b).reduce((t, c) => t + c.to - c.from, 0);
}
const cutsMs = () => cutsIn(trimA(), trimB()).map((c) => ({ from_ms: Math.round(c.from * 1000), to_ms: Math.round(c.to * 1000) }));
/** Pour l'envoi, l'aperçu ou le son. `null` : il ne reste presque rien. */
function clipCuts() {
  if (clipMedia?.kind !== "video" || !tl.cuts.length) return [];
  if (keptS() >= KEPT_MIN_S - 0.01) return cutsMs();
  toast("Presque tout le passage est enlevé : remets un morceau d'abord", true);
  return null;
}
function setClipCuts(cuts) {
  tl.cuts = (Array.isArray(cuts) ? cuts : []).map((c) => ({ from: c.from_ms / 1000, to: c.to_ms / 1000 }));
  tl.cutDrag = null;
  renderCutChips();
}
/** Une pastille par passage enlevé : un clic le remet. */
function renderCutChips() {
  const box = $(".tl-cuts", dlgClip);
  box.hidden = !tl.cuts.length;
  box.replaceChildren(
    ...tl.cuts.map((c) => {
      const text = `${fmtS(c.from)} à ${fmtS(c.to)}`;
      const b = el("button", { type: "button", title: "Remettre ce passage dans la vidéo" }, `✂ ${text}  ✕`);
      b.setAttribute("aria-label", `Remettre le passage de ${text}`);
      b.addEventListener("click", () => {
        tl.cuts = tl.cuts.filter((x) => x !== c);
        cutsChanged();
      });
      return b;
    }),
  );
}
function cutsChanged() {
  renderCutChips();
  trimUi();
  if (tlPlaying) tlAudio();
}
/** Ce qu'on attrape en `x` (px) : un bord de passage enlevé, ou son milieu. */
function cutAt(x) {
  let best = null, dist = 8;
  for (const c of tl.cuts) {
    for (const side of ["from", "to"]) {
      const d = Math.abs(tlX(c[side]) - x);
      if (d <= dist) [best, dist] = [{ cut: c, side }, d];
    }
  }
  if (best) return best;
  const t = tlT(x);
  const cut = tl.cuts.find((c) => t > c.from && t < c.to);
  return cut ? { cut, side: "move", grab: t - cut.from } : null;
}
function moveCut(t) {
  const { cut, side, grab } = tl.cutDrag;
  const a = trimA(), b = trimB();
  if (side === "from") cut.from = r1(Math.max(a, Math.min(t, cut.to - CUT_MIN_S)));
  else if (side === "to") cut.to = r1(Math.min(b, Math.max(t, cut.from + CUT_MIN_S)));
  else {
    const len = cut.to - cut.from;
    cut.from = r1(Math.max(a, Math.min(t - grab, b - len)));
    cut.to = r1(cut.from + len);
  }
  // L'image montre l'endroit de la coupure.
  clipVideo.currentTime = side === "to" ? cut.to : cut.from;
  renderCutChips();
  trimUi();
}
// Passage enlevé réglé : refusé s'il ne laisse presque rien ; deux passages
// qui se touchent n'en font plus qu'un.
function endCutDrag() {
  const d = tl.cutDrag;
  if (!d) return;
  tl.cutDrag = null;
  if (d.moved) {
    if (keptS() < KEPT_MIN_S - 0.01) {
      Object.assign(d.cut, d.before);
      toast("Il faut garder au moins une demi-seconde de vidéo", true);
    }
    // On réécoute juste avant la coupure, pour juger le raccord.
    clipVideo.currentTime = Math.max(trimA(), d.cut.from - 1.5);
    tl.cuts = cutsIn(0, tl.dur);
    cutsChanged();
  }
  if (d.playing) tlPlay();
}
/** Où reprendre si `t` tombe dans un passage enlevé. */
function afterCut(t) {
  const c = cutsIn(trimA(), trimB()).find((c) => t >= c.from - 0.01 && t < c.to - 0.02);
  return c ? c.to : t;
}
/** Pendant la lecture du passage : l'image saute ce qui est enlevé. */
function skipCut() {
  if (!tlPlaying || !tl.loop || !tl.cuts.length || clipVideo.seeking) return;
  const t = clipVideo.currentTime;
  const next = afterCut(t);
  if (next !== t) clipVideo.currentTime = next;
}
function tlHeadUi() {
  const t = clipVideo.currentTime || 0;
  const [v0, v1] = tl.view;
  tlHead.hidden = t < v0 - 0.01 || t > v1 + 0.01;
  tlHead.style.left = `${tlX(t)}px`;
  $("[data-tl-now]", dlgClip).textContent = `${fmtS(t)} / ${fmtS(tl.dur)}`;
}
function tlDraw() {
  const w = tlBox.clientWidth, h = tlBox.clientHeight;
  if (!w || !h) return;
  const dpr = window.devicePixelRatio || 1;
  if (tlCanvas.width !== Math.round(w * dpr) || tlCanvas.height !== Math.round(h * dpr)) {
    tlCanvas.width = Math.round(w * dpr);
    tlCanvas.height = Math.round(h * dpr);
  }
  const ctx = tlCanvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const css = getComputedStyle(document.documentElement);
  const v = (name, d) => css.getPropertyValue(name).trim() || d;
  const accent = v("--accent", "#4f46e5");
  const muted = v("--muted", "#888");
  const [v0, v1] = tl.view;
  const a = trimA(), b = trimB();
  const xa = tlX(a), xb = tlX(b);
  // Même dessin que l'onde de l'éditeur de son : fond doux, barres arrondies
  // à la couleur d'accent dans le passage, grises ailleurs.
  const top = TL_RULER + 2, bottom = h;
  const pad = 6, mid = (top + bottom) / 2;
  ctx.fillStyle = v("--fill", "rgba(0,0,0,.05)");
  ctx.beginPath();
  ctx.roundRect(0, top, w, bottom - top, 10);
  ctx.fill();
  const n = tl.peaks.length;
  if (n && tl.dur) {
    const step = 4, bw = 2.5;
    for (let x = TL_THUMB / 2; x < w - TL_THUMB / 2; x += step) {
      const t0 = tlT(x), t1 = tlT(x + step);
      const i0 = Math.min(n - 1, Math.floor((t0 / tl.dur) * n));
      const i1 = Math.min(n, Math.max(i0 + 1, Math.ceil((t1 / tl.dur) * n)));
      let p = 0;
      for (let i = i0; i < i1; i++) p = Math.max(p, tl.peaks[i] || 0);
      const bh = Math.max(2, p * (bottom - top - pad * 2 - 6));
      const tm = (t0 + t1) / 2;
      ctx.fillStyle = tm >= a && tm <= b && !tl.cuts.some((c) => tm >= c.from && tm < c.to) ? accent : v("--wave-off", muted);
      ctx.beginPath();
      ctx.roundRect(x, mid - bh / 2, bw, bh, bw / 2);
      ctx.fill();
    }
  } else if (tl.dur) {
    ctx.fillStyle = muted;
    ctx.font = '12px -apple-system, "Segoe UI", sans-serif';
    ctx.textAlign = "center";
    ctx.fillText(tl.peaksFailed ? "Forme du son indisponible" : "Chargement de la forme du son…", w / 2, mid + 4);
    ctx.textAlign = "start";
  }
  // Le passage : un cadre à la couleur d'accent et deux poignées épaisses
  // avec un trait blanc, comme dans l'éditeur de son.
  const grip = TL_THUMB;
  ctx.strokeStyle = accent;
  ctx.lineWidth = 2.5;
  ctx.beginPath();
  ctx.roundRect(xa, top + 1.25, Math.max(0, xb - xa), bottom - top - 2.5, 2);
  ctx.stroke();
  const focused = document.activeElement;
  for (const [hx, input, side] of [[xa, formClip.start, 1], [xb, formClip.end, -1]]) {
    const gx = hx - grip / 2;
    ctx.fillStyle = accent;
    ctx.beginPath();
    ctx.roundRect(gx, top, grip, bottom - top, side > 0 ? [6, 0, 0, 6] : [0, 6, 6, 0]);
    ctx.fill();
    ctx.fillStyle = "#fff";
    ctx.beginPath();
    ctx.roundRect(hx - 1.25, mid - 9, 2.5, 18, 1.25);
    ctx.fill();
    if (focused === input && input.matches(":focus-visible")) {
      ctx.strokeStyle = accent;
      ctx.globalAlpha = 0.35;
      ctx.lineWidth = 4;
      ctx.beginPath();
      ctx.roundRect(gx - 3, top - 2, grip + 6, bottom - top + 2, 8);
      ctx.stroke();
      ctx.globalAlpha = 1;
    }
  }
  // Passages enlevés : voile rouge et deux bords, comme dans l'éditeur de son.
  const danger = v("--danger", "#d33");
  for (const c of cutsIn(a, b)) {
    const ca = tlX(c.from), cb = tlX(c.to);
    if (cb < 0 || ca > w) continue;
    ctx.fillStyle = danger;
    ctx.globalAlpha = 0.14;
    ctx.fillRect(ca, top + 3, cb - ca, bottom - top - 6);
    ctx.globalAlpha = 1;
    for (const cx of [ca, cb]) {
      ctx.fillStyle = danger;
      ctx.beginPath();
      ctx.roundRect(cx - 1.5, top + 3, 3, bottom - top - 6, 1.5);
      ctx.fill();
      ctx.beginPath();
      ctx.arc(cx, mid, 5.5, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = "#fff";
      ctx.beginPath();
      ctx.arc(cx, mid, 3, 0, Math.PI * 2);
      ctx.fill();
    }
    if (cb - ca > 46) {
      ctx.fillStyle = danger;
      ctx.font = '600 11px -apple-system, "Segoe UI", sans-serif';
      ctx.textAlign = "center";
      ctx.fillText("enlevé", (ca + cb) / 2, top + 18);
      ctx.textAlign = "start";
    }
  }
  // La règle : un trait et l'heure tous les « pas », choisis selon le zoom.
  const pxPerS = (w - TL_THUMB) / Math.max(0.001, v1 - v0);
  const step = [0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800].find((s) => s * pxPerS >= 56) || 3600;
  ctx.fillStyle = muted;
  ctx.font = '10px -apple-system, "Segoe UI", system-ui, sans-serif';
  ctx.textBaseline = "top";
  for (let t = Math.ceil(v0 / step - 1e-6) * step; t <= v1 + 1e-6; t += step) {
    const x = Math.round(tlX(t));
    ctx.globalAlpha = 0.6;
    ctx.fillRect(x, TL_RULER - 5, 1, 4);
    ctx.globalAlpha = 1;
    const label = step < 1 ? fmtS(t) : `${Math.floor(t / 60)}:${String(Math.round(t % 60)).padStart(2, "0")}`;
    const lw = ctx.measureText(label).width;
    const lx = Math.min(w - lw, Math.max(0, x - lw / 2));
    ctx.fillText(label, lx, 0);
  }
  ctx.textBaseline = "alphabetic";
}
function trimUi() {
  const a = trimA(), b = trimB();
  $("[data-trim-label]", dlgClip).textContent = `de ${fmtS(a)} à ${fmtS(b)} (${keptS().toFixed(1).replace(".", ",")} s${cutsIn(a, b).length ? " gardées" : ""})`;
  dlgClip.querySelectorAll("[data-zoom]").forEach((x) => x.classList.toggle("active", x.dataset.zoom === tl.zoom));
  dlgClip.querySelectorAll("[data-len]").forEach((x) => x.classList.toggle("active", Math.abs(b - a - Number(x.dataset.len)) < 0.05));
  tlDraw();
  tlHeadUi();
}
// Partie montrée par la barre. Elle contient toujours le passage : une
// poignée hors de la barre serait ramenée dedans et changerait le passage.
function setView(v0, v1) {
  const a = trimA(), b = trimB();
  v0 = Math.max(0, Math.floor(Math.min(v0, a) * 10) / 10);
  v1 = Math.min(tl.dur, Math.ceil(Math.max(v1, b) * 10) / 10);
  tl.view = [v0, v1];
  for (const r of [formClip.start, formClip.end]) {
    r.min = String(v0);
    r.max = String(v1);
  }
  formClip.start.value = String(a);
  formClip.end.value = String(b);
  trimUi();
}
function zoomView(mode) {
  tl.zoom = mode;
  if (mode === "all") return setView(0, tl.dur);
  const a = trimA(), b = trimB();
  const pad = Math.max(1.5, (b - a) * 0.3);
  setView(a - pad, b + pad);
}
let trimLast = [0, CLIP_MAX_S];
let trimDrag = null;
let trimWasPlaying = false;
// Passage posé d'un coup (boutons) : la barre s'élargit s'il en sort.
function applyTrim(a, b) {
  a = r1(Math.max(0, a));
  b = r1(Math.min(tl.dur, b));
  if (b - a < 0.5) return;
  trimLast = [a, b];
  const [v0, v1] = tl.view;
  tl.view = [Math.min(v0, Math.floor(a * 10) / 10), Math.max(v1, b)];
  for (const r of [formClip.start, formClip.end]) {
    r.min = String(tl.view[0]);
    r.max = String(tl.view[1]);
  }
  formClip.start.value = String(a);
  formClip.end.value = String(b);
  trimUi();
  if (tlPlaying) tlAudio();
}
function setTrim(moved) {
  const [v0, v1] = tl.view;
  let a = trimA(), b = trimB();
  if (moved === "start") {
    // Le début emmène tout le passage (même durée), comme on s'y attend.
    const len = Math.max(0.5, trimLast[1] - trimLast[0]);
    b = Math.min(v1, a + len);
    if (b - a < len) a = Math.max(v0, b - len);
  } else {
    if (b - a > CLIP_MAX_S) a = b - CLIP_MAX_S;
    if (a > b - 0.5) a = Math.max(v0, b - 0.5);
    if (b - a < 0.5) b = Math.min(v1, a + 0.5);
  }
  formClip.start.value = String(r1(a));
  formClip.end.value = String(r1(b));
  trimLast = [trimA(), trimB()];
  trimUi();
}

// ▶ : l'image et le son ensemble. Dans le passage, la lecture tourne en
// boucle dessus ; ailleurs (pour chercher un moment), elle continue.
function tlPlayUi() {
  tlPlayBtn.textContent = tlPlaying ? "⏸" : "▶";
  tlPlayBtn.setAttribute("aria-label", tlPlaying ? "Mettre en pause" : "Lire le passage avec le son");
}
function tlAudio() {
  const media = clipMedia;
  if (media?.kind !== "video") return;
  const t = clipVideo.currentTime || 0;
  const a = trimA(), b = trimB();
  tl.loop = t >= a - 0.05 && t < b - 0.05;
  // Le niveau est celui du passage entier : le volume ne change pas selon
  // l'endroit d'où on reprend.
  const startS = tl.loop ? a : t;
  const endS = tl.loop ? b : Math.min(tl.dur, t + CLIP_MAX_S);
  tl.audioEnd = endS;
  const seq = ++tl.audioSeq;
  clipListening = true;
  invoke("clip_listen", { media: media.path, soundId: null, startS, endS, volume: Number(formClip.cvol.value), atS: Math.max(startS, t), cuts: tl.loop ? cutsMs() : [] }).then(
    () => {
      // Mis en pause pendant que le son se préparait.
      if (!tlPlaying && seq === tl.audioSeq) invoke("stop_preview");
    },
    (err) => {
      if (seq !== tl.audioSeq || !tlPlaying) return;
      // Pas de son lisible : l'image joue quand même.
      clipListening = false;
      toast(String(err), true);
    },
  );
}
function tlPlay() {
  if (clipMedia?.kind !== "video") return;
  tlPlaying = true;
  if (clipVideo.ended || clipVideo.currentTime >= tl.dur - 0.05) clipVideo.currentTime = trimA();
  const from = afterCut(clipVideo.currentTime);
  if (from !== clipVideo.currentTime) clipVideo.currentTime = from < trimB() - 0.05 ? from : afterCut(trimA());
  clipVideo.play().catch(() => {});
  tlAudio();
  tlPlayUi();
}
function tlPause() {
  tlPlaying = false;
  tl.audioSeq += 1;
  clipVideo.pause();
  if (clipListening) invoke("stop_preview");
  clipListening = false;
  tlPlayUi();
}
function tlSeek(t) {
  clipVideo.currentTime = Math.min(Math.max(0, tl.dur - 0.05), Math.max(0, t));
  tlHeadUi();
  if (tlPlaying) tlAudio();
}
tlPlayBtn.addEventListener("click", () => (tlPlaying ? tlPause() : tlPlay()));
clipVideo.addEventListener("click", () => (tlPlaying ? tlPause() : tlPlay()));
let tlRaf = 0;
function tlTick() {
  skipCut();
  tlHeadUi();
  tlRaf = clipVideo.paused ? 0 : requestAnimationFrame(tlTick);
}
clipVideo.addEventListener("play", () => {
  if (!tlRaf) tlTick();
});
clipVideo.addEventListener("seeked", tlHeadUi);
clipVideo.addEventListener("ended", () => {
  if (!tlPlaying) return;
  if (!tl.loop) return tlPause();
  clipVideo.currentTime = trimA();
  clipVideo.play().catch(() => {});
  tlAudio();
});
clipVideo.addEventListener("timeupdate", () => {
  if (clipMedia?.kind !== "video" || trimDrag || tl.cutDrag) return;
  tlHeadUi();
  if (!tlPlaying) return;
  const t = clipVideo.currentTime;
  if (tl.loop && t >= trimB()) {
    clipVideo.currentTime = trimA();
    tlAudio();
  } else if (!tl.loop && t >= tl.audioEnd - 0.1 && t < tl.dur - 0.3) {
    // Lecture hors du passage : le son est demandé par tranches de 30 s.
    tlAudio();
  }
});

for (const which of ["start", "end"]) {
  // Poignée réglée au clavier : un halo la montre (dessiné avec la barre).
  formClip[which].addEventListener("focus", tlDraw);
  formClip[which].addEventListener("blur", tlDraw);
  formClip[which].addEventListener("input", () => {
    setTrim(which);
    if (clipMedia?.kind !== "video") return;
    // Pendant qu'on glisse : l'image montre l'endroit de la poignée.
    if (!trimDrag) trimWasPlaying = tlPlaying;
    trimDrag = which;
    if (tlPlaying) tlPause();
    clipVideo.currentTime = Number(formClip[which].value);
    tlHeadUi();
  });
  formClip[which].addEventListener("change", () => {
    trimDrag = null;
    if (clipMedia?.kind !== "video") return;
    // Fin déplacée : on réécoute les 2 dernières secondes, là où ça coupe.
    clipVideo.currentTime = which === "end" ? Math.max(trimA(), trimB() - 2) : trimA();
    tlHeadUi();
    if (trimWasPlaying) tlPlay();
    trimWasPlaying = false;
  });
}
clipVideo.addEventListener("loadedmetadata", () => {
  const dur = Math.round((clipVideo.duration || 0) * 10) / 10;
  if (!dur || !isFinite(dur)) return;
  tl.dur = dur;
  tl.view = [0, dur];
  for (const r of [formClip.start, formClip.end]) {
    r.min = "0";
    r.max = String(dur);
  }
  const a = r1(Math.min(clipTrimFrom, Math.max(0, dur - 0.5)));
  formClip.start.value = String(a);
  const wanted = clipTrimEnd != null && clipTrimEnd > a ? clipTrimEnd : a + CLIP_MAX_S;
  clipTrimEnd = null;
  formClip.end.value = String(r1(Math.min(dur, wanted, a + CLIP_MAX_S)));
  trimLast = [a, trimB()];
  clipVideo.currentTime = a;
  // Longue vidéo : le passage serait minuscule, on zoome dessus d'office.
  zoomView(dur > 150 ? "sel" : "all");
});
// Forme du son de la vidéo choisie (mesurée en arrière-plan).
function loadClipWaveform(media) {
  tl.peaks = [];
  tl.peaksFailed = false;
  tlDraw();
  invoke("clip_waveform", { media: media.path }).then(
    (peaks) => {
      if (clipMedia !== media) return;
      tl.peaks = Array.isArray(peaks) ? peaks : [];
      tl.peaksFailed = !tl.peaks.length;
      tlDraw();
    },
    () => {
      if (clipMedia !== media) return;
      tl.peaksFailed = true;
      tlDraw();
    },
  );
}
// Un clic (ou un glissé) sur la barre, hors des poignées : on va à ce moment.
tlBox.addEventListener("pointerdown", (e) => {
  if (e.target === formClip.start || e.target === formClip.end || e.button !== 0 || !tl.dur) return;
  tlBox.setPointerCapture(e.pointerId);
  const x = e.clientX - tlBox.getBoundingClientRect().left;
  const hit = cutAt(x);
  if (!hit) return tlSeek(tlT(x));
  tl.cutDrag = { ...hit, x, moved: false, before: { ...hit.cut }, playing: tlPlaying };
  if (tlPlaying) tlPause();
});
tlBox.addEventListener("pointerup", endCutDrag);
tlBox.addEventListener("pointercancel", endCutDrag);
// Double-clic sur un passage enlevé : il revient.
tlBox.addEventListener("dblclick", (e) => {
  const hit = cutAt(e.clientX - tlBox.getBoundingClientRect().left);
  if (!hit) return;
  tl.cuts = tl.cuts.filter((c) => c !== hit.cut);
  cutsChanged();
});
// « Enlever un passage » : posé là où on en est, sinon au milieu du passage.
$('[data-action="clip-cut"]', dlgClip).addEventListener("click", () => {
  if (!tl.dur) return;
  const a = trimA(), b = trimB(), t = clipVideo.currentTime, kept = keptS();
  const len = r1(Math.min(3, Math.max(0.3, kept * 0.2)));
  if (kept - len < KEPT_MIN_S) return toast("Le passage est trop court pour en enlever un morceau", true);
  const fits = (from) => from >= a && from + len <= b + 0.001 && !tl.cuts.some((c) => from < c.to && from + len > c.from);
  // Libre à cet endroit, sinon au milieu, sinon la première place qui reste.
  const from = [t > a + 0.1 ? t : -1, (a + b - len) / 2, a, ...tl.cuts.map((c) => c.to + 0.2)].map(r1).find(fits);
  if (from == null || tl.cuts.length >= 32) return toast("Plus de place ici : agrandis plutôt un passage déjà enlevé", true);
  tl.cuts.push({ from, to: r1(from + len) });
  tl.cuts.sort((x, y) => x.from - y.from);
  cutsChanged();
});
tlBox.addEventListener("pointermove", (e) => {
  const x = e.clientX - tlBox.getBoundingClientRect().left;
  if (tl.cutDrag) {
    // Un simple clic ne déplace rien.
    if (!tl.cutDrag.moved && Math.abs(x - tl.cutDrag.x) < 3) return;
    tl.cutDrag.moved = true;
    return moveCut(tlT(x));
  }
  const over = e.buttons ? null : cutAt(x);
  tlBox.style.cursor = over ? (over.side === "move" ? "grab" : "ew-resize") : "";
  if (e.buttons) {
    if (tlBox.hasPointerCapture(e.pointerId)) tlSeek(tlT(x));
    return;
  }
  // Poignées collées (longue vidéo) : on attrape celle qui est la plus proche.
  const t = tlT(x);
  const startCloser = Math.abs(t - trimA()) < Math.abs(t - trimB());
  formClip.start.style.zIndex = startCloser ? "3" : "2";
  formClip.end.style.zIndex = startCloser ? "2" : "3";
});
// Ctrl + molette : zoom autour du pointeur, comme sur l'onde de l'éditeur
// de son. La molette seule fait défiler la fenêtre comme d'habitude.
tlBox.addEventListener("wheel", (e) => {
  if (!tl.dur || !e.ctrlKey) return;
  e.preventDefault();
  const [v0, v1] = tl.view;
  const t = tlT(e.clientX - tlBox.getBoundingClientRect().left);
  const span = Math.min(tl.dur, Math.max(2, (v1 - v0) * (e.deltaY < 0 ? 0.7 : 1 / 0.7)));
  const from = Math.min(tl.dur - span, Math.max(0, t - ((t - v0) / Math.max(0.001, v1 - v0)) * span));
  tl.zoom = span >= tl.dur ? "all" : "";
  setView(from, from + span);
}, { passive: false });
dlgClip.querySelectorAll("[data-zoom]").forEach((b) => b.addEventListener("click", () => tl.dur && zoomView(b.dataset.zoom)));
// « Début ici » / « Fin ici » : le passage se cale sur l'endroit où on en est.
$('[data-action="set-start"]', dlgClip).addEventListener("click", () => {
  if (!tl.dur) return;
  const t = r1(clipVideo.currentTime), b = trimB();
  const len = Math.min(CLIP_MAX_S, trimLast[1] - trimLast[0]);
  applyTrim(Math.min(t, tl.dur - 0.5), b > t + 0.5 && b - t <= CLIP_MAX_S ? b : Math.min(tl.dur, t + len));
});
$('[data-action="set-end"]', dlgClip).addEventListener("click", () => {
  if (!tl.dur) return;
  const t = r1(clipVideo.currentTime), a = trimA();
  const len = Math.min(CLIP_MAX_S, trimLast[1] - trimLast[0]);
  const end = Math.max(0.5, t);
  applyTrim(a < end - 0.5 && end - a <= CLIP_MAX_S ? a : Math.max(0, end - len), end);
});
dlgClip.querySelectorAll("[data-len]").forEach((b) =>
  b.addEventListener("click", () => {
    if (!tl.dur) return;
    const len = Math.min(Number(b.dataset.len), tl.dur);
    const end = Math.min(tl.dur, trimA() + len);
    applyTrim(Math.max(0, end - len), end);
  }),
);
// Espace : lecture / pause (sauf en train d'écrire).
dlgClip.addEventListener("keydown", (e) => {
  if (e.code !== "Space" || sendStep !== "adjust" || clipMedia?.kind !== "video") return;
  const el = e.target;
  if (el.matches?.('input:not([type="range"]), textarea, select, button')) return;
  e.preventDefault();
  if (tlPlaying) tlPause();
  else tlPlay();
});
new ResizeObserver(() => tl.dur && trimUi()).observe(tlBox);
// État de l'envoi, à côté du bouton (il reste affiché jusqu'au prochain).
function setSendStatus(text, kind = "") {
  sendStatus.textContent = text;
  sendStatus.className = "send-status" + (kind ? ` ${kind}` : "");
}
sendBtn.addEventListener("click", () => {
  if (!clipMedia) return;
  const cuts = clipCuts();
  if (!cuts) return;
  sendClip({
    media: clipMedia.path,
    soundId: clipMedia.kind === "image" ? formClip.sound.value || null : null,
    title: formClip.title.value,
    startS: clipMedia.kind === "video" ? Number(formClip.start.value) || 0 : null,
    endS: clipMedia.kind === "video" ? Number(formClip.end.value) || null : null,
    volume: clipMedia.kind === "video" ? Number(formClip.cvol.value) : null,
    style: formClip.title.value.trim() ? clipStyle() : "",
    cuts,
  });
});
// Le son d'un passage de vidéo devient un son de la soundboard (rangé dans
// l'onglet ouvert avant « Envoyer »), puis sa fiche s'ouvre pour le nommer
// ou l'ajuster. Un passage déjà transformé n'est pas refait sans le dire.
const toSoundBtn = $('[data-action="to-sound"]', dlgClip);
let toSoundBusy = false;
async function clipToSound({ media, startS, endS, name, cuts = [] }) {
  if (toSoundBusy) return toast("Un son est déjà en train d'être récupéré, patiente un instant", true);
  toSoundBusy = true;
  toSoundBtn.disabled = true;
  toSoundBtn.textContent = "Récupération du son…";
  setSendStatus("Récupération du son de la vidéo…", "busy");
  const args = { media, startS, endS, name, category: tabCategory(), cuts };
  try {
    let res = await invoke("clip_to_sound", { ...args, force: false });
    if (res.existed) {
      const old = res.snapshot.config.sounds.find((s) => s.id === res.id);
      const v = await ask("Tu as déjà un son avec ce passage", old ? `C'est « ${old.name} ».` : "", [
        { label: "Ouvrir ce son", value: "open" },
        { label: "En faire un autre quand même", value: "again" },
      ]);
      if (v === "again") res = await invoke("clip_to_sound", { ...args, force: true });
    }
    render(res.snapshot);
    setSendStatus(res.existed ? "" : "✓ Son ajouté à ta soundboard", res.existed ? "" : "ok");
    const sound = state.config.sounds.find((s) => s.id === res.id);
    if (sound) {
      openTab(currentTab);
      openSoundDialog(sound);
    }
    if (!res.existed) toast("🔊 Son ajouté : donne-lui un nom et un emoji si tu veux");
  } catch (err) {
    setSendStatus(`✗ ${err}`, "err");
    toast(String(err), true);
  } finally {
    toSoundBusy = false;
    toSoundBtn.disabled = false;
    toSoundBtn.textContent = "🔊 En faire un son";
  }
}
toSoundBtn.addEventListener("click", () => {
  if (clipMedia?.kind !== "video") return;
  const cuts = clipCuts();
  if (!cuts) return;
  clipToSound({
    cuts,
    media: clipMedia.path,
    startS: Number(formClip.start.value) || 0,
    endS: Number(formClip.end.value) || 0,
    name: formClip.title.value.trim() || clipMedia.title || "",
  });
});
// Envoie l'extrait décrit par `clip` (celui de l'étape 2, ou un extrait
// gardé renvoyé tel quel) à la personne choisie en bas.
async function sendClip(clip) {
  if (sendBtn.classList.contains("busy")) return;
  if (!state.config.settings.room_code) return toast("Rejoins d'abord un salon avec tes potes : Réglages → Potes", true);
  if (!room.members.length && formClip.to.value !== "*moi") {
    setSendStatus("Aucun pote en ligne : choisis « Le salon et moi » pour tester seul", "err");
    return $(".send-chip:last-child", dlgClip)?.focus();
  }
  const to = formClip.to.value || null;
  const who = to === "*moi" ? "au salon et à toi" : (room.members.find((m) => m.id === to)?.name ? `à ${room.members.find((m) => m.id === to).name}` : "au salon");
  sendBtn.classList.add("busy");
  sendBtn.disabled = true;
  sendBtn.textContent = "Envoi…";
  setSendStatus(`Envoi ${who}… (jusqu'à 1 min pour une vidéo)`, "busy");
  try {
    await invoke("send_clip", { ...clip, to });
    const at = new Date().toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });
    setSendStatus(`✓ Envoyé ${who} à ${at}`, "ok");
    if (!sendOpen) toast(`🎬 Extrait envoyé ${who}`);
    renderClipRecents();
  } catch (err) {
    setSendStatus(`✗ ${err}`, "err");
    if (!sendOpen) toast(String(err), true);
  } finally {
    sendBtn.classList.remove("busy");
    sendBtn.textContent = `Envoyer ${sendToLabel()}`;
    clipUi();
  }
}
invoke("room_status").then((r) => {
  room = r;
  if (state) renderRoom();
}).catch(() => {});
// Sons partagés arrivés avant l'ouverture de la fenêtre (app lancée avec Windows).
invoke("pending_gifts").then((list) => {
  if (!Array.isArray(list) || !list.length) return;
  const known = new Set(gifts.map((g) => g.id));
  gifts = [...gifts, ...list.filter((g) => !known.has(g.id))];
  if (state) renderRoom();
}).catch(() => {});

function fillFriendsSettings(s) {
  const f = formSettings;
  f.replay_enabled.checked = s.replay_enabled ?? true;
  f.duck_enabled.checked = !!s.duck_enabled;
  const levels = [0.6, 0.35, 0.15];
  f.duck_level.value = String(levels.reduce((b, o) => (Math.abs(o - (s.duck_level ?? 0.35)) < Math.abs(b - (s.duck_level ?? 0.35)) ? o : b), 0.35));
  updateDuckRow();
  $("#discord-status").textContent = state.discord_heard
    ? "✓ Discord est capté : la voix de tes potes compte pour « Rejouer » et la baisse auto."
    : "Discord n'est pas capté pour l'instant (lancé ? Windows 10 de mai 2020 ou plus récent ?). « Rejouer » garde quand même ta voix et tes sons.";
  f.room_code.value = s.room_code ?? "";
  syncRoomCopy();
  f.room_name.value = s.room_name ?? "";
  f.room_accept.checked = s.room_accept ?? true;
  f.clips_mode.value = s.clips_mode || "ask";
  f.clips_place.value = s.clips_place || "bas-droite";
  f.clips_size.value = s.clips_size || "normale";
  renderRoom();
  renderLinkLists();
}
function updateDuckRow() {
  formSettings.duck_level.disabled = !formSettings.duck_enabled.checked;
}
formSettings.duck_enabled.addEventListener("change", updateDuckRow);
// « Copier » n'a de sens que s'il y a un code.
function syncRoomCopy() {
  $('[data-action="room-copy"]', dlgSettings).disabled = !formSettings.room_code.value.trim();
}
formSettings.room_code.addEventListener("input", syncRoomCopy);
// Carte d'essai à la place et à la taille choisies (pas encore enregistrées).
$('[data-action="clips-try"]', dlgSettings).addEventListener("click", () => {
  invoke("clip_try", { place: formSettings.clips_place.value, size: formSettings.clips_size.value }).catch((e) => toast(String(e), true));
});
// Changer la place ou la taille remontre tout de suite la carte d'essai.
for (const k of ["clips_place", "clips_size"]) {
  formSettings[k].addEventListener("change", () => $('[data-action="clips-try"]', dlgSettings).click());
}
$('[data-action="room-new"]', dlgSettings).addEventListener("click", async () => {
  const code = await call("new_room_code");
  if (code) formSettings.room_code.value = code;
  syncRoomCopy();
  toast("Code créé : copie-le et donne-le à tes potes, puis enregistre");
});
// Invitation : de quoi installer l'appli et rejoindre le salon, en un message.
const DOWNLOAD_URL = "https://seboulo.github.io/soundboard/";
const invitation = (code) =>
  `Rejoins mon salon Soundboard 🎧\n1. Installe l'appli : ${DOWNLOAD_URL}\n2. Copie ce message et colle-le dans l'appli (Ctrl + V).\nCode du salon : ${code}`;
/** Le code d'une invitation collée (ou d'un code seul collé dans le champ). */
const invitedCode = (text) => /Code du salon\s*:\s*(\S+)/i.exec(text || "")?.[1] ?? null;

$('[data-action="room-copy"]', dlgSettings).addEventListener("click", async () => {
  const code = formSettings.room_code.value.trim();
  if (!code) return toast("Crée d'abord un code", true);
  try {
    await navigator.clipboard.writeText(invitation(code));
    toast("Invitation copiée : colle-la à tes potes dans Discord");
  } catch {
    formSettings.room_code.select();
  }
});
// Toute l'invitation collée dans le champ : on n'en garde que le code.
formSettings.room_code.addEventListener("paste", (e) => {
  const code = invitedCode(e.clipboardData?.getData("text"));
  if (!code) return;
  e.preventDefault();
  formSettings.room_code.value = code;
  syncRoomCopy();
});

/** Invitation collée dans la fenêtre : proposer de rejoindre le salon. */
async function joinFromInvitation(code) {
  if (state.config.settings.room_code === code) return toast("Tu es déjà dans ce salon");
  const v = await ask("Rejoindre le salon de ton pote ?", `Code : ${code}. Vous pourrez jouer vos sons l'un chez l'autre. Tu pourras le changer dans Réglages > Potes.`, [
    { label: "Plus tard", value: "no" },
    { label: "Rejoindre", value: "yes", kind: "primary" },
  ]);
  if (v !== "yes") return;
  if (await call("update_settings", { settings: { ...state.config.settings, room_code: code }, takeHotkeys: [] })) toast("Salon rejoint : tes potes te voient dans la barre du bas");
}

// ---------- Quoi de neuf ----------

// Dernière version dont la fenêtre « Quoi de neuf » a été vue.
const SEEN_KEY = "soundboard.seenVersion";
const NEWS_SHOWN = 4; // les suivants se déplient avec « Voir les … autres »
const dlgNews = $("#dlg-news");

/** Les points de NOUVEAUTES.md pour cette version (vide s'il n'y en a pas). */
async function newsFor(version) {
  let text = "";
  try {
    text = String(await invoke("whats_new"));
  } catch {
    return [];
  }
  const lines = text.split(/\r?\n/);
  const at = lines.findIndex((l) => l.trim() === `Nouveautés de la ${version} :`);
  if (at < 0) return [];
  const items = [];
  for (const l of lines.slice(at + 1)) {
    if (!l.startsWith("- ")) {
      if (items.length) break;
      continue;
    }
    // « (ci-dessous) » parle de la page de téléchargement, pas de l'appli.
    items.push(l.slice(2).replace(/\s*\(ci-dessous\)/g, "").trim());
  }
  return items;
}

function newsItem(text) {
  const li = document.createElement("li");
  // « Appli Android : installe… » → le début en gras.
  const cut = text.indexOf(" : ");
  if (cut > 0 && cut <= 40) {
    const b = document.createElement("b");
    b.textContent = text.slice(0, cut);
    li.append(b, text.slice(cut));
  } else li.textContent = text;
  return li;
}

async function showNews(version, afterUpdate) {
  const items = await newsFor(version);
  if (!items.length) {
    if (!afterUpdate) toast(`Pas de liste des nouveautés pour la ${version}`);
    return;
  }
  $("h2", dlgNews).textContent = `Quoi de neuf dans la ${version}`;
  $(".ask-text", dlgNews).textContent = afterUpdate
    ? "Ta soundboard vient d'être mise à jour, tes sons et réglages sont gardés. À essayer :"
    : "Les nouveautés de ta version :";
  const list = $(".news-list", dlgNews);
  list.replaceChildren(...items.slice(0, NEWS_SHOWN).map(newsItem));
  const more = $(".news-more", dlgNews);
  const rest = items.slice(NEWS_SHOWN);
  more.hidden = !rest.length;
  more.textContent = rest.length > 1 ? `Voir les ${rest.length} autres` : "Voir l'autre";
  more.onclick = () => {
    list.append(...rest.map(newsItem));
    more.hidden = true;
  };
  if (!dlgNews.open) dlgNews.showModal();
}

const newerThan = (a, b) => {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < 3; i++) if ((pa[i] || 0) !== (pb[i] || 0)) return (pa[i] || 0) > (pb[i] || 0);
  return false;
};

/** Au lancement : la fenêtre s'ouvre une fois, juste après une mise à jour. */
function newsAfterUpdate() {
  const v = state.version;
  let seen = null;
  try {
    seen = localStorage.getItem(SEEN_KEY);
    localStorage.setItem(SEEN_KEY, v);
  } catch {
    return;
  }
  // Première installation : l'assistant passe d'abord, rien n'est « nouveau ».
  if (!v || !state.config.settings.setup_done || seen === v) return;
  if (seen && !newerThan(v, seen)) return;
  showNews(v, true);
}

$('[data-action="news"]', dlgSettings).addEventListener("click", () => showNews(state.version, false));

// ---------- Partager une appli (Spotify…) ----------
// Le son d'une seule appli part dans Discord, sur sa propre voie. Coupé à
// chaque démarrage ; le volume et la baisse automatique sont gardés.

const sharePill = $("#share-pill");
const shareStop = $("#share-stop");
const sharePop = $("#share-pop");
let share = { active: false, state: "off", app: null, exe: null, message: null, level: 0 };
/** null : liste en cours de lecture ; texte : erreur ; tableau : les applis. */
let shareApps = null;
let sharePick = null;
let shareRefresh = null;
let shareTuneTimer = null;

function el(tag, props = {}, ...children) {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...children);
  return e;
}

function renderSharePill() {
  const live = share.active && share.state === "live";
  sharePill.classList.toggle("live", live);
  sharePill.classList.toggle("wait", share.active && !live);
  shareStop.hidden = !share.active;
  const text = !share.active ? "Partager une appli" : live ? `En direct · ${share.app}` : share.message || `En attente de ${share.app}`;
  const icon = live ? el("span", { className: "live-dot" }) : svgIcon(share.active ? "clock" : "volume");
  sharePill.replaceChildren(icon, el("span", { className: "pill-text" }, text));
  sharePill.title = share.active
    ? `${share.app} part dans le salon Discord. Clique pour le volume ; ✕ pour couper.`
    : "Partager le son d'une appli (Spotify…) dans le salon Discord";
}

function placeSharePop() {
  // Au-dessus de la barre du bas, côté droit (là où se trouve « Plus »).
  const dock = $("#dock").getBoundingClientRect();
  sharePop.style.left = "auto";
  sharePop.style.right = "16px";
  sharePop.style.bottom = `${Math.max(8, Math.round(innerHeight - dock.top + 8))}px`;
  // Petite fenêtre : la liste défile plutôt que de passer sous la barre.
  sharePop.style.maxHeight = `${Math.max(160, Math.round(dock.top - 16))}px`;
}
// La barre du bas passe sur deux lignes quand le partage démarre : le panneau suit.
new ResizeObserver(() => sharePop.hidden || placeSharePop()).observe($("#dock"));

function shareDuckText() {
  const s = state.config.settings;
  return `−${Math.round(s.app_share_duck_db ?? 12)} dB, descend en ${s.app_share_attack_ms ?? 100} ms, remonte en ${s.app_share_release_ms ?? 600} ms`;
}

function tuneShare(patch) {
  Object.assign(state.config.settings, Object.fromEntries(Object.entries(patch).map(([k, v]) => [k === "volume" ? "app_share_volume" : "app_share_" + k, v])));
  return call("app_share_tune", { tune: patch });
}

function renderSharePop() {
  if (sharePop.hidden) return;
  const s = state.config.settings;
  if (share.active) {
    const live = share.state === "live";
    const head = el("div", { className: "share-head" }, live ? el("span", { className: "live-dot" }) : svgIcon("clock"),
      el("h3", {}, live ? `En direct dans Discord : ${share.app}` : share.message || `En attente de ${share.app}`));
    const vol = Math.round((s.app_share_volume ?? 0.6) * 100);
    const out = el("span", { className: "share-val" }, `${vol} %`);
    const range = el("input", { type: "range", id: "share-volume", min: 0, max: 200, step: 5, value: vol });
    range.addEventListener("input", () => {
      out.textContent = `${range.value} %`;
      clearTimeout(shareTuneTimer);
      shareTuneTimer = setTimeout(() => tuneShare({ volume: Number(range.value) / 100 }), 40);
    });
    const volRow = el("div", { className: "share-vol" }, el("label", { htmlFor: "share-volume" }, el("span", {}, "Volume de la musique"), out), range);
    const meter = el("div", { className: "share-meter", title: "Niveau envoyé dans Discord" }, el("span", { id: "share-level" }));
    const check = (id, on, title, small, key) => {
      const box = el("input", { type: "checkbox", id, checked: !!on });
      box.addEventListener("change", () => tuneShare({ [key]: box.checked }));
      return el("label", { className: "share-opt" }, box, el("span", {}, el("b", {}, title), small ? el("small", {}, small) : ""));
    };
    const hk = s.app_share_hotkey;
    const hint = el("p", { className: "share-hint" },
      ...(hk ? ["Couper tout de suite : ", el("kbd", {}, hotkeyLabel(hk)), " · coupé à chaque démarrage"] : ["Coupé à chaque démarrage. Un raccourci pour couper se choisit dans Réglages → Raccourcis."]));
    const stop = el("button", { type: "button", className: "danger share-go" }, "Arrêter le partage");
    stop.addEventListener("click", stopShare);
    sharePop.replaceChildren(head, volRow,
      el("div", { className: "share-meter-row" }, el("span", {}, "Niveau envoyé"), meter),
      check("share-auto-level", s.app_share_auto_level ?? true, "Niveau automatique", "La musique arrive au bon niveau, même si l'appli est réglée bas dans ton casque", "auto_level"),
      check("share-duck-voice", s.app_share_duck_voice ?? true, "Baisser quand je parle", shareDuckText(), "duck_voice"),
      check("share-duck-sound", s.app_share_duck_sound, "Baisser aussi pendant un son", "", "duck_sound"),
      hint, stop);
    updateShareLevel();
    return;
  }
  const list = el("div", { className: "share-list", role: "listbox", ariaLabel: "Applis qui ont du son" });
  if (shareApps === null) list.append(el("p", { className: "empty-note" }, "Recherche des applis qui ont du son…"));
  else if (typeof shareApps === "string") list.append(el("p", { className: "share-error" }, shareApps));
  else if (!shareApps.length) list.append(el("p", { className: "empty-note" }, "Aucune appli ne joue de son. Lance ta musique : elle apparaîtra ici."));
  else {
    if (!shareApps.some((a) => a.exe === sharePick)) sharePick = (shareApps.find((a) => a.playing) ?? shareApps[0]).exe;
    for (const a of shareApps) {
      const b = el("button", { type: "button", className: "share-app" + (a.exe === sharePick ? " on" : ""), role: "option" },
        el("span", { className: "share-app-txt" }, el("b", {}, a.name), el("small", {}, a.playing ? "Joue du son" : "Muette pour l'instant")),
        el("span", { className: "share-bar" }, el("span", { style: `width:${Math.round(Math.min(1, a.level * 1.4) * 100)}%` })));
      b.setAttribute("aria-selected", String(a.exe === sharePick));
      b.addEventListener("click", () => { sharePick = a.exe; renderSharePop(); });
      b.addEventListener("dblclick", startShare);
      list.append(b);
    }
  }
  const ok = Array.isArray(shareApps) && shareApps.length > 0;
  const go = el("button", { type: "button", className: "primary share-go", disabled: !ok }, "Lancer le partage");
  go.addEventListener("click", startShare);
  sharePop.replaceChildren(
    el("div", {}, el("h3", {}, "Partager une appli"), el("p", { className: "share-sub" }, "Seule l'appli choisie part dans Discord. Tu continues de l'entendre comme d'habitude.")),
    list,
    el("p", { className: "share-hint" }, "Discord et la soundboard ne sont jamais proposés (écho)."),
    ...(s.app_share_notice_seen || typeof shareApps === "string" ? [] : [el("p", { className: "share-notice" },
      "Première fois : les conditions de Spotify réservent l'écoute à un usage personnel, partage seulement si tu en as le droit. Discord compresse le son : la qualité sera celle d'un appel. Rien n'est enregistré.")]),
    go,
  );
}

function updateShareLevel() {
  const bar = $("#share-level");
  if (bar) bar.style.width = `${Math.round(Math.min(1, share.level * 1.4) * 100)}%`;
}

const shareKey = (apps) => (Array.isArray(apps) ? apps.map((a) => `${a.exe}:${a.playing}`).join("|") : String(apps));

async function loadShareApps() {
  const before = shareKey(shareApps);
  try {
    shareApps = await invoke("app_share_apps");
  } catch (e) {
    shareApps = String(e);
    clearInterval(shareRefresh);
  }
  if (share.active) return;
  // Même liste : seulement les niveaux (le focus et le choix restent en place).
  const bars = sharePop.querySelectorAll(".share-bar span");
  if (before === shareKey(shareApps) && bars.length === shareApps.length) {
    shareApps.forEach((a, i) => (bars[i].style.width = `${Math.round(Math.min(1, a.level * 1.4) * 100)}%`));
    return;
  }
  const hadFocus = sharePop.contains(document.activeElement);
  renderSharePop();
  if (hadFocus) (sharePop.querySelector(".share-app.on") ?? sharePop).focus();
}

function setSharePop(open) {
  sharePop.hidden = !open;
  sharePill.setAttribute("aria-expanded", String(open));
  clearInterval(shareRefresh);
  invoke("app_share_meter", { on: open && share.active }).catch(() => {});
  if (!open) return;
  placeSharePop();
  if (!share.active) {
    shareApps = null;
    loadShareApps();
    shareRefresh = setInterval(loadShareApps, 1500);
  }
  renderSharePop();
  (sharePop.querySelector("button:not([disabled]), input") ?? sharePop).focus();
}

async function startShare() {
  const a = Array.isArray(shareApps) && shareApps.find((x) => x.exe === sharePick);
  if (!a) return;
  try {
    share = await invoke("app_share_start", { exe: a.exe, pid: a.pid });
  } catch (e) {
    toast(String(e), true);
    return;
  }
  state.config.settings.app_share_notice_seen = true;
  clearInterval(shareRefresh);
  renderSharePill();
  invoke("app_share_meter", { on: !sharePop.hidden }).catch(() => {});
  renderSharePop();
  toast(`${share.app} part maintenant dans le salon Discord`);
}

function stopShare() {
  if (!share.active) return;
  invoke("app_share_stop").catch(() => {});
  const name = share.app;
  share = { active: false, state: "off", app: null, exe: null, message: null, level: 0 };
  renderSharePill();
  setSharePop(false);
  toast(`Partage de ${name} coupé`);
}

sharePill.addEventListener("click", () => setSharePop(sharePop.hidden));
shareStop.addEventListener("click", stopShare);
document.addEventListener("pointerdown", (e) => {
  if (!sharePop.hidden && !e.target.closest("#share-pop, .share-wrap")) setSharePop(false);
});
sharePop.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.stopPropagation();
    setSharePop(false);
    sharePill.focus();
  }
});
addEventListener("resize", () => sharePop.hidden || placeSharePop());
listen("app-share", ({ payload }) => {
  const was = share;
  share = payload;
  if (was.active && !share.active) setSharePop(false);
  if (was.state !== share.state || was.app !== share.app || was.message !== share.message) {
    renderSharePill();
    renderSharePop();
  } else updateShareLevel();
});

// ---------- Démarrage ----------

(async () => {
  render(await invoke("get_state"));
  Display.loadFile().then((res) => res && toast("Le fichier de ton affichage était abîmé : retour à l'affichage d'origine. Tes sons et tes réglages n'ont pas bougé."));
  share = await invoke("app_share_status").catch(() => share);
  renderSharePill();
  if ((await invoke("take_setup_resume").catch(() => false)) === true) resumePrepare();
  else if (!state.config.settings.setup_done) openWizard();
  newsAfterUpdate();
  migratePlayCounts();
  checkUpdate();
})();
