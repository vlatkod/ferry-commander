/* Freight Commander for Android — prototype logic. The camera, network, permissions and copies are simulated. */
(() => {
"use strict";
const LANGS = window.ANDROID_LANGS, TXT = window.ANDROID_TEXT;
const $ = (s, r = document) => r.querySelector(s);
const esc = s => String(s).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

/* ---------- Icons ---------- */
const P = {
  search: '<circle cx="10.500" cy="10.500" r="6"/><path d="m15 15 5 5"/>',
  sort: '<path d="M4 7h16M4 12h11M4 17h6"/>',
  folderPlus: '<path d="M3.5 7A1.5 1.5 0 0 1 5 5.500h4l2 2.500h8A1.500 1.500 0 0 1 20.500 9.500V17a1.500 1.500 0 0 1-1.500 1.500H5A1.500 1.500 0 0 1 3.500 17z"/><path d="M12 10.500v5M9.500 13h5"/>',
  more: '<g fill="currentColor" stroke="none"><circle cx="12" cy="5.500" r="1.700"/><circle cx="12" cy="12" r="1.700"/><circle cx="12" cy="18.500" r="1.700"/></g>',
  chev: '<path d="m9.500 6 6 6-6 6"/>',
  all: '<rect x="4" y="4" width="16" height="16" rx="2.500"/><path d="m8 12.500 3 3 5.500-6.500"/>',
  pen: '<path d="M5 19l1-4L16 5l3 3L9 18z"/>',
  copy: '<rect x="8.500" y="8.500" width="11" height="11" rx="2"/><path d="M15.500 5.500v-1h-11v11h1"/>',
  move: '<path d="M4 12h15M13 6l6 6-6 6"/>',
  trash: '<path d="M4.500 7h15M9 7V4.500h6V7M6.500 7l1 13h9l1-13"/>',
  open: '<path d="M10 5H5v14h14v-5M13.500 5H19v5.500M19 5l-8 8"/>',
  doc: '<path d="M7 3.500h7l4 4V20a.500.500 0 0 1-.500.500H7a.500.500 0 0 1-.500-.500V4z"/><path d="M14 3.500V8h4"/>',
  play: '<path d="M8.500 6v12l9.500-6z"/>',
  music: '<path d="M9 17.500V6l10-2v11.500"/><circle cx="6.500" cy="17.500" r="2.500"/><circle cx="16.500" cy="15.500" r="2.500"/>',
  box: '<path d="M4.500 8.500h15V19h-15zM3.500 5h17v3.500h-17zM10 12h4"/>',
  sd: '<path d="M7 3.500h7l4 4V20H6V4.500z"/><path d="M9.500 7v2.500M12.500 7v2.500"/>',
  phone: '<rect x="7" y="3" width="10" height="18" rx="2.200"/><path d="M11 18h2"/>',
  download: '<path d="M12 4v11M7.500 10.500 12 15l4.500-4.500M5 19.500h14"/>',
  shot: '<path d="M5 9V5h4M15 5h4v4M19 15v4h-4M9 19H5v-4"/>',
  back: '<path d="M20 12H5M11 6l-6 6 6 6"/>',
  x: '<path d="M6 6l12 12M18 6 6 18"/>',
  gear: '<circle cx="12" cy="12" r="3.2"/><path d="M12 3v2.6M12 18.4V21M3 12h2.6M18.4 12H21M5.6 5.6l1.9 1.9M16.5 16.5l1.9 1.9M18.4 5.6l-1.9 1.9M7.5 16.5l-1.9 1.9"/>',
  mac: '<rect x="4" y="5" width="16" height="11" rx="1.8"/><path d="M2 19h20"/>',
  qr: '<rect x="4" y="4" width="6" height="6" rx="1"/><rect x="14" y="4" width="6" height="6" rx="1"/><rect x="4" y="14" width="6" height="6" rx="1"/><path d="M14 14h2.5v2.5M20 14v0M20 17.5V20h-3M14 20v0"/>',
  folder: '<path d="M3.5 7A1.5 1.5 0 0 1 5 5.5h4l2 2.5h8A1.5 1.5 0 0 1 20.5 9.5V17a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 17z"/>',
  photo: '<rect x="3.5" y="5" width="17" height="14" rx="2"/><circle cx="9" cy="10" r="1.6"/><path d="m4.5 17 5-4.5 4 3.5 2.5-2 4 3.5"/>',
  lock: '<rect x="5.5" y="10.5" width="13" height="9.5" rx="2"/><path d="M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5"/>',
  camera: '<rect x="3" y="7" width="18" height="13" rx="2.5"/><path d="M8.5 7 10 4.5h4L15.5 7"/><circle cx="12" cy="13.5" r="3.5"/>',
  wifi: '<path d="M3 9.5a13 13 0 0 1 18 0M6.3 13a8.2 8.2 0 0 1 11.4 0M9.5 16.4a3.6 3.6 0 0 1 5 0"/><circle cx="12" cy="19" r=".8" fill="currentColor"/>',
  wifiOff: '<path d="M4 4l16 16M3 9.5a13 13 0 0 1 4.5-2.8M11 6a13 13 0 0 1 10 3.5M6.3 13a8.2 8.2 0 0 1 4.2-2.2M9.5 16.4a3.6 3.6 0 0 1 5 0"/>',
  bell: '<path d="M6 16.5V11a6 6 0 0 1 12 0v5.5l1.5 1.5h-15zM10 20.5h4"/>',
  clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7v5.2l3.5 2"/>',
  bolt: '<path d="M13 3 5.5 13.5H11L10 21l7.5-10.5H12z"/>',
  bt: '<path d="m7 8 10 8-5 4V4l5 4-10 8"/>',
  torch: '<path d="M8 3h8v4l-2 3v11h-4V10L8 7zM8 7h8"/>',
  check: '<path d="M5 12.5 9.5 17 19 7"/>',
  globe: '<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c5 5.5 5 11.500 0 17M12 3.5c-5 5.500-5 11.500 0 17"/>',
  theme: '<circle cx="12" cy="12" r="8.500"/><path d="M12 3.500v17a8.500 8.500 0 0 0 0-17z" fill="currentColor"/>',
  help: '<circle cx="12" cy="12" r="8.500"/><path d="M9.600 9.700a2.500 2.500 0 1 1 3.600 2.300c-.800.400-1.200.900-1.200 1.800M12 16.700v.100"/>',
  flag: '<path d="M6 21V4.500h11.500L15 8.700l2.500 4.300H6"/>',
  code: '<path d="m8.500 7.500-5 4.500 5 4.500M15.500 7.500l5 4.500-5 4.500"/>',
  shield: '<path d="M12 3.500 5.500 6v5.500c0 4.200 2.700 7.400 6.500 9 3.800-1.600 6.500-4.800 6.500-9V6z"/>',
  eye: '<path d="M2.800 12S6 6 12 6s9.200 6 9.200 6-3.200 6-9.200 6-9.200-6-9.200-6z"/><circle cx="12" cy="12" r="2.700"/>',
  info: '<circle cx="12" cy="12" r="8.500"/><path d="M12 11v5.500M12 7.700v.100"/>',
  sim: '<path d="M4 8h9M17 8h3M4 16h3M11 16h9"/><circle cx="15" cy="8" r="2"/><circle cx="9" cy="16" r="2"/>'
};
const icon = (n, cls = "") => `<svg class="od-icon ${cls}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${P[n]}</svg>`;
const GLYPH = '<svg class="od-icon" viewBox="0 0 21 18" fill="currentColor" aria-hidden="true"><path d="M1.200 9.200H13L14 7.300H19.600Q20.200 7.300 20 7.900L18.300 12.200Q18 13 17.200 13H4Q3.200 13 2.850 12.300Z"/><path d="M2.700 9.600V5.600Q2.700 5 3.300 5H3.700V2.600Q3.700 2.200 4.100 2.200H5.200Q5.600 2.200 5.600 2.600V3.700H6.500Q6.900 3.700 7 4.100L7.250 5Q7.700 5.100 7.700 5.600V9.600Z"/><path d="M8.800 4.800H10.900L12.300 6.200V8.200H8.800Z"/><path d="M1.700 15.500Q3.900 17 6.100 15.500T10.500 15.500T14.900 15.500T19.300 15.500" fill="none" stroke="currentColor" stroke-width="1.300" stroke-linecap="round"/></svg>';
const QR = "M0 0h1v1h-1zM1 0h1v1h-1zM2 0h1v1h-1zM3 0h1v1h-1zM4 0h1v1h-1zM5 0h1v1h-1zM6 0h1v1h-1zM10 0h1v1h-1zM13 0h1v1h-1zM15 0h1v1h-1zM16 0h1v1h-1zM20 0h1v1h-1zM22 0h1v1h-1zM23 0h1v1h-1zM24 0h1v1h-1zM25 0h1v1h-1zM26 0h1v1h-1zM27 0h1v1h-1zM28 0h1v1h-1zM0 1h1v1h-1zM6 1h1v1h-1zM9 1h1v1h-1zM11 1h1v1h-1zM13 1h1v1h-1zM14 1h1v1h-1zM15 1h1v1h-1zM17 1h1v1h-1zM19 1h1v1h-1zM20 1h1v1h-1zM22 1h1v1h-1zM28 1h1v1h-1zM0 2h1v1h-1zM2 2h1v1h-1zM3 2h1v1h-1zM4 2h1v1h-1zM6 2h1v1h-1zM8 2h1v1h-1zM10 2h1v1h-1zM12 2h1v1h-1zM16 2h1v1h-1zM17 2h1v1h-1zM20 2h1v1h-1zM22 2h1v1h-1zM24 2h1v1h-1zM25 2h1v1h-1zM26 2h1v1h-1zM28 2h1v1h-1zM0 3h1v1h-1zM2 3h1v1h-1zM3 3h1v1h-1zM4 3h1v1h-1zM6 3h1v1h-1zM9 3h1v1h-1zM12 3h1v1h-1zM15 3h1v1h-1zM17 3h1v1h-1zM19 3h1v1h-1zM22 3h1v1h-1zM24 3h1v1h-1zM25 3h1v1h-1zM26 3h1v1h-1zM28 3h1v1h-1zM0 4h1v1h-1zM2 4h1v1h-1zM3 4h1v1h-1zM4 4h1v1h-1zM6 4h1v1h-1zM9 4h1v1h-1zM10 4h1v1h-1zM12 4h1v1h-1zM13 4h1v1h-1zM15 4h1v1h-1zM19 4h1v1h-1zM22 4h1v1h-1zM24 4h1v1h-1zM25 4h1v1h-1zM26 4h1v1h-1zM28 4h1v1h-1zM0 5h1v1h-1zM6 5h1v1h-1zM10 5h1v1h-1zM11 5h1v1h-1zM13 5h1v1h-1zM15 5h1v1h-1zM16 5h1v1h-1zM19 5h1v1h-1zM20 5h1v1h-1zM22 5h1v1h-1zM28 5h1v1h-1zM0 6h1v1h-1zM1 6h1v1h-1zM2 6h1v1h-1zM3 6h1v1h-1zM4 6h1v1h-1zM5 6h1v1h-1zM6 6h1v1h-1zM8 6h1v1h-1zM10 6h1v1h-1zM12 6h1v1h-1zM14 6h1v1h-1zM16 6h1v1h-1zM18 6h1v1h-1zM20 6h1v1h-1zM22 6h1v1h-1zM23 6h1v1h-1zM24 6h1v1h-1zM25 6h1v1h-1zM26 6h1v1h-1zM27 6h1v1h-1zM28 6h1v1h-1zM8 7h1v1h-1zM12 7h1v1h-1zM15 7h1v1h-1zM18 7h1v1h-1zM19 7h1v1h-1zM0 8h1v1h-1zM1 8h1v1h-1zM2 8h1v1h-1zM4 8h1v1h-1zM5 8h1v1h-1zM6 8h1v1h-1zM7 8h1v1h-1zM8 8h1v1h-1zM11 8h1v1h-1zM13 8h1v1h-1zM20 8h1v1h-1zM21 8h1v1h-1zM22 8h1v1h-1zM26 8h1v1h-1zM0 9h1v1h-1zM3 9h1v1h-1zM5 9h1v1h-1zM9 9h1v1h-1zM11 9h1v1h-1zM12 9h1v1h-1zM13 9h1v1h-1zM14 9h1v1h-1zM15 9h1v1h-1zM16 9h1v1h-1zM17 9h1v1h-1zM18 9h1v1h-1zM19 9h1v1h-1zM20 9h1v1h-1zM25 9h1v1h-1zM26 9h1v1h-1zM28 9h1v1h-1zM0 10h1v1h-1zM2 10h1v1h-1zM3 10h1v1h-1zM5 10h1v1h-1zM6 10h1v1h-1zM7 10h1v1h-1zM8 10h1v1h-1zM10 10h1v1h-1zM12 10h1v1h-1zM16 10h1v1h-1zM18 10h1v1h-1zM22 10h1v1h-1zM23 10h1v1h-1zM24 10h1v1h-1zM26 10h1v1h-1zM1 11h1v1h-1zM2 11h1v1h-1zM7 11h1v1h-1zM8 11h1v1h-1zM9 11h1v1h-1zM10 11h1v1h-1zM14 11h1v1h-1zM15 11h1v1h-1zM17 11h1v1h-1zM18 11h1v1h-1zM19 11h1v1h-1zM20 11h1v1h-1zM24 11h1v1h-1zM27 11h1v1h-1zM0 12h1v1h-1zM1 12h1v1h-1zM6 12h1v1h-1zM7 12h1v1h-1zM10 12h1v1h-1zM15 12h1v1h-1zM19 12h1v1h-1zM20 12h1v1h-1zM21 12h1v1h-1zM23 12h1v1h-1zM28 12h1v1h-1zM0 13h1v1h-1zM4 13h1v1h-1zM5 13h1v1h-1zM7 13h1v1h-1zM9 13h1v1h-1zM10 13h1v1h-1zM13 13h1v1h-1zM15 13h1v1h-1zM16 13h1v1h-1zM18 13h1v1h-1zM19 13h1v1h-1zM20 13h1v1h-1zM21 13h1v1h-1zM23 13h1v1h-1zM25 13h1v1h-1zM26 13h1v1h-1zM0 14h1v1h-1zM1 14h1v1h-1zM3 14h1v1h-1zM4 14h1v1h-1zM6 14h1v1h-1zM8 14h1v1h-1zM10 14h1v1h-1zM11 14h1v1h-1zM12 14h1v1h-1zM13 14h1v1h-1zM15 14h1v1h-1zM18 14h1v1h-1zM20 14h1v1h-1zM28 14h1v1h-1zM0 15h1v1h-1zM2 15h1v1h-1zM3 15h1v1h-1zM7 15h1v1h-1zM8 15h1v1h-1zM12 15h1v1h-1zM13 15h1v1h-1zM14 15h1v1h-1zM15 15h1v1h-1zM17 15h1v1h-1zM20 15h1v1h-1zM23 15h1v1h-1zM25 15h1v1h-1zM1 16h1v1h-1zM2 16h1v1h-1zM5 16h1v1h-1zM6 16h1v1h-1zM7 16h1v1h-1zM9 16h1v1h-1zM10 16h1v1h-1zM13 16h1v1h-1zM15 16h1v1h-1zM20 16h1v1h-1zM24 16h1v1h-1zM27 16h1v1h-1zM28 16h1v1h-1zM1 17h1v1h-1zM3 17h1v1h-1zM8 17h1v1h-1zM9 17h1v1h-1zM10 17h1v1h-1zM14 17h1v1h-1zM15 17h1v1h-1zM17 17h1v1h-1zM19 17h1v1h-1zM20 17h1v1h-1zM21 17h1v1h-1zM23 17h1v1h-1zM25 17h1v1h-1zM26 17h1v1h-1zM27 17h1v1h-1zM28 17h1v1h-1zM0 18h1v1h-1zM2 18h1v1h-1zM3 18h1v1h-1zM4 18h1v1h-1zM5 18h1v1h-1zM6 18h1v1h-1zM7 18h1v1h-1zM8 18h1v1h-1zM10 18h1v1h-1zM14 18h1v1h-1zM16 18h1v1h-1zM19 18h1v1h-1zM22 18h1v1h-1zM23 18h1v1h-1zM26 18h1v1h-1zM27 18h1v1h-1zM1 19h1v1h-1zM7 19h1v1h-1zM8 19h1v1h-1zM9 19h1v1h-1zM11 19h1v1h-1zM13 19h1v1h-1zM14 19h1v1h-1zM16 19h1v1h-1zM18 19h1v1h-1zM20 19h1v1h-1zM24 19h1v1h-1zM25 19h1v1h-1zM28 19h1v1h-1zM0 20h1v1h-1zM2 20h1v1h-1zM4 20h1v1h-1zM5 20h1v1h-1zM6 20h1v1h-1zM7 20h1v1h-1zM8 20h1v1h-1zM13 20h1v1h-1zM15 20h1v1h-1zM17 20h1v1h-1zM19 20h1v1h-1zM20 20h1v1h-1zM21 20h1v1h-1zM22 20h1v1h-1zM23 20h1v1h-1zM24 20h1v1h-1zM25 20h1v1h-1zM8 21h1v1h-1zM11 21h1v1h-1zM13 21h1v1h-1zM15 21h1v1h-1zM16 21h1v1h-1zM17 21h1v1h-1zM18 21h1v1h-1zM20 21h1v1h-1zM24 21h1v1h-1zM27 21h1v1h-1zM28 21h1v1h-1zM0 22h1v1h-1zM1 22h1v1h-1zM2 22h1v1h-1zM3 22h1v1h-1zM4 22h1v1h-1zM5 22h1v1h-1zM6 22h1v1h-1zM8 22h1v1h-1zM9 22h1v1h-1zM10 22h1v1h-1zM11 22h1v1h-1zM12 22h1v1h-1zM13 22h1v1h-1zM15 22h1v1h-1zM16 22h1v1h-1zM19 22h1v1h-1zM20 22h1v1h-1zM22 22h1v1h-1zM24 22h1v1h-1zM25 22h1v1h-1zM0 23h1v1h-1zM6 23h1v1h-1zM8 23h1v1h-1zM13 23h1v1h-1zM14 23h1v1h-1zM17 23h1v1h-1zM19 23h1v1h-1zM20 23h1v1h-1zM24 23h1v1h-1zM25 23h1v1h-1zM27 23h1v1h-1zM0 24h1v1h-1zM2 24h1v1h-1zM3 24h1v1h-1zM4 24h1v1h-1zM6 24h1v1h-1zM8 24h1v1h-1zM10 24h1v1h-1zM11 24h1v1h-1zM13 24h1v1h-1zM14 24h1v1h-1zM17 24h1v1h-1zM19 24h1v1h-1zM20 24h1v1h-1zM21 24h1v1h-1zM22 24h1v1h-1zM23 24h1v1h-1zM24 24h1v1h-1zM26 24h1v1h-1zM27 24h1v1h-1zM28 24h1v1h-1zM0 25h1v1h-1zM2 25h1v1h-1zM3 25h1v1h-1zM4 25h1v1h-1zM6 25h1v1h-1zM10 25h1v1h-1zM13 25h1v1h-1zM17 25h1v1h-1zM20 25h1v1h-1zM21 25h1v1h-1zM24 25h1v1h-1zM25 25h1v1h-1zM27 25h1v1h-1zM28 25h1v1h-1zM0 26h1v1h-1zM2 26h1v1h-1zM3 26h1v1h-1zM4 26h1v1h-1zM6 26h1v1h-1zM8 26h1v1h-1zM14 26h1v1h-1zM16 26h1v1h-1zM17 26h1v1h-1zM18 26h1v1h-1zM19 26h1v1h-1zM20 26h1v1h-1zM21 26h1v1h-1zM22 26h1v1h-1zM23 26h1v1h-1zM24 26h1v1h-1zM28 26h1v1h-1zM0 27h1v1h-1zM6 27h1v1h-1zM8 27h1v1h-1zM9 27h1v1h-1zM10 27h1v1h-1zM11 27h1v1h-1zM12 27h1v1h-1zM13 27h1v1h-1zM14 27h1v1h-1zM16 27h1v1h-1zM22 27h1v1h-1zM23 27h1v1h-1zM24 27h1v1h-1zM25 27h1v1h-1zM27 27h1v1h-1zM28 27h1v1h-1zM0 28h1v1h-1zM1 28h1v1h-1zM2 28h1v1h-1zM3 28h1v1h-1zM4 28h1v1h-1zM5 28h1v1h-1zM6 28h1v1h-1zM8 28h1v1h-1zM9 28h1v1h-1zM11 28h1v1h-1zM13 28h1v1h-1zM15 28h1v1h-1zM16 28h1v1h-1zM17 28h1v1h-1zM19 28h1v1h-1zM20 28h1v1h-1zM23 28h1v1h-1zM24 28h1v1h-1zM28 28h1v1h-1z";

/* ---------- Sample files on the phone ---------- */
let fid = 0;
function two(n) { return String(n).padStart(2, "0"); }
function ago(days, h = 12, m = 0, s = 0) { const d = new Date(2026, 11, 21, h, m, s); d.setDate(d.getDate() - days); return d; }
function file(name, bytes, mtime = ago(40)) { return { id: ++fid, name, bytes, mtime }; }
/* kids can be a function: a very large folder is only made when someone opens it. */
function dir(name, kids = [], mtime = ago(60), count = 0) { return { id: ++fid, name, dir: true, kids, mtime, count }; }
function roll(n, perDay, seed, prefix = "PXL_", ext = ".jpg", clip = 150e6) {
  let x = seed;
  const r = () => { x = (x * 9301 + 49297) % 233280; return x / 233280; };
  return Array.from({ length: n }, (_, i) => {
    const d = ago(Math.floor(i / perDay), 8 + Math.floor(r() * 13), Math.floor(r() * 60), Math.floor(r() * 60)), v = ext === ".jpg" && i % 9 === 4;
    return file(`${prefix}${d.getFullYear()}${two(d.getMonth() + 1)}${two(d.getDate())}_${two(d.getHours())}${two(d.getMinutes())}${two(d.getSeconds())}${v ? ".mp4" : ext}`, v ? (0.4 + r() * 1.2) * clip : (2 + r() * 2.8) * 1e6, d);
  });
}
function sampleTree() {
  return {
    int: dir("int", [
      dir("Android", [dir("media", [], ago(1))], ago(1)),
      dir("Backups", [file("old-phone-backup-2025.zip", 5.2e9, ago(430)), file("offline-map-austria.obf", 1.4e9, ago(240))], ago(240)),
      dir("DCIM", [dir(".thumbnails", Array.from({ length: 12 }, (_, i) => file(`${1000 + i * 7}.jpg`, 24e3 + i * 900, ago(3 + i))), ago(3)), dir("Camera", roll(74, 3, 7), ago(0, 18))], ago(0)),
      dir("Documents", [dir("Scans", Array.from({ length: 24 }, (_, i) => file(`Scan ${two(i + 1)}.pdf`, 1.4e6 + i * 9e4, ago(30 + i * 6))), ago(30)), file("Resume_2026.pdf", 312e3, ago(48)), file("Tax return 2025.pdf", 1.8e6, ago(220)), file("Reading list.docx", 48e3, ago(5))], ago(5)),
      dir("Download", [file("Invoice_2026-11.pdf", 228e3, ago(19, 10, 2)), file("photos-export.zip", 812e6, ago(4, 22, 11)), file("Train tickets Vienna–Munich.pdf", 156e3, ago(1, 8, 20)), file("Concert in Athens.mkv", 1.3e9, ago(26, 23, 5)), file("game-installer-2.4.apk", 940e6, ago(75))], ago(1)),
      dir("Movies", [], ago(200)),
      dir("Music", [file("Bonobo — Kerala.mp3", 9.4e6, ago(120)), file("Nils Frahm — Says.mp3", 18.6e6, ago(90)), file("Ólafur Arnalds — saman.mp3", 7.9e6, ago(90))], ago(90)),
      dir("Pictures", [dir("All photos", () => roll(10000, 9, 23, "PXL_", ".jpg", 16e6), ago(0), 10000), dir("Screenshots", roll(14, 1, 3, "Screenshot_", ".png"), ago(0))], ago(0)),
      dir("Recordings", [file("Recording 2026-12-03 09-14.m4a", 12.2e6, ago(17, 9, 14))], ago(17)),
      file(".nomedia", 0, ago(300))
    ], ago(0)),
    sd: dir("sd", [
      dir("Movies", [file("Holiday 2026.mp4", 2.4e9, ago(130)), file("Road trip.mp4", 2.7e9, ago(395))], ago(130)),
      dir("Backups", [file("notes-backup-2026-11.zip", 64e6, ago(28))], ago(28))
    ], ago(28))
  };
}
const CAP = { int: 256e9, sd: 256e9 };
const freshFiles = () => ({ tree: sampleTree(), used: { int: 122e9, sd: 16e9 }, path: null, base: 1, q: null, sel: null, clip: null, job: null, sort: null,
  load: null, seen: new Set(), thumbs: new Set(), fresh: new Set(), scroll: {}, ver: 0, cache: null, slow: false, sd: true, full: false });

/* ---------- State ---------- */
const MAC = "Studio Mac";
const fresh = () => ({
  screen: "welcome", stack: [], access: "none", refused: false, perms: {}, name: "Pixel 9 Pro", hidden: false, setScroll: 0, mac: null, near: true,
  session: null, charging: false, shade: false, torch: false, bt: true, digits: "", accessFrom: "welcome",
  sim: { expired: false, blocked: false, deny: false }, f: freshFiles()
});
let S = fresh();
const pref = { lang: "system", theme: "system" };
const sysLang = () => { const c = (navigator.language || "en").slice(0, 2); return LANGS.some(l => l.code === c) ? c : "en"; };
const lang = () => pref.lang === "system" ? sysLang() : pref.lang;
function t(key, vars = {}) {
  const row = TXT[key];
  const text = row[LANGS.findIndex(l => l.code === lang())] || row[0];
  return text.replace(/\{(\w+)\}/g, (m, k) => k in vars ? vars[k] : m);
}
const T = (key, vars) => esc(t(key, { mac: MAC, phone: S.name, ...vars }));
const num = n => new Intl.NumberFormat(lang()).format(n);
const size = b => { const g = b >= 1e9; return new Intl.NumberFormat(lang(), { style: "unit", unit: g ? "gigabyte" : "megabyte", unitDisplay: "short", maximumFractionDigits: g ? 1 : 0 }).format(b / (g ? 1e9 : 1e6)); };

/* ---------- Building blocks ---------- */
const btn = (act, key, cls = "") => `<button type="button" class="b ${cls}" data-act="${act}">${T(key)}</button>`;
const bar = (title, o = {}) => `<header class="bar">${o.back === false ? "" : `<button type="button" class="ib" data-act="back" aria-label="${T("back")}">${icon("back", "flip")}</button>`}<h1 tabindex="-1">${title}</h1>${o.end || ""}</header>`;
/* foot holds the buttons of a screen, below it can be the tabs or a file action bar */
const screen = (head, main, foot = "", cls = "pad", below = "") => `<div class="od-screen">${head}<div class="od-scroll"><div class="main ${cls}" style="min-height:100%">${main}</div></div><div>${foot ? `<footer class="foot">${foot}</footer>` : ""}${below}</div></div>`;
const numbered = keys => `<ol class="points">${keys.map((k, i) => `<li><span class="num">${num(i + 1)}</span><span>${T(k)}</span></li>`).join("")}</ol>`;
const problem = (ic, title, body, extra, foot) => screen(bar("", {}), `<span class="badge warn">${icon(ic)}</span><h2 class="big" tabindex="-1" data-title>${T(title)}</h2>${body ? `<p class="sub">${T(body)}</p>` : ""}${extra}`, foot);
const accessName = () => t({ all: "acAll", media: "acMedia", none: "acNone" }[S.access]);

/* The Mac, the phone and the cord between them. The cord fills as the copy moves. */
function linkArt() {
  const j = S.session.job, toMac = j && j.dir === "to";
  const d = toMac ? "M803 440V315A111.5 111.5 0 0 0 580 315V684.5A137.5 137.5 0 0 1 305 684.5V590" : "M305 590V684.5A137.5 137.5 0 0 0 580 684.5V315A111.5 111.5 0 0 1 803 315V440";
  return `<svg class="link ${S.session.lost ? "is-lost" : ""}" viewBox="70 170 870 700" aria-hidden="true"><path class="way" d="${d}"/><path class="cord" id="cord" d="${d}" pathLength="100" stroke-dasharray="100 200" stroke-dashoffset="0"/><rect class="dev" x="156" y="282" width="298" height="224" rx="40"/><path class="base" d="M118 560H492"/><rect class="dev" x="706" y="420" width="194" height="422" rx="52"/></svg>`;
}

/* ---------- Screens ---------- */
const SCREENS = {
  welcome: () => screen("<span></span>", `<div class="center"><img class="mark" src="icon/freight-commander-icon.svg" width="88" height="88" alt=""><h1 class="big" tabindex="-1" data-title>${T("wTitle")}</h1><p class="sub">${T("wBody")}</p><p class="sub small">${T("wFree")}</p></div>`, btn("start", "wStart", "fill")),
  access: () => screen(bar(""), `<span class="badge ${S.refused ? "warn" : ""}">${icon(S.refused ? "lock" : "folder")}</span><h2 class="big" tabindex="-1" data-title>${T(S.refused ? "aNoTitle" : "aTitle")}</h2><p class="sub">${T(S.refused ? "aNoBody" : "aBody")}</p><ul class="points"><li>${icon("check")}<span>${T("aAll")}</span></li><li>${icon("check")}<span>${T("aMedia")}</span></li><li class="no">${icon("lock")}<span>${T("aNot")}</span></li></ul>`, btn("sysall", "aOpen", "fill") + btn("photos", "aPhotos")),
  sysall: () => screen(bar(T("sysAll")), `<p class="sys-tag">${T("sysSim")}</p><div class="row" style="background:none;padding-inline:8px"><img src="icon/freight-commander-icon.svg" width="44" height="44" alt=""><span class="od-field"><span class="t">Freight Commander</span><span class="d">1.1</span></span></div><button type="button" class="row" role="switch" aria-checked="${S.access === "all"}" data-act="allswitch"><span class="t grow">${T("sysAllow")}</span><span class="sw"></span></button><p class="sub small" style="padding-inline:8px">${T("sysNote")}</p>`, "", ""),
  home: () => {
    const gear = `<button type="button" class="ib" data-act="settings" aria-label="${T("settings")}">${icon("gear")}</button>`;
    const warn = S.access === "none" ? `<div class="note">${icon("lock")}<span class="grow">${T("hAccess")}</span>${btn("access", "hFix")}</div>` : "";
    if (!S.mac) return screen(bar(T("hTitle"), { back: false, end: gear }), `${warn}<div class="center" style="padding-inline:8px"><span class="badge">${icon("mac")}</span><h2 class="big">${T("hNone")}</h2><p class="sub">${T("hNoneBody")}</p></div>`, btn("scan", "hScan", "fill"), "", tabs("home"));
    const on = !!S.session;
    const row = on
      ? `<button type="button" class="row" data-act="session">${icon("mac")}<span class="od-field grow"><span class="t">${esc(MAC)}</span><span class="d on">${T(S.session.lost ? "seLost" : "seOn")}</span></span></button>`
      : `<div class="row">${icon("mac")}<span class="od-field grow"><span class="t">${esc(MAC)}</span><span class="d">${T(S.near ? "hNear" : "hAway")}</span></span><button type="button" class="b ${S.near ? "fill" : "line"}" data-act="connect" aria-label="${T("hConnect")}: ${esc(MAC)}">${T("hConnect")}</button></div>`;
    return screen(bar(T("hTitle"), { back: false, end: gear }), `${warn}<div class="list">${row}</div>`, on ? "" : btn("scan", "hScan", "tone"), "", tabs("home"));
  },
  scan: () => `<div class="cam"><header class="bar"><button type="button" class="ib" data-act="back" aria-label="${T("close")}">${icon("x")}</button><h1 tabindex="-1" data-title>${T("scTitle")}</h1></header><div class="cam-view"><div class="cam-mac" aria-hidden="true"><svg viewBox="-3 -3 35 35" shape-rendering="crispEdges"><rect x="-3" y="-3" width="35" height="35" fill="#fff"/><path d="${QR}" fill="#0d1b3a"/></svg></div><svg class="cam-frame ${S.hit ? "hit" : ""}" viewBox="0 0 100 100" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M3 22V11a8 8 0 0 1 8-8h11M78 3h11a8 8 0 0 1 8 8v11M97 78v11a8 8 0 0 1-8 8H78M22 97H11a8 8 0 0 1-8-8V78"/></svg></div><p class="cam-text" aria-live="polite">${T(S.hit ? "scFound" : "scHint")}</p><footer class="foot">${btn("address", "scCant")}</footer></div>`,
  camoff: () => problem("camera", "scCant", "scCamOff", "", btn("address", "scType", "fill") + btn("camagain", "scCamOn")),
  localoff: () => problem("wifiOff", "lcTitle", "lcBody", "", btn("localagain", "qAllow", "fill")),
  address: () => screen(bar(""), `<h2 class="big" tabindex="-1" data-title>${T("adTitle")}</h2><p class="sub">${T("adBody")}</p><div class="fld"><label for="addr">${T("adLabel")}</label><input id="addr" inputmode="decimal" autocomplete="off" spellcheck="false" dir="ltr" value="${esc(S.addr || "")}" aria-describedby="addrHelp addrErr"><span class="sub small" id="addrHelp">${T("adHelp")}</span><span class="err" id="addrErr" role="alert" hidden>${T("adErr")}</span></div>`, btn("sendaddr", "cont", "fill")),
  digits: () => screen(bar(""), `<h2 class="big" tabindex="-1" data-title>${T("dgTitle")}</h2><p class="digits" dir="ltr">${S.digits.slice(0, 3)} ${S.digits.slice(3)}</p><p class="sub">${T("dgBody")}</p>`, btn("match", "dgYes", "fill") + btn("home", "dgNo", "bad")),
  approve: () => screen(bar(""), `<span class="badge">${icon("mac")}</span><h2 class="big" tabindex="-1" data-title>${T("apTitle")}</h2><p class="sub">${T("apBody")}</p><p class="wait"><span class="spin" aria-hidden="true"></span><span>${esc(MAC)}</span></p>`),
  connecting: () => screen(bar(""), `<div class="center"><span class="spin" aria-hidden="true" style="width:40px;height:40px"></span><h2 class="big" tabindex="-1" data-title>${T("coTitle")}</h2></div>`),
  expired: () => problem("clock", "exTitle", "exBody", "", btn("scan", "exAgain", "fill")),
  blocked: () => problem("wifiOff", "blTitle", "blBody", numbered(["bl1", "bl2", "bl3"]), btn("home", "close", "fill")),
  denied: () => problem("lock", "dnTitle", "dnBody", "", btn("scan", "exAgain", "fill") + btn("home", "close")),
  notfound: () => problem("wifiOff", "nfTitle", "", numbered(["nf1", "nf2", "nf3"]), btn("connect", "retry", "fill") + btn("scan", "hScan")),
  session: () => {
    const s = S.session, j = s.job, live = j && j.st === "run";
    const head = s.lost && live ? [T("sePause"), T("sePauseBody")] : s.lost ? [T("seLost"), ""]
      : !j ? [T("seIdle"), T("seIdleBody")]
      : j.st === "check" ? [T("seCheck"), ""]
      : j.st === "done" ? [T("seDone"), T("seSum", { total: num(j.total), size: size(j.size) })]
      : [T(j.dir === "to" ? "seTo" : "seFrom"), ""];
    const job = live ? `<div class="job"><div class="prog" role="progressbar" aria-valuemin="0" aria-valuemax="100" id="jBar"><i></i></div><p class="num-line" id="jCount"></p><p class="sub small num-line" id="jSpeed"></p><p class="sub small od-truncate" id="jFile" dir="ltr" style="text-align:start"></p></div>` : "";
    const tip = S.charging ? `<p class="note calm">${icon("bolt")}<span>${T("seCharging")}</span></p>` : live ? `<p class="note">${icon("bolt")}<span>${T("seTip")}</span></p>` : "";
    return screen(bar(esc(MAC)), `${linkArt()}<div class="state" aria-live="polite"><h2>${head[0]}</h2>${head[1] ? `<p class="sub">${head[1]}</p>` : ""}</div>${job}${tip}<span class="grow"></span><button type="button" class="row" data-act="access">${icon(S.access === "media" ? "photo" : S.access === "none" ? "lock" : "folder")}<span class="od-field grow"><span class="d">${T("seSees")}</span><span class="t">${esc(accessName())}</span></span></button>`, btn("stop", "seStop", "line"));
  },
  sysperm: () => {
    const sw = (perm, key) => `<button type="button" class="row" role="switch" aria-checked="${S.perms[perm] === true}" data-act="permswitch" data-i="${perm}"><span class="t grow">${T(key)}</span><span class="sw"></span></button>`;
    return screen(bar(T("sysPerm")), `<p class="sys-tag">${T("sysSim")}</p><div class="row" style="background:none;padding-inline:8px"><img src="icon/freight-commander-icon.svg" width="44" height="44" alt=""><span class="od-field"><span class="t">Freight Commander</span><span class="d">1.1</span></span></div><div class="list">${sw("notif", "pmNotif")}${sw("cam", "pmCam")}${sw("local", "pmLocal")}</div>`, "", "");
  },
  /* One page, no submenus. Every row shows its value, and a problem says what doesn't work. */
  settings: () => {
    const row = (act, ic, title, sub, o = {}) => `<button type="button" class="row" data-act="${act}" ${o.i ? `data-i="${o.i}"` : ""}>${icon(ic)}<span class="od-field grow"><span class="t">${title}</span>${sub ? `<span class="d ${o.off ? "off" : ""}" ${o.auto ? 'dir="auto"' : ""}>${sub}</span>` : ""}</span></button>`;
    const sec = (id, key, rows) => `<section aria-labelledby="set-${id}"><h2 class="sec" id="set-${id}">${T(key)}</h2><div class="list flat">${rows}</div></section>`;
    const perm = (p, ic) => { const key = { notif: "pmNotif", cam: "pmCam", local: "pmLocal" }[p], v = S.perms[p]; return row("perm", ic, T(key), T(v ? "pmOk" : v === false ? key + "Off" : key + "Ask"), { i: p, off: v === false }); };
    const langName = pref.lang === "system" ? t("stSystem") : LANGS.find(l => l.code === pref.lang).name;
    const themeName = t({ system: "stSystem", light: "stLight", dark: "stDark" }[pref.theme]);
    const all = S.access === "all";
    return screen(bar(T("settings")), `<div class="setpage">`
      + sec("phone", "stPhone", row("phonename", "phone", T("stName"), esc(S.name), { auto: true }))
      + sec("files", "stFiles", row("access", "folder", T("stAccess"), esc(accessName()), { off: S.access === "none" })
        + `<button type="button" class="row" role="switch" aria-checked="${showHidden()}" data-act="hidden" ${all ? "" : "disabled"}>${icon("eye")}<span class="od-field grow"><span class="t">${T("stHidden")}</span><span class="d">${T(all ? "stHiddenD" : "stHiddenNo")}</span></span><span class="sw"></span></button>`)
      + sec("macs", "stMacs", S.mac ? `<div class="row">${icon("mac")}<span class="od-field grow"><span class="t">${esc(MAC)}</span><span class="d">${T(S.session ? "seOn" : S.near ? "hNear" : "hAway")}</span></span><button type="button" class="b" data-act="forget" aria-label="${T("stRmQ")}">${T("stRemove")}</button></div>` : `<p class="sub setnone">${T("stNoMacs")}</p>`)
      + sec("perms", "stPerms", perm("notif", "bell") + perm("cam", "camera") + perm("local", "wifi"))
      + sec("look", "stLook", row("lang", "globe", T("stLang"), esc(langName)) + row("theme", "theme", T("stTheme"), esc(themeName)))
      + sec("help", "stHelp", row("web", "help", T("hpHelp"), T("hpHelpD"), { i: "help" }) + row("web", "flag", T("hpReport"), T("hpReportD"), { i: "report" }) + row("web", "shield", T("hpPriv"), T("hpPrivD"), { i: "privacy" }) + row("web", "code", T("hpCode"), "GitHub · MPL-2.0", { i: "code" }) + row("licences", "doc", T("hpLic"), T("hpLicD"))
        + `<div class="row"><img src="icon/freight-commander-icon.svg" width="40" height="40" alt=""><span class="od-field grow"><span class="t">Freight Commander</span><span class="d">${T("stVer")}</span><span class="d">${T("stOss")}</span></span></div><button type="button" class="row only-narrow" data-act="simopen">${icon("sim")}<span class="od-field grow"><span class="t">${T("smTitle")}</span><span class="d">${T("smNote")}</span></span></button>`)
      + `</div>`, "", "");
  }
};

/* ---------- Files ----------
   Fast to load, in this order: names first, then thumbnails and folder counts for the rows on
   screen only. A row's height never changes, so nothing moves while details arrive. */
const ROW = 64, SPARE = 6;
const kidsOf = n => { if (typeof n.kids === "function") n.kids = n.kids(); return n.kids; };
/* Hidden files need access to all files. They are only shown here; the Mac has its own setting. */
const showHidden = () => S.hidden && S.access === "all";
const shown = n => showHidden() || !n.name.startsWith(".");
const countOf = n => typeof n.kids === "function" ? n.count : n.kids.filter(shown).length;
const bytesOf = n => !n.dir ? n.bytes : typeof n.kids === "function" ? n.count * 4.8e6 : n.kids.reduce((a, k) => a + bytesOf(k), 0);
const isMedia = n => /\.(jpe?g|png|heic|mp4|mkv|mov)$/i.test(n.name);
const hasMedia = n => !n.dir ? isMedia(n) : typeof n.kids === "function" || n.kids.some(hasMedia);
const kindOf = n => n.dir ? "folder" : /\.(jpe?g|png|heic)$/i.test(n.name) ? "photo" : /\.(mp4|mkv|mov)$/i.test(n.name) ? "video" : /\.(mp3|m4a|opus|flac)$/i.test(n.name) ? "music" : /\.(zip|apk)$/i.test(n.name) ? "box" : "doc";
const inside = (n, x) => n === x || (n.dir && typeof n.kids !== "function" && n.kids.some(k => inside(k, x)));
const rootKey = node => node === S.f.tree.sd ? "sd" : "int";
const cur = () => S.f.path[S.f.path.length - 1];
const nameOf = n => n === S.f.tree.int ? t("fInt") : n === S.f.tree.sd ? t("fSd") : n.name;
const freeOf = k => Math.max(0, CAP[k] - S.f.used[k]);
/* Until someone chooses an order: newest first where the camera and screenshots go, names elsewhere. */
const sortOf = () => S.f.sort || (S.f.path.some(n => ["DCIM", "Pictures"].includes(n.name)) ? "date" : "name");
const canEdit = () => S.access === "all";
const itemsText = n => t(n === 1 ? "fItem1" : "fItems", { n: num(n) });
const fdate = d => new Intl.DateTimeFormat(lang(), { day: "numeric", month: "short", year: "numeric" }).format(d);
function fsize(b) {
  const u = ["byte", "kilobyte", "megabyte", "gigabyte"];
  let i = 0;
  while (b >= 1000 && i < 3) { b /= 1000; i++; }
  return new Intl.NumberFormat(lang(), { style: "unit", unit: u[i], unitDisplay: "short", maximumFractionDigits: i && b < 10 ? 1 : 0 }).format(b);
}
function resolvePath(root, names) {
  const out = [S.f.tree[root]];
  for (const n of names) { const k = kidsOf(out[out.length - 1]).find(x => x.dir && x.name === n); if (!k) return null; out.push(k); }
  return out;
}
const SHORTCUTS = [["cCam", "camera", ["DCIM", "Camera"], true], ["cDown", "download", ["Download"]], ["cShot", "shot", ["Pictures", "Screenshots"], true], ["cDoc", "doc", ["Documents"]], ["cMus", "music", ["Music"]]];

/* The rows of the open folder, sorted. Kept until something changes, so scrolling never sorts again. */
function entries() {
  const f = S.f, node = cur(), q = (f.q || "").trim().toLocaleLowerCase(lang());
  const sort = sortOf(), key = [node.id, q, sort, S.access, showHidden(), f.ver, lang()].join("|");
  if (!f.cache || f.cache.key !== key) {
    const ok = n => shown(n) && (S.access === "all" || hasMedia(n));
    let list = [];
    if (q) {
      const walk = (d, at) => kidsOf(d).forEach(n => { if (!ok(n)) return; if (n.name.toLocaleLowerCase(lang()).includes(q)) list.push({ n, parent: d, at }); if (n.dir) walk(n, [...at, n]); });
      walk(node, [...f.path]);
    } else list = kidsOf(node).filter(ok).map(n => ({ n, parent: node, at: f.path }));
    const c = new Intl.Collator(lang(), { numeric: true, sensitivity: "base" });
    const by = { name: () => 0, date: (a, b) => b.n.mtime - a.n.mtime, size: (a, b) => (a.n.dir ? 0 : b.n.bytes - a.n.bytes) }[sort];
    list.sort((a, b) => (!!b.n.dir - !!a.n.dir) || by(a, b) || c.compare(a.n.name, b.n.name));
    f.cache = { key, list };
  }
  return f.load && f.load.id === node.id && !q ? f.cache.list.slice(0, f.load.n) : f.cache.list;
}

/* ----- parts ----- */
const ib = (act, ic, key, extra = "") => `<button type="button" class="ib" data-act="${act}" aria-label="${T(key)}" ${extra}>${icon(ic)}</button>`;
const tabs = on => `<nav class="tabs" aria-label="Freight Commander">${[["tabfiles", "folder", "nFiles", "files"], ["home", "mac", "nMacs", "home"]].map(([act, ic, key, id]) => `<button type="button" data-act="${act}" ${on === id ? 'aria-current="page"' : ""}><i>${icon(ic)}</i><span>${T(key)}</span></button>`).join("")}</nav>`;
function miniBar() {
  const s = S.session, j = s && s.job, live = j && j.st === "run";
  if (!s) return "";
  const text = s.lost ? T(live ? "sePause" : "seLost") : live ? T(j.dir === "to" ? "seTo" : "seFrom") : j && j.st === "check" ? T("seCheck") : `${esc(MAC)}: ${T("seOn")}`;
  return `<button type="button" class="mini" data-act="session">${icon("mac")}<span class="od-field grow"><span class="od-truncate">${text}</span>${live ? `<span class="prog"><i></i></span>` : ""}</span>${live ? `<span class="num-line small" id="mCount"></span>` : ""}</button>`;
}
/* What sits at the bottom: file actions, "copy here", or the tabs. */
function filesFoot() {
  const f = S.f;
  if (f.sel) {
    const a = (act, ic, key, dis) => `<button type="button" data-act="${act}" ${dis ? "disabled" : ""}>${icon(ic)}<span>${T(key)}</span></button>`;
    return `<div class="actbar">${a("frename", "pen", "fRen", f.sel.size !== 1)}${a("fmove", "move", "fMove")}${a("fcopy", "copy", "fCopy")}${a("fdelete", "trash", "fDel")}</div>`;
  }
  if (f.clip) {
    const here = S.screen === "folder";
    return `<div class="paste"><p>${T(here ? "fPickHere" : "fPick", { items: itemsText(f.clip.items.length) })}</p><div>${btn("fpastex", "cancel")}${btn("fpaste", f.clip.mode === "move" ? "fMoveHere" : "fCopyHere", "fill").replace("<button", `<button ${here ? "" : "disabled"}`)}</div></div>`;
  }
  const job = f.job ? `<div class="mini"><span class="spin" aria-hidden="true"></span><span class="od-field grow"><span>${T(f.job.mode === "move" ? "fMoving" : "fCopying")}</span><span class="fjob"><i style="transform:scaleX(${f.job.done / f.job.bytes})"></i></span></span>${btn("fjobx", "cancel")}</div>` : "";
  return job + miniBar() + tabs("files");
}
const mediaNote = () => S.access === "media" ? `<div class="note calm fnote">${icon("photo")}<span class="grow">${T("fOnlyP")}</span>${btn("access", "fChange")}</div>` : "";

Object.assign(SCREENS, {
  files: () => {
    const f = S.f, gear = ib("settings", "gear", "settings");
    if (S.access === "none") return screen(bar(T("nFiles"), { back: false, end: gear }), `<div class="center"><span class="badge warn">${icon("lock")}</span><h2 class="big">${T("aNoTitle")}</h2><p class="sub">${T("aNoBody")}</p></div>`, btn("access", "hFix", "fill"), "pad", miniBar() + tabs("files"));
    const store = (k, ic, key) => {
      const free = freeOf(k), low = free < CAP[k] * 0.05;
      return `<button type="button" class="row" data-act="froot" data-i="${k}">${icon(ic)}<span class="od-field grow"><span class="t">${T(key)}</span><span class="meter ${low ? "low" : ""}"><i style="width:${Math.round((1 - free / CAP[k]) * 100)}%"></i></span><span class="d">${T("fFree", { free: fsize(free), total: fsize(CAP[k]) })}</span></span></button>`;
    };
    const quick = SHORTCUTS.map((s, i) => ({ s, i })).filter(({ s }) => (S.access === "all" || s[3]) && resolvePath("int", s[2]));
    return screen(bar(T("nFiles"), { back: false, end: (f.clip ? "" : ib("fsearchall", "search", "fSearch")) + gear }),
      `${mediaNote()}<div class="list">${store("int", "phone", "fInt")}${f.sd ? store("sd", "sd", "fSd") : ""}</div>${quick.length ? `<h2 class="sec">${T("fQuick")}</h2><div class="quick">${quick.map(({ s, i }) => `<button type="button" data-act="fquick" data-i="${i}">${icon(s[1])}<span>${T(s[0])}</span></button>`).join("")}</div>` : ""}`, "", "", filesFoot());
  },
  folder: () => {
    const f = S.f, node = cur();
    if (S.access === "none") return SCREENS.files();
    const head = f.sel
      ? `<header class="bar sel">${ib("fselx", "x", "close")}<h1 tabindex="-1" aria-live="polite">${T("fSelN", { n: num(f.sel.size) })}</h1>${ib("fselall", "all", "fAll")}</header>`
      : f.q !== null
        ? `<header class="bar"><button type="button" class="ib" data-act="back" aria-label="${T("back")}">${icon("back", "flip")}</button><input id="fq" class="fq" type="search" enterkeyhint="search" autocomplete="off" spellcheck="false" value="${esc(f.q)}" placeholder="${T("fSearchIn", { name: nameOf(node) })}" aria-label="${T("fSearchIn", { name: nameOf(node) })}"></header>`
        : bar(`<span class="od-truncate" dir="auto">${esc(nameOf(node))}</span>`, { end: ib("fsearch", "search", "fSearch") + ib("fsort", "sort", "fSort") + (canEdit() ? ib("fnew", "folderPlus", "fNew") : "") });
    const crumbs = f.q !== null ? "" : `<nav class="crumbs od-rail" aria-label="${T("fPath")}">${f.path.map((n, i) => `<button type="button" data-act="fcrumb" data-i="${i}" ${i === f.path.length - 1 ? 'aria-current="page"' : ""} ${f.sel ? "disabled" : ""}>${esc(nameOf(n))}</button>`).join(icon("chev", "flip"))}</nav>`;
    return `<div class="od-screen">${`<div>${head}${crumbs}<div class="thin" id="fthin" ${f.load && f.load.id === node.id ? `role="progressbar" aria-label="${T("fLoading")}"` : ""}><i></i></div></div>`}<div class="od-scroll fscroll" id="fbody">${folderBody()}</div><div>${filesFoot()}</div></div>`;
  }
});
function folderBody() {
  const f = S.f, list = entries(), loading = f.load && f.load.id === cur().id, q = (f.q || "").trim();
  if (!list.length) return mediaNote() + (loading ? "" : `<div class="fempty">${icon(q ? "search" : "folder")}<h2>${T(q ? "fNoHit" : "fEmpty")}</h2>${q ? `<p class="sub">${T("fNoHitB")}</p>` : ""}</div>`);
  return `${mediaNote()}<div class="vl" id="fvl" style="height:${list.length * ROW}px"><ul id="frows"></ul></div>`;
}
/* Details that arrive after the name: the date and size are known, a folder's count is not. */
const subText = e => S.f.q && S.f.q.trim() ? e.at.map(nameOf).join(" › ")
  : e.n.dir ? fdate(e.n.mtime) + (S.f.thumbs.has(e.n.id) ? ` · ${itemsText(countOf(e.n))}` : "") : `${fdate(e.n.mtime)} · ${fsize(e.n.bytes)}`;
function rowHtml(e, i, total) {
  const f = S.f, n = e.n, k = kindOf(n), on = f.sel && f.sel.has(n), pic = k === "photo" || k === "video";
  const off = f.clip && (!n.dir || f.clip.items.some(x => x.n === n));
  return `<li class="fr ${on ? "on" : ""} ${n.name.startsWith(".") ? "hid" : ""} ${f.fresh.has(n.id) ? "fresh" : ""}" aria-setsize="${total}" aria-posinset="${i + 1}"><button type="button" class="fmain" data-act="fopen" data-i="${i}" ${f.sel ? `aria-pressed="${!!on}"` : ""} ${off ? "disabled" : ""}><span class="th ${k} ${pic && f.thumbs.has(n.id) ? "in" : ""}" style="--a:${n.id * 47 % 360};--b:${n.id * 31 % 60 + 20}%">${on ? icon("check") : icon(k === "video" ? "play" : k)}</span><span class="od-field grow"><span class="t od-truncate" dir="auto">${esc(n.name)}</span><span class="d od-truncate">${esc(subText(e))}</span></span></button>${f.sel || f.clip ? "" : `<button type="button" class="ib" data-act="fmenu" data-i="${i}" aria-label="${T("fMore", { name: n.name })}">${icon("more")}</button>`}</li>`;
}
let drawn = "", thumbTimer = null;
/* Draws only the rows on screen, plus a few spare ones above and below. */
function drawRows(force) {
  const sc = $("#fbody"), vl = $("#fvl"), ul = $("#frows");
  if (!vl) return;
  const list = entries(), from = Math.max(0, Math.floor((sc.scrollTop - vl.offsetTop) / ROW) - SPARE), to = Math.min(list.length, from + Math.ceil(sc.clientHeight / ROW) + SPARE * 2);
  const range = from + "-" + to;
  if (!force && range === drawn) return;
  drawn = range;
  const a = document.activeElement, keep = a && ul.contains(a) ? keyOf(a) : null;
  ul.style.transform = `translateY(${from * ROW}px)`;
  ul.innerHTML = list.slice(from, to).map((e, i) => rowHtml(e, from + i, list.length)).join("");
  const el = keep && $(keep, ul);
  if (el) el.focus({ preventScroll: true });
  /* While the list is moving fast, no thumbnails are asked for. */
  clearTimeout(thumbTimer);
  thumbTimer = setTimeout(() => {
    if (!ul.isConnected) return;
    list.slice(from, to).forEach((e, i) => {
      const li = ul.children[i];
      if (!li || S.f.thumbs.has(e.n.id)) return;
      S.f.thumbs.add(e.n.id);
      if (e.n.dir) { const d = $(".d", li); if (d) d.textContent = subText(e); } else if (isMedia(e.n)) $(".th", li).classList.add("in");
    });
  }, S.f.slow ? 800 : 160);
}
function mountFolder(moved, typing) {
  const sc = $("#fbody");
  if (!sc) return;
  const id = cur().id;
  if (moved) sc.scrollTop = S.f.scroll[id] || 0;
  sc.onscroll = () => { if (S.f.q === null) S.f.scroll[id] = sc.scrollTop; stopPress(); drawRows(); };
  const c = $(".crumbs [aria-current]");
  if (c) { const r = c.parentElement; r.scrollLeft = isRtl() ? -r.scrollWidth : r.scrollWidth; }
  drawRows(true);
  const q = $("#fq");
  if (q && (moved || typing)) { q.focus(); q.setSelectionRange(q.value.length, q.value.length); }
}
const isRtl = () => document.documentElement.dir === "rtl";
function redrawBody() {
  const sc = $("#fbody");
  if (!sc || S.screen !== "folder") return;
  const top = sc.scrollTop;
  sc.innerHTML = folderBody();
  sc.scrollTop = top;
  const on = S.f.load && S.f.load.id === cur().id, bar = $("#fthin");
  if (on) { bar.setAttribute("role", "progressbar"); bar.setAttribute("aria-label", t("fLoading")); } else { bar.removeAttribute("role"); bar.removeAttribute("aria-label"); }
  drawRows(true);
}

/* ----- moving around ----- */
function openFolder(path, base) {
  const f = S.f, node = path[path.length - 1], down = !f.path || path.length > f.path.length || path[0] !== f.path[0];
  f.path = path; f.q = null; f.sel = null;
  f.base = base || Math.min(f.base, path.length);
  if (down) f.scroll[node.id] = 0;
  f.load = null;
  /* A folder that was open before shows at once. Slow storage sends the first rows early. */
  if (f.slow && !f.seen.has(node.id)) {
    const mine = f.load = { id: node.id, n: 0 };
    setTimeout(() => { if (S.f.load === mine) { mine.n = 20; redrawBody(); } }, 700);
    setTimeout(() => { if (S.f.load === mine) { S.f.load = null; redrawBody(); } }, 2200);
  }
  f.seen.add(node.id);
  S.stack = [];
  go("folder", false);
}
function showFiles(start) {
  if (start) { S.f.path = null; S.f.sel = null; S.f.q = null; }
  S.stack = [];
  go(S.f.path && S.access !== "none" ? "folder" : "files", false);
}
function folderBack() {
  const f = S.f;
  if (f.sel) { f.sel = null; render(); return; }
  if (f.q !== null) { f.q = null; render(true); return; }
  if (f.path.length > f.base) openFolder(f.path.slice(0, -1));
  else showFiles(true);
}

/* ----- selecting ----- */
let press = null, skipClick = false;
function stopPress() { if (press) { clearTimeout(press.timer); press = null; } }
function select(n, toggle) {
  const f = S.f;
  if (!canEdit() || f.clip) return;
  f.sel = f.sel || new Set();
  if (toggle && f.sel.has(n)) f.sel.delete(n); else f.sel.add(n);
  if (!f.sel.size) f.sel = null;
  render();
}
const rowAt = el => entries()[+el.dataset.i];
document.addEventListener("pointerdown", e => {
  skipClick = false;
  const b = e.target.closest(".fmain");
  if (!b || e.button) return;
  const x = rowAt(b);
  press = { x: e.clientX, y: e.clientY, timer: setTimeout(() => { press = null; skipClick = true; select(x.n); }, 450) };
});
document.addEventListener("pointermove", e => { if (press && Math.hypot(e.clientX - press.x, e.clientY - press.y) > 10) stopPress(); });
["pointerup", "pointercancel"].forEach(k => document.addEventListener(k, () => { stopPress(); setTimeout(() => { skipClick = false; }, 60); }));
document.addEventListener("contextmenu", e => { const b = e.target.closest(".fmain"); if (b) { e.preventDefault(); stopPress(); if (!skipClick) select(rowAt(b).n); } });

/* ----- changing files ----- */
const picked = () => entries().filter(e => S.f.sel && S.f.sel.has(e.n));
const uniqueIn = (d, name) => {
  const has = x => kidsOf(d).some(k => k.name === x);
  if (!has(name)) return name;
  const dot = name.lastIndexOf("."), b = dot > 0 ? name.slice(0, dot) : name, e = dot > 0 ? name.slice(dot) : "";
  let i = 2;
  while (has(`${b} (${i})${e}`)) i++;
  return `${b} (${i})${e}`;
};
const clone = n => n.dir ? { ...n, id: ++fid, kids: typeof n.kids === "function" ? n.kids : n.kids.map(clone) } : { ...n, id: ++fid };
const changed = () => { S.f.ver++; };
/* Asks for a name. Used for renaming and for new folders. */
function askName(title, value, parent, self, okKey, done) {
  const dot = value.lastIndexOf("."), end = self && !self.dir && dot > 0 ? dot : value.length;
  let name = "";
  dialog({ title: T(title), html: `<div class="fld"><label for="fname">${T("fName")}</label><input id="fname" autocomplete="off" spellcheck="false" dir="auto" value="${esc(value)}" aria-describedby="fnameErr"><span class="err" id="fnameErr" role="alert" hidden></span></div>`, acts: [{ key: "cancel" }, { key: okKey, cls: "tone", check: () => {
    name = $("#fname").value.trim();
    const bad = !name ? "fErrEmpty" : /[\/\\:*?"<>|]/.test(name) || /^\.+$/.test(name) ? (showHidden() ? "fErrBadH" : "fErrBad") : !showHidden() && name.startsWith(".") ? "fErrBad" : kidsOf(parent).some(k => k !== self && k.name.toLowerCase() === name.toLowerCase()) ? "fErrDup" : "";
    if (bad) { const e = $("#fnameErr"); e.textContent = t(bad); e.hidden = false; $("#fname").setAttribute("aria-invalid", "true"); $("#fname").focus(); }
    return !bad;
  }, run: () => done(name) }] });
  $("#fname").focus();
  $("#fname").setSelectionRange(0, end);
}
function renameEntry(e) {
  askName("fRen", e.n.name, e.parent, e.n, "fRen", name => { e.n.name = name; S.f.sel = null; changed(); render(); });
}
function deleteEntries(list) {
  dialog({ title: list.length === 1 ? T("fDelQ1", { name: list[0].n.name }) : T("fDelQn", { items: itemsText(list.length) }), body: T("fDelB"), acts: [{ key: "cancel" }, { key: "fDel", cls: "bad", run: () => {
    const f = S.f, k = rootKey(f.path[0]);
    list.forEach(e => { e.parent.kids = kidsOf(e.parent).filter(x => x !== e.n); f.used[k] = Math.max(0, f.used[k] - bytesOf(e.n)); });
    f.sel = null; changed(); render(); snack(T("fDeleted"));
  } }] });
}
function pickUp(mode, list) {
  const f = S.f;
  if (f.job) { snack(T("fBusy")); return; }
  f.clip = { mode, root: rootKey(f.path[0]), items: list };
  f.sel = null;
  if (f.q !== null) f.q = null;
  render(true);
}
function putDown() {
  const f = S.f, { mode, items, root } = f.clip, dest = cur(), to = rootKey(f.path[0]), same = root === to;
  if (mode === "move" && items.every(e => e.parent === dest)) { snack(T("fSame")); return; }
  if (items.some(e => e.n.dir && inside(e.n, dest))) { snack(T("fInto")); return; }
  const bytes = items.reduce((a, e) => a + bytesOf(e.n), 0), free = freeOf(to);
  if ((mode === "copy" || !same) && bytes > free) { dialog({ title: T("fFullT"), body: T("fFullB", { need: fsize(bytes), free: fsize(free) }), acts: [{ key: "close" }] }); return; }
  const finish = () => {
    items.forEach(e => {
      const n = mode === "move" ? e.n : clone(e.n);
      if (mode === "move") { if (e.parent === dest) return; e.parent.kids = kidsOf(e.parent).filter(x => x !== e.n); if (!same) f.used[root] = Math.max(0, f.used[root] - bytesOf(e.n)); }
      n.name = uniqueIn(dest, n.name);
      kidsOf(dest).push(n);
      f.fresh.add(n.id);
    });
    if (mode === "copy" || !same) f.used[to] += bytes;
    changed();
    setTimeout(() => f.fresh.clear(), 2500);
  };
  f.clip = null;
  if (mode === "move" && same) { finish(); render(); snack(T("fMoved")); return; }
  f.job = { mode, bytes: Math.max(1, bytes), done: 0, roots: [root, to], finish };
  render();
}
let fileLast = performance.now();
setInterval(() => {
  const now = performance.now(), dt = Math.min(0.5, (now - fileLast) / 1000), j = S.f.job;
  fileLast = now;
  if (!j) return;
  j.done = Math.min(j.bytes, j.done + 320e6 * dt);
  const i = $(".fjob > i");
  if (i) i.style.transform = `scaleX(${j.done / j.bytes})`;
  if (j.done < j.bytes) return;
  S.f.job = null;
  j.finish();
  if (S.screen === "folder" || S.screen === "files") render();
  snack(T(j.mode === "move" ? "fMoved" : "fCopied"));
}, 200);
function openFile(n) { dialog({ title: `<span dir="auto">${esc(n.name)}</span>`, body: T("fOpenB"), acts: [{ key: "close" }] }); }
function rowMenu(e) {
  const n = e.n, open = { key: "fOpen", ic: n.dir ? "folder" : "open", run: () => (n.dir ? openFolder([...e.at, n]) : openFile(n)) };
  dialog({ cls: "menu", title: `<span dir="auto">${esc(n.name)}</span>`, body: esc(n.dir ? `${fdate(n.mtime)} · ${itemsText(countOf(n))}` : `${fdate(n.mtime)} · ${fsize(n.bytes)}`), acts: [open, ...(canEdit() ? [
    { key: "fSelect", ic: "check", run: () => select(n) }, { key: "fRen", ic: "pen", run: () => renameEntry(e) }, { key: "fMove", ic: "move", run: () => pickUp("move", [e]) }, { key: "fCopy", ic: "copy", run: () => pickUp("copy", [e]) }, { key: "fDel", ic: "trash", cls: "bad", run: () => deleteEntries([e]) }] : []), { key: "cancel" }] });
}
function removeSd() {
  const f = S.f;
  f.sd = !f.sd;
  if (!f.sd) {
    if (f.job && f.job.roots.includes("sd")) f.job = null;
    if (f.clip && f.clip.root === "sd") f.clip = null;
    const here = f.path && f.path[0] === f.tree.sd;
    if (here) { f.path = null; f.sel = null; f.q = null; }
    if (here && S.screen === "folder") go("files", false); else render();
    snack(T("fSdGone"));
  } else render();
}
const FILE_ACT = {
  tabfiles: () => showFiles(S.screen === "folder" || S.screen === "files"),
  froot: b => openFolder([S.f.tree[b.dataset.i]], 1),
  fquick: b => { const p = resolvePath("int", SHORTCUTS[+b.dataset.i][2]); openFolder(p, p.length); },
  fcrumb: b => { const i = +b.dataset.i; if (i < S.f.path.length - 1) openFolder(S.f.path.slice(0, i + 1)); },
  fsearchall: () => { openFolder([S.f.tree.int], 1); FILE_ACT.fsearch(); },
  fsearch: () => { S.f.q = ""; render(true); },
  fsort: () => choose("fSort", [["name", t("soName")], ["date", t("soDate")], ["size", t("soSize")]], sortOf(), v => { S.f.sort = v; S.f.scroll[cur().id] = 0; render(true); }),
  fnew: () => { const d = cur(); askName("fNew", uniqueIn(d, t("fNew")), d, null, "fCreate", name => { const n = dir(name, [], new Date()); kidsOf(d).push(n); S.f.fresh.add(n.id); changed(); render(); }); },
  fopen: b => {
    if (skipClick) { skipClick = false; return; }
    const e = rowAt(b);
    if (S.f.sel) select(e.n, true);
    else if (e.n.dir) openFolder([...e.at, e.n]);
    else openFile(e.n);
  },
  fmenu: b => rowMenu(rowAt(b)),
  fselx: () => { S.f.sel = null; render(); },
  fselall: () => { const all = entries(); S.f.sel = S.f.sel.size === all.length ? null : new Set(all.map(e => e.n)); render(); },
  frename: () => renameEntry(picked()[0]),
  fmove: () => pickUp("move", picked()),
  fcopy: () => pickUp("copy", picked()),
  fdelete: () => deleteEntries(picked()),
  fpaste: putDown,
  fpastex: () => { S.f.clip = null; render(); },
  fjobx: () => { S.f.job = null; render(); }
};

/* ---------- Navigation ---------- */
/* Finds a control again after the screen was drawn anew. */
const keyOf = a => a.dataset && a.dataset.act ? `[data-act="${a.dataset.act}"]${a.dataset.i ? `[data-i="${a.dataset.i}"]` : ""}` : null;
let flow = null; /* the timer of the current step; leaving the step cancels it */
const later = (fn, ms) => { clearTimeout(flow); flow = setTimeout(fn, ms); };
function render(moved) {
  const app = $("#app"), a = document.activeElement;
  const keep = !moved && a && app.contains(a) ? keyOf(a) : null;
  const typing = !!a && a.id === "fq";
  const scroll = !moved && $(".od-scroll", app) ? $(".od-scroll", app).scrollTop : 0;
  if (S.shown === "settings" && $(".od-scroll", app)) S.setScroll = $(".od-scroll", app).scrollTop;
  S.shown = S.screen;
  app.innerHTML = SCREENS[S.screen]();
  const sc = $(".od-scroll", app);
  if (sc) sc.scrollTop = S.screen === "settings" ? S.setScroll : scroll;
  if (S.screen === "folder") mountFolder(moved, typing);
  const cam = S.screen === "scan" && !S.shade;
  $("#phone").style.setProperty("--phone-system-fg", cam ? "#fff" : "");
  if (!cam) $("#phone").style.removeProperty("--phone-system-fg");
  $("#phone").classList.toggle("is-on", !!S.session);
  if (keep) { const el = $(keep, app); if (el) el.focus({ preventScroll: true }); }
  if (moved && booted && !$("#fq")) { const h = $("[data-title]", app) || $("h1", app); if (h) h.focus({ preventScroll: true }); }
  const foot = $(".od-screen", app); /* messages sit above whatever is at the bottom */
  $("#phone").style.setProperty("--foot", `${foot ? foot.lastElementChild.offsetHeight : 0}px`);
  if (S.shade) renderShade();
  renderSim();
  paint();
}
let booted = false;
function go(name, push = true) {
  clearTimeout(flow);
  if (push && S.screen !== name) S.stack.push(S.screen);
  S.screen = name;
  render(true);
}
/* Goes home and forgets the steps in between, so Back never returns to a finished step. */
function home() { S.stack = []; go("home", false); }
const STEPS = ["scan", "address", "digits", "approve", "connecting", "expired", "blocked", "denied", "notfound", "camoff", "localoff"];
function back() {
  if (S.shade) { toggleShade(false); return; }
  if (S.screen === "sysall") { leaveSystem(); return; }
  if (S.screen === "folder") { folderBack(); return; }
  if (S.screen === "files") { if (S.f.clip) { S.f.clip = null; render(); } return; }
  if (S.screen === "home") { showFiles(); return; }
  if (S.screen === "welcome") return;
  if (S.screen === "session" && ["files", "folder"].includes(S.stack[S.stack.length - 1])) { S.screen = S.stack.pop(); render(true); return; }
  if (S.screen === "session" || (STEPS.includes(S.screen) && S.screen !== "address")) { home(); return; }
  clearTimeout(flow);
  let prev = S.stack.pop() || "home";
  if (prev === "scan") { S.screen = "home"; startScan(); return; }
  S.screen = prev;
  render(true);
}

/* ---------- Dialogs and messages ---------- */
let dlgActs = [], dlgFrom = null;
function dialog({ sys, cls, ic, title, body, html, acts }) {
  dlgActs = acts;
  const a = document.activeElement;
  dlgFrom = a ? keyOf(a) : null;
  $("#ovl").innerHTML = `<div class="scrim"><div class="dlg ${sys ? "sys" : cls || ""}" role="alertdialog" aria-modal="true" aria-labelledby="dlgT">${ic ? icon(ic) : ""}<h2 id="dlgT">${title}</h2>${body ? `<p class="sub">${body}</p>` : ""}${html || ""}<div class="acts">${acts.map((x, i) => `<button type="button" class="b ${x.cls || ""}" data-dlg="${i}">${x.ic ? icon(x.ic) : ""}${T(x.key)}</button>`).join("")}</div></div></div>`;
  [$("#app"), $("#shade"), $("#pull")].forEach(el => { el.inert = true; });
  const f = $("#ovl .opt[aria-checked='true']") || $("#ovl .acts button");
  f.focus();
}
function closeDialog() {
  $("#ovl").innerHTML = "";
  dlgActs = [];
  [$("#app"), $("#shade"), $("#pull")].forEach(el => { el.inert = false; });
  $("#app").inert = S.shade;
  const el = dlgFrom && $("#app " + dlgFrom);
  if (el) el.focus();
}
function ask(perm, title, ic, yes, next, no) {
  if (S.perms[perm]) { next(); return; }
  dialog({ sys: true, ic, title: T(title), acts: [
    { key: yes, run: () => { S.perms[perm] = true; next(); } },
    { key: "qDeny", run: () => { S.perms[perm] = false; if (no) no(); } }
  ] });
}
/* The name that Macs show for this phone. A connected Mac shows a new name at once. */
function askPhoneName() {
  let name = "";
  dialog({ title: T("stName"), html: `<div class="fld"><label for="fname">${T("fName")}</label><input id="fname" autocomplete="off" spellcheck="false" dir="auto" maxlength="30" value="${esc(S.name)}" aria-describedby="fnameHelp fnameErr"><span class="sub small" id="fnameHelp">${T("stNameD")}</span><span class="err" id="fnameErr" role="alert" hidden></span></div>`, acts: [{ key: "cancel" }, { key: "stSave", cls: "tone", check: () => {
    name = $("#fname").value.trim();
    if (!name) { const e = $("#fnameErr"); e.textContent = t("fErrEmpty"); e.hidden = false; $("#fname").setAttribute("aria-invalid", "true"); $("#fname").focus(); }
    return !!name;
  }, run: () => { S.name = name; render(); } }] });
  $("#fname").focus();
  $("#fname").select();
}
function choose(title, options, value, pick) {
  dialog({ title: T(title), html: `<div role="radiogroup" aria-labelledby="dlgT">${options.map(([v, l, code]) => `<button type="button" class="opt" role="radio" aria-checked="${v === value}" data-pick="${v}" ${code ? `lang="${code}"` : ""}><i></i><span>${esc(l)}</span></button>`).join("")}</div>`, acts: [{ key: "cancel" }] });
  $("#ovl").onclick = e => { const o = e.target.closest("[data-pick]"); if (!o) return; $("#ovl").onclick = null; closeDialog(); pick(o.dataset.pick); };
}
let snackTimer = null;
function snack(text) {
  $("#snack").innerHTML = `<p class="snack">${text}</p>`;
  clearTimeout(snackTimer);
  snackTimer = setTimeout(() => { $("#snack").innerHTML = ""; }, 3200);
}

/* ---------- Access ---------- */
function gotAccess() {
  S.refused = false;
  if (S.accessFrom === "welcome") showFiles(true);
  else { S.screen = S.accessFrom; S.stack = S.accessFrom === "settings" || S.accessFrom === "session" ? S.stack.slice(0, 1) : []; render(true); }
}
function leaveSystem() {
  if (S.access === "all") { gotAccess(); return; }
  S.refused = S.access === "none";
  S.stack = S.stack.filter(x => x !== "access" && x !== "sysall");
  S.screen = "access";
  render(true);
}

/* ---------- Pairing and connecting ---------- */
function startScan() {
  if (S.session) stopSession(false);
  ask("cam", "qCamera", "camera", "qWhile", () => {
    S.hit = false;
    go("scan");
    later(() => {
      S.hit = true;
      render();
      later(() => {
        S.hit = false;
        const expired = S.sim.expired;
        S.sim.expired = false;
        if (expired) { go("expired", false); return; }
        needLocal(() => (S.sim.blocked ? go("blocked", false) : approve()));
      }, 900);
    }, 2600);
  }, () => go("camoff"));
}
function needLocal(next) { S.afterLocal = next; ask("local", "qLocal", "wifi", "qAllow", next, () => go("localoff", false)); }
function approve() {
  go("approve", false);
  later(() => {
    if (S.sim.deny) { S.sim.deny = false; go("denied", false); return; }
    connected();
  }, 2800);
}
function connectMac() {
  if (S.session) { go("session"); return; }
  needLocal(() => {
    go("connecting", S.screen === "home");
    later(() => {
      if (!S.near) go("notfound", false);
      else if (S.sim.blocked) go("blocked", false);
      else connected();
    }, 1600);
  });
}
function connected() {
  S.mac = MAC;
  S.near = true;
  S.session = { lost: false, job: null };
  S.stack = ["home"];
  go("session", false);
  if (S.perms.notif === undefined) ask("notif", "qNotif", "bell", "qAllow", () => {});
}
function stopSession(byMac) {
  S.session = null;
  clearTimeout(dropTimer);
  if (S.screen === "session") home(); else render();
  snack(T(byMac ? "gone" : "off"));
}
function requestStop() {
  const j = S.session && S.session.job;
  if (!j || j.st === "done") { stopSession(false); return; }
  if (S.shade) toggleShade(false);
  dialog({ title: T("seStopQ"), body: T("seStopB"), acts: [{ key: "seStop", cls: "bad", run: () => stopSession(false) }, { key: "seKeep", cls: "tone" }] });
}

/* ---------- Copying ---------- */
const NAMES = {
  to: ["PXL_20261220_174512.jpg", "PXL_20261220_174530.jpg", "PXL_20261220_181204.mp4", "PXL_20261221_093311.jpg", "PXL_20261221_101745.jpg", "PXL_20261221_142208.mp4"],
  from: ["Q1 roadmap.pdf", "Holiday playlist.m4a", "Coast at dusk.png"]
};
function startJob(dir) {
  if (!S.session) return;
  S.session.job = dir === "to" ? { dir, total: 18, size: 620e6, done: 0, st: "run", speed: 24e6 } : { dir, total: 3, size: 218e6, done: 0, st: "run", speed: 24e6 };
  if (S.screen === "home" && !S.shade) { S.stack = ["home"]; go("session", false); } else render();
}
let dropTimer = null, last = performance.now();
function dropWifi() {
  S.session.lost = true;
  render();
  clearTimeout(dropTimer);
  dropTimer = setTimeout(() => { if (S.session) { S.session.lost = false; render(); } }, 6000);
}
function tick() {
  const now = performance.now(), dt = Math.min(0.6, (now - last) / 1000), s = S.session;
  last = now;
  if (!s || s.lost || !s.job) return;
  const j = s.job;
  if (j.st === "run") {
    j.speed = 24e6 * (0.92 + Math.random() * 0.16);
    j.done = Math.min(j.size, j.done + j.speed * dt);
    if (j.done >= j.size) { j.st = "check"; j.wait = 1.6; render(); } else paint();
  } else if (j.st === "check" && (j.wait -= dt) <= 0) { j.st = "done"; render(); }
}
/* Updates only the numbers and bars, so focus and scroll position stay put. */
function paint() {
  const j = S.session && S.session.job;
  const frac = j ? j.done / j.size : 1;
  const cord = $("#cord");
  if (cord) cord.setAttribute("stroke-dashoffset", String(100 * (1 - frac)));
  if (!j) return;
  const n = Math.min(j.total, Math.floor(frac * j.total));
  const set = (id, text) => { const el = $(id); if (el) el.textContent = text; };
  set("#jCount", t("seCount", { n: num(n), total: num(j.total) }));
  set("#jSpeed", t("seSpeed", { done: size(j.done), total: size(j.size), speed: size(j.speed) }));
  set("#jFile", NAMES[j.dir][n % NAMES[j.dir].length]);
  set("#mCount", `${num(Math.round(frac * 100))}%`);
  set("#nCount", t("seCount", { n: num(n), total: num(j.total) }));
  const p = $("#jBar");
  if (p) { p.setAttribute("aria-valuenow", String(Math.round(frac * 100))); p.setAttribute("aria-label", t(j.dir === "to" ? "seTo" : "seFrom", { mac: MAC })); }
  document.querySelectorAll(".prog > i").forEach(i => { i.style.transform = `scaleX(${frac})`; });
}

/* ---------- Notifications and quick settings ---------- */
function toggleShade(open) {
  S.shade = open;
  $("#shade").hidden = !open;
  $("#app").inert = open;
  render();
  $("#pull").setAttribute("aria-expanded", String(open));
  if (open) $('#shade [data-act="tile"]').focus(); else $("#pull").focus();
}
function renderShade() {
  const el = $("#shade"), s = S.session, j = s && s.job, a = document.activeElement;
  const keep = a && el.contains(a) ? a.dataset.act : null;
  const tile = (act, ic, name, sub, on) => `<button type="button" class="tile ${on ? "on" : ""}" aria-pressed="${!!on}" data-act="${act}">${ic}<span class="od-field"><span class="t">${name}</span><span class="d">${sub}</span></span></button>`;
  const live = j && j.st === "run";
  const title = !s ? "" : s.lost ? T(live ? "sePause" : "seLost") : live ? T(j.dir === "to" ? "seTo" : "seFrom") : j && j.st === "check" ? T("seCheck") : T("shConn");
  const ntf = s && S.perms.notif ? `<section class="ntf"><div class="hd">${GLYPH}<span>Freight Commander</span></div><p class="t">${title}</p>${live ? `<p class="sub small num-line" id="nCount"></p><div class="prog"><i></i></div>` : j && j.st === "done" ? `<p class="sub small">${T("seDone")}</p>` : ""}<div class="acts">${btn("stop", "shStop")}${btn("open", "shShow")}</div></section>` : `<p class="sub" style="text-align:center">${T("shNone")}</p>`;
  el.setAttribute("aria-label", t("shOpen"));
  el.innerHTML = `<div class="tiles">${tile("noop", icon("wifi"), T("shNet"), "Home-5G", true)}${tile("bt", icon("bt"), T("shBt"), T(S.bt ? "shOn" : "shOff"), S.bt)}${tile("tile", GLYPH, "Freight", !S.mac ? T("shNoMac") : s ? esc(MAC) : T("shTap"), !!s)}${tile("torch", icon("torch"), T("shTorch"), T(S.torch ? "shOn" : "shOff"), S.torch)}</div>${ntf}<span class="grow"></span>${btn("shadeoff", "shClose", "line")}`;
  if (keep) { const f = $(`[data-act="${keep}"]`, el); if (f) f.focus(); }
}

/* ---------- Prototype controls, outside the phone ---------- */
function renderSim() {
  const el = $("#sim"), on = !!S.session, j = on && S.session.job, busy = j && j.st !== "done", a = document.activeElement;
  const keep = a && el.contains(a) ? a.dataset.sim : null;
  const b = (k, key, o = {}) => `<button type="button" data-sim="${k}" ${o.dis ? "disabled" : ""} ${"on" in o ? `aria-pressed="${!!o.on}"` : ""}>${T(key)}</button>`;
  el.innerHTML = `<h2 id="simH">${T("smTitle")}</h2><p>${T("smNote")}</p>`
    + b("to", "smCopyTo", { dis: !on || busy || S.session.lost }) + b("from", "smCopyFrom", { dis: !on || busy || S.session.lost }) + b("drop", "smDrop", { dis: !on || S.session.lost })
    + b("charge", "smCharge", { on: S.charging }) + b("gone", "smGone", { dis: !on }) + b("shade", "smShade", { dis: S.shade })
    + b("expired", "smExpired", { on: S.sim.expired }) + b("deny", "smDeny", { on: S.sim.deny }) + b("blocked", "smBlocked", { on: S.sim.blocked }) + b("away", "smAway", { on: !S.near, dis: on })
    + b("slow", "smSlow", { on: S.f.slow }) + b("big", "smBig", { dis: S.access === "none" || S.screen === "welcome" }) + b("sd", "smSd", { on: !S.f.sd }) + b("full", "smFull", { on: S.f.full })
    + b("reset", "smReset") + b("mac", "smMac") + `<button type="button" class="sim-x" data-sim="close">${T("close")}</button>`;
  if (keep) { const f = $(`[data-sim="${keep}"]`, el); if (f && !f.disabled) f.focus(); }
}
function simulate(k) {
  if (k !== "close" && dlgActs.length && k !== "reset" && k !== "mac") return; /* answer the open question first */
  $("#sim").classList.remove("open");
  if (k === "to" || k === "from") startJob(k);
  else if (k === "drop") dropWifi();
  else if (k === "charge") { S.charging = !S.charging; render(); }
  else if (k === "gone") stopSession(true);
  else if (k === "shade") toggleShade(true);
  else if (k === "expired" || k === "deny" || k === "blocked") { S.sim[k] = !S.sim[k]; renderSim(); }
  else if (k === "away") { S.near = !S.near; render(); }
  else if (k === "slow") { S.f.slow = !S.f.slow; S.f.seen.clear(); S.f.thumbs.clear(); renderSim(); }
  else if (k === "big") { const p = resolvePath("int", ["Pictures", "All photos"]); if (S.shade) toggleShade(false); S.f.clip = null; if (p) openFolder(p, p.length); }
  else if (k === "sd") removeSd();
  else if (k === "full") { S.f.full = !S.f.full; S.f.used.int = S.f.full ? CAP.int - 40e6 : 122e9; render(); }
  else if (k === "mac") location.href = "mac-wifi.html";
  else if (k === "reset") {
    clearTimeout(flow); clearTimeout(dropTimer);
    if (dlgActs.length) { $("#ovl").onclick = null; closeDialog(); }
    S = fresh();
    $("#shade").hidden = true;
    $("#app").inert = false;
    render(true);
  }
}

/* ---------- Actions ---------- */
const validAddr = v => /^(\d{1,3}\.){3}\d{1,3}$/.test(v) && v.split(".").every(n => +n <= 255);
function checkAddr(force) {
  const i = $("#addr"), v = i.value.trim();
  S.addr = v;
  const bad = !validAddr(v) && (force || v !== "");
  $("#addrErr").hidden = !bad;
  i.setAttribute("aria-invalid", String(bad));
  return !bad;
}
const ACT = {
  ...FILE_ACT,
  back,
  home,
  start: () => { S.accessFrom = "welcome"; go("access"); },
  access: () => { S.accessFrom = S.screen; S.refused = false; go("access"); },
  sysall: () => go("sysall"),
  allswitch: () => { S.access = S.access === "all" ? "none" : "all"; render(); },
  photos: () => ask("photos", "qPhotos", "photo", "qAllow", () => { S.access = "media"; gotAccess(); }, () => { if (S.access === "none") { S.refused = true; render(true); } }),
  settings: () => { S.setScroll = 0; go("settings"); },
  phonename: askPhoneName,
  hidden: () => { S.hidden = !S.hidden; changed(); render(); },
  /* Android asks only once. After that, the answer can only be changed in Android's own settings. */
  perm: el => { const p = el.dataset.i, q = { notif: ["qNotif", "bell", "qAllow"], cam: ["qCamera", "camera", "qWhile"], local: ["qLocal", "wifi", "qAllow"] }[p]; if (S.perms[p] === undefined) ask(p, ...q, render, render); else go("sysperm"); },
  permswitch: el => { const p = el.dataset.i; S.perms[p] = !S.perms[p]; if (p === "local" && !S.perms.local && S.session) stopSession(false); else render(); },
  web: el => { const w = { help: ["hpHelp", "vlatkod.github.io/freight-commander/support.html"], report: ["hpReport", "github.com/vlatkod/freight-commander/issues"], privacy: ["hpPriv", "vlatkod.github.io/freight-commander/privacy.html"], code: ["hpCode", "github.com/vlatkod/freight-commander"] }[el.dataset.i]; dialog({ title: T(w[0]), body: T("hpWeb"), html: `<p class="small weburl" dir="ltr">${w[1]}</p>`, acts: [{ key: "close" }] }); },
  licences: () => dialog({ title: T("hpLic"), body: T("hpLicB"), acts: [{ key: "close" }] }),
  scan: startScan,
  camagain: startScan,
  localagain: () => needLocal(S.afterLocal),
  address: () => go("address"),
  sendaddr: () => {
    if (!checkAddr(true)) { $("#addr").focus(); return; }
    needLocal(() => { if (S.sim.blocked) { go("blocked", false); return; } S.digits = String(Math.floor(100000 + Math.random() * 900000)); go("digits", false); });
  },
  match: () => { go("connecting", false); later(connected, 1500); },
  connect: connectMac,
  session: () => go("session"),
  stop: requestStop,
  forget: () => dialog({ title: T("stRmQ"), body: T("stRmB"), acts: [{ key: "cancel" }, { key: "stRemove", cls: "bad", run: () => { S.mac = null; S.session = null; clearTimeout(dropTimer); render(true); snack(T("stRmd")); } }] }),
  lang: () => choose("stLang", [["system", t("stSystem")], ...LANGS.map(l => [l.code, l.name, l.code])], pref.lang, v => { pref.lang = v; applyPrefs(); render(); }),
  theme: () => choose("stTheme", [["system", t("stSystem")], ["light", t("stLight")], ["dark", t("stDark")]], pref.theme, v => { pref.theme = v; applyPrefs(); render(); }),
  simopen: () => { $("#sim").classList.add("open"); $("#sim button:not(:disabled)").focus(); },
  shade: () => toggleShade(!S.shade),
  shadeoff: () => toggleShade(false),
  noop: () => {},
  bt: () => { S.bt = !S.bt; renderShade(); },
  torch: () => { S.torch = !S.torch; renderShade(); },
  tile: () => {
    if (S.session) { requestStop(); return; }
    toggleShade(false);
    if (S.access === "none") { S.accessFrom = "home"; S.stack = [S.screen]; go("access", false); return; }
    if (!S.mac) { startScan(); return; }
    S.stack = ["home"]; S.screen = "home"; connectMac();
  },
  open: () => { toggleShade(false); S.stack = ["home"]; go("session", false); }
};
const dark = matchMedia("(prefers-color-scheme: dark)");
function applyPrefs() {
  document.documentElement.lang = lang();
  document.documentElement.dir = LANGS.find(l => l.code === lang()).dir;
  document.documentElement.dataset.theme = pref.theme === "system" ? (dark.matches ? "dark" : "light") : pref.theme;
  $("#pull").setAttribute("aria-label", t("shOpen"));
}
document.addEventListener("click", e => {
  const d = e.target.closest("[data-dlg]");
  if (d) { const x = dlgActs[+d.dataset.dlg]; if (x && x.check && !x.check()) return; $("#ovl").onclick = null; closeDialog(); if (x && x.run) x.run(); return; }
  const s = e.target.closest("[data-sim]");
  if (s) { simulate(s.dataset.sim); return; }
  const a = e.target.closest("[data-act]");
  if (a && ACT[a.dataset.act]) ACT[a.dataset.act](a);
});
document.addEventListener("focusout", e => { if (e.target.id === "addr" && $("#addr") && !(e.relatedTarget && e.relatedTarget.closest('[data-act="back"]'))) checkAddr(false); });
document.addEventListener("input", e => { if (e.target.id === "addr" && !$("#addrErr").hidden) checkAddr(false); if (e.target.id === "fq") { S.f.q = e.target.value; $("#fbody").scrollTop = 0; redrawBody(); } });
document.addEventListener("keydown", e => {
  if (e.key === "Enter" && e.target.id === "addr") { e.preventDefault(); ACT.sendaddr(); }
  if (e.key === "Enter" && e.target.id === "fname") { e.preventDefault(); $("#ovl .acts button:last-child").click(); }
  if (e.key !== "Escape") return;
  if ($("#sim").classList.contains("open")) { $("#sim").classList.remove("open"); return; }
  if (dlgActs.length) { const c = dlgActs.find(x => x.key === "cancel" || x.key === "seKeep" || x.key === "close"); if (c) { $("#ovl").onclick = null; closeDialog(); } return; }
  back();
});
/* swipe down from the top edge */
let pullY = null;
$("#pull").addEventListener("pointerdown", e => { pullY = e.clientY; });
addEventListener("pointerup", e => { if (pullY !== null && e.clientY - pullY > 40 && !S.shade) toggleShade(true); pullY = null; });
dark.addEventListener("change", applyPrefs);

applyPrefs();
render(true);
booted = true;
setInterval(tick, 250);
})();
