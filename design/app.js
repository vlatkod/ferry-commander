/* Freight Commander — macOS prototype logic (simulated devices, no real USB access). */
(() => {
"use strict";
const STR = window.FREIGHT_STRINGS, LANGS = window.FREIGHT_LANGS;
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
const esc = s => String(s).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const sameArr = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);
const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));

/* ---------------- Icons (one outline family, 1.6 stroke) ---------------- */
const P = {
  sidebar: '<rect x="3" y="5" width="18" height="14" rx="2.5"/><path d="M9 5v14"/>',
  chevL: '<path d="M15 5l-7 7 7 7"/>',
  chevR: '<path d="M9 5l7 7-7 7"/>',
  list: '<path d="M9 7h11M9 12h11M9 17h11"/><circle cx="4.5" cy="7" r=".9" fill="currentColor"/><circle cx="4.5" cy="12" r=".9" fill="currentColor"/><circle cx="4.5" cy="17" r=".9" fill="currentColor"/>',
  grid: '<rect x="4" y="4" width="6.5" height="6.5" rx="1.5"/><rect x="13.5" y="4" width="6.5" height="6.5" rx="1.5"/><rect x="4" y="13.5" width="6.5" height="6.5" rx="1.5"/><rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1.5"/>',
  dual: '<rect x="3" y="5" width="18" height="14" rx="2.5"/><path d="M12 5v14"/>',
  folderPlus: '<path d="M3.5 7.5A1.5 1.5 0 0 1 5 6h4l2 2h8a1.5 1.5 0 0 1 1.5 1.5v8A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z"/><path d="M12 11v5M9.5 13.5h5"/>',
  import: '<path d="M12 4v11M7.5 10.5 12 15l4.5-4.5M4.5 19.5h15"/>',
  transfers: '<path d="M8 4v15M4.5 15.5 8 19l3.5-3.5M16 20V5M12.5 8.5 16 5l3.5 3.5"/>',
  phone: '<rect x="7" y="2.5" width="10" height="19" rx="2.5"/><path d="M11 18.5h2"/>',
  tablet: '<rect x="4" y="3" width="16" height="18" rx="2.5"/><path d="M11 18h2"/>',
  storage: '<rect x="3" y="7.5" width="18" height="9" rx="2"/><circle cx="16.5" cy="12" r=".9" fill="currentColor"/><path d="M6.5 12h5"/>',
  sd: '<path d="M7 3h7.5L18 6.5V20a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z"/><path d="M9.5 3v3.5M12 3v3.5M14.5 3v3.5"/>',
  eject: '<path d="M12 5.5 18.5 13h-13z"/><path d="M5.5 17.5h13"/>',
  camera: '<rect x="3" y="7" width="18" height="13" rx="2.5"/><path d="M8.5 7 10 4.5h4L15.5 7"/><circle cx="12" cy="13.5" r="3.5"/>',
  screenshot: '<path d="M4 8.5V5.5a1.5 1.5 0 0 1 1.5-1.5h3M15.5 4h3A1.5 1.5 0 0 1 20 5.5v3M20 15.5v3a1.5 1.5 0 0 1-1.5 1.5h-3M8.5 20h-3A1.5 1.5 0 0 1 4 18.5v-3"/>',
  download: '<circle cx="12" cy="12" r="8.5"/><path d="M12 8v8M8.5 12.5 12 16l3.5-3.5"/>',
  chat: '<path d="M4.5 5.5h15v10H10l-5.5 4z"/>',
  music: '<path d="M9 17.5V6l10-2v11.5"/><circle cx="6.5" cy="17.5" r="2.5"/><circle cx="16.5" cy="15.5" r="2.5"/>',
  desktop: '<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M9 20h6M12 16v4"/>',
  doc: '<path d="M7 3h7l4 4v13a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z"/><path d="M14 3v4h4"/>',
  photo: '<rect x="3" y="5" width="18" height="14" rx="2.5"/><circle cx="9" cy="10" r="1.8"/><path d="m4 17 5-4.5 4 3.5 3-2.5 4 3.5"/>',
  home: '<path d="M4 11 12 4l8 7v8.5a1 1 0 0 1-1 1h-4.5v-6h-5v6H5a1 1 0 0 1-1-1z"/>',
  pause: '<path d="M9 6v12M15 6v12"/>',
  play: '<path d="M8 5.5v13l10-6.5z"/>',
  x: '<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>',
  check: '<path d="M5 12.5 9.5 17 19 7"/>',
  checkCircle: '<circle cx="12" cy="12" r="8.5"/><path d="M8 12.5 11 15.5 16.5 9"/>',
  up: '<path d="M6 15l6-6 6 6"/>',
  down: '<path d="M6 9l6 6 6-6"/>',
  folder: '<path d="M3.5 7.5A1.5 1.5 0 0 1 5 6h4l2 2h8a1.5 1.5 0 0 1 1.5 1.5v8A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z"/>',
  search: '<circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5 5"/>',
  info: '<circle cx="12" cy="12" r="8.5"/><path d="M12 11v5"/><circle cx="12" cy="8" r=".6" fill="currentColor"/>',
  lock: '<rect x="5" y="10.5" width="14" height="10" rx="2"/><path d="M8 10.5V8a4 4 0 0 1 8 0v2.5"/>',
  expand: '<path d="M14 4.5h5.5V10M10 19.5H4.5V14M19 5l-6 6M5 19l6-6"/>',
  plug: '<path d="M9 3v4M15 3v4M7 7h10v4a5 5 0 0 1-10 0z"/><path d="M12 16v5"/>',
  videoOff: '<rect x="3" y="6" width="13" height="12" rx="2.5"/><path d="m16 10.5 5-3v9l-5-3M4 4l16 16"/>',
  terminal: '<rect x="3" y="5" width="18" height="14" rx="2.5"/><path d="m7 9.5 3 2.5-3 2.5M12.5 15H17"/>',
  retry: '<path d="M4.5 12a7.5 7.5 0 1 0 2.2-5.3"/><path d="M4.5 4.5v4h4"/>'
};
const icon = (name, cls = "") => `<svg class="od-icon ${cls}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${P[name]}</svg>`;

const KIND_COLOR = { jpeg: "#2e9a58", png: "#2e9a58", video: "#7b52d6", audio: "#d23f7b", pdf: "#d33a2f", apk: "#12868c", zip: "#86868c", doc: "#2f6fd6", file: "#86868c" };
function fileIcon(node) {
  const k = kindOf(node);
  if (k === "folder") {
    return `<svg class="od-icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M2.5 6.5A1.5 1.5 0 0 1 4 5h5l2 2h9a1.5 1.5 0 0 1 1.5 1.5V10h-19z" fill="var(--folder-tab)"/><path d="M2.5 9.5h19V18a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 18z" fill="var(--folder)"/></svg>`;
  }
  return `<svg class="od-icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M5.5 2.5h9l4 4v15h-13z" fill="var(--page)" stroke="var(--page-line)" stroke-width=".8" stroke-linejoin="round"/><path d="M14.5 2.5v4h4" fill="none" stroke="var(--page-line)" stroke-width=".8" stroke-linejoin="round"/><rect x="7" y="14.5" width="10" height="4.5" rx="1" fill="${KIND_COLOR[k]}"/></svg>`;
}
function kindOf(n) {
  if (n.type === "folder") return "folder";
  const ext = (n.name.split(".").pop() || "").toLowerCase();
  if (ext === "jpg" || ext === "jpeg" || ext === "heic") return "jpeg";
  if (ext === "png") return "png";
  if (["mp4", "mov", "mkv"].includes(ext)) return "video";
  if (["mp3", "m4a", "opus", "flac"].includes(ext)) return "audio";
  if (ext === "pdf") return "pdf";
  if (ext === "apk") return "apk";
  if (ext === "zip") return "zip";
  if (["docx", "txt", "pages", "xlsx"].includes(ext)) return "doc";
  return "file";
}

/* ---------------- Simulated file systems ---------------- */
let uid = 0;
const day = (back, h = 12, m = 0, s = 0) => { const d = new Date(2026, 11, 20, h, m, s); d.setDate(d.getDate() - back); return d; };
const F = (name, size, mtime) => ({ id: ++uid, name, type: "file", size: Math.round(size), mtime: mtime || day(40) });
const Dir = (name, children = [], mtime) => ({ id: ++uid, name, type: "folder", children, mtime: mtime || day(60) });
const pad = n => String(n).padStart(2, "0");
const stamp = d => `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}_${pad(d.getHours())}${pad(d.getMinutes())}${pad(d.getSeconds())}`;
function rng(seed) { let x = seed; return () => { x = (x * 9301 + 49297) % 233280; return x / 233280; }; }
function cameraRoll(count, seed, naming) {
  const r = rng(seed), out = [];
  for (let i = 0; i < count; i++) {
    const d = day(Math.floor(i * 0.3), 8 + Math.floor(r() * 13), Math.floor(r() * 60), Math.floor(r() * 60));
    const vid = i % 7 === 3;
    const size = vid ? (40 + r() * 280) * 1e6 : (2.1 + r() * 2.7) * 1e6;
    out.push(F(naming(d, vid), size, d));
  }
  return out;
}
const pixelCamera = cameraRoll(64, 7, (d, v) => `PXL_${stamp(d)}${v ? ".mp4" : ".jpg"}`);
pixelCamera.push(F("PXL_20261214_183022.mp4", 4.62e9, new Date(2026, 11, 14, 18, 30, 22)));
const tabCamera = cameraRoll(18, 31, (d, v) => `${stamp(d)}${v ? ".mp4" : ".jpg"}`);
const screenshots = cameraRoll(14, 3, d => `Screenshot_${stamp(d).replace("_", "-")}.png`).map(n => { n.size = 0.6e6 + (n.size % 1.4e6); return n; });

const pixelRoot = Dir("Internal storage", [
  Dir("Alarms", [], day(300)),
  Dir("Android", [
    Dir("data", [], day(2)),
    Dir("media", [
      Dir("com.whatsapp", [
        Dir("WhatsApp", [
          Dir("Media", [
            Dir("WhatsApp Images", cameraRoll(22, 11, d => `IMG-${stamp(d).slice(0, 8)}-WA${String(d.getSeconds() * 37 % 9999).padStart(4, "0")}.jpg`).map(n => { n.size = n.size / 4; return n; }), day(1)),
            Dir("WhatsApp Video", cameraRoll(5, 19, d => `VID-${stamp(d).slice(0, 8)}-WA${String(d.getMinutes() * 41 % 9999).padStart(4, "0")}.mp4`), day(3)),
            Dir("WhatsApp Documents", [
              F("Boarding pass LH1407.pdf", 184e3, day(6, 7, 12)),
              F("Lease agreement 2027.pdf", 2.4e6, day(12, 16, 3)),
              F("Menu — Christmas dinner.pdf", 920e3, day(2, 19, 40))
            ], day(2)),
            Dir("WhatsApp Voice Notes", [F("PTT-20261219-WA0007.opus", 86e3, day(1, 21, 5)), F("PTT-20261217-WA0003.opus", 142e3, day(3, 9, 47))], day(1))
          ], day(1))
        ], day(1))
      ], day(1))
    ], day(1))
  ], day(1)),
  Dir("DCIM", [Dir("Camera", pixelCamera, day(0, 18)), Dir(".thumbnails", [F(".database_uuid", 36)], day(0))], day(0)),
  Dir("Documents", [F("Resume_2026.pdf", 312e3, day(48)), F("Tax return 2025.pdf", 1.8e6, day(220))], day(48)),
  Dir("Download", [
    F("Invoice_2026-11.pdf", 228e3, day(19, 10, 2)),
    F("signal-website-universal-release-7.80.apk", 141e6, day(9, 14, 30)),
    F("photos-export.zip", 812e6, day(4, 22, 11)),
    F("Train tickets Vienna–Munich.pdf", 156e3, day(1, 8, 20)),
    F("Concert in Athens.mkv", 1.3e9, day(26, 23, 5))
  ], day(1)),
  Dir("Movies", [], day(200)),
  Dir("Music", [F("Nils Frahm — Says.mp3", 18.6e6, day(90)), F("Ólafur Arnalds — saman.mp3", 7.9e6, day(90)), F("Bonobo — Kerala.mp3", 9.4e6, day(120))], day(90)),
  Dir("Notifications", [], day(300)),
  Dir("Pictures", [Dir("Screenshots", screenshots, day(0))], day(0)),
  Dir("Podcasts", [], day(300)),
  Dir("Recordings", [F("Recording 2026-12-03 09-14.m4a", 12.2e6, day(17, 9, 14))], day(17)),
  Dir("Ringtones", [], day(300)),
  F(".nomedia", 0, day(300))
], day(0));

const tabInt = Dir("Internal storage", [
  Dir("DCIM", [Dir("Camera", tabCamera, day(0))], day(0)),
  Dir("Documents", [F("Sketchbook export.pdf", 22e6, day(30)), F("Reading list.docx", 48e3, day(5))], day(5)),
  Dir("Download", [], day(14)),
  Dir("Music", [], day(200))
], day(0));
const tabSd = Dir("SD card", [
  Dir("Movies", [F("Holiday 2026.mp4", 2.4e9, day(130)), F("Ski trip — edit 3.mp4", 1.1e9, day(300))], day(130)),
  Dir("Backups", [F("notes-backup-2026-11.zip", 64e6, day(28))], day(28)),
  Dir("Music", [], day(300))
], day(28));

const macHome = Dir("Home", [
  Dir("Desktop", [F("Q1 roadmap.pdf", 1.2e6, day(2)), F("Screen Recording 2026-12-18.mov", 210e6, day(2))], day(2)),
  Dir("Documents", [Dir("Projects", [], day(10)), F("Notes.txt", 4e3, day(1))], day(1)),
  Dir("Downloads", [
    F("Invoice_2026-11.pdf", 228e3, day(19, 10, 4)),
    F("freight-0.1-prototype.dmg", 9.8e6, day(0, 9)),
    F("Holiday playlist.m4a", 64e6, day(8))
  ], day(0)),
  Dir("Music", [], day(100)),
  Dir("Pictures", [Dir("Freight Commander", [], day(6)), Dir("Wallpapers", [F("Coast at dusk.png", 8.2e6, day(70))], day(70))], day(6))
], day(0));

const ROOTS = {
  pixel: { node: pixelRoot, device: "pixel", labelKey: "sb.internal", icon: "storage" },
  tabInt: { node: tabInt, device: "tab", labelKey: "sb.internal", icon: "storage" },
  tabSd: { node: tabSd, device: "tab", labelKey: "sb.sd", icon: "sd" },
  mac: { node: macHome, device: null, labelKey: "mac.home", icon: "home" }
};
const DEVICES = {
  pixel: { name: "Pixel 9 Pro", icon: "phone", roots: ["pixel"], cap: { pixel: 256e9 }, base: { pixel: 112e9 }, camera: ["pixel", ["DCIM", "Camera"]], download: ["pixel", ["Download"]] },
  tab: { name: "Galaxy Tab S10 FE", icon: "tablet", roots: ["tabInt", "tabSd"], cap: { tabInt: 128e9, tabSd: 256e9 }, base: { tabInt: 39e9, tabSd: 12e9 }, camera: ["tabInt", ["DCIM", "Camera"]], download: ["tabInt", ["Download"]] }
};
const MAC_FREE = 412e9;
const MAC_LOC = { Desktop: "mac.desktop", Documents: "mac.documents", Downloads: "mac.downloads", Pictures: "mac.pictures", Music: "fav.music" };
const FAVORITES = [
  { key: "fav.camera", icon: "camera", root: "pixel", path: ["DCIM", "Camera"] },
  { key: "fav.screens", icon: "screenshot", root: "pixel", path: ["Pictures", "Screenshots"] },
  { key: "fav.download", icon: "download", root: "pixel", path: ["Download"] },
  { key: "fav.whatsapp", icon: "chat", root: "pixel", path: ["Android", "media", "com.whatsapp", "WhatsApp", "Media"] },
  { key: "fav.music", icon: "music", root: "pixel", path: ["Music"] }
];
const MAC_PLACES = [
  { name: "Desktop", icon: "desktop" }, { name: "Documents", icon: "doc" }, { name: "Downloads", icon: "download" }, { name: "Pictures", icon: "photo" }
];
const IMPORT_DESTS = [["Pictures", "Freight Commander"], ["Downloads"], ["Desktop"]];

/* ---------------- State ---------------- */
const mkPane = (root, path, sort) => ({ root, path, sel: new Set(), cursor: null, anchor: null, back: [], fwd: [], q: "", sort: sort || { key: "name", dir: 1 }, scroll: {} });
const state = {
  langPref: "system", theme: "system", view: "list", dual: false, hidden: false, conflict: "ask", importDest: 0,
  connected: { pixel: false, tab: false }, phase: "waiting",
  panes: { left: mkPane("mac", ["Downloads"]), right: mkPane("pixel", ["DCIM", "Camera"], { key: "date", dir: -1 }) },
  active: "right", transfers: [], fresh: new Set(), imported: new Set(),
  lastImport: new Date(2026, 11, 14, 9, 0), sidebarOpen: !matchMedia("(max-width: 768px)").matches
};

Object.assign(state, { locked: {}, inUse: {}, lowSpace: false, failNext: false, autoOpen: false, access: [], store: false, retried: false, quit: false, inspector: !matchMedia("(max-width: 1024px)").matches });

/* ---------------- i18n + formatting ---------------- */
const sysLang = () => { const n = (navigator.language || "en").slice(0, 2); return STR[n] ? n : "en"; };
const lang = () => state.langPref === "system" ? sysLang() : state.langPref;
const fmtNum = n => new Intl.NumberFormat(lang()).format(n);
function t(key, vars = {}) {
  const L = STR[lang()] || STR.en;
  let v = L[key] ?? STR.en[key] ?? key;
  if (typeof v === "object") { const cat = new Intl.PluralRules(lang()).select(vars.n ?? 0); v = v[cat] ?? v.other; }
  return v.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? (typeof vars[k] === "number" ? fmtNum(vars[k]) : vars[k]) : m));
}
const items = n => t("items", { n });
const kindText = n => /\.mkv$/i.test(n.name) ? t("kind.mkv") : t("kind." + kindOf(n));
const clockTime = secs => { secs = Math.max(0, Math.floor(secs)); const h = Math.floor(secs / 3600), m = Math.floor(secs % 3600 / 60), x = pad(secs % 60); return h ? `${h}:${pad(m)}:${x}` : `${m}:${x}`; };
function fmtSize(b) {
  const units = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"];
  let i = 0, v = b;
  while (v >= 1000 && i < units.length - 1) { v /= 1000; i++; }
  return new Intl.NumberFormat(lang(), { style: "unit", unit: units[i], unitDisplay: "short", maximumFractionDigits: i === 0 ? 0 : (v < 10 ? 1 : 0) }).format(v);
}
const fmtDate = d => new Intl.DateTimeFormat(lang(), { dateStyle: "medium", timeStyle: "short" }).format(d);
const fmtDay = d => new Intl.DateTimeFormat(lang(), { dateStyle: "long" }).format(d);
function fmtDur(s) {
  s = Math.max(1, Math.round(s));
  if (s < 60) return new Intl.NumberFormat(lang(), { style: "unit", unit: "second", unitDisplay: "short" }).format(s);
  return new Intl.NumberFormat(lang(), { style: "unit", unit: "minute", unitDisplay: "short" }).format(Math.ceil(s / 60));
}
const isRTL = () => document.documentElement.dir === "rtl";
function applyI18n() {
  $$("[data-i18n]").forEach(el => { el.textContent = t(el.dataset.i18n); });
  $$("[data-i18n-attr]").forEach(el => el.dataset.i18nAttr.split(";").forEach(pair => { const [a, k] = pair.split(":"); el.setAttribute(a, t(k)); }));
}
function applyLang() {
  const L = lang(), meta = LANGS.find(l => l.code === L) || LANGS[0];
  document.documentElement.lang = L;
  document.documentElement.dir = meta.dir;
  applyI18n();
  closeMenu(false);
  renderAll();
  if ($("#dlgSettings").open) fillSettings();
  if ($("#dlgImport").open) refreshImport();
  if ($("#dlgWelcome").open) fillWelcome();
  tickClock();
}
function applyTheme() {
  if (state.theme === "system") document.documentElement.removeAttribute("data-theme");
  else document.documentElement.setAttribute("data-theme", state.theme);
}

/* ---------------- Tree helpers ---------------- */
const child = (folder, name) => (folder && folder.children ? folder.children.find(c => c.name === name) : null) || null;
function getNode(root, path) {
  let n = ROOTS[root].node;
  for (const p of path) { n = child(n, p); if (!n || n.type !== "folder") return null; }
  return n;
}
const sizeOf = n => n.type === "file" ? n.size : n.children.reduce((a, c) => a + sizeOf(c), 0);
const clone = (n, name) => n.type === "file" ? { ...n, id: ++uid, name: name ?? n.name } : { id: ++uid, name: name ?? n.name, type: "folder", mtime: n.mtime, children: n.children.map(c => clone(c)) };
const contains = (a, b) => a === b || (a.type === "folder" && a.children.some(c => contains(c, b)));
function uniqueName(folder, name) {
  const dot = name.lastIndexOf(".");
  const base = dot > 0 ? name.slice(0, dot) : name, ext = dot > 0 ? name.slice(dot) : "";
  let i = 2;
  while (child(folder, `${base} ${i}${ext}`)) i++;
  return `${base} ${i}${ext}`;
}
const deviceOf = root => ROOTS[root].device;
/* The Mac folders the user has chosen. "~" is the whole home folder. */
const hasAccess = path => state.access.includes("~") || (path.length > 0 && state.access.includes(path[0]));
const macFolderName = f => f === "~" || !f ? t("mac.home") : dispName("mac", 0, f);
const rootAvailable = root => root === "mac" || !!state.connected[deviceOf(root)];
const rootLabel = root => t(ROOTS[root].labelKey);
const dispName = (root, depth, name) => (root === "mac" && depth === 0 && MAC_LOC[name]) ? t(MAC_LOC[name]) : name;
const folderLabel = (root, path) => path.length ? dispName(root, path.length - 1, path[path.length - 1]) : (deviceOf(root) && DEVICES[deviceOf(root)].roots.length === 1 ? DEVICES[deviceOf(root)].name : rootLabel(root));
function freeOf(root) {
  const dev = deviceOf(root);
  if (!dev) return MAC_FREE;
  if (state.lowSpace && root === "tabInt") return 312e6;
  const D = DEVICES[dev];
  return Math.max(0, D.cap[root] - D.base[root] - sizeOf(ROOTS[root].node));
}
function visibleItems(p) {
  if (p.root === "mac" && !hasAccess(p.path)) return [];
  if (deviceOf(p.root) && (state.locked[deviceOf(p.root)] || state.inUse[deviceOf(p.root)])) return [];
  const f = getNode(p.root, p.path);
  if (!f) return [];
  let list = f.children.filter(c => state.hidden || !c.name.startsWith("."));
  if (p.q) { const q = p.q.toLocaleLowerCase(lang()); list = list.filter(c => c.name.toLocaleLowerCase(lang()).includes(q)); }
  const coll = new Intl.Collator(lang(), { numeric: true, sensitivity: "base" });
  const { key, dir } = p.sort;
  return list.sort((a, b) => {
    if (a.type !== b.type) return a.type === "folder" ? -1 : 1;
    let r = 0;
    if (key === "name") r = coll.compare(a.name, b.name);
    else if (key === "date") r = a.mtime - b.mtime;
    else if (key === "size") r = sizeOf(a) - sizeOf(b);
    else r = coll.compare(kindText(a), kindText(b));
    return (r * dir) || coll.compare(a.name, b.name);
  });
}

/* ---------------- Panes ---------------- */
const paneEl = id => $("#pane-" + id);
const listEl = id => $(".list", paneEl(id));
const rowId = (id, node) => `r-${id}-${node.id}`;

function buildPane(id) {
  const el = paneEl(id);
  el.innerHTML = `<div class="pane-head"></div><div class="list-head" role="presentation"></div>
    <div class="list od-scroll" role="listbox" tabindex="0" aria-multiselectable="true"></div>
    <div class="empty od-scroll" hidden></div>`;
  const list = listEl(id);

  el.addEventListener("pointerdown", () => { if (state.active !== id) setActive(id); });
  el.addEventListener("focusin", () => { if (state.active !== id) setActive(id); });

  $(".pane-head", el).addEventListener("click", e => {
    const b = e.target.closest("[data-crumb]");
    if (!b) return;
    const p = state.panes[id];
    navigate(id, p.root, p.path.slice(0, +b.dataset.crumb));
  });
  $(".list-head", el).addEventListener("click", e => {
    const b = e.target.closest("[data-col]");
    if (!b) return;
    const p = state.panes[id], k = b.dataset.col;
    p.sort = p.sort.key === k ? { key: k, dir: -p.sort.dir } : { key: k, dir: k === "date" || k === "size" ? -1 : 1 };
    renderPane(id);
  });
  $(".empty", el).addEventListener("click", e => {
    const ul = e.target.closest("[data-unlock]");
    if (ul) { unlockDevice(ul.dataset.unlock); return; }
    if (e.target.closest("[data-choose]")) { chooseFolder(state.panes[id].path[0] || "~"); return; }
    const rl = e.target.closest("[data-release]");
    if (rl) { releaseDevice(rl.dataset.release); return; }
    if (e.target.closest("[data-clear]")) { state.panes[id].q = ""; $("#search").value = ""; renderPane(id); renderStatus(); list.focus(); }
  });

  list.addEventListener("click", e => {
    const p = state.panes[id];
    const row = e.target.closest(".row");
    if (!row) { p.sel.clear(); p.cursor = null; updateSelectionDom(id); renderStatus(); return; }
    const name = row.dataset.name;
    if (e.detail >= 2 && !e.metaKey && !e.ctrlKey && !e.shiftKey) { openItem(id, name); return; }
    if (e.metaKey || e.ctrlKey) { p.sel.has(name) ? p.sel.delete(name) : p.sel.add(name); p.anchor = name; }
    else if (e.shiftKey && p.anchor) selectRange(id, p.anchor, name);
    else { p.sel = new Set([name]); p.anchor = name; }
    p.cursor = name;
    updateSelectionDom(id);
    renderStatus();
  });
  list.addEventListener("contextmenu", e => {
    e.preventDefault();
    const p = state.panes[id];
    const row = e.target.closest(".row");
    if (row && !p.sel.has(row.dataset.name)) { p.sel = new Set([row.dataset.name]); p.anchor = p.cursor = row.dataset.name; updateSelectionDom(id); renderStatus(); }
    if (!row) { p.sel.clear(); updateSelectionDom(id); }
    showMenu(contextItems(id), e.clientX, e.clientY, { kind: "ctx", alignEnd: isRTL() });
  });
  list.addEventListener("keydown", e => listKeys(id, e));

  /* drag & drop */
  list.addEventListener("dragstart", e => {
    const row = e.target.closest(".row");
    if (!row) return;
    const p = state.panes[id], name = row.dataset.name;
    if (!p.sel.has(name)) { p.sel = new Set([name]); p.anchor = p.cursor = name; updateSelectionDom(id); }
    drag = { pane: id, names: [...p.sel] };
    e.dataTransfer.setData("text/plain", drag.names.join("\n"));
    e.dataTransfer.effectAllowed = "copyMove";
  });
  list.addEventListener("dragover", e => {
    if (!drag) return;
    const target = dropTarget(id, e);
    clearDrop();
    if (!target) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = target.mode;
    (target.row || list).classList.add("drop-ok");
  });
  list.addEventListener("dragleave", e => { if (!list.contains(e.relatedTarget)) clearDrop(); });
  list.addEventListener("drop", e => {
    if (!drag) return;
    const target = dropTarget(id, e);
    clearDrop();
    if (!target) return;
    e.preventDefault();
    const d = drag; drag = null;
    enqueueFromPane(d.pane, d.names, target.dest, target.mode);
  });
  list.addEventListener("dragend", () => { drag = null; clearDrop(); });
}
let drag = null;
function clearDrop() { $$(".drop-ok").forEach(el => el.classList.remove("drop-ok")); }
function dropTarget(id, e) {
  const p = state.panes[id];
  const row = e.target.closest(".row");
  const node = row ? child(getNode(p.root, p.path), row.dataset.name) : null;
  const samePane = drag.pane === id;
  if (node && node.type === "folder" && !(samePane && drag.names.includes(node.name))) {
    return { row, dest: { root: p.root, path: [...p.path, node.name] }, mode: samePane ? (e.altKey ? "copy" : "move") : (e.altKey ? "move" : "copy") };
  }
  if (!samePane) return { row: null, dest: { root: p.root, path: [...p.path] }, mode: e.altKey ? "move" : "copy" };
  return null;
}

function renderPane(id) {
  const p = state.panes[id], el = paneEl(id);
  if (!rootAvailable(p.root) || !getNode(p.root, p.path)) { p.path = []; if (!rootAvailable(p.root)) p.root = "mac"; }
  const list = listEl(id);
  const key = p.root + "/" + p.path.join("/");
  if (el.dataset.key && el.dataset.key !== key) p.scroll[el.dataset.key] = list.scrollTop;
  const keepScroll = el.dataset.key === key ? list.scrollTop : (p.scroll[key] || 0);
  el.dataset.key = key;
  el.classList.toggle("is-active", state.active === id);

  /* header + breadcrumbs */
  const dev = deviceOf(p.root);
  const crumbs = [{ label: dev && DEVICES[dev].roots.length === 1 ? DEVICES[dev].name : rootLabel(p.root) }]
    .concat(p.path.map((n, i) => ({ label: dispName(p.root, i, n) })));
  const headIcon = dev ? DEVICES[dev].icon : "desktop";
  $(".pane-head", el).innerHTML = `${icon(headIcon)}<ol class="crumbs" aria-label="${esc(folderLabel(p.root, p.path))}">${crumbs.map((c, i) => `<li>${i ? `<span class="sep">${icon("chevR")}</span>` : ""}<button type="button" class="crumb" data-crumb="${i}" ${i === crumbs.length - 1 ? 'aria-current="page"' : ""}><span>${esc(c.label)}</span></button></li>`).join("")}</ol>`;

  /* column header */
  const lh = $(".list-head", el);
  lh.classList.toggle("icons-mode", state.view === "icons");
  const col = (k, label) => `<button type="button" class="lh-btn" data-col="${k}">${esc(label)}${p.sort.key === k ? icon(p.sort.dir > 0 ? "up" : "down") : ""}</button>`;
  lh.innerHTML = col("name", t("col.name")) + col("date", t("col.date")) + col("size", t("col.size")) + col("kind", t("col.kind"));

  /* rows */
  const arr = visibleItems(p);
  const empty = $(".empty", el);
  list.classList.toggle("icons", state.view === "icons");
  list.setAttribute("aria-label", folderLabel(p.root, p.path));
  empty.classList.toggle("is-locked", !!(dev && (state.locked[dev] || state.inUse[dev])));
  if (dev && state.inUse[dev]) {
    list.hidden = true;
    list.innerHTML = "";
    empty.hidden = false;
    empty.innerHTML = `${icon("terminal")}<h3>${esc(t("tu.title", { device: DEVICES[dev].name }))}</h3><p>${esc(t("tu.body"))}</p><button type="button" class="btn primary" data-release="${dev}">${esc(t("lk.retry"))}</button>`;
  } else if (dev && state.locked[dev]) {
    list.hidden = true;
    list.innerHTML = "";
    empty.hidden = false;
    empty.innerHTML = `${icon("lock")}<h3>${esc(t("lk.title", { device: DEVICES[dev].name }))}</h3><p>${esc(t("lk.body"))}</p><button type="button" class="btn primary" data-unlock="${dev}">${esc(t("lk.retry"))}</button>`;
  } else if (p.root === "mac" && !hasAccess(p.path)) {
    list.hidden = true;
    list.innerHTML = "";
    empty.hidden = false;
    empty.innerHTML = `${icon("folder")}<h3>${esc(t("ac.title", { folder: macFolderName(p.path[0]) }))}</h3><p>${esc(t("ac.body"))}</p><button type="button" class="btn primary" data-choose>${esc(t("ac.choose"))}</button>`;
  } else if (!arr.length) {
    list.hidden = true;
    list.innerHTML = "";
    empty.hidden = false;
    empty.innerHTML = p.q
      ? `${icon("search")}<h3>${esc(t("empty.search.title", { q: p.q }))}</h3><p>${esc(t("empty.search.body"))}</p><button type="button" class="btn" data-clear>${esc(t("empty.clear"))}</button>`
      : `${icon("folder")}<h3>${esc(t("empty.folder.title"))}</h3><p>${esc(t("empty.folder.body"))}</p>`;
    bindEmptyDrop(id, empty);
  } else {
    empty.hidden = true;
    list.hidden = false;
    list.innerHTML = arr.map(n => {
      const sel = p.sel.has(n.name);
      const kind = kindOf(n);
      const size = n.type === "folder" ? "—" : fmtSize(n.size);
      return `<div class="row${n.name.startsWith(".") ? " is-hidden-file" : ""}${state.fresh.has(n.id) ? " is-new" : ""}${p.cursor === n.name ? " is-cursor" : ""}" role="option" id="${rowId(id, n)}" draggable="true" data-name="${esc(n.name)}" aria-selected="${sel}"><span class="c-name">${fileIcon(n)}<span class="nm od-truncate" title="${esc(n.name)}">${esc(dispName(p.root, p.path.length, n.name))}</span></span><span class="c-date od-truncate">${esc(fmtDate(n.mtime))}</span><span class="c-size od-nowrap">${esc(size)}</span><span class="c-kind od-truncate">${esc(t("kind." + kind))}</span></div>`;
    }).join("");
    list.scrollTop = keepScroll;
  }
  setActiveDescendant(id);
}
function bindEmptyDrop(id, empty) {
  if (empty.dataset.bound) return;
  empty.dataset.bound = "1";
  empty.addEventListener("dragover", e => {
    if (!drag || drag.pane === id) return;
    e.preventDefault(); e.dataTransfer.dropEffect = e.altKey ? "move" : "copy"; empty.classList.add("drop-ok");
  });
  empty.addEventListener("dragleave", () => empty.classList.remove("drop-ok"));
  empty.addEventListener("drop", e => {
    if (!drag || drag.pane === id) return;
    e.preventDefault(); empty.classList.remove("drop-ok");
    const d = drag; drag = null; const p = state.panes[id];
    enqueueFromPane(d.pane, d.names, { root: p.root, path: [...p.path] }, e.altKey ? "move" : "copy");
  });
}
function updateSelectionDom(id) {
  const p = state.panes[id];
  $$(".row", listEl(id)).forEach(r => {
    r.setAttribute("aria-selected", String(p.sel.has(r.dataset.name)));
    r.classList.toggle("is-cursor", p.cursor === r.dataset.name);
  });
  setActiveDescendant(id);
}
function setActiveDescendant(id) {
  const p = state.panes[id], list = listEl(id);
  const node = p.cursor ? child(getNode(p.root, p.path), p.cursor) : null;
  const row = node ? document.getElementById(rowId(id, node)) : null;
  if (row) list.setAttribute("aria-activedescendant", row.id); else list.removeAttribute("aria-activedescendant");
}
function selectRange(id, from, to) {
  const p = state.panes[id], arr = visibleItems(p).map(n => n.name);
  const a = arr.indexOf(from), b = arr.indexOf(to);
  if (a < 0 || b < 0) { p.sel = new Set([to]); return; }
  p.sel = new Set(arr.slice(Math.min(a, b), Math.max(a, b) + 1));
}
function moveCursor(id, delta, extend) {
  const p = state.panes[id], arr = visibleItems(p);
  if (!arr.length) return;
  const idx = arr.findIndex(n => n.name === p.cursor);
  const i = idx < 0 ? (delta > 0 ? 0 : arr.length - 1) : clamp(idx + delta, 0, arr.length - 1);
  const name = arr[i].name;
  if (extend && p.anchor) selectRange(id, p.anchor, name); else { p.sel = new Set([name]); p.anchor = name; }
  p.cursor = name;
  updateSelectionDom(id);
  renderStatus();
  const row = document.getElementById(rowId(id, arr[i]));
  if (row) row.scrollIntoView({ block: "nearest" });
}
function iconCols(id) {
  const list = listEl(id), first = $(".row", list);
  if (!first || state.view !== "icons") return 1;
  return Math.max(1, Math.floor((list.clientWidth - 24 + 8) / (first.offsetWidth + 8)));
}
function listKeys(id, e) {
  const p = state.panes[id], meta = e.metaKey || e.ctrlKey;
  const cols = iconCols(id);
  switch (e.key) {
    case "ArrowDown": e.preventDefault(); if (meta) openSelected(id); else moveCursor(id, cols, e.shiftKey); break;
    case "ArrowUp": e.preventDefault(); if (meta) goUp(id); else moveCursor(id, -cols, e.shiftKey); break;
    case "ArrowRight": if (state.view === "icons") { e.preventDefault(); moveCursor(id, isRTL() ? -1 : 1, e.shiftKey); } break;
    case "ArrowLeft": if (state.view === "icons") { e.preventDefault(); moveCursor(id, isRTL() ? 1 : -1, e.shiftKey); } break;
    case "Home": e.preventDefault(); moveCursor(id, -1e6, e.shiftKey); break;
    case "End": e.preventDefault(); moveCursor(id, 1e6, e.shiftKey); break;
    case "Enter": e.preventDefault(); if (p.sel.size === 1) openNameDialog("rename"); break;
    case " ": e.preventDefault(); quickLook(); break;
    case "Backspace": if (meta) { e.preventDefault(); confirmDelete(); } break;
    case "Delete": e.preventDefault(); confirmDelete(); break;
    case "a": case "A": if (meta) { e.preventDefault(); p.sel = new Set(visibleItems(p).map(n => n.name)); updateSelectionDom(id); renderStatus(); } break;
    case "o": case "O": if (meta) { e.preventDefault(); openSelected(id); } break;
    case "ContextMenu": case "F10":
      if (e.key === "ContextMenu" || e.shiftKey) {
        e.preventDefault();
        const node = p.cursor ? child(getNode(p.root, p.path), p.cursor) : null;
        const row = node ? document.getElementById(rowId(id, node)) : null;
        const r = (row || listEl(id)).getBoundingClientRect();
        showMenu(contextItems(id), isRTL() ? r.right - 24 : r.left + 24, r.top + Math.min(r.height, 28), { kind: "ctx", alignEnd: isRTL() });
      }
      break;
  }
}

/* ---------------- Navigation ---------------- */
function navigate(id, root, path, push = true) {
  const p = state.panes[id];
  if (p.root === root && sameArr(p.path, path)) { renderAll(); return; }
  if (push) { p.back.push({ root: p.root, path: [...p.path] }); p.fwd = []; }
  p.root = root; p.path = [...path];
  p.sel = new Set(); p.cursor = null; p.anchor = null; p.q = "";
  if (id === state.active) $("#search").value = "";
  renderAll();
}
function goBack(id = state.active) {
  const p = state.panes[id];
  let e;
  while ((e = p.back.pop()) && !rootAvailable(e.root)) { /* skip unavailable */ }
  if (!e) { renderToolbar(); return; }
  p.fwd.push({ root: p.root, path: [...p.path] });
  const from = p.path[p.path.length - 1];
  navigate(id, e.root, e.path, false);
  if (from && p.path.length < e.path.length + 1) selectByName(id, from);
}
function goFwd(id = state.active) {
  const p = state.panes[id];
  let e;
  while ((e = p.fwd.pop()) && !rootAvailable(e.root)) { /* skip */ }
  if (!e) { renderToolbar(); return; }
  p.back.push({ root: p.root, path: [...p.path] });
  navigate(id, e.root, e.path, false);
}
function goUp(id = state.active) {
  const p = state.panes[id];
  if (!p.path.length) return;
  const from = p.path[p.path.length - 1];
  navigate(id, p.root, p.path.slice(0, -1));
  selectByName(id, from);
}
function selectByName(id, name) {
  const p = state.panes[id];
  if (!child(getNode(p.root, p.path), name)) return;
  p.sel = new Set([name]); p.cursor = p.anchor = name;
  updateSelectionDom(id); renderStatus();
  const node = child(getNode(p.root, p.path), name);
  const row = document.getElementById(rowId(id, node));
  if (row) row.scrollIntoView({ block: "nearest" });
}
function openItem(id, name) {
  const p = state.panes[id];
  const node = child(getNode(p.root, p.path), name);
  if (!node) return;
  if (node.type === "folder") { navigate(id, p.root, [...p.path, name]); listEl(id).focus(); }
  else { p.sel = new Set([name]); p.cursor = name; updateSelectionDom(id); quickLook(); }
}
function openSelected(id) {
  const p = state.panes[id];
  const name = p.cursor && p.sel.has(p.cursor) ? p.cursor : [...p.sel][0];
  if (name) openItem(id, name);
}
function setActive(id) {
  state.active = id;
  ["left", "right"].forEach(k => paneEl(k).classList.toggle("is-active", k === id));
  $("#search").value = state.panes[id].q;
  renderToolbar(); renderSidebar(); renderStatus();
}
const focusActiveList = () => { const l = listEl(state.active); if (l && !l.hidden && state.phase === "ready") l.focus(); else if (state.phase === "ready") ($(".empty .btn", paneEl(state.active)) || $("#btnNewFolder")).focus(); };

/* ---------------- Sidebar ---------------- */
function meter(root) {
  if (state.inUse[deviceOf(root)]) return `<div class="sb-meter">${esc(t("tu.short"))}</div>`;
  const cap = DEVICES[deviceOf(root)].cap[root], free = freeOf(root);
  const pct = clamp(Math.round((1 - free / cap) * 100), 0, 100);
  return `<div class="sb-meter od-field"><span class="bar"><i style="width:${pct}%"></i></span><span>${esc(t("sb.free", { free: fmtSize(free), total: fmtSize(cap) }))}</span></div>`;
}
function renderSidebar() {
  const nav = $("#sbNav"), ready = state.phase === "ready";
  const p = state.panes[state.active];
  const cur = (root, path) => ready && p.root === root && sameArr(p.path, path) ? 'aria-current="true"' : "";
  const item = (root, path, ic, label) => `<button type="button" class="sb-item" data-root="${root}" data-path="${esc(JSON.stringify(path))}" ${cur(root, path)}>${icon(ic)}<span class="od-truncate">${esc(label)}</span></button>`;
  const devs = ready ? Object.keys(DEVICES).filter(d => state.connected[d]) : [];
  let h = `<div class="sb-sec"><h2 class="sb-h">${esc(t("sb.devices"))}</h2>`;
  if (!devs.length) h += `<p class="sb-none">${esc(t("cn.looking"))}</p>`;
  else h += `<ul class="sb-list">${devs.map(d => {
    const D = DEVICES[d];
    const devBtn = D.roots.length === 1 ? item(D.roots[0], [], D.icon, D.name) : `<button type="button" class="sb-item" data-root="${D.roots[0]}" data-path="[]">${icon(D.icon)}<span class="od-truncate">${esc(D.name)}</span></button>`;
    const sub = D.roots.length > 1
      ? `<ul class="sb-list sb-sub">${D.roots.map(r => `<li>${item(r, [], ROOTS[r].icon, rootLabel(r))}${meter(r)}</li>`).join("")}</ul>`
      : meter(D.roots[0]);
    if (state.inUse[d]) return `<li><div class="sb-dev">${devBtn}</div>${D.roots.length > 1 ? meter(D.roots[0]) : sub}</li>`;
    return `<li><div class="sb-dev">${devBtn}<button type="button" class="sb-eject" data-eject="${d}" aria-label="${esc(t("sb.eject", { device: D.name }))}" title="${esc(t("sb.eject", { device: D.name }))}">${icon("eject")}</button></div>${sub}</li>`;
  }).join("")}</ul>`;
  h += "</div>";
  if (ready && state.connected.pixel) {
    h += `<div class="sb-sec"><h2 class="sb-h">${esc(t("sb.favorites"))} · Pixel</h2><ul class="sb-list">${FAVORITES.map(f => `<li>${item(f.root, f.path, f.icon, t(f.key))}</li>`).join("")}</ul></div>`;
  }
  if (ready) {
    h += `<div class="sb-sec"><h2 class="sb-h">${esc(t("sb.mac"))}</h2><ul class="sb-list">${MAC_PLACES.map(m => `<li>${item("mac", [m.name], m.icon, t(MAC_LOC[m.name]))}</li>`).join("")}</ul></div>`;
  }
  nav.innerHTML = h;
}
function bindSidebar() {
  const nav = $("#sbNav");
  nav.addEventListener("click", e => {
    const ej = e.target.closest("[data-eject]");
    if (ej) { requestEject(ej.dataset.eject); return; }
    const b = e.target.closest(".sb-item");
    if (!b) return;
    navigate(state.active, b.dataset.root, JSON.parse(b.dataset.path));
    if (matchMedia("(max-width: 768px)").matches) setSidebar(false);
    focusActiveList();
  });
  nav.addEventListener("dragover", e => {
    const b = e.target.closest(".sb-item");
    clearDrop();
    if (!drag || !b) return;
    e.preventDefault(); e.dataTransfer.dropEffect = e.altKey ? "move" : "copy"; b.classList.add("drop-ok");
  });
  nav.addEventListener("dragleave", e => { if (!nav.contains(e.relatedTarget)) clearDrop(); });
  nav.addEventListener("drop", e => {
    const b = e.target.closest(".sb-item");
    clearDrop();
    if (!drag || !b) return;
    e.preventDefault();
    const d = drag; drag = null;
    enqueueFromPane(d.pane, d.names, { root: b.dataset.root, path: JSON.parse(b.dataset.path) }, e.altKey ? "move" : "copy");
  });
}
function setSidebar(open) {
  state.sidebarOpen = open;
  $("#win").classList.toggle("no-sidebar", !open);
  $("#btnSidebar").setAttribute("aria-expanded", String(open));
}

/* ---------------- Toolbar / status / fn bar ---------------- */
function renderToolbar() {
  const ready = state.phase === "ready", rtl = isRTL();
  const p = state.panes[state.active];
  $("#btnSidebar").innerHTML = icon("sidebar");
  $("#btnBack").innerHTML = icon(rtl ? "chevR" : "chevL");
  $("#btnFwd").innerHTML = icon(rtl ? "chevL" : "chevR");
  $("#btnList").innerHTML = icon("list");
  $("#btnIcons").innerHTML = icon("grid");
  $("#btnDual").innerHTML = icon("dual");
  $("#btnNewFolder").innerHTML = icon("folderPlus");
  $("#btnImport").innerHTML = `${icon("import")}<span>${esc(t("tb.import"))}</span>`;
  $("#btnImport").setAttribute("aria-label", t("tb.import"));
  $("#btnBack").disabled = !ready || !p.back.some(e => rootAvailable(e.root));
  $("#btnFwd").disabled = !ready || !p.fwd.some(e => rootAvailable(e.root));
  $("#btnInspector").innerHTML = icon("info");
  $("#btnInspector").setAttribute("aria-pressed", String(state.inspector));
  ["btnList", "btnIcons", "btnDual", "btnNewFolder", "btnInspector", "search"].forEach(i => { $("#" + i).disabled = !ready; });
  if (ready && state.inUse[deviceOf(p.root)]) { $("#btnNewFolder").disabled = true; $("#search").disabled = true; }
  $("#btnImport").disabled = !ready || !Object.values(state.connected).some(Boolean);
  $("#btnList").setAttribute("aria-pressed", String(state.view === "list"));
  $("#btnIcons").setAttribute("aria-pressed", String(state.view === "icons"));
  $("#btnDual").setAttribute("aria-pressed", String(state.dual));
  const dev = deviceOf(p.root);
  $("#tbTitleMain").textContent = ready ? folderLabel(p.root, p.path) : "Freight Commander";
  $("#tbTitleSub").textContent = ready ? (dev ? DEVICES[dev].name : t("sb.mac")) : "";
  updateTransferButton(true);
}
function renderStatus() {
  const sb = $("#statusbar");
  if (state.phase !== "ready") { sb.textContent = ""; renderInspector(); return; }
  if (state.inUse[deviceOf(state.panes[state.active].root)]) { sb.textContent = t("tu.short"); renderInspector(); return; }
  const p = state.panes[state.active], arr = visibleItems(p);
  if (p.root === "mac" && !hasAccess(p.path)) { sb.textContent = t("ac.short"); renderInspector(); return; }
  const lead = p.sel.size ? t("status.selected", { n: p.sel.size, total: arr.length }) : items(arr.length);
  sb.textContent = `${lead} · ${t("status.free", { free: fmtSize(freeOf(p.root)) })}`;
  renderInspector();
}
function renderFnbar() {
  const fb = $("#fnbar");
  fb.hidden = !(state.dual && state.phase === "ready");
  if (fb.hidden) return;
  const k = (key, label, fn, cls = "") => `<button type="button" class="fn-btn ${cls}" data-fn="${fn}" aria-label="${esc(label)} (${key})"><kbd>${key}</kbd><span>${esc(label)}</span></button>`;
  fb.innerHTML = k("F3", t("fn.look"), "look") + k("F5", t("fn.copy"), "copy") + k("F6", t("fn.move"), "move") + k("F7", t("fn.mkdir"), "mkdir") + k("F8", t("fn.delete"), "delete", "danger") + k("Tab", t("fn.switch"), "switch");
}
function runFn(fn) {
  if (fn === "look") quickLook();
  else if (fn === "copy") copyToOther("copy");
  else if (fn === "move") copyToOther("move");
  else if (fn === "mkdir") openNameDialog("new");
  else if (fn === "delete") confirmDelete();
  else if (fn === "switch") switchPane();
}
function switchPane() {
  if (!state.dual) return;
  setActive(state.active === "left" ? "right" : "left");
  focusActiveList();
}
function setView(v) { state.view = v; renderAll(); }
function toggleDual() {
  state.dual = !state.dual;
  if (!state.dual) state.active = "right";
  renderAll();
  focusActiveList();
}
function toggleHidden(v) { state.hidden = v ?? !state.hidden; renderAll(); }

function renderConnect() {
  $("#connectView").hidden = state.phase === "ready";
  $("#panes").hidden = state.phase !== "ready";
  $("#cnWaiting").hidden = state.phase !== "waiting";
  $("#cnBlocked").hidden = state.phase !== "blocked";
  $("#cnConnecting").hidden = state.phase !== "connecting";
  $("#cnFixWay").hidden = state.store;
  $("#cnStoreWay").hidden = !state.store;
  $("#cnStill").textContent = state.retried ? t("cn.still", { device: "Pixel 9 Pro" }) : "";
  $("#cnBlockedTitle").textContent = t("cn.blockedTitle", { device: "Pixel 9 Pro" });
  $("#cnConnectingText").innerHTML = `<span class="spinner" aria-hidden="true"></span><span>${esc(t("cn.connecting", { device: "Pixel 9 Pro" }))}</span>`;
}
function renderPanes() {
  $("#panes").classList.toggle("dual", state.dual);
  paneEl("left").hidden = !state.dual;
  renderPane("right");
  if (state.dual) renderPane("left");
  state.fresh.clear();
}
function renderAll() {
  renderConnect();
  renderSidebar();
  renderToolbar();
  if (state.phase === "ready") renderPanes();
  renderFnbar();
  renderStatus();
  renderTransfersIfChanged(true);
}

/* ---------------- Phases (connection flow) ---------------- */
function setPhase(ph) { state.phase = ph; state.retried = false; renderAll(); }
const focusBlocked = () => $(state.store ? "#btnRetry" : "#btnFix").focus();
/* App Store apps can't close other apps, so that version explains the steps. The first try fails, to show that state too. */
function retryBlocked() {
  if (state.retried) { connectNow(); return; }
  state.retried = true;
  renderConnect();
}
function holdDevices() {
  state.connected = { pixel: false, tab: false }; state.locked = {}; state.inUse = {};
  setPhase("blocked");
  requestAnimationFrame(focusBlocked);
}
function startWaiting(replug) {
  setPhase("waiting");
  setTimeout(() => {
    if (state.phase !== "waiting") return;
    if (replug) { connectNow(); return; }
    setPhase("blocked");
    requestAnimationFrame(focusBlocked);
  }, replug ? 3500 : 2600);
}
function connectNow() {
  setPhase("connecting");
  setTimeout(() => {
    state.connected.pixel = true; state.connected.tab = true;
    resumeInterrupted();
    const r = state.panes.right;
    if (r.root === "mac" && !r.back.length) { r.root = "pixel"; r.path = ["DCIM", "Camera"]; }
    setPhase("ready");
    focusActiveList();
  }, 1400);
}
function eject(dev) {
  state.transfers.forEach(j => {
    if (j.devs.includes(dev) && UNFINISHED.includes(j.status)) { j.status = "canceled"; j.batch.canceled++; checkBatch(j.batch); }
  });
  state.connected[dev] = false;
  const other = Object.keys(DEVICES).find(d => state.connected[d]);
  ["left", "right"].forEach(id => {
    const p = state.panes[id];
    p.back = p.back.filter(e => rootAvailable(e.root));
    p.fwd = p.fwd.filter(e => rootAvailable(e.root));
    if (deviceOf(p.root) === dev) {
      if (other) { p.root = DEVICES[other].roots[0]; p.path = []; }
      else { p.root = id === "right" ? "pixel" : "mac"; p.path = id === "right" ? ["DCIM", "Camera"] : ["Downloads"]; p.back = []; p.fwd = []; }
      p.sel = new Set(); p.cursor = null; p.q = "";
    }
  });
  toast(t("toast.ejected", { device: DEVICES[dev].name }));
  if (!other) startWaiting(true); else { renderAll(); focusActiveList(); }
}
function ejectActive() { const d = deviceOf(state.panes[state.active].root); if (d && !state.inUse[d]) requestEject(d); }

/* ---------------- Transfers ---------------- */
let jobSeq = 0, batchSeq = 0;
function otherDest(id) {
  const p = state.panes[id];
  if (state.dual) { const o = state.panes[id === "left" ? "right" : "left"]; return { root: o.root, path: [...o.path] }; }
  if (p.root === "mac") {
    const d = Object.keys(DEVICES).find(k => state.connected[k]);
    if (!d) return null;
    const [root, path] = DEVICES[d].download;
    return { root, path: [...path] };
  }
  return { root: "mac", path: [...IMPORT_DESTS[state.importDest]] };
}
function ensureMacPath(path) {
  let f = macHome;
  for (const n of path) { let c = child(f, n); if (!c) { c = Dir(n, [], new Date()); f.children.push(c); } f = c; }
  return f;
}
function copyToOther(mode) {
  const id = state.active, p = state.panes[id];
  if (!p.sel.size) { toast(t("toast.noSel")); return; }
  const dest = otherDest(id);
  if (!dest) return;
  if (dest.root === "mac") ensureMacPath(dest.path);
  enqueueFromPane(id, [...p.sel], dest, mode);
}
function enqueueFromPane(srcId, names, dest, mode) {
  if (dest.root === "mac" && !hasAccess(dest.path)) { chooseFolder(dest.path[0] || "~", () => enqueueFromPane(srcId, names, dest, mode)); return; }
  const sp = state.panes[srcId];
  const srcFolder = getNode(sp.root, sp.path), destFolder = getNode(dest.root, dest.path);
  if (!srcFolder || !destFolder) return;
  if (srcFolder === destFolder) { toast(t("toast.sameDir")); return; }
  const specs = names.map(n => child(srcFolder, n)).filter(n => n && !contains(n, destFolder)).map(node => ({ node, srcParent: srcFolder, destFolder }));
  if (!specs.length) { toast(t("toast.sameDir")); return; }
  const devs = [deviceOf(sp.root), deviceOf(dest.root)].filter(Boolean);
  if (toastInUse(devs)) return;
  enqueueSpecs(specs, mode, folderLabel(dest.root, dest.path), { devs, toMac: dest.root === "mac", destRoot: dest.root, destLoc: { root: dest.root, path: [...dest.path] } });
}
function askConflict(name, folder) {
  return new Promise(resolve => {
    const d = $("#dlgConflict");
    $("#cfTitle").textContent = t("cf.title", { name, folder });
    $("#cfAll").checked = false;
    const finish = choice => { d.removeEventListener("click", onClick); d.removeEventListener("cancel", onCancel); const all = $("#cfAll").checked; d.close(); resolve({ choice, all }); };
    const onClick = e => { const b = e.target.closest("[data-choice]"); if (b) finish(b.dataset.choice); };
    const onCancel = e => { e.preventDefault(); finish("cancel"); };
    d.addEventListener("click", onClick);
    d.addEventListener("cancel", onCancel);
    openDialog(d, d.querySelector('[data-choice="keep"]'));
  });
}
async function enqueueSpecs(specs, mode, destLabel, opts = {}) {
  if (opts.destRoot && deviceOf(opts.destRoot)) {
    const need = specs.reduce((a, sp) => a + sizeOf(sp.node), 0);
    const pending = state.transfers.filter(j => ACTIVE.includes(j.status) && j.destRoot === opts.destRoot).reduce((a, j) => a + j.size - j.done, 0);
    const avail = Math.max(0, freeOf(opts.destRoot) - pending);
    if (need > avail) { showSpace(opts.destRoot, need, avail); return 0; }
  }
  const batch = { id: ++batchSeq, total: 0, done: 0, canceled: 0, mode, destLabel, destLoc: opts.destLoc || null, import: !!opts.import, reported: false };
  let applyAll = null;
  const jobs = [];
  for (const s of specs) {
    let name = s.node.name, replace = false;
    if (child(s.destFolder, name) && !jobs.some(j => j.destFolder === s.destFolder && j.name === name)) {
      let choice = state.conflict !== "ask" ? state.conflict : applyAll;
      if (!choice) { const r = await askConflict(name, s.destLabel || destLabel); choice = r.choice; if (r.all) applyAll = choice; }
      if (choice === "cancel") { toast(t("toast.cfCancel")); focusActiveList(); return 0; }
      if (choice === "skip") continue;
      if (choice === "replace") replace = true;
      if (choice === "keep") name = uniqueName(s.destFolder, name);
    }
    jobs.push({ id: ++jobSeq, name, node: s.node, srcParent: s.srcParent, destFolder: s.destFolder, destLabel: s.destLabel || destLabel,
      mode, replace, size: sizeOf(s.node), done: 0, speed: 0, status: "queued", batch, devs: opts.devs || [], toMac: !!opts.toMac, destRoot: opts.destRoot || null, importKey: s.importKey });
  }
  batch.total = jobs.length;
  if (!jobs.length) { focusActiveList(); return 0; }
  state.transfers.push(...jobs);
  renderTransfersIfChanged(true);
  focusActiveList();
  return jobs.length;
}
function checkBatch(b) {
  if (b.reported || b.done + b.canceled < b.total) return;
  b.reported = true;
  if (b.done) notify({
    title: t("nt.doneTitle"),
    body: t(b.mode === "move" ? "toast.moved" : "toast.copied", { items: items(b.done), dest: b.destLabel }),
    action: b.destLoc ? { label: t("nt.show"), run: () => showLocation(b.destLoc) } : null
  });
}
function completeJob(j) {
  if (j.replace) { const ex = child(j.destFolder, j.name); if (ex) j.destFolder.children.splice(j.destFolder.children.indexOf(ex), 1); }
  const c = clone(j.node, j.name);
  j.destFolder.children.push(c);
  state.fresh.add(c.id);
  if (j.mode === "move") {
    const i = j.srcParent.children.indexOf(j.node);
    if (i >= 0) j.srcParent.children.splice(i, 1);
    Object.values(state.panes).forEach(p => { if (getNode(p.root, p.path) === j.srcParent) { p.sel.delete(j.node.name); if (p.cursor === j.node.name) p.cursor = null; } });
  }
  if (j.importKey) {
    state.imported.add(j.importKey);
    if (j.node.mtime > state.lastImport) state.lastImport = new Date(j.node.mtime);
  }
  j.status = "done";
  j.batch.done++;
  checkBatch(j.batch);
}
const runnable = j => j.devs.every(d => state.connected[d] && !state.locked[d] && !state.inUse[d]);
const nextJob = () => state.transfers.find(j => (j.status === "running" || j.status === "checking") && runnable(j)) || state.transfers.find(j => j.status === "queued" && runnable(j));
let lastTick = performance.now();
function tick() {
  const now = performance.now();
  let budget = Math.min(0.5, (now - lastTick) / 1000);
  lastTick = now;
  let changed = false, job = nextJob();
  while (job && budget > 0) {
    if (job.status === "checking") {
      const d = Math.min(budget, job.check);
      job.check -= d; budget -= d;
      if (job.check > 0.001) break;
      completeJob(job);
      changed = true;
      job = nextJob();
      continue;
    }
    job.status = "running";
    const speed = (job.toMac ? 42e6 : 28e6) * (0.92 + Math.random() * 0.16) * (vpReading(job.devs) ? 0.6 : 1);
    job.speed = speed;
    if (state.failNext && job.done + speed * budget >= job.size * 0.38) {
      job.done = Math.max(job.done, job.size * 0.38);
      state.failNext = false;
      failJob(job);
      changed = true;
      job = nextJob();
      continue;
    }
    const need = (job.size - job.done) / speed;
    if (need <= budget) { budget -= need; job.done = job.size; job.status = "checking"; job.check = clamp(0.25 + job.size / 1e9, 0.25, 1.5); }
    else { job.done += speed * budget; budget = 0; }
  }
  if (changed && state.phase === "ready") { renderPanes(); renderSidebar(); renderStatus(); }
  renderTransfersIfChanged();
}
const ACTIVE = ["running", "checking", "queued", "paused", "interrupted", "locked", "inuse"];
let trSig = "", btnActive = null;
function updateTransferButton(force) {
  const btn = $("#btnTransfers");
  const act = state.transfers.filter(j => ACTIVE.includes(j.status));
  const isActive = act.length > 0;
  const label = isActive ? `${t("tb.transfers")} — ${t("tr.active", { n: act.length })}` : t("tb.transfers");
  btn.setAttribute("aria-label", label);
  btn.title = label;
  if (force || isActive !== btnActive) {
    btnActive = isActive;
    btn.innerHTML = isActive
      ? `<svg class="od-icon ring" viewBox="0 0 20 20" aria-hidden="true"><circle class="track" cx="10" cy="10" r="8"/><circle class="val" cx="10" cy="10" r="8" stroke-dasharray="50.27" stroke-dashoffset="50.27"/></svg><span class="badge"></span>`
      : icon("transfers");
  }
  if (isActive) {
    const total = act.reduce((a, j) => a + j.size, 0), done = act.reduce((a, j) => a + j.done, 0);
    $(".val", btn).setAttribute("stroke-dashoffset", String(50.27 * (1 - (total ? done / total : 0))));
    $(".badge", btn).textContent = fmtNum(act.length);
  }
}
function statusText(j) {
  if (j.status === "queued") return t("tr.queued");
  if (j.status === "running") return t("tr.progress", { done: fmtSize(j.done), total: fmtSize(j.size), speed: fmtSize(j.speed || 1), eta: fmtDur((j.size - j.done) / (j.speed || 1)) });
  if (j.status === "checking") return t("tr.checking");
  if (j.status === "paused") return t("tr.paused", { done: fmtSize(j.done), total: fmtSize(j.size) });
  if (j.status === "done") return t("tr.done", { total: fmtSize(j.size) });
  if (j.status === "interrupted") return t("tr.interrupted", { done: fmtSize(j.done), total: fmtSize(j.size) });
  if (j.status === "locked") return t("tr.locked", { device: DEVICES[j.devs.find(d => state.locked[d]) || j.devs[0]].name });
  if (j.status === "inuse") return t("tr.inUse", { device: DEVICES[j.devs.find(d => state.inUse[d]) || j.devs[0]].name });
  if (j.status === "failed") return t("tr.failed", { done: fmtSize(j.done), total: fmtSize(j.size) });
  return t("tr.canceled");
}
function renderTransfersIfChanged(force) {
  const sig = state.transfers.map(j => j.id + ":" + j.status).join("|") + "|" + lang();
  if (force || sig !== trSig) { trSig = sig; renderTransfers(); } else updateTransferProgress();
  updateTransferButton();
  updateExtra(force);
}
function renderTransfers() {
  const body = $("#trBody");
  $("#btnClearDone").disabled = !state.transfers.some(j => j.status === "done" || j.status === "canceled");
  if ($("#trPop").hidden) return;
  const ae = document.activeElement;
  const focus = ae && ae.dataset && ae.dataset.trAct ? { id: ae.closest("[data-id]").dataset.id, act: ae.dataset.trAct } : null;
  if (!state.transfers.length) {
    body.innerHTML = `<div class="tr-empty">${icon("transfers")}<strong>${esc(t("tr.empty"))}</strong><span>${esc(t("tr.emptyBody"))}</span></div>`;
  } else {
    body.innerHTML = `<ul class="tr-list">${[...state.transfers].reverse().map(j => {
      const active = ACTIVE.includes(j.status);
      const btn = (act, ic, label) => `<button type="button" class="icon-btn" data-tr-act="${act}" aria-label="${esc(label)} — ${esc(j.name)}" title="${esc(label)}">${icon(ic)}</button>`;
      const acts = j.status === "paused" ? btn("resume", "play", t("tr.resume")) + btn("cancel", "x", t("tr.cancel"))
        : ["interrupted", "locked", "inuse", "checking"].includes(j.status) ? btn("cancel", "x", t("tr.cancel"))
        : j.status === "failed" ? btn("retry", "retry", t("tr.retry")) + btn("cancel", "x", t("tr.cancel"))
        : active ? btn("pause", "pause", t("tr.pause")) + btn("cancel", "x", t("tr.cancel"))
        : j.status === "done" ? icon("checkCircle", "tr-done") : "";
      return `<li class="tr-item is-${j.status}" data-id="${j.id}">${fileIcon(j.node)}<div class="od-field"><span class="tr-name od-truncate" title="${esc(j.name)}">${esc(j.name)}</span>${active || j.status === "failed" ? '<span class="tr-bar"><i></i></span>' : ""}<span class="tr-sub od-truncate" data-sub></span><span class="tr-sub od-truncate">${esc(t("tr.to", { dest: j.destLabel }))}</span></div><div class="tr-acts">${acts}</div></li>`;
    }).join("")}</ul>`;
  }
  updateTransferProgress();
  if (focus) {
    const target = body.querySelector(`[data-id="${focus.id}"] [data-tr-act]`) || $("#btnClearDone");
    target.focus();
  }
}
function updateTransferProgress() {
  if ($("#trPop").hidden) return;
  state.transfers.forEach(j => {
    const li = $(`#trBody [data-id="${j.id}"]`);
    if (!li) return;
    const sub = $("[data-sub]", li);
    if (sub) sub.textContent = statusText(j);
    const bar = $(".tr-bar > i", li);
    if (bar) bar.style.transform = `scaleX(${j.size ? j.done / j.size : 1})`;
  });
}
function toggleTransfers(force) {
  const pop = $("#trPop"), btn = $("#btnTransfers");
  const open = force ?? pop.hidden;
  if (open === !pop.hidden) return;
  if (open) {
    closeMenu(false);
    pop.hidden = false;
    positionPopover();
    renderTransfersIfChanged(true);
    btn.setAttribute("aria-expanded", "true");
    const first = $("#trBody [data-tr-act]") || $("#btnClearDone:not(:disabled)") || pop;
    if (first === pop) pop.setAttribute("tabindex", "-1");
    first.focus();
  } else {
    pop.hidden = true;
    btn.setAttribute("aria-expanded", "false");
  }
}
function positionPopover() {
  const pop = $("#trPop"), w = $("#win").getBoundingClientRect(), b = $("#btnTransfers").getBoundingClientRect();
  const pw = pop.offsetWidth;
  pop.style.top = (b.bottom - w.top + 6) + "px";
  let left = isRTL() ? b.left - w.left : b.right - w.left - pw;
  pop.style.left = clamp(left, 8, w.width - pw - 8) + "px";
}

/* ---------------- Menus ---------------- */
let menuOpen = null;
const MENUS = {
  app: () => [
    { label: t("menu.about"), act: () => openDialog($("#dlgAbout")) },
    { label: t("menu.welcome"), act: openWelcome },
    { label: t("menu.tui"), act: () => { location.href = "tui.html"; } },
    { sep: true },
    { label: t("menu.settings"), key: "⌘,", act: openSettings },
    { sep: true },
    { label: t("menu.quit"), key: "⌘Q", act: requestQuit }
  ],
  file: () => {
    const ready = state.phase === "ready";
    const dev = deviceOf(state.panes[state.active].root), used = !!(dev && state.inUse[dev]);
    return [
      { label: t("menu.newFolder"), key: "⇧⌘N", act: () => openNameDialog("new"), dis: !ready || used },
      { label: t("menu.import"), key: "⇧⌘I", act: openImport, dis: !ready || !Object.values(state.connected).some(Boolean) },
      { sep: true },
      { label: t("menu.eject", { device: dev && ready ? DEVICES[dev].name : "—" }), key: "⌘E", act: ejectActive, dis: !ready || !dev || used }
    ];
  },
  view: () => {
    const ready = state.phase === "ready";
    return [
      { label: t("menu.asList"), key: "⌘1", check: state.view === "list", act: () => setView("list"), dis: !ready },
      { label: t("menu.asIcons"), key: "⌘2", check: state.view === "icons", act: () => setView("icons"), dis: !ready },
      { sep: true },
      { label: t("menu.dual"), key: "⇧⌘D", check: state.dual, act: toggleDual, dis: !ready },
      { label: t("menu.hidden"), key: "⇧⌘.", check: state.hidden, act: () => toggleHidden() },
      { sep: true },
      { label: t(state.inspector ? "in.hide" : "in.show"), key: "⌘I", act: () => toggleInspector(), dis: !ready }
    ];
  },
  sim: () => {
    const ready = state.phase === "ready", px = DEVICES.pixel.name, tb = DEVICES.tab.name;
    return [
      { label: t("sim.header"), dis: true },
      { sep: true },
      state.connected.pixel
        ? { label: t("sim.unplug", { device: px }), act: () => unplugDevice("pixel"), dis: !ready }
        : { label: t("sim.replug", { device: px }), act: () => replugDevice("pixel"), dis: state.phase === "connecting" || state.phase === "blocked" },
      { label: t(state.locked.pixel ? "sim.unlock" : "sim.lock", { device: px }), act: () => (state.locked.pixel ? unlockDevice("pixel") : lockDevice("pixel")), dis: !ready || !state.connected.pixel || !!state.inUse.pixel },
      { label: t(state.inUse.pixel ? "sim.tuClose" : "sim.tuOpen", { device: px }), act: () => (state.inUse.pixel ? releaseDevice("pixel") : takeDevice("pixel")), dis: !ready || !!state.locked.pixel || (!state.inUse.pixel && busyWith("pixel")) },
      { label: t("sim.space", { device: tb }), check: state.lowSpace, act: () => { state.lowSpace = !state.lowSpace; renderAll(); }, dis: !ready || !state.connected.tab },
      { label: t("sim.hold"), act: holdDevices, dis: !ready || busyWith("pixel") || busyWith("tab") },
      { label: t("sim.store"), check: state.store, act: () => { state.store = !state.store; renderAll(); } },
      { label: t("sim.fail"), check: state.failNext, act: () => { state.failNext = !state.failNext; }, dis: !ready }
    ];
  },
  go: () => {
    const ready = state.phase === "ready", p = state.panes[state.active];
    return [
      { label: t("menu.back"), key: "⌘[", act: () => goBack(), dis: !ready || !p.back.length },
      { label: t("menu.forward"), key: "⌘]", act: () => goFwd(), dis: !ready || !p.fwd.length },
      { label: t("menu.up"), key: "⌘↑", act: () => goUp(), dis: !ready || !p.path.length }
    ];
  }
};
function contextItems(id) {
  const p = state.panes[id];
  if (!p.sel.size) return [{ label: t("menu.newFolder"), act: () => openNameDialog("new") }];
  const dest = otherDest(id);
  const destName = dest ? folderLabel(dest.root, dest.path) : "—";
  const one = p.sel.size === 1;
  return [
    { label: t("ctx.open"), act: () => openSelected(id), dis: !one },
    { label: t("ctx.look"), key: "␣", act: quickLook },
    { label: t("in.getInfo"), key: "⌘I", act: () => toggleInspector(true) },
    { sep: true },
    { label: t("ctx.copyTo", { dest: destName }), key: state.dual ? "F5" : "", act: () => copyToOther("copy"), dis: !dest },
    { label: t("ctx.moveTo", { dest: destName }), key: state.dual ? "F6" : "", act: () => copyToOther("move"), dis: !dest },
    { sep: true },
    { label: t("ctx.rename"), key: "↩", act: () => openNameDialog("rename"), dis: !one },
    { label: t("ctx.delete"), key: "⌘⌫", act: confirmDelete }
  ];
}
function showMenu(list, x, y, meta) {
  closeMenu(false);
  const m = $("#menuPop");
  const returnFocus = document.activeElement;
  m.innerHTML = list.map((it, i) => it.sep ? '<div class="menu-sep" role="separator"></div>'
    : `<button type="button" class="menu-item" role="${it.check !== undefined ? "menuitemcheckbox" : "menuitem"}" ${it.check !== undefined ? `aria-checked="${!!it.check}"` : ""} data-i="${i}" ${it.dis ? "disabled" : ""}><span class="mi-check">${it.check ? icon("check") : ""}</span><span class="mi-label">${esc(it.label)}</span>${it.key ? `<span class="mi-key">${esc(it.key)}</span>` : ""}</button>`).join("");
  m.hidden = false;
  const mw = m.offsetWidth, mh = m.offsetHeight;
  const left = clamp(meta.alignEnd ? x - mw : x, 8, innerWidth - mw - 8);
  m.style.left = left + "px";
  m.style.top = clamp(y, 8, innerHeight - mh - 8) + "px";
  menuOpen = { ...meta, items: list, returnFocus };
  if (meta.btn) meta.btn.setAttribute("aria-expanded", "true");
  const first = $(".menu-item:not(:disabled)", m);
  if (first) first.focus();
}
function closeMenu(restore = true) {
  if (!menuOpen) return;
  $("#menuPop").hidden = true;
  if (menuOpen.btn) menuOpen.btn.setAttribute("aria-expanded", "false");
  const rf = menuOpen.returnFocus;
  menuOpen = null;
  if (restore && rf && rf.isConnected) rf.focus();
}
function openBarMenu(b) {
  const r = b.getBoundingClientRect();
  const rtl = isRTL();
  const prevFocus = menuOpen ? menuOpen.returnFocus : document.activeElement;
  showMenu(MENUS[b.dataset.menu](), rtl ? r.right : r.left, r.bottom + 2, { kind: "bar", btn: b, alignEnd: rtl });
  menuOpen.returnFocus = prevFocus;
}
function bindMenus() {
  const m = $("#menuPop");
  $$(".mb-item").forEach(b => {
    b.addEventListener("click", () => { if (menuOpen && menuOpen.btn === b) closeMenu(); else openBarMenu(b); });
    b.addEventListener("mouseenter", () => { if (menuOpen && menuOpen.kind === "bar" && menuOpen.btn !== b) openBarMenu(b); });
  });
  m.addEventListener("click", e => {
    const b = e.target.closest(".menu-item");
    if (!b || b.disabled || !menuOpen) return;
    const it = menuOpen.items[+b.dataset.i];
    closeMenu();
    if (it.act) it.act();
  });
  m.addEventListener("keydown", e => {
    const btns = $$(".menu-item:not(:disabled)", m);
    const i = btns.indexOf(document.activeElement);
    if (e.key === "ArrowDown") { e.preventDefault(); btns[(i + 1) % btns.length].focus(); }
    else if (e.key === "ArrowUp") { e.preventDefault(); btns[(i - 1 + btns.length) % btns.length].focus(); }
    else if (e.key === "Escape") { e.preventDefault(); const btn = menuOpen && menuOpen.btn; closeMenu(!btn); if (btn) btn.focus(); }
    else if (e.key === "Tab") { closeMenu(); }
    else if ((e.key === "ArrowRight" || e.key === "ArrowLeft") && menuOpen && menuOpen.kind === "bar") {
      e.preventDefault();
      const bars = $$(".mb-item"), bi = bars.indexOf(menuOpen.btn);
      const dir = (e.key === "ArrowRight") !== isRTL() ? 1 : -1;
      openBarMenu(bars[(bi + dir + bars.length) % bars.length]);
    }
  });
  document.addEventListener("pointerdown", e => {
    if (menuOpen && !m.contains(e.target) && !e.target.closest(".mb-item")) closeMenu(false);
    const pop = $("#trPop");
    if (!pop.hidden && !pop.contains(e.target) && !e.target.closest("#btnTransfers")) toggleTransfers(false);
  });
}

/* ---------------- Dialogs ---------------- */
let dlgReturn = null;
function openDialog(d, focusEl) {
  closeMenu(false);
  if (!$("#trPop").hidden) toggleTransfers(false);
  if (!$("#extraPop").hidden) toggleExtra(false);
  if (!$("dialog[open]")) dlgReturn = document.activeElement;
  d.showModal();
  requestAnimationFrame(() => { const f = focusEl || $("button", d); if (f) f.focus(); });
}
function bindDialogs() {
  document.addEventListener("click", e => { const c = e.target.closest("[data-close]"); if (c) c.closest("dialog").close(); });
  $$("dialog").forEach(d => d.addEventListener("close", () => {
    setTimeout(() => {
      if ($("dialog[open]")) return;
      const r = dlgReturn; dlgReturn = null;
      if (r && r.isConnected && !r.closest("[hidden]") && !r.disabled && r !== document.body) r.focus(); else focusActiveList();
    }, 0);
  }));

  /* name dialog */
  const inp = $("#nameInput");
  $("#nameOk").addEventListener("click", submitName);
  inp.addEventListener("keydown", e => { if (e.key === "Enter") { e.preventDefault(); submitName(); } });
  inp.addEventListener("input", () => { if (!$("#nameErr").hidden) showNameErr(validateName(inp.value)); });

  /* delete */
  $("#delOk").addEventListener("click", doDelete);

  /* import */
  ["imSkip", "imByDate", "imDelete"].forEach(i => $("#" + i).addEventListener("change", refreshImport));
  $("#imOk").addEventListener("click", doImport);

  /* settings */
  $("#setLang").addEventListener("change", e => { state.langPref = e.target.value; applyLang(); });
  $$('input[name="theme"]').forEach(r => r.addEventListener("change", e => { state.theme = e.target.value; applyTheme(); }));
  $("#setDest").addEventListener("change", e => { state.importDest = +e.target.value; });
  $("#setHidden").addEventListener("change", e => toggleHidden(e.target.checked));
  $("#setAuto").addEventListener("change", e => { state.autoOpen = e.target.checked; });

  /* folder access, eject and quit */
  $("#fdOk").addEventListener("click", grantFolder);
  document.addEventListener("click", e => {
    if (e.target.closest("[data-ac-add]")) chooseFolder();
    const x = e.target.closest("[data-ac-remove]");
    if (x) { const h = x.closest("dialog"); removeAccess(x.dataset.acRemove); const f = $("[data-ac-add]", h); if (f) f.focus(); }
  });
  $("#cnfOk").addEventListener("click", () => { const run = cnfRun; cnfRun = null; $("#dlgConfirm").close(); if (run) run(); });
  $("#btnRetry").addEventListener("click", retryBlocked);
  $("#btnReopen").addEventListener("click", reopenApp);
  $("#setConflict").addEventListener("change", e => { state.conflict = e.target.value; });
}

let nameCtx = null;
function openNameDialog(kind) {
  if (state.phase !== "ready") return;
  const id = state.active, p = state.panes[id];
  if (toastInUse([deviceOf(p.root)])) return;
  if (p.root === "mac" && !hasAccess(p.path)) { chooseFolder(p.path[0] || "~", () => openNameDialog(kind)); return; }
  const folder = getNode(p.root, p.path);
  if (!folder) return;
  let old = null;
  if (kind === "rename") {
    if (p.sel.size !== 1) { toast(t("toast.noSel")); return; }
    old = [...p.sel][0];
  }
  nameCtx = { kind, id, folder, old };
  $("#dlgNameTitle").textContent = t(kind === "new" ? "dlg.newFolder" : "dlg.rename");
  $("#nameOk").textContent = t(kind === "new" ? "dlg.create" : "dlg.save");
  const inp = $("#nameInput");
  const base = t("dlg.newFolder");
  inp.value = kind === "new" ? (child(folder, base) ? uniqueName(folder, base) : base) : old;
  showNameErr(null);
  openDialog($("#dlgName"), inp);
  requestAnimationFrame(() => {
    const dot = inp.value.lastIndexOf(".");
    inp.setSelectionRange(0, kind === "rename" && dot > 0 ? dot : inp.value.length);
  });
}
function validateName(v) {
  const name = v.trim();
  if (!name) return t("err.empty");
  if (/[\/:]/.test(name)) return t("err.chars");
  if (child(nameCtx.folder, name) && name !== nameCtx.old) return t("err.exists", { name });
  return null;
}
function showNameErr(msg) {
  const e = $("#nameErr"), inp = $("#nameInput");
  e.hidden = !msg; e.textContent = msg || "";
  if (msg) inp.setAttribute("aria-invalid", "true"); else inp.removeAttribute("aria-invalid");
}
function submitName() {
  const inp = $("#nameInput"), err = validateName(inp.value);
  if (err) { showNameErr(err); inp.focus(); return; }
  const name = inp.value.trim(), { kind, id, folder, old } = nameCtx, p = state.panes[id];
  if (kind === "new") {
    const n = Dir(name, [], new Date());
    folder.children.push(n);
    state.fresh.add(n.id);
    toast(t("toast.folder", { name }));
  } else if (name !== old) {
    const n = child(folder, old);
    if (n) n.name = name;
    toast(t("toast.renamed", { name }));
  }
  p.q = ""; if (id === state.active) $("#search").value = "";
  p.sel = new Set([name]); p.cursor = p.anchor = name;
  $("#dlgName").close();
  renderAll();
  selectByName(id, name);
}

let delCtx = null;
function confirmDelete() {
  if (state.phase !== "ready") return;
  const id = state.active, p = state.panes[id];
  if (!p.sel.size) { toast(t("toast.noSel")); return; }
  const names = [...p.sel], dev = deviceOf(p.root);
  $("#delTitle").textContent = names.length === 1 ? t("del.titleOne", { name: names[0] }) : t("del.titleMany", { items: items(names.length) });
  $("#delBody").textContent = dev ? t("del.bodyDevice", { device: DEVICES[dev].name }) : t("del.bodyMac");
  delCtx = { id, folder: getNode(p.root, p.path), names };
  openDialog($("#dlgDelete"), $("#dlgDelete [data-close]"));
}
function doDelete() {
  const { id, folder, names } = delCtx, p = state.panes[id];
  const arr = visibleItems(p).map(n => n.name);
  const lastIdx = Math.max(...names.map(n => arr.indexOf(n)));
  const nextName = arr.slice(lastIdx + 1).find(n => !names.includes(n)) || arr.slice(0, lastIdx).reverse().find(n => !names.includes(n));
  folder.children = folder.children.filter(c => !names.includes(c.name));
  p.sel = nextName ? new Set([nextName]) : new Set();
  p.cursor = p.anchor = nextName || null;
  $("#dlgDelete").close();
  toast(t("toast.deleted", { items: items(names.length) }));
  renderAll();
}

/* Smart Import */
let imCtx = null;
function importSource() {
  const d = deviceOf(state.panes[state.active].root);
  if (d && state.connected[d]) return d;
  return ["pixel", "tab"].find(k => state.connected[k] && !state.inUse[k]) || ["pixel", "tab"].find(k => state.connected[k]) || null;
}
const camFolder = dev => getNode(DEVICES[dev].camera[0], DEVICES[dev].camera[1]);
function importCandidates() {
  const f = camFolder(imCtx.dev);
  if (!f) return [];
  const skip = $("#imSkip").checked;
  return f.children.filter(n => n.type === "file" && !n.name.startsWith(".") && (!skip || (n.mtime > state.lastImport && !state.imported.has(imCtx.dev + ":" + n.name))));
}
function fillDestSelect(sel, value) {
  sel.innerHTML = IMPORT_DESTS.map((p, i) => `<option value="${i}">${esc(p.map((n, d) => dispName("mac", d, n)).join(" › "))}</option>`).join("");
  sel.value = String(value);
}
function openImport() {
  if (state.phase !== "ready") return;
  const dev = importSource();
  if (!dev) { toast(t("toast.nothing")); return; }
  if (toastInUse([dev])) return;
  imCtx = { dev };
  fillDestSelect($("#imDest"), state.importDest);
  $("#imDelete").checked = false;
  refreshImport();
  openDialog($("#dlgImport"), $("#imOk").disabled ? $("#dlgImport [data-close]") : $("#imOk"));
}
function refreshImport() {
  if (!imCtx) return;
  const D = DEVICES[imCtx.dev];
  $("#imIcon").innerHTML = `<span style="--od-icon-size:32px;color:var(--accent);display:block">${icon(D.icon)}</span>`;
  $("#imFrom").textContent = t("im.from", { device: D.name });
  const arr = importCandidates();
  const photos = arr.filter(n => ["jpeg", "png"].includes(kindOf(n))).length;
  const videos = arr.filter(n => kindOf(n) === "video").length;
  const size = arr.reduce((a, n) => a + n.size, 0);
  $("#imSummary").innerHTML = arr.length
    ? `${$("#imSkip").checked ? `<strong>${esc(t("im.since", { date: fmtDay(state.lastImport) }))}</strong>` : ""}<span>${esc(t("im.summary", { photos, videos, size: fmtSize(size) }))}</span>`
    : `<strong>${esc(t("im.none"))}</strong>`;
  $("#imOk").textContent = t("im.start", { n: items(arr.length) });
  $("#imOk").disabled = !arr.length;
  $("#imWarn").hidden = !$("#imDelete").checked;
}
async function doImport() {
  const arr = importCandidates();
  if (!arr.length) return;
  const destPath = IMPORT_DESTS[+$("#imDest").value];
  if (!hasAccess(destPath)) { chooseFolder(destPath[0], doImport); return; }
  const destFolder = ensureMacPath(destPath);
  const label = folderLabel("mac", destPath);
  const byDate = $("#imByDate").checked, del = $("#imDelete").checked, dev = imCtx.dev, src = camFolder(dev);
  const specs = arr.map(n => {
    let df = destFolder, lbl = label;
    if (byDate) {
      const key = `${n.mtime.getFullYear()}-${pad(n.mtime.getMonth() + 1)}-${pad(n.mtime.getDate())}`;
      df = child(destFolder, key) || (destFolder.children.push(Dir(key, [], new Date())), child(destFolder, key));
      lbl = key;
    }
    return { node: n, srcParent: src, destFolder: df, destLabel: lbl, importKey: dev + ":" + n.name };
  });
  $("#dlgImport").close();
  const count = await enqueueSpecs(specs, del ? "move" : "copy", label, { import: true, devs: [dev], toMac: true, destRoot: "mac", destLoc: { root: "mac", path: [...destPath] } });
  if (count) toast(t("toast.importing", { items: items(count), dest: label }));
  renderAll();
}

/* Folder access. The real app uses the standard macOS open panel. */
let fdNeed = null, fdThen = null;
function chooseFolder(need, then) {
  fdNeed = need || null; fdThen = then || null;
  $("#fdBody").textContent = then ? t("fd.need", { folder: macFolderName(need) }) : t("fd.body");
  const all = state.access.includes("~"), opts = ["~", ...Object.keys(MAC_LOC)];
  const has = f => all || state.access.includes(f);
  const pick = need && !has(need) ? need : opts.find(f => f !== "~" && !has(f)) || "~";
  $("#fdList").innerHTML = opts.map(f => {
    const pl = MAC_PLACES.find(m => m.name === f);
    return `<label class="fd-row"><input type="radio" name="fd" value="${f}" ${has(f) ? "disabled" : ""} ${f === pick && !has(f) ? "checked" : ""}>${icon(f === "~" ? "home" : pl ? pl.icon : "music")}<span class="od-fill">${esc(macFolderName(f))}</span>${has(f) ? `<span class="wl-hint">${esc(t("fd.allowed"))}</span>` : ""}</label>`;
  }).join("");
  $("#fdOk").disabled = all;
  openDialog($("#dlgFolder"), $("#fdOk"));
}
function grantFolder() {
  const r = $('#fdList input:checked');
  if (!r) return;
  state.access = r.value === "~" ? ["~"] : [...state.access, r.value];
  const then = fdThen, ok = fdNeed === "~" ? state.access.includes("~") : !!fdNeed && hasAccess([fdNeed]);
  $("#dlgFolder").close();
  renderAll(); renderAccess();
  if (then && ok) then();
}
function removeAccess(f) {
  state.access = state.access.filter(x => x !== f);
  Object.values(state.panes).forEach(p => { if (p.root === "mac" && !hasAccess(p.path)) { p.sel = new Set(); p.cursor = null; } });
  renderAll(); renderAccess();
}
function renderAccess() {
  $$("[data-access]").forEach(h => {
    h.innerHTML = state.access.length
      ? state.access.map(f => { const n = macFolderName(f), l = t("ac.remove", { folder: n }); return `<div class="set-row">${icon("folder")}<div class="od-field"><span>${esc(n)}</span></div><button type="button" class="btn" data-ac-remove="${f}" aria-label="${esc(l)}">${esc(t("ac.removeShort"))}</button></div>`; }).join("")
      : `<div class="set-row"><div class="od-field"><span class="ac-none">${esc(t("ac.none"))}</span></div></div>`;
  });
}

/* Confirmation used before ejecting or quitting during a transfer */
let cnfRun = null;
function confirmStop(title, body, ok, run) {
  $("#cnfTitle").textContent = title;
  $("#cnfBody").textContent = body;
  $("#cnfOk").textContent = ok;
  cnfRun = run;
  openDialog($("#dlgConfirm"), $("#cnfNo"));
}
const UNFINISHED = ["running", "queued", "paused", "locked", "checking", "inuse", "interrupted"];
function requestEject(dev) {
  const n = state.transfers.filter(j => j.devs.includes(dev) && UNFINISHED.includes(j.status)).length;
  if (!n) { eject(dev); return; }
  confirmStop(t("ej.title", { device: DEVICES[dev].name }), t("ej.body", { items: items(n) }), t("ej.ok"), () => eject(dev));
}
function requestQuit() {
  const n = state.transfers.filter(j => UNFINISHED.includes(j.status)).length;
  if (!n) { quitApp(); return; }
  confirmStop(t("qt.title"), t("qt.body", { items: items(n) }), t("qt.ok"), quitApp);
}
function quitApp() {
  toggleTransfers(false); toggleExtra(false);
  state.transfers.forEach(j => { if (["running", "queued", "locked", "checking", "inuse"].includes(j.status)) j.status = "interrupted"; });
  state.connected = { pixel: false, tab: false }; state.locked = {}; state.inUse = {};
  state.quit = true;
  setPhase("waiting");
  $("#notifs").innerHTML = "";
  document.body.classList.add("app-closed");
  $("#closed").hidden = false;
  requestAnimationFrame(() => $("#btnReopen").focus());
}
function reopenApp() {
  state.quit = false;
  document.body.classList.remove("app-closed");
  $("#closed").hidden = true;
  connectNow();
}

/* ---------------- Video player (simulated streaming) ---------------- */
const vps = { in: null, dlg: null };
const isVideo = n => !!n && n.type === "file" && kindOf(n) === "video";
function newVp(n, dev) {
  return { n, dev, dur: mediaInfo(n).secs, bad: /\.mkv$/i.test(n.name), st: "idle", pos: 0, from: 0, buf: 0, wait: 0, sim: "" };
}
function vpTrouble(v) {
  if (!v.dev) return null;
  if (v.sim === "unplug" || !state.connected[v.dev]) return "unplug";
  if (v.sim === "lock" || state.locked[v.dev]) return "lock";
  return state.inUse[v.dev] ? "inuse" : null;
}
const vpCopying = v => !!v.dev && state.transfers.some(j => (j.status === "running" || j.status === "checking") && j.devs.includes(v.dev));
const vpReading = devs => Object.values(vps).some(v => v && v.dev && devs.includes(v.dev) && (v.st === "play" || v.st === "buffer"));
const vpCached = v => !v.dev || (v.pos >= v.from && v.buf - v.pos >= Math.min(2, v.dur - v.pos));
function vpLoad(v) {
  if (vpCached(v)) { v.st = "play"; return; }
  if (v.pos < v.from || v.pos > v.buf) { v.from = v.pos; v.buf = v.pos; }
  v.st = "buffer";
  v.wait = vpCopying(v) ? 1.6 : 0.7;
}
function vpToggle(v) {
  if (v.bad || vpTrouble(v)) return;
  if (v.st === "play" || v.st === "buffer") { v.st = "pause"; return; }
  if (v.st === "end") v.pos = 0;
  vpLoad(v);
}
function vpSeek(v, to) {
  v.pos = clamp(to, 0, v.dur);
  if (v.st === "play" || v.st === "buffer") vpLoad(v);
  else if (v.st === "end" && v.pos < v.dur) v.st = "pause";
}
let vpLast = performance.now();
function vpTick() {
  const now = performance.now(), dt = Math.min(0.5, (now - vpLast) / 1000);
  vpLast = now;
  Object.keys(vps).forEach(slot => {
    const v = vps[slot];
    if (!v) return;
    if (v.st === "play" || v.st === "buffer") {
      if (vpTrouble(v)) v.st = "pause";
      else {
        if (v.wait > 0) v.wait -= dt;
        else if (v.dev) v.buf = Math.min(v.dur, v.buf + dt * (v.sim === "slow" ? 0.55 : vpCopying(v) ? 2.5 : 6));
        if (v.st === "buffer") { if (v.wait <= 0 && vpCached(v)) v.st = "play"; }
        else {
          v.pos = Math.min(v.dur, v.pos + dt);
          if (v.pos >= v.dur) v.st = "end";
          else if (v.dev && v.pos >= v.buf) { v.pos = v.buf; v.st = "buffer"; }
        }
      }
    }
    vpPaint(slot);
  });
}
function vpMarkup(slot, v, info) {
  const tall = info.h > info.w;
  return `<div class="vp" data-vp="${slot}">
    <div class="ip-stage media vp-screen${tall ? " tall" : ""}" style="--ip-ratio:${info.w} / ${info.h}">
      <div class="vp-frame"><svg class="vp-scene" viewBox="0 0 320 180" preserveAspectRatio="xMidYMid slice" aria-hidden="true"><rect width="320" height="180" fill="#23395d"/><circle data-vp-sun cx="60" cy="66" r="15" fill="#f6c177"/><path d="M0 120C60 80 110 110 160 100S270 70 320 110V180H0z" fill="#35608a"/><path d="M0 146C70 120 130 152 200 136S290 130 320 142V180H0z" fill="#1b2c45"/></svg></div>
      <div class="vp-over" data-vp-over role="status"></div>
    </div>
    <div class="vp-bar" dir="ltr">
      <button type="button" class="icon-btn" data-vp-act="toggle"></button>
      <span class="vp-time" data-vp-pos></span>
      <input type="range" min="0" max="${v.dur}" step="1" value="0" data-vp-range aria-label="${esc(t("vp.seek"))}">
      <span class="vp-time">${clockTime(v.dur)}</span>
      ${slot === "in" ? `<button type="button" class="icon-btn" data-vp-act="expand" aria-label="${esc(t("vp.expand"))}" title="${esc(t("vp.expand"))}">${icon("expand")}</button>` : ""}
    </div>
  </div>`;
}
function vpPaint(slot) {
  const root = $(`[data-vp="${slot}"]`), v = vps[slot];
  if (!root || !v) return;
  const bad = v.bad ? "bad" : vpTrouble(v), on = v.st === "play" || v.st === "buffer";
  const over = $("[data-vp-over]", root), range = $("[data-vp-range]", root), btn = $('[data-vp-act="toggle"]', root), time = clockTime(v.pos);
  const key = [bad || v.st, bad && bad !== "bad" ? time : "", v.st === "buffer" && vpCopying(v), lang()].join("|");
  if (over.dataset.k !== key) {
    over.dataset.k = key;
    const dev = v.dev ? DEVICES[v.dev].name : "";
    const note = (ic, title, body, act = "") => `<div class="vp-note">${icon(ic)}<strong>${esc(title)}</strong>${body ? `<span>${esc(body)}</span>` : ""}${act}</div>`;
    over.innerHTML = bad === "bad" ? note("videoOff", t("vp.bad"), t(v.dev ? "vp.badBody" : "vp.badMac"), v.dev && slot === "in" ? `<button type="button" class="btn" data-vp-act="copy">${esc(t("vp.copy"))}</button>` : "")
      : bad === "unplug" ? note("plug", t("vp.unplug", { device: dev }), t("vp.unplugBody", { time }))
      : bad === "lock" ? note("lock", t("vp.lock", { device: dev }), t("vp.lockBody", { time }))
      : bad === "inuse" ? note("terminal", t("tu.title", { device: dev }), "")
      : v.st === "buffer" ? `<div class="vp-note"><span class="spinner" aria-hidden="true"></span><span>${esc(t(vpCopying(v) ? "vp.bufferCopy" : "vp.buffer"))}</span></div>`
      : v.st === "play" ? "" : `<button type="button" class="ip-play" data-vp-act="toggle" tabindex="-1" aria-label="${esc(t("vp.play"))}">${icon("play")}</button>`;
  }
  const bk = (on ? "pause" : "play") + lang();
  if (btn.dataset.k !== bk) { btn.dataset.k = bk; const l = t(on ? "vp.pause" : "vp.play"); btn.innerHTML = icon(on ? "pause" : "play"); btn.setAttribute("aria-label", l); btn.title = l; }
  btn.disabled = !!bad;
  range.disabled = !!bad;
  range.value = String(Math.floor(v.pos));
  range.setAttribute("aria-valuetext", time);
  const pc = x => `${(x / v.dur * 100).toFixed(2)}%`;
  range.style.setProperty("--p", pc(v.pos));
  range.style.setProperty("--a", v.dev ? pc(v.from) : "0%");
  range.style.setProperty("--b", v.dev ? pc(Math.max(v.buf, v.from)) : "100%");
  $("[data-vp-pos]", root).textContent = time;
  $("[data-vp-sun]", root).setAttribute("transform", `translate(${(v.pos / v.dur * 200).toFixed(1)} 0)`);
}
function openPlayer(node) {
  const p = state.panes[state.active], info = mediaInfo(node), v = newVp(node, deviceOf(p.root)), a = vps.in && vps.in.n === node ? vps.in : null;
  if (a) {
    Object.assign(v, { pos: a.pos, from: a.from, buf: a.buf, st: a.st === "buffer" ? "pause" : a.st });
    if (a.st === "buffer") vpToggle(v);
    if (a.st === "play" || a.st === "buffer") a.st = "pause";
  }
  vps.dlg = v;
  $("#pvHost").innerHTML = vpMarkup("dlg", v, info);
  $("#pvName").textContent = node.name;
  $("#pvMeta").textContent = `${kindText(node)} · ${fmtSize(node.size)} · ${fmtNum(info.w)} × ${fmtNum(info.h)}`;
  const dest = otherDest(state.active);
  $("#pvCopy").hidden = !dest;
  if (dest) $("#pvCopy").textContent = t("ctx.copyTo", { dest: folderLabel(dest.root, dest.path) });
  $("#pvSimRow").hidden = !v.dev || v.bad;
  $("#pvSim").innerHTML = ["", "slow", "unplug", "lock"].map(k => `<option value="${k}">${esc(t("vp.sim" + (k || "none")))}</option>`).join("");
  vpPaint("dlg");
  openDialog($("#dlgVideo"), v.bad ? $("#pvClose") : $('[data-vp-act="toggle"]', $("#pvHost")));
}
function bindPlayer() {
  document.addEventListener("click", e => {
    const b = e.target.closest("[data-vp-act]");
    if (!b) return;
    const slot = b.closest("[data-vp]").dataset.vp, v = vps[slot], act = b.dataset.vpAct;
    if (!v) return;
    if (act === "toggle") { vpToggle(v); vpPaint(slot); const bar = $(`[data-vp="${slot}"] .vp-bar [data-vp-act="toggle"]`); if (bar && !b.isConnected) bar.focus(); }
    else if (act === "expand") openPlayer(v.n);
    else if (act === "copy") copyToOther("copy");
  });
  document.addEventListener("input", e => {
    const h = e.target.matches("[data-vp-range]") && e.target.closest("[data-vp]");
    if (h && vps[h.dataset.vp]) { vpSeek(vps[h.dataset.vp], +e.target.value); vpPaint(h.dataset.vp); }
  });
  $("#pvSim").addEventListener("change", e => { if (vps.dlg) { vps.dlg.sim = e.target.value; vpPaint("dlg"); } });
  $("#pvCopy").addEventListener("click", () => { $("#dlgVideo").close(); copyToOther("copy"); });
  $("#dlgVideo").addEventListener("keydown", e => { if (e.key === " " && vps.dlg && !e.target.closest("button, select, input")) { e.preventDefault(); vpToggle(vps.dlg); vpPaint("dlg"); } });
  $("#dlgVideo").addEventListener("close", () => {
    const v = vps.dlg, a = vps.in;
    vps.dlg = null;
    $("#pvHost").innerHTML = "";
    if (v && a && a.n === v.n) { Object.assign(a, { pos: v.pos, from: v.from, buf: v.buf, st: v.st === "idle" || v.st === "end" ? v.st : "pause" }); vpPaint("in"); }
  });
}

/* Quick Look */
function quickLook() {
  if (state.phase !== "ready") return;
  const p = state.panes[state.active];
  const name = p.cursor && p.sel.has(p.cursor) ? p.cursor : [...p.sel][0];
  const node = name ? child(getNode(p.root, p.path), name) : null;
  if (!node) { toast(t("toast.noSel")); return; }
  if (isVideo(node)) { openPlayer(node); return; }
  $("#qlStage").innerHTML = fileIcon(node);
  $("#qlName").textContent = node.name;
  const size = node.type === "folder" ? `${items(node.children.length)} · ${fmtSize(sizeOf(node))}` : fmtSize(node.size);
  $("#qlMeta").textContent = `${kindText(node)} · ${size} · ${fmtDate(node.mtime)}`;
  const d = $("#dlgQL");
  openDialog(d, $("[data-close]", d));
}

/* Settings */
function fillSettings() {
  const s = $("#setLang");
  const sysName = (LANGS.find(l => l.code === sysLang()) || LANGS[0]).name;
  s.innerHTML = `<option value="system">${esc(t("st.langSystem"))} (${esc(sysName)})</option>` + LANGS.map(l => `<option value="${l.code}" lang="${l.code}">${esc(l.name)}</option>`).join("");
  s.value = state.langPref;
  $$('input[name="theme"]').forEach(r => { r.checked = r.value === state.theme; });
  fillDestSelect($("#setDest"), state.importDest);
  $("#setHidden").checked = state.hidden;
  $("#setAuto").checked = state.autoOpen;
  renderAccess();
  const c = $("#setConflict");
  c.innerHTML = [["ask", t("st.ask")], ["replace", t("cf.replace")], ["skip", t("cf.skip")], ["keep", t("cf.keep")]].map(([v, l]) => `<option value="${v}">${esc(l)}</option>`).join("");
  c.value = state.conflict;
}
function openSettings() { fillSettings(); openDialog($("#dlgSettings"), $("#setLang")); }

/* ---------------- Toasts + clock ---------------- */
function toast(msg) {
  const host = $("#toasts"), el = document.createElement("div");
  el.className = "toast";
  el.textContent = msg;
  host.append(el);
  while (host.children.length > 3) host.firstElementChild.remove();
  setTimeout(() => { el.classList.add("out"); setTimeout(() => el.remove(), 200); }, 3200);
}
function tickClock() {
  $("#clock").textContent = new Intl.DateTimeFormat(lang(), { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" }).format(new Date());
}

/* ---------------- Global wiring ---------------- */
function bindToolbar() {
  $("#btnSidebar").addEventListener("click", () => setSidebar(!state.sidebarOpen));
  $("#btnBack").addEventListener("click", () => goBack());
  $("#btnFwd").addEventListener("click", () => goFwd());
  $("#btnList").addEventListener("click", () => setView("list"));
  $("#btnIcons").addEventListener("click", () => setView("icons"));
  $("#btnDual").addEventListener("click", toggleDual);
  $("#btnNewFolder").addEventListener("click", () => openNameDialog("new"));
  $("#btnImport").addEventListener("click", openImport);
  $("#btnTransfers").addEventListener("click", () => toggleTransfers());
  $("#btnFix").addEventListener("click", connectNow);
  $("#btnClearDone").addEventListener("click", () => {
    state.transfers = state.transfers.filter(j => ACTIVE.includes(j.status) || j.status === "failed");
    renderTransfersIfChanged(true);
    $("#btnTransfers").focus();
    toggleTransfers(false);
  });
  $("#trBody").addEventListener("click", e => {
    const b = e.target.closest("[data-tr-act]");
    if (!b) return;
    const j = state.transfers.find(x => String(x.id) === b.closest("[data-id]").dataset.id);
    if (!j) return;
    if (b.dataset.trAct === "pause") j.status = "paused";
    else if (b.dataset.trAct === "resume" || b.dataset.trAct === "retry") j.status = "queued";
    else if (b.dataset.trAct === "cancel") { j.status = "canceled"; j.batch.canceled++; checkBatch(j.batch); }
    renderTransfersIfChanged(true);
  });
  $("#trPop").addEventListener("keydown", e => { if (e.key === "Escape") { e.preventDefault(); toggleTransfers(false); $("#btnTransfers").focus(); } });
  $("#fnbar").addEventListener("click", e => { const b = e.target.closest("[data-fn]"); if (b) runFn(b.dataset.fn); });
  const search = $("#search");
  search.addEventListener("input", () => { const id = state.active; state.panes[id].q = search.value; renderPane(id); renderStatus(); });
  search.addEventListener("keydown", e => {
    if (e.key === "Escape" && search.value) { e.preventDefault(); search.value = ""; state.panes[state.active].q = ""; renderPane(state.active); renderStatus(); }
    if (e.key === "ArrowDown" || e.key === "Enter") { e.preventDefault(); focusActiveList(); }
  });
  $("#content").addEventListener("pointerdown", () => { if (state.sidebarOpen && matchMedia("(max-width: 768px)").matches) setSidebar(false); });
  addEventListener("resize", () => { if (!$("#trPop").hidden) positionPopover(); closeMenu(false); });
}
document.addEventListener("keydown", e => {
  if (menuOpen && e.key === "Escape") { closeMenu(); return; }
  if (state.quit || $("dialog[open]")) return;
  const meta = e.metaKey || e.ctrlKey, typing = e.target.matches("input, select, textarea");
  const k = e.key.toLowerCase();
  if (meta && e.key === ",") { e.preventDefault(); openSettings(); return; }
  if (state.phase !== "ready") return;
  const fnMap = { F3: "look", F5: "copy", F6: "move", F7: "mkdir", F8: "delete" };
  if (fnMap[e.key] && !typing) { e.preventDefault(); runFn(fnMap[e.key]); return; }
  if (e.key === "Tab" && state.dual && !meta && !e.altKey && !e.shiftKey && e.target.closest(".list")) { e.preventDefault(); switchPane(); return; }
  if (!meta) return;
  if (e.key === "[") { e.preventDefault(); goBack(); }
  else if (e.key === "]") { e.preventDefault(); goFwd(); }
  else if (e.key === "ArrowUp" && !typing && !e.target.closest(".list")) { e.preventDefault(); goUp(); }
  else if (k === "n" && e.shiftKey) { e.preventDefault(); openNameDialog("new"); }
  else if (k === "i" && e.shiftKey) { e.preventDefault(); openImport(); }
  else if (k === "i" && !e.shiftKey && !typing) { e.preventDefault(); toggleInspector(); }
  else if (k === "d" && e.shiftKey) { e.preventDefault(); toggleDual(); }
  else if ((e.key === "." || e.key === ">") && e.shiftKey) { e.preventDefault(); toggleHidden(); }
  else if (k === "f" && !e.shiftKey) { e.preventDefault(); $("#search").focus(); $("#search").select(); }
  else if (e.key === "1" && !typing) { e.preventDefault(); setView("list"); }
  else if (e.key === "2" && !typing) { e.preventDefault(); setView("icons"); }
  else if (k === "e" && !typing) { e.preventDefault(); ejectActive(); }
});

/* ---------------- Menu bar extra (status item) ---------------- */
const APP_GLYPH = `<svg class="od-icon" viewBox="0 0 21 18" fill="currentColor" aria-hidden="true"><path d="M1.200 9.200H13L14 7.300H19.600Q20.200 7.300 20 7.900L18.300 12.200Q18 13 17.200 13H4Q3.200 13 2.850 12.300Z"/><path d="M2.700 9.600V5.600Q2.700 5 3.300 5H3.700V2.600Q3.700 2.200 4.100 2.200H5.200Q5.600 2.200 5.600 2.600V3.700H6.500Q6.900 3.700 7 4.100L7.250 5Q7.700 5.100 7.700 5.600V9.600Z"/><path d="M8.800 4.800H10.900L12.300 6.200V8.200H8.800Z"/><path d="M1.700 15.500Q3.900 17 6.100 15.500T10.500 15.500T14.900 15.500T19.300 15.500" fill="none" stroke="currentColor" stroke-width="1.300" stroke-linecap="round"/></svg>`;
const connectedDevs = () => state.phase === "ready" ? Object.keys(DEVICES).filter(d => state.connected[d]) : [];
const activeJobs = () => state.transfers.filter(j => ACTIVE.includes(j.status));
let exSig = "", exRingOn = null, exReturn = null;
function updateExtra(force) {
  const btn = $("#btnExtra"), act = activeJobs(), on = act.length > 0;
  const total = act.reduce((a, j) => a + j.size, 0), done = act.reduce((a, j) => a + j.done, 0);
  const frac = total ? done / total : 0;
  if (force || on !== exRingOn) {
    exRingOn = on;
    btn.innerHTML = on
      ? `<svg class="od-icon mx-ring" viewBox="0 0 20 20" aria-hidden="true"><circle class="track" cx="10" cy="10" r="8"/><circle class="val" cx="10" cy="10" r="8" stroke-dasharray="50.27" stroke-dashoffset="50.27"/></svg><span class="mx-pct"></span>`
      : APP_GLYPH;
  }
  if (on) {
    $(".val", btn).setAttribute("stroke-dashoffset", String(50.27 * (1 - frac)));
    $(".mx-pct", btn).textContent = new Intl.NumberFormat(lang(), { style: "percent" }).format(Math.min(frac, 0.99));
  }
  const devs = connectedDevs();
  const label = `${t("mx.label")} — ${on ? t("tr.active", { n: act.length }) : devs.length ? devs.map(d => DEVICES[d].name).join(", ") : t("mx.noDevice")}`;
  btn.setAttribute("aria-label", label);
  btn.title = label;
  if ($("#extraPop").hidden) return;
  const sig = [state.phase, devs.join(","), state.transfers.map(j => j.id + ":" + j.status).join("|"), lang()].join("#");
  if (force || sig !== exSig) { exSig = sig; renderExtra(); } else updateExtraProgress();
}
function renderExtra() {
  const pop = $("#extraPop"), devs = connectedDevs(), act = activeJobs();
  const ae = document.activeElement;
  const fk = ae && pop.contains(ae) && ae.dataset.mx ? ae.dataset.mx : null;
  const status = devs.length ? t("mx.connected")
    : state.phase === "blocked" ? t("mx.inUse")
    : state.phase === "connecting" ? t("cn.connecting", { device: "Pixel 9 Pro" })
    : t("cn.looking");
  let h = `<div class="mx-head od-row"><span class="mx-logo od-fixed">${APP_GLYPH}</span><div class="od-field od-fill"><h2 id="exTitle">Freight Commander</h2><span>${esc(status)}</span></div></div>`;

  h += `<div class="mx-sep"></div><h3 class="mx-h">${esc(t("sb.devices"))}</h3>`;
  if (devs.length) {
    h += `<ul class="mx-list">${devs.map(d => {
      const D = DEVICES[d];
      const free = D.roots.reduce((a, r) => a + freeOf(r), 0), cap = D.roots.reduce((a, r) => a + D.cap[r], 0);
      const ej = t("sb.eject", { device: D.name });
      return `<li class="mx-dev od-row"><span class="mx-dev-ic od-fixed">${icon(D.icon)}</span><div class="od-field od-fill"><span class="mx-name od-truncate">${esc(D.name)}</span><span class="mx-sub od-truncate">${esc(state.inUse[d] ? t("tu.short") : state.locked[d] ? t("lk.short") : t("sb.free", { free: fmtSize(free), total: fmtSize(cap) }))}</span></div>${state.inUse[d] ? "" : `<button type="button" class="icon-btn" data-mx="eject:${d}" aria-label="${esc(ej)}" title="${esc(ej)}">${icon("eject")}</button>`}</li>`;
    }).join("")}</ul>`;
  } else if (state.phase === "blocked") {
    h += `<div class="mx-empty"><p>${esc(t("cn.blockedTitle", { device: "Pixel 9 Pro" }))}</p><button type="button" class="btn primary" data-mx="${state.store ? "steps" : "fix"}">${esc(t(state.store ? "cn.showSteps" : "cn.fix"))}</button></div>`;
  } else {
    h += `<p class="mx-empty">${esc(state.phase === "connecting" ? status : t("mx.noDevice"))}</p>`;
  }

  const running = act.some(j => ["running", "queued", "checking"].includes(j.status));
  h += `<div class="mx-sep"></div><div class="mx-h-row od-row"><h3 class="mx-h od-fill">${esc(t("tr.title"))}</h3>${act.length ? `<button type="button" class="mx-link" data-mx="${running ? "pauseAll" : "resumeAll"}">${esc(t(running ? "mx.pauseAll" : "mx.resumeAll"))}</button>` : ""}</div>`;
  if (act.length) {
    h += `<p class="mx-overall" data-mx-overall></p><ul class="mx-list">${act.slice(0, 3).map(j => `<li class="mx-job" data-job="${j.id}"><div class="od-row">${fileIcon(j.node)}<span class="mx-name od-truncate od-fill" title="${esc(j.name)}">${esc(j.name)}</span></div><span class="tr-bar"><i></i></span><span class="mx-sub od-truncate" data-sub></span></li>`).join("")}</ul>`;
    if (act.length > 3) h += `<p class="mx-sub mx-more">${esc(t("mx.more", { n: act.length - 3 }))}</p>`;
  } else {
    h += `<p class="mx-empty">${esc(t("mx.idle"))}</p>`;
  }

  const actions = [["import", t("menu.import"), !devs.some(d => !state.inUse[d])], ["showAll", t("mx.showAll"), false], ["open", t("mx.openWindow"), false], ["settings", t("menu.settings"), false]];
  h += `<div class="mx-sep"></div><div class="mx-actions">${actions.map(([k, l, dis]) => `<button type="button" class="menu-item" data-mx="${k}" ${dis ? "disabled" : ""}><span class="mi-label">${esc(l)}</span></button>`).join("")}</div>`;
  pop.innerHTML = h;
  updateExtraProgress();
  if (fk) { const el = pop.querySelector(`[data-mx="${fk}"]`) || pop.querySelector("[data-mx]:not(:disabled)"); if (el) el.focus(); }
}
function updateExtraProgress() {
  const pop = $("#extraPop");
  if (pop.hidden) return;
  const act = activeJobs();
  const ov = $("[data-mx-overall]", pop);
  if (ov) {
    const total = act.reduce((a, j) => a + j.size, 0), done = act.reduce((a, j) => a + j.done, 0);
    ov.textContent = `${t("tr.active", { n: act.length })} · ${t("mx.overall", { done: fmtSize(done), total: fmtSize(total) })}`;
  }
  $$("[data-job]", pop).forEach(li => {
    const j = state.transfers.find(x => String(x.id) === li.dataset.job);
    if (!j) return;
    $("[data-sub]", li).textContent = statusText(j);
    $(".tr-bar > i", li).style.transform = `scaleX(${j.size ? j.done / j.size : 1})`;
  });
}
function positionExtra() {
  const pop = $("#extraPop"), r = $("#btnExtra").getBoundingClientRect(), pw = pop.offsetWidth;
  pop.style.left = clamp(isRTL() ? r.left : r.right - pw, 8, innerWidth - pw - 8) + "px";
}
function toggleExtra(force) {
  const pop = $("#extraPop"), btn = $("#btnExtra");
  const open = force ?? pop.hidden;
  if (open === !pop.hidden) return;
  if (open) {
    closeMenu(false);
    if (!$("#trPop").hidden) toggleTransfers(false);
    exReturn = document.activeElement;
    pop.hidden = false;
    updateExtra(true);
    positionExtra();
    btn.setAttribute("aria-expanded", "true");
    const f = pop.querySelector("[data-mx]:not(:disabled)");
    if (f) f.focus();
  } else {
    pop.hidden = true;
    btn.setAttribute("aria-expanded", "false");
  }
}
function bindExtra() {
  const pop = $("#extraPop"), btn = $("#btnExtra");
  btn.addEventListener("click", () => {
    if (pop.hidden) toggleExtra(true);
    else { toggleExtra(false); if (exReturn && exReturn.isConnected && exReturn !== btn) exReturn.focus(); }
  });
  pop.addEventListener("click", e => {
    const b = e.target.closest("[data-mx]");
    if (!b || b.disabled) return;
    const [act, arg] = b.dataset.mx.split(":");
    if (act === "eject") { requestEject(arg); updateExtra(true); }
    else if (act === "fix") { connectNow(); updateExtra(true); }
    else if (act === "pauseAll") { activeJobs().forEach(j => { if (j.status === "running" || j.status === "queued") j.status = "paused"; }); renderTransfersIfChanged(true); }
    else if (act === "resumeAll") { activeJobs().forEach(j => { if (j.status === "paused") j.status = "queued"; }); renderTransfersIfChanged(true); }
    else if (act === "import") { toggleExtra(false); openImport(); }
    else if (act === "showAll") { toggleExtra(false); toggleTransfers(true); }
    else if (act === "open" || act === "steps") { toggleExtra(false); if (state.phase === "blocked") focusBlocked(); else focusActiveList(); }
    else if (act === "settings") { toggleExtra(false); openSettings(); }
  });
  pop.addEventListener("keydown", e => {
    if (e.key === "Escape") { e.preventDefault(); toggleExtra(false); btn.focus(); return; }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const els = $$("[data-mx]:not(:disabled)", pop), i = els.indexOf(document.activeElement);
      if (!els.length) return;
      e.preventDefault();
      els[(i + (e.key === "ArrowDown" ? 1 : -1) + els.length) % els.length].focus();
    }
  });
  document.addEventListener("pointerdown", e => {
    if (!pop.hidden && !pop.contains(e.target) && !btn.contains(e.target)) toggleExtra(false);
  });
  addEventListener("resize", () => { if (!pop.hidden) positionExtra(); });
}

/* ---------------- Device problems (simulated) ---------------- */
function relocatePanes(dev) {
  const other = Object.keys(DEVICES).find(d => state.connected[d]);
  ["left", "right"].forEach(id => {
    const p = state.panes[id];
    p.back = p.back.filter(e => rootAvailable(e.root));
    p.fwd = p.fwd.filter(e => rootAvailable(e.root));
    if (deviceOf(p.root) === dev) {
      if (other) { p.root = DEVICES[other].roots[0]; p.path = []; }
      else { p.root = "mac"; p.path = ["Downloads"]; }
      p.sel = new Set(); p.cursor = null; p.q = "";
    }
  });
  return other;
}
function unplugDevice(dev) {
  let n = 0;
  state.transfers.forEach(j => { if (j.devs.includes(dev) && ["queued", "running", "checking", "paused", "locked", "inuse"].includes(j.status)) { j.status = "interrupted"; n++; } });
  state.connected[dev] = false;
  state.locked[dev] = false;
  state.inUse[dev] = false;
  const other = relocatePanes(dev);
  if (n) notify({ title: t("nt.intTitle"), body: t("nt.intBody", { device: DEVICES[dev].name, items: items(n) }), error: true, action: { label: t("nt.showTransfers"), run: () => toggleTransfers(true) } });
  else toast(t("toast.ejected", { device: DEVICES[dev].name }));
  if (!other) startWaiting(true); else renderAll();
}
function replugDevice(dev) {
  if (state.phase !== "ready") { connectNow(); return; }
  state.connected[dev] = true;
  resumeInterrupted();
  renderAll();
}
function resumeInterrupted() {
  const back = state.transfers.filter(j => (j.status === "interrupted" || j.status === "inuse") && j.devs.every(d => state.connected[d] && !state.inUse[d]));
  back.forEach(j => { j.status = "queued"; });
  if (back.length) {
    const dev = back[0].devs[0];
    notify({ title: t("nt.recTitle", { device: DEVICES[dev] ? DEVICES[dev].name : "Mac" }), body: t("nt.recBody", { items: items(back.length) }) });
  }
}
/* Only one app can hold a phone. The terminal app can take it when Freight Commander has no transfer running on it. */
const busyWith = dev => state.transfers.some(j => j.devs.includes(dev) && ["running", "queued", "paused", "locked", "checking"].includes(j.status));
function toastInUse(devs) {
  const d = devs.find(k => k && state.inUse[k]);
  if (d) toast(t("tu.title", { device: DEVICES[d].name }));
  return !!d;
}
function takeDevice(dev) {
  state.connected[dev] = true;
  state.inUse[dev] = true;
  state.transfers.forEach(j => { if (j.devs.includes(dev) && j.status === "interrupted") j.status = "inuse"; });
  Object.values(state.panes).forEach(p => { if (deviceOf(p.root) === dev) { p.sel = new Set(); p.cursor = null; } });
  renderAll();
}
function releaseDevice(dev) {
  state.inUse[dev] = false;
  resumeInterrupted();
  renderAll();
  focusActiveList();
}
function lockDevice(dev) {
  state.locked[dev] = true;
  state.transfers.forEach(j => { if (j.devs.includes(dev) && ["running", "queued", "checking"].includes(j.status)) j.status = "locked"; });
  renderAll();
}
function unlockDevice(dev) {
  state.locked[dev] = false;
  state.transfers.forEach(j => { if (j.status === "locked" && runnable(j)) j.status = "queued"; });
  renderAll();
  focusActiveList();
}
function failJob(j) {
  j.status = "failed";
  const dev = j.devs[0];
  notify({
    title: t("nt.failTitle"),
    body: t("nt.failBody", { name: j.name, device: dev ? DEVICES[dev].name : "Mac" }),
    error: true,
    action: { label: t("nt.retry"), run: () => { if (j.status === "failed") { j.status = "queued"; renderTransfersIfChanged(true); } } }
  });
}
function showSpace(root, need, free) {
  const dev = deviceOf(root);
  $("#spTitle").textContent = t("sp.title", { device: DEVICES[dev].name });
  $("#spBody").textContent = t("sp.body", { need: fmtSize(need), free: fmtSize(free), storage: rootLabel(root) });
  openDialog($("#dlgSpace"), $("#dlgSpace [data-close]"));
}
function showLocation(loc) {
  if (!rootAvailable(loc.root) || !getNode(loc.root, loc.path) || state.phase !== "ready") return;
  navigate(state.active, loc.root, loc.path);
  focusActiveList();
}

/* ---------------- Notification banners ---------------- */
function notify({ title, body, action, error }) {
  const host = $("#notifs"), el = document.createElement("div");
  el.className = "notif" + (error ? " is-error" : "");
  el.setAttribute("role", error ? "alert" : "status");
  el.innerHTML = `<span class="mx-logo">${APP_GLYPH}</span><div class="od-field"><span class="nt-title">${esc(title)}</span><span class="nt-body">${esc(body)}</span>${action ? `<span class="nt-acts"><button type="button" class="btn" data-nt-act>${esc(action.label)}</button></span>` : ""}</div><button type="button" class="icon-btn" data-nt-close aria-label="${esc(t("nt.dismiss"))}" title="${esc(t("nt.dismiss"))}">${icon("x")}</button>`;
  let timer;
  const close = () => { clearTimeout(timer); if (!el.isConnected || el.classList.contains("out")) return; el.classList.add("out"); setTimeout(() => el.remove(), 180); };
  $("[data-nt-close]", el).addEventListener("click", close);
  if (action) $("[data-nt-act]", el).addEventListener("click", () => { close(); action.run(); });
  timer = setTimeout(close, 7000);
  el.addEventListener("mouseenter", () => clearTimeout(timer));
  el.addEventListener("mouseleave", () => { timer = setTimeout(close, 4000); });
  el.addEventListener("focusin", () => clearTimeout(timer));
  host.prepend(el);
  while (host.children.length > 3) host.lastElementChild.remove();
}

/* ---------------- First-launch welcome ---------------- */
let wlStep = 0, bootStarted = false;
function fillWelcome() {
  const sel = $("#wlLang");
  const sysName = (LANGS.find(l => l.code === sysLang()) || LANGS[0]).name;
  sel.innerHTML = `<option value="system">${esc(t("st.langSystem"))} (${esc(sysName)})</option>` + LANGS.map(l => `<option value="${l.code}" lang="${l.code}">${esc(l.name)}</option>`).join("");
  sel.value = state.langPref;
  $$("[data-wl]").forEach(sec => { sec.hidden = +sec.dataset.wl !== wlStep; });
  $("#dlgWelcome").setAttribute("aria-labelledby", "wlH" + wlStep);
  $("#wlStep").textContent = t("wl.step", { n: wlStep + 1, total: 4 });
  $$(".wl-dots i").forEach((d, i) => d.classList.toggle("on", i === wlStep));
  $("#wlBack").classList.toggle("wl-back-hidden", wlStep === 0);
  $("#wlBack").disabled = wlStep === 0;
  $("#wlNext").textContent = t(wlStep < 3 ? "wl.next" : "wl.start");
  $("#wlAuto").checked = state.autoOpen;
  renderAccess();
}
function openWelcome() {
  wlStep = 0;
  fillWelcome();
  openDialog($("#dlgWelcome"), $("#wlNext"));
}
function finishWelcome() {
  const d = $("#dlgWelcome");
  if (d.open) d.close();
  if (!bootStarted) { bootStarted = true; startWaiting(false); }
}
function bindWelcome() {
  const d = $("#dlgWelcome");
  $("#wlNext").addEventListener("click", () => { if (wlStep < 3) { wlStep++; fillWelcome(); $("#wlNext").focus(); } else finishWelcome(); });
  $("#wlBack").addEventListener("click", () => { if (wlStep > 0) { wlStep--; fillWelcome(); (wlStep === 0 ? $("#wlNext") : $("#wlBack")).focus(); } });
  $("#wlLang").addEventListener("change", e => { state.langPref = e.target.value; applyLang(); $("#wlLang").focus(); });
  $("#wlAuto").addEventListener("change", e => { state.autoOpen = e.target.checked; });
  d.addEventListener("cancel", e => { e.preventDefault(); finishWelcome(); });
}

/* ---------------- Get Info inspector ---------------- */
let inSig = "";
function mediaInfo(n) {
  const k = kindOf(n), seed = n.id * 7919;
  const pick = arr => arr[seed % arr.length];
  const camera = n.name.startsWith("PXL_") ? "Pixel 9 Pro" : /^\d{8}_\d{6}/.test(n.name) ? "Galaxy Tab S10 FE" : null;
  const dur = secs => { secs = Math.max(1, Math.round(secs)); const h = Math.floor(secs / 3600), m = Math.floor(secs % 3600 / 60), s2 = secs % 60; return h ? `${h}:${pad(m)}:${pad(s2)}` : `${m}:${pad(s2)}`; };
  if (k === "jpeg") { const d = camera ? pick([[4080, 3072], [3072, 4080], [4080, 3072]]) : pick([[1600, 1200], [1200, 1600], [1280, 960]]); return { w: d[0], h: d[1], camera }; }
  if (k === "png") return n.name.startsWith("Screenshot") ? { w: 1344, h: 2992 } : { w: 3840, h: 2160 };
  if (k === "video") { const d = camera ? pick([[3840, 2160], [1920, 1080], [2160, 3840]]) : [1920, 1080]; return { w: d[0], h: d[1], camera, duration: dur(n.size / (camera ? 6e6 : 2.2e6)), secs: Math.max(1, Math.round(n.size / (camera ? 6e6 : 2.2e6))) }; }
  if (k === "audio") return { duration: dur(n.size / (n.name.endsWith(".opus") ? 4e3 : 40e3)) };
  if (k === "pdf") return { pages: Math.max(1, Math.min(48, Math.round(n.size / 90e3))) };
  return {};
}
function waveform(n) {
  const r = rng(n.id + 17), bars = 40;
  let h = "";
  for (let i = 0; i < bars; i++) {
    const v = 0.2 + Math.abs(Math.sin(i / 3.1 + n.id)) * 0.55 + r() * 0.25;
    const bh = Math.round(v * 52);
    h += `<rect x="${i * 4.8}" y="${32 - bh / 2}" width="2.8" height="${bh}" rx="1.4" fill="currentColor"/>`;
  }
  return `<svg class="ip-wave" viewBox="0 0 192 64" role="img" aria-label="Audio waveform">${h}</svg>`;
}
function previewFor(n, info) {
  const k = kindOf(n);
  if (k === "video") {
    if (!vps.in) vps.in = newVp(n, deviceOf(state.panes[state.active].root));
    return `${vpMarkup("in", vps.in, info)}<p class="ip-note">${esc(t("in.sample"))}</p>`;
  }
  if ((k === "jpeg" || k === "png" || k === "video") && info.w) {
    const tall = info.h > info.w;
    return `<div class="ip-stage media${tall ? " tall" : ""}" style="--ip-ratio:${info.w} / ${info.h}">${icon(k === "video" ? "camera" : "photo", "ip-glyph")}${k === "video" ? `<span class="ip-play">${icon("play")}</span>` : ""}<span class="ip-chip">${k === "video" ? esc(info.duration) : `${info.w} × ${info.h}`}</span></div><p class="ip-note">${esc(t("in.sample"))}</p>`;
  }
  if (k === "audio") return `<div class="ip-stage">${waveform(n)}<span class="ip-chip">${esc(info.duration)}</span></div><p class="ip-note">${esc(t("in.sample"))}</p>`;
  return `<div class="ip-stage">${fileIcon(n)}</div>`;
}
function inspectorTarget() {
  const p = state.panes[state.active], folder = getNode(p.root, p.path);
  const nodes = folder ? [...p.sel].map(nm => child(folder, nm)).filter(Boolean) : [];
  const cur = p.cursor && p.sel.has(p.cursor) ? child(folder, p.cursor) : null;
  if (cur) { nodes.splice(nodes.indexOf(cur), 1); nodes.unshift(cur); }
  return { p, folder, nodes };
}
function renderInspector(force) {
  const el = $("#inspector");
  const show = !!state.inspector && state.phase === "ready";
  el.hidden = !show;
  const btn = $("#btnInspector");
  if (btn) btn.setAttribute("aria-pressed", String(!!state.inspector));
  if (!show) { inSig = ""; vps.in = null; return; }
  const { p, nodes } = inspectorTarget();
  const sig = [state.active, p.root, p.path.join("/"), nodes.map(n => `${n.id}:${n.name}:${sizeOf(n)}:${n.type === "folder" ? n.children.length : ""}`).join("|"), lang(), state.dual, JSON.stringify(otherDest(state.active))].join("#");
  if (!force && sig === inSig) return;
  inSig = sig;
  if (vps.in && !(nodes.length === 1 && vps.in.n === nodes[0])) vps.in = null;
  const ae = document.activeElement;
  const refocus = ae && el.contains(ae) ? ae.dataset.in : null;
  const head = `<div class="in-head od-row"><h2 id="inTitle" class="od-fill">${esc(t("in.title"))}</h2><button type="button" class="icon-btn" data-in="close" aria-label="${esc(t("in.close"))}" title="${esc(t("in.close"))}">${icon("x")}</button></div>`;
  const dev = deviceOf(p.root);
  const where = [dev ? DEVICES[dev].name : t("sb.mac")].concat(dev && DEVICES[dev].roots.length > 1 ? [rootLabel(p.root)] : []).concat(p.path.map((n, i) => dispName(p.root, i, n))).join(" › ");
  const dest = otherDest(state.active);
  const destName = dest ? folderLabel(dest.root, dest.path) : null;
  const row = (k, v) => v == null || v === "" ? "" : `<dt>${esc(t(k))}</dt><dd>${esc(v)}</dd>`;
  let body;
  if (!nodes.length) {
    body = `<div class="in-empty">${icon("info")}<strong>${esc(t("in.none"))}</strong><span>${esc(t("in.noneBody"))}</span></div>`;
  } else if (nodes.length > 1) {
    const total = nodes.reduce((a, n) => a + sizeOf(n), 0);
    const kinds = {};
    nodes.forEach(n => { const k = kindText(n); kinds[k] = (kinds[k] || 0) + 1; });
    const kindList = Object.entries(kinds).sort((a, b) => b[1] - a[1]).map(([k, c]) => `${fmtNum(c)} × ${k}`).join(", ");
    body = `<div class="ip-stage"><div class="ip-stack">${nodes.slice(0, 3).reverse().map(fileIcon).join("")}</div></div>
      <div><h3 class="in-name">${esc(t("in.multi", { items: items(nodes.length) }))}</h3><p class="in-sub">${esc(fmtSize(total))}</p></div>
      <section class="in-sec"><h3>${esc(t("in.general"))}</h3><dl class="in-dl">${row("in.kind", kindList)}${row("in.size", `${fmtSize(total)} (${t("in.bytes", { n: total })})`)}${row("in.where", where)}</dl></section>
      <div class="in-acts">${destName ? `<button type="button" class="btn" data-in="copy">${esc(t("ctx.copyTo", { dest: destName }))}</button>` : ""}</div>`;
  } else {
    const n = nodes[0], info = n.type === "file" ? mediaInfo(n) : {};
    const size = sizeOf(n);
    const media = [
      row("in.dims", info.w ? `${fmtNum(info.w)} × ${fmtNum(info.h)}` : null),
      row("in.duration", info.duration),
      row("in.pages", info.pages ? fmtNum(info.pages) : null),
      row("in.camera", info.camera)
    ].join("");
    body = `${previewFor(n, info)}
      <div><h3 class="in-name">${esc(dispName(p.root, p.path.length, n.name))}</h3><p class="in-sub">${esc(kindText(n))} · ${esc(fmtSize(size))}</p></div>
      <section class="in-sec"><h3>${esc(t("in.general"))}</h3><dl class="in-dl">
        ${row("in.kind", kindText(n))}
        ${row("in.size", `${fmtSize(size)} (${t("in.bytes", { n: size })})`)}
        ${n.type === "folder" ? row("in.contains", items(n.children.length)) : ""}
        ${row("in.where", where)}
        ${row("in.modified", fmtDate(n.mtime))}
        ${row("in.device", dev ? `${DEVICES[dev].name} — ${rootLabel(p.root)}` : t("sb.mac"))}
      </dl></section>
      ${media ? `<section class="in-sec"><h3>${esc(t("in.media"))}</h3><dl class="in-dl">${media}</dl></section>` : ""}
      <div class="in-acts">
        <button type="button" class="btn" data-in="look">${esc(t("ctx.look"))}</button>
        ${destName ? `<button type="button" class="btn" data-in="copy">${esc(t("ctx.copyTo", { dest: destName }))}</button>` : ""}
        <button type="button" class="btn" data-in="rename">${esc(t("ctx.rename"))}</button>
      </div>`;
  }
  el.innerHTML = head + body;
  vpPaint("in");
  if (refocus) { const f = el.querySelector(`[data-in="${refocus}"]`) || el.querySelector("[data-in]"); if (f) f.focus(); }
}
function toggleInspector(force) {
  if (state.phase !== "ready") return;
  const was = state.inspector;
  state.inspector = force ?? !state.inspector;
  renderInspector(true);
  if (state.inspector && !was && force) { const c = $('#inspector [data-in="close"]'); if (c && matchMedia("(max-width: 1024px)").matches) c.focus(); }
  if (!state.inspector) focusActiveList();
}
function bindInspector() {
  $("#btnInspector").addEventListener("click", () => toggleInspector());
  $("#inspector").addEventListener("click", e => {
    const b = e.target.closest("[data-in]");
    if (!b) return;
    const a = b.dataset.in;
    if (a === "close") toggleInspector(false);
    else if (a === "look") quickLook();
    else if (a === "copy") copyToOther("copy");
    else if (a === "rename") openNameDialog("rename");
  });
  $("#inspector").addEventListener("keydown", e => { if (e.key === "Escape" && matchMedia("(max-width: 1024px)").matches) { e.preventDefault(); toggleInspector(false); } });
}

/* ---------------- Init ---------------- */
buildPane("left");
buildPane("right");
bindSidebar();
bindToolbar();
bindMenus();
bindDialogs();
bindExtra();
bindWelcome();
bindInspector();
bindPlayer();
setSidebar(state.sidebarOpen);
applyTheme();
applyLang();
setPhase("waiting");
openWelcome();
setInterval(tick, 200);
setInterval(vpTick, 200);
setInterval(tickClock, 30000);
})();
