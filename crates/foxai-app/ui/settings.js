// Settings window logic: config editing, account status and the privacy notice.
// Uses Tauri's global (`window.__TAURI__`) directly through the invoke/listen
// helpers; the commands live in crates/foxai-app/src/commands.rs.
(function () {
  "use strict";

  const tauri = window.__TAURI__ || {};
  const core = tauri.core || {};
  const event = tauri.event || {};
  const invoke = typeof core.invoke === "function"
    ? core.invoke
    : function () { return Promise.reject(new Error("Tauri invoke is unavailable")); };

  function statusLine() {
    return document.getElementById("status-line");
  }

  function setStatus(text, ok) {
    const el = statusLine();
    if (!el) return;
    el.textContent = text || "";
    el.className = ok === true ? "flash-ok" : ok === false ? "flash-err" : "";
  }

  // ── Account ──
  // Integer US cents as dollars with two decimals; zero and negative print as
  // $0.00 (the balance may go below zero after the last session's overrun).
  function formatDollars(cents) {
    if (!cents || cents <= 0) return "$0.00";
    const rest = String(cents % 100).padStart(2, "0");
    return "$" + Math.floor(cents / 100) + "." + rest;
  }

  function creditsText(status) {
    if (status.unlimited) return "unlimited";
    const balance = formatDollars(status.balanceCents);
    if (status.minutes === 0) return balance + " — top up from $5";
    return balance + " (≈ " + status.minutes + " min)";
  }

  function renderAccount(status) {
    const el = document.getElementById("account");
    if (!el) return;
    el.innerHTML = "";
    if (!status || !status.loggedIn) {
      const note = document.createElement("div");
      note.textContent = status && status.email
        ? "Not signed in (" + status.email + "). Run `foxai login` in a terminal."
        : "Not signed in. Run `foxai login` in a terminal.";
      el.appendChild(note);
      return;
    }
    const rows = [
      ["Email", status.email],
      ["Balance", creditsText(status)],
    ];
    for (const [label, value] of rows) {
      const row = document.createElement("div");
      row.className = "row";
      const l = document.createElement("label");
      l.textContent = label;
      const v = document.createElement("span");
      v.className = "value";
      v.textContent = value;
      row.appendChild(l);
      row.appendChild(v);
      el.appendChild(row);
    }

    const buy = document.createElement("button");
    buy.className = "buy";
    buy.textContent = "Add credits";
    if (status.buyUrl) {
      buy.addEventListener("click", function () {
        invoke("open_buy_page").catch(function (err) {
          setStatus("Could not open the account page: " + err, false);
        });
      });
    } else {
      buy.disabled = true;
      buy.title = "Set account.site_url to add credits";
    }
    el.appendChild(buy);
  }

  function revealAccount() {
    const section = document.getElementById("account-section");
    if (section && section.scrollIntoView) section.scrollIntoView({ behavior: "smooth" });
  }

  async function loadAccount() {
    try {
      renderAccount(await invoke("account_status"));
    } catch (err) {
      renderAccount(null);
      setStatus("Could not load the account: " + err, false);
    }
  }

  // ── Configuration ──
  function renderConfig(entries) {
    const el = document.getElementById("config");
    if (!el) return;
    el.innerHTML = "";
    for (const entry of entries) {
      const wrap = document.createElement("div");
      wrap.className = "entry";

      const row = document.createElement("div");
      row.className = "row";

      const label = document.createElement("label");
      label.textContent = entry.key;

      const input = document.createElement("input");
      input.type = "text";
      input.value = entry.value;
      input.setAttribute("aria-label", entry.key);

      const save = document.createElement("button");
      save.className = "save";
      save.textContent = "Save";

      save.addEventListener("click", async function () {
        save.disabled = true;
        try {
          const saved = await invoke("config_set", { key: entry.key, value: input.value });
          input.value = saved;
          setStatus(entry.key + " = " + saved, true);
        } catch (err) {
          setStatus("Could not save " + entry.key + ": " + err, false);
        } finally {
          save.disabled = false;
        }
      });

      row.appendChild(label);
      row.appendChild(input);
      row.appendChild(save);
      wrap.appendChild(row);

      if (entry.description) {
        const desc = document.createElement("div");
        desc.className = "desc";
        desc.textContent = entry.description;
        wrap.appendChild(desc);
      }
      el.appendChild(wrap);
    }
  }

  async function loadConfig() {
    try {
      renderConfig(await invoke("config_list"));
    } catch (err) {
      setStatus("Could not load the configuration: " + err, false);
    }
  }

  // ── Privacy and usage notice (C5) ──
  let currentNoticeVersion = null;

  function renderNotice(notice) {
    const content = document.getElementById("notice-content");
    const versionEl = document.getElementById("notice-version");
    const accept = document.getElementById("notice-accept");
    if (!content) return;

    currentNoticeVersion = notice && typeof notice.version === "number" ? notice.version : null;
    if (versionEl) {
      versionEl.textContent = currentNoticeVersion ? "v" + currentNoticeVersion : "";
    }

    const markdown = notice && notice.markdown ? notice.markdown : "";
    if (markdown.trim()) {
      if (typeof marked !== "undefined" && typeof marked.parse === "function") {
        content.innerHTML = marked.parse(markdown);
      } else {
        content.textContent = markdown;
      }
    } else if (notice && notice.url) {
      content.textContent = "Could not download the notice text. Read it at " + notice.url;
    } else {
      content.textContent = "No notice available.";
    }
    if (accept) accept.disabled = currentNoticeVersion === null;
  }

  async function loadNotice() {
    try {
      renderNotice(await invoke("notice"));
    } catch (err) {
      const content = document.getElementById("notice-content");
      if (content) content.textContent = "Could not load the notice: " + err;
      setStatus("Could not load the notice: " + err, false);
    }
  }

  async function acceptNotice() {
    const accept = document.getElementById("notice-accept");
    if (currentNoticeVersion === null || !accept) return;
    accept.disabled = true;
    try {
      const version = await invoke("notice_accept", { version: currentNoticeVersion });
      setStatus("Notice v" + version + " accepted.", true);
    } catch (err) {
      setStatus("Could not accept the notice: " + err, false);
      accept.disabled = false;
    }
  }

  function init() {
    const close = document.getElementById("close-btn");
    if (close) {
      close.addEventListener("click", function () {
        invoke("close_window").catch(function () { /* window may already be gone */ });
      });
    }
    const accept = document.getElementById("notice-accept");
    if (accept) accept.addEventListener("click", acceptNotice);

    loadAccount();
    loadConfig();
    loadNotice();

    // C3/C5: realtime refused the handshake because the notice is old. Show it.
    if (typeof event.listen === "function") {
      event.listen("hello-error", function (e) {
        const payload = (e && e.payload) || {};
        if (payload.code === "notice") {
          setStatus("A new privacy and usage notice must be accepted.", false);
          loadNotice();
          const section = document.getElementById("notice-section");
          if (section && section.scrollIntoView) section.scrollIntoView({ behavior: "smooth" });
        }
        // C3/C7: out of credits (`plan` is `none` or `limit`). Show the dollar
        // balance and the Add credits button.
        if (payload.code === "plan" || payload.code === "limit") {
          setStatus(payload.message || "You are out of credits — top up from $5.", false);
          loadAccount();
          revealAccount();
        }
      });

      // C4 mid-session limit: a `status` frame with component `plan`.
      event.listen("status", function (e) {
        const payload = (e && e.payload) || {};
        if (payload.component === "plan" && payload.state === "limit") {
          setStatus(payload.message || "You are out of credits — top up from $5.", false);
          loadAccount();
          revealAccount();
        }
      });

      // Focused again (the user may have logged in from a terminal).
      event.listen("refresh-account", function () {
        loadAccount();
      });

      // Connection indicator status line.
      event.listen("connection-status", function (e) {
        const payload = (e && e.payload) || {};
        const connected = payload.state === "connected";
        setStatus("Connection: " + (connected ? "connected" : "disconnected"), connected);
      });

      // A fatal realtime reason: show the message and open the right section.
      event.listen("fatal", function (e) {
        const payload = (e && e.payload) || {};
        if (payload.message) setStatus(payload.message, false);
        if (payload.section === "notice") {
          loadNotice();
          const section = document.getElementById("notice-section");
          if (section && section.scrollIntoView) section.scrollIntoView({ behavior: "smooth" });
        }
        if (payload.section === "login") loadAccount();
      });
    }
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }
})();
