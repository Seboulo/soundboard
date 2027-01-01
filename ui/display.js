"use strict";

// L'affichage : thèmes, couleurs, tailles, disposition, et les affichages
// enregistrés (« Normal », « Jeu »…). Chargé dans <head>, avant que l'appli se
// dessine : le bon thème est là dès la première image.
//
// Un affichage ne contient que les réglages de RULES. L'appliquer ne fait que
// poser des variables et des attributs sur <html> : themes.css et style.css
// font le reste, sans redessiner les sons.
//
// Gardé à deux endroits : ici (localStorage, lu tout de suite) et dans
// affichage.json à côté de config.json (repris par la sauvegarde complète).

const Display = (() => {
  const root = document.documentElement;
  const KEY = "soundboard.affichage";
  const THEMES = { nuit: "Nuit", noir: "Noir profond", abysse: "Abysse", moka: "Moka", jour: "Jour", contraste: "Contraste fort" };
  const SORTS = ["favorites", "manual", "name", "plays", "added", "duration", "color"];
  const VIEWS = ["grid", "list"];
  const yes = "oui/non";
  // Les seules valeurs acceptées : une liste, [min, max], oui/non, une couleur ou une image.
  const RULES = {
    theme: Object.keys(THEMES), clair: yes, follow: yes, accent: "couleur",
    back: ["uni", "degrade", "image"], img: "image", blur: [0, 30], dim: [30, 90],
    text: ["0.9", "1", "1.15", "1.3"], dens: ["compact", "normal", "aere"], zoom: ["0.9", "1", "1.1", "1.25", "1.5"],
    fill: ["neutre", "teinte", "plein"], size: [100, 220], shape: ["large", "carree", "etroite"], rad: [0, 24],
    pic: ["image", "emoji", "rien"], dur: yes, key: yes, tab: yes, view: VIEWS, sort: SORTS,
    pos: ["haut", "gauche"], side: [150, 380], t_fav: yes, t_rec: yes, t_top: yes, t_key: yes,
    count: yes, salon: yes, vol: yes, b_ajouter: yes, b_envoyer: yes, b_ligne: yes, b_hasard: yes, b_vues: yes,
    motion: ["full", "reduced", "off"],
  };
  const BASE = {
    theme: "nuit", clair: false, follow: false, accent: "", back: "uni", img: "", blur: 6, dim: 60,
    text: "1", dens: "normal", zoom: "1", fill: "neutre", size: 140, shape: "large", rad: 12,
    pic: "image", dur: true, key: true, tab: false, view: "grid", sort: "favorites",
    pos: "haut", side: 220, t_fav: true, t_rec: true, t_top: true, t_key: true,
    count: true, salon: true, vol: true, b_ajouter: true, b_envoyer: true, b_ligne: false, b_hasard: false, b_vues: true,
    motion: "full",
  };
  const MAX_VIEWS = 12;
  const IMG_ID = /^[a-z0-9]{1,32}$/;

  /** Vérifie chaque valeur une par une : une inconnue reprend celle d'origine. */
  function clean(x) {
    const d = {};
    for (const [k, rule] of Object.entries(RULES)) {
      const v = x?.[k];
      const ok =
        rule === yes ? typeof v === "boolean"
        : rule === "couleur" ? v === "" || (typeof v === "string" && /^#[0-9a-f]{6}$/i.test(v))
        : rule === "image" ? v === "" || (typeof v === "string" && IMG_ID.test(v))
        : typeof rule[0] === "number" ? Number.isFinite(v) && v >= rule[0] && v <= rule[1]
        : rule.includes(v);
      d[k] = ok ? v : BASE[k];
    }
    return d;
  }
  const cleanName = (n) => (typeof n === "string" ? n.replace(/\s+/g, " ").trim().slice(0, 24) : "") || "Affichage";

  /** Lit un enregistrement ; null s'il est inutilisable. */
  function parse(text) {
    try {
      const o = JSON.parse(text);
      if (!Array.isArray(o?.views) || !o.views.length) return null;
      const views = o.views.slice(0, MAX_VIEWS).map((v) => ({ n: cleanName(v?.n), d: clean(v?.d) }));
      const tabs = {};
      if (o.tabs && typeof o.tabs === "object") {
        for (const [name, t] of Object.entries(o.tabs)) {
          const keep = {};
          if (VIEWS.includes(t?.view)) keep.view = t.view;
          if (SORTS.includes(t?.sort)) keep.sort = t.sort;
          if (Object.keys(keep).length) tabs[name] = keep;
        }
      }
      return { v: 1, at: Number.isFinite(o.at) ? o.at : 0, cur: views[o.cur] ? o.cur : 0, views, tabs };
    } catch {
      return null;
    }
  }

  const stored = (key) => {
    try {
      return localStorage.getItem(key);
    } catch {
      return null;
    }
  };

  /** Premier lancement de cette version : on reprend les anciens réglages. */
  function migrated() {
    const d = { ...BASE };
    let old = {};
    try {
      old = JSON.parse(stored("soundboard.display") || "{}") || {};
    } catch {}
    const theme = stored("soundboard.theme");
    if (theme === "light") d.theme = "jour";
    d.follow = theme === "auto";
    if (old.contrast === true) Object.assign(d, { theme: "contraste", clair: theme === "light" });
    if (old.reduceMotion === true) d.motion = "reduced";
    if (old.sideTabs === true) d.pos = "gauche";
    d.side = old.sideTabsW;
    d.zoom = String(old.zoom ?? "1");
    d.size = Number(stored("soundboard.padSize") ?? NaN);
    d.view = stored("soundboard.view");
    d.sort = stored("soundboard.sort");
    return origin(clean(d));
  }
  /** Les affichages de départ : le tien, puis deux prêts à l'emploi. */
  function origin(d = { ...BASE }) {
    return {
      v: 1, at: 0, cur: 0, tabs: {},
      views: [
        { n: "Normal", d },
        { n: "Jeu", d: { ...BASE, zoom: d.zoom, theme: "noir", dens: "compact", shape: "etroite", size: 170, dur: false, t_rec: false, t_top: false, count: false, salon: false, b_envoyer: false, b_ajouter: false, motion: "off" } },
        { n: "Rangement", d: { ...BASE, zoom: d.zoom, pos: "gauche", view: "list", sort: "name", tab: true, b_ligne: true } },
      ],
    };
  }

  const cached = stored(KEY);
  let S = cached == null ? migrated() : parse(cached) ?? origin();
  const d = () => S.views[S.cur].d;

  // ---------- Couleurs ----------

  const rgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
  const hex = (a) => "#" + a.map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, "0")).join("");
  const mix = (a, b, t) => hex(rgb(a).map((v, i) => v + (rgb(b)[i] - v) * t));
  const light = (h) =>
    rgb(h).map((v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)).reduce((s, v, i) => s + v * [0.2126, 0.7152, 0.0722][i], 0);
  /** Contraste entre deux couleurs, de 1 (identiques) à 21 (noir sur blanc). */
  const contrast = (a, b) => {
    const [x, y] = [light(a), light(b)].sort((p, q) => q - p);
    return (x + 0.05) / (y + 0.05);
  };

  // Les couleurs des thèmes sont écrites une seule fois, dans themes.css : on
  // les relit sur un élément caché.
  const probe = document.createElement("i");
  probe.className = "look";
  probe.hidden = true;
  const looks = {};
  function look(id) {
    if (looks[id]) return looks[id];
    root.append(probe);
    probe.dataset.look = id;
    const css = getComputedStyle(probe);
    const get = (k) => css.getPropertyValue("--" + k).trim();
    const t = { dark: get("dark") === "1" };
    for (const k of ["bg", "panel", "panel-2", "pad-bg", "accent"]) t[k] = get(k);
    probe.remove();
    return /^#[0-9a-f]{6}$/i.test(t.bg) ? (looks[id] = t) : t;
  }

  const darkQuery = matchMedia("(prefers-color-scheme: dark)");
  const motionQuery = matchMedia("(prefers-reduced-motion: reduce)");
  /** Thème réellement affiché (« Comme Windows » et fond blanc compris). */
  function lookId(x = d()) {
    const day = x.follow && !darkQuery.matches;
    if (x.theme === "contraste") return (x.follow ? day : x.clair) ? "contraste-clair" : "contraste";
    return day ? "jour" : x.theme;
  }
  /** La couleur choisie reste sur les boutons ; pour un texte ou un contour,
   *  elle est éclaircie (ou assombrie) jusqu'à être lisible sur tous les fonds. */
  function accentColors() {
    const id = lookId();
    const t = look(id);
    const fill = d().accent || t.accent;
    const need = id.startsWith("contraste") ? 7 : 4.5;
    const worst = (c) => Math.min(...["bg", "panel", "panel-2", "pad-bg"].map((k) => contrast(c, t[k])));
    let ink = fill;
    for (let k = 0.04; k <= 1.001 && worst(ink) < need; k += 0.04) ink = mix(fill, t.dark ? "#ffffff" : "#000000", Math.min(1, k));
    const on = contrast(fill, "#15171a") >= contrast(fill, "#ffffff") ? "#15171a" : "#ffffff";
    return { fill, ink, on, dark: t.dark, fixed: ink !== fill };
  }

  // ---------- Appliquer ----------

  const reduced = () => d().motion !== "full" || motionQuery.matches;
  let zoomShown = null;
  function paint() {
    const x = d();
    const id = lookId(x);
    const style = root.style;
    const set = (k, v) => (v == null ? style.removeProperty("--" + k) : style.setProperty("--" + k, v));
    Object.assign(root.dataset, { look: id, theme: look(id).dark ? "dark" : "light", fill: x.fill, shape: x.shape, pic: x.pic, motion: x.motion, back: x.back, dens: x.dens });
    // Couleur du thème : themes.css suffit. Couleur à toi : calculée ici.
    const a = x.accent ? accentColors() : {};
    set("accent", a.fill);
    set("accent-ink", a.ink);
    set("accent-line", a.ink);
    set("ring", a.ink);
    set("on-accent", a.on);
    set("fs", x.text);
    set("pad-size", x.size + "px");
    set("pad-rad", x.rad + "px");
    set("side-tabs-user", x.side + "px");
    root.classList.toggle("contrast", x.theme === "contraste");
    root.classList.toggle("reduce-motion", reduced());
    root.classList.toggle("side-tabs", x.pos === "gauche");
    root.classList.toggle("show-tab", x.tab);
    for (const k of ["dur", "key", "count", "salon", "vol", "b_ajouter", "b_envoyer", "b_ligne", "b_hasard"]) root.classList.toggle("no-" + k, !x[k]);
    // Zoom de la fenêtre elle-même (comme Ctrl + dans un navigateur).
    if (zoomShown !== x.zoom) {
      zoomShown = x.zoom;
      window.__TAURI__.core.invoke("set_zoom", { scale: Number(x.zoom) || 1 }).catch(() => {});
    }
    paintBack(id);
  }

  // ---------- Image de fond ----------

  const IMG_SIDE = 1920;
  const images = new Map(); // id → octets JPEG
  let backShown = "";
  // Une feuille de style à part plutôt qu'une variable sur <html> : l'image
  // (longue) n'est pas recopiée dans chaque élément de la page.
  const backSheet = new CSSStyleSheet();
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, backSheet];
  const showBack = (url) => backSheet.replaceSync(url ? `:root[data-back="image"] body::before { background-image: url("${url}"); }` : "");
  async function imageBytes(id) {
    if (!images.has(id)) {
      const res = await window.__TAURI__.core.invoke("load_background", { id }).catch(() => null);
      const bytes = Array.isArray(res) ? new Uint8Array(res) : null;
      if (!bytes?.length) return null;
      images.set(id, bytes);
    }
    return images.get(id);
  }
  /** Flou et assombrissement sont calculés une fois, dans une image fixe :
   *  rien à refaire quand la page défile ou qu'un son joue. */
  async function paintBack(id) {
    const x = d();
    const key = x.back === "image" && x.img ? [x.img, x.blur, x.dim, id].join() : "";
    if (key === backShown) return;
    backShown = key;
    if (!key) return showBack();
    const bytes = await imageBytes(x.img);
    const pic = bytes && (await createImageBitmap(new Blob([bytes], { type: "image/jpeg" })).catch(() => null));
    if (key !== backShown) return pic?.close();
    if (!pic) return showBack();
    const cv = document.createElement("canvas");
    cv.width = pic.width;
    cv.height = pic.height;
    const g = cv.getContext("2d");
    const blur = (x.blur * pic.width) / 1280;
    if (blur) g.filter = `blur(${blur}px)`;
    // Débord : sinon le flou laisse un bord clair.
    g.drawImage(pic, -2 * blur, -2 * blur, pic.width + 4 * blur, pic.height + 4 * blur);
    g.filter = "none";
    g.globalAlpha = x.dim / 100;
    g.fillStyle = look(id).bg;
    g.fillRect(0, 0, cv.width, cv.height);
    showBack(cv.toDataURL("image/jpeg", 0.85));
    pic.close();
  }
  /** Range une image : réduite à 1920 px, en JPEG. Renvoie ce qui a été fait. */
  async function addImage(file) {
    const pic = await createImageBitmap(file).catch(() => null);
    if (!pic) throw "Cette image est illisible : choisis un fichier JPG, PNG ou WebP.";
    const k = Math.min(1, IMG_SIDE / Math.max(pic.width, pic.height));
    const cv = document.createElement("canvas");
    cv.width = Math.max(1, Math.round(pic.width * k));
    cv.height = Math.max(1, Math.round(pic.height * k));
    const g = cv.getContext("2d");
    g.fillStyle = "#000";
    g.fillRect(0, 0, cv.width, cv.height);
    g.imageSmoothingQuality = "high";
    g.drawImage(pic, 0, 0, cv.width, cv.height);
    const blob = await new Promise((ok) => cv.toBlob(ok, "image/jpeg", 0.85));
    const bytes = new Uint8Array(await blob.arrayBuffer());
    const id = "f" + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
    await window.__TAURI__.core.invoke("save_background", { id, data: [...bytes] });
    images.set(id, bytes);
    const res = { id, from: [pic.width, pic.height, file.size], to: [cv.width, cv.height, bytes.length] };
    pic.close();
    return res;
  }

  // ---------- Garder ----------

  let saveTimer = 0;
  function save() {
    S.at = Date.now();
    const text = JSON.stringify(S);
    try {
      localStorage.setItem(KEY, text);
    } catch {}
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => window.__TAURI__.core.invoke("save_display", { text }).catch(() => {}), 300);
  }

  const listeners = [];
  /** Dessine le nouvel état et prévient l'appli de ce qui a changé. */
  function refresh(before) {
    paint();
    const old = JSON.parse(before);
    const a = old.views[old.cur].d;
    const changed = new Set(Object.keys(RULES).filter((k) => a[k] !== d()[k]));
    if (JSON.stringify(old.tabs) !== JSON.stringify(S.tabs)) changed.add("tabs");
    if (old.cur !== S.cur || old.views.map((v) => v.n).join("\n") !== S.views.map((v) => v.n).join("\n")) changed.add("views");
    for (const f of listeners) f(changed);
  }

  // ---------- Changer, annuler, rétablir ----------

  const undo = [];
  const redo = [];
  const note = (before, extra) => {
    undo.push({ text: before, ...extra });
    if (undo.length > 60) undo.shift();
    redo.length = 0;
  };
  /** Change l'état ; `extra.back` / `extra.again` : ce qui vit ailleurs (ordre
   *  et couleur des onglets), à refaire en annulant ou en rétablissant. */
  function change(fn, extra) {
    const before = JSON.stringify(S);
    fn(S);
    if (before === JSON.stringify(S) && !extra) return;
    note(before, extra);
    save();
    refresh(before);
  }
  let dragFrom = null;
  const api = {
    themeAccent: () => look(lookId()).accent,
    THEMES, RULES, BASE, clean, contrast, change, paint, addImage, accentColors, reduced, lookId, parse,
    get d() { return d(); },
    get views() { return S.views; },
    get cur() { return S.cur; },
    get canUndo() { return undo.length > 0; },
    get canRedo() { return redo.length > 0; },
    onChange: (f) => listeners.push(f),
    set: (k, v) => change(() => (d()[k] = v)),
    /** Curseur en train de glisser : montré tout de suite, gardé au relâchement. */
    live(k, v) {
      dragFrom ??= JSON.stringify(S);
      d()[k] = v;
      paint();
    },
    settle() {
      if (dragFrom == null) return;
      const before = dragFrom;
      dragFrom = null;
      if (before === JSON.stringify(S)) return;
      note(before);
      save();
      refresh(before);
    },
    step(back) {
      const from = back ? undo : redo;
      if (!from.length) return false;
      const e = from.pop();
      const now = JSON.stringify(S);
      (back ? redo : undo).push({ ...e, text: now });
      S = parse(e.text) ?? S;
      save();
      refresh(now);
      (back ? e.back : e.again)?.();
      return true;
    },
    go(i) {
      if (i === S.cur || !S.views[i]) return;
      const before = JSON.stringify(S);
      S.cur = i;
      save();
      refresh(before);
    },
    add(n, from = d()) {
      if (S.views.length >= MAX_VIEWS) throw `${MAX_VIEWS} affichages au plus : supprime-en un d'abord.`;
      change(() => (S.cur = S.views.push({ n: cleanName(n), d: clean(from) }) - 1));
    },
    rename: (n) => change(() => (S.views[S.cur].n = cleanName(n))),
    remove: () => S.views.length > 1 && change(() => { S.views.splice(S.cur, 1); S.cur = 0; }),
    reset: () => change(() => (S.views[S.cur].d = { ...BASE })),
    // Vue et tri propres à un onglet, sinon ceux de l'affichage.
    own: (tab, k) => (tab != null && S.tabs[tab]?.[k]) || d()[k],
    tabOwn: (tab, k) => S.tabs[tab]?.[k] ?? "",
    setTab: (tab, k, v) => change(() => {
      const t = { ...S.tabs[tab], [k]: v };
      if (!v) delete t[k];
      if (Object.keys(t).length) S.tabs[tab] = t;
      else delete S.tabs[tab];
    }),
    /** Onglet renommé ou supprimé : ses réglages le suivent. */
    moveTab(old, name) {
      const t = S.tabs[old];
      if (!t) return;
      delete S.tabs[old];
      if (name && !S.tabs[name]) S.tabs[name] = t;
      save();
    },
    async exportText() {
      const x = { ...d() };
      const bytes = x.back === "image" && x.img ? await imageBytes(x.img) : null;
      let image;
      if (bytes) {
        let s = "";
        for (let i = 0; i < bytes.length; i += 8192) s += String.fromCharCode(...bytes.subarray(i, i + 8192));
        image = btoa(s);
      }
      delete x.img;
      return JSON.stringify({ affichage: S.views[S.cur].n, version: 1, reglages: x, image }, null, 2);
    },
    async importText(text) {
      let o = null;
      try {
        o = JSON.parse(text);
      } catch {}
      if (o?.version !== 1 || !o.reglages || !(o.reglages.theme in THEMES)) throw "Ce fichier est abîmé, ou ce n'est pas un affichage de la soundboard : rien n'a changé.";
      const x = { ...clean(o.reglages), img: "" };
      if (x.back === "image") {
        try {
          const bytes = Uint8Array.from(atob(o.image), (c) => c.charCodeAt(0));
          x.img = (await addImage(new Blob([bytes], { type: "image/jpeg" }))).id;
        } catch {
          x.back = "uni";
        }
      }
      api.add(o.affichage, x);
      return S.views[S.cur].n;
    },
    /** Lit affichage.json. Renvoie « abîmé » s'il a fallu le mettre de côté.
     *  `force` : sauvegarde restaurée, le fichier gagne toujours. */
    async loadFile(force = false) {
      const res = await window.__TAURI__.core.invoke("load_display").catch(() => null);
      const before = JSON.stringify(S);
      const file = typeof res?.text === "string" ? parse(res.text) : null;
      const broken = res?.broken === true || (typeof res?.text === "string" && !file);
      if (broken) S = origin();
      // Fermée juste après un changement : la copie d'ici est plus récente.
      else if (file && (force || file.at >= S.at)) S = file;
      if (force && !file) return "";
      if (!file || broken || file.at < S.at) save();
      else {
        try {
          localStorage.setItem(KEY, JSON.stringify(S));
        } catch {}
      }
      if (before !== JSON.stringify(S)) {
        undo.length = redo.length = 0;
        backShown = "";
        refresh(before);
      }
      return broken || (cached != null && !parse(cached) && !file) ? "abîmé" : "";
    },
  };

  darkQuery.addEventListener("change", () => d().follow && refresh(JSON.stringify(S)));
  motionQuery.addEventListener("change", paint);
  paint();
  return api;
})();
