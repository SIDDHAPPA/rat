"use strict";
(() => {
  const root = document.currentScript.dataset.root, page = document.documentElement, $ = (s, e = document) => e.querySelector(s);

  // Light and dark. Without a choice, the page follows the computer's setting.
  $(".theme").addEventListener("click", () => {
    const dark = page.dataset.theme ? page.dataset.theme === "dark" : matchMedia("(prefers-color-scheme: dark)").matches;
    page.dataset.theme = dark ? "light" : "dark";
    try { localStorage.setItem("theme", page.dataset.theme); } catch {}
  });

  // The menu on small screens.
  const menuButton = $(".menu-button");
  const showMenu = (open) => {
    document.body.classList.toggle("menu-open", open);
    menuButton.setAttribute("aria-expanded", open);
  };
  menuButton.addEventListener("click", () => showMenu(!document.body.classList.contains("menu-open")));
  const here = $(".side [aria-current]");
  if (here) $(".side").scrollTop = here.offsetTop - innerHeight / 3;

  for (const box of document.querySelectorAll(".code:not(.plain)")) {
    const button = document.createElement("button");
    button.className = "copy";
    button.textContent = "Copy";
    button.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText($("code", box).textContent + "\n");
        button.textContent = "Copied";
      } catch { button.textContent = "Select and copy by hand"; }
      setTimeout(() => (button.textContent = "Copy"), 1500);
    });
    box.append(button);
  }

  // The examples on the home page.
  const tabs = [...document.querySelectorAll("[role=tab]")];
  const choose = (tab) => {
    for (const t of tabs) {
      const on = t === tab;
      t.setAttribute("aria-selected", on);
      t.tabIndex = on ? 0 : -1;
      document.getElementById(t.getAttribute("aria-controls")).hidden = !on;
    }
  };
  tabs.forEach((tab, i) => {
    tab.addEventListener("click", () => choose(tab));
    tab.addEventListener("keydown", (e) => {
      const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (!step) return;
      const next = tabs[(i + step + tabs.length) % tabs.length];
      choose(next);
      next.focus();
    });
  });

  // Marks the section that is being read.
  const links = new Map([...document.querySelectorAll(".toc a")].map((a) => [decodeURIComponent(a.hash.slice(1)), a]));
  if (links.size) {
    const heads = [...links.keys()].map((id) => document.getElementById(id));
    const mark = () => {
      const now = heads.findLast((h) => h.getBoundingClientRect().top < 140) ?? heads[0];
      for (const [id, a] of links) a.classList.toggle("now", id === now.id);
    };
    addEventListener("scroll", mark, { passive: true });
    mark();
  }

  // Search. The list of pages is only loaded when somebody searches.
  const dialog = $(".search"), input = $("input", dialog), list = $(".results"), hint = $(".hint");
  let loading, found = [], at = 0;
  const load = () => (loading ??= new Promise((done) => {
    const script = document.createElement("script");
    script.src = root + "search.js";
    script.onload = () => done(ratSearch.map(([t, u, b, k, p, s]) => ({ t, u, b, k, p, s, low: t.toLowerCase(), body: b.toLowerCase() })));
    script.onerror = () => { loading = undefined; hint.textContent = "Search couldn't be loaded. Check your connection and try again."; };
    document.head.append(script);
  }));
  const score = (r, words, all) => {
    const name = r.low.replace("()", "").split(".").pop(), whole = r.low.replace("()", "");
    const full = `${r.p.toLowerCase()}.${whole}`;
    if (full === all) return 200;
    let n = name === all || whole === all ? 100 : 0;
    for (const w of words) {
      const i = r.low.indexOf(w);
      if (i === 0 || name.startsWith(w)) n += 30;
      else if (i > 0) n += 15;
      else if (r.p.toLowerCase().includes(w)) n += 6;
      else if (r.body.includes(w)) n += 3;
      else return 0;
    }
    return n + (r.k === "p" ? 4 : r.k === "f" ? 3 : 0);
  };
  const mark = (i) => {
    at = i;
    [...list.children].forEach((li, k) => {
      li.firstChild.classList.toggle("now", k === i);
      if (k === i) li.scrollIntoView({ block: "nearest" });
    });
  };
  const search = async () => {
    const all = input.value.trim().toLowerCase();
    if (!all) {
      list.replaceChildren();
      found = [];
      hint.textContent = "Try split, KeyError, read a file or sorted.";
      return;
    }
    const records = await load(), words = all.replace(/\(\)?$/, "").split(/\s+/);
    if (input.value.trim().toLowerCase() !== all) return;
    found = records.map((r) => [score(r, words, all.replace(/\(\)?$/, "")), r]).filter(([n]) => n).sort((a, b) => b[0] - a[0]).slice(0, 30).map(([, r]) => r);
    list.replaceChildren(...found.map((r, i) => {
      const li = document.createElement("li"), a = document.createElement("a"), b = document.createElement("b"), where = document.createElement("small"),
        text = document.createElement("span"), hit = r.body.indexOf(words[0]);
      a.href = root + r.u;
      b.textContent = r.t;
      if (r.k === "f") b.className = "f";
      where.textContent = r.k === "p" ? r.s : r.p;
      text.textContent = hit > 60 ? "…" + r.b.slice(hit - 30, hit + 160) : r.b.slice(0, 190);
      a.append(b, where, text);
      a.addEventListener("click", () => dialog.close());
      a.addEventListener("pointermove", () => mark(i));
      li.append(a);
      return li;
    }));
    hint.textContent = found.length ? "" : `Nothing found for “${input.value.trim()}”. Try a shorter word.`;
    if (found.length) mark(0);
  };
  const openSearch = () => {
    if (dialog.open) return;
    dialog.showModal();
    input.select();
    load();
    search();
  };
  $(".find").addEventListener("click", openSearch);
  input.addEventListener("input", search);
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (found.length) mark((at + (e.key === "ArrowDown" ? 1 : -1) + found.length) % found.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      list.children[at]?.firstChild.click();
    }
  });
  dialog.addEventListener("click", (e) => e.target === dialog && dialog.close());
  addEventListener("keydown", (e) => {
    const typing = e.target.closest?.("input, textarea");
    if ((e.key === "/" && !typing) || (e.key.toLowerCase() === "k" && (e.metaKey || e.ctrlKey))) {
      e.preventDefault();
      openSearch();
    } else if (e.key === "Escape") showMenu(false);
  });
})();
