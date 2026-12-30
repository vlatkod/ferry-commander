(() => {
  "use strict";
  const c = window.FERRY_SITE || {};
  const all = s => Array.from(document.querySelectorAll(s));
  if (c.repo) all("[data-repo]").forEach(a => { a.href = c.repo + a.dataset.repo; });

  const store = document.querySelector("#store");
  if (store && c.appStore) {
    store.querySelector("a").href = c.appStore;
    store.classList.add("is-live");
  }
  const brew = document.querySelector("#brew");
  if (brew && c.homebrew) brew.classList.add("is-live");

  const cli = document.querySelector("#cli");
  if (cli && c.terminal) cli.classList.add("is-live");

  const download = document.querySelector("#download");
  if (download && c.download) download.classList.add("is-live");

  const android = document.querySelector("#android");
  if (android && c.android) android.classList.add("is-live");

  const play = document.querySelector("#play");
  if (play && c.playStore) {
    play.querySelector("a").href = c.playStore;
    play.classList.add("is-live");
    play.hidden = false;
  }

  if (c.appStore || c.homebrew || c.terminal || c.download) {
    all("[data-status]").forEach(el => { el.hidden = true; });
    all("[data-main]").forEach(a => { a.hidden = false; });
  }

  all(".copy").forEach(copy => copy.addEventListener("click", async () => {
    const item = copy.closest("li"), code = item.querySelector("code"), said = item.querySelector("[data-copied]");
    try {
      await navigator.clipboard.writeText(code.textContent.trim());
      copy.textContent = "Copied";
      said.textContent = "Command copied";
    } catch {
      const r = document.createRange();
      r.selectNodeContents(code);
      const s = getSelection();
      s.removeAllRanges();
      s.addRange(r);
      copy.textContent = "Press ⌘C";
      said.textContent = "Command selected. Press Command C to copy.";
    }
    setTimeout(() => { copy.textContent = "Copy"; said.textContent = ""; }, 2500);
  }));
})();
