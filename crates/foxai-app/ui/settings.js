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

  // ── Account (C8 §6) ──
  // Signing in runs the C2 device flow in Rust; this page only shows the user
  // code and the progress events. The balance wording comes from
  // `foxai_core::balance` (via account_status), so the app and `finalclues status`
  // agree.
  let signInCode = null;
  let signingIn = false;

  function accountEl() {
    return document.getElementById("account");
  }

  function button(label, className, onClick) {
    const el = document.createElement("button");
    el.className = className;
    el.textContent = label;
    el.addEventListener("click", onClick);
    return el;
  }

  function appendRow(parent, label, value) {
    const row = document.createElement("div");
    row.className = "row";
    const l = document.createElement("label");
    l.textContent = label;
    const v = document.createElement("span");
    v.className = "value";
    v.textContent = value;
    row.appendChild(l);
    row.appendChild(v);
    parent.appendChild(row);
  }

  function renderSignedOut() {
    const el = accountEl();
    if (!el) return;
    el.innerHTML = "";
    const note = document.createElement("div");
    note.className = "muted";
    note.textContent = "You are not signed in.";
    el.appendChild(note);

    const actions = document.createElement("div");
    actions.className = "account-actions";
    actions.appendChild(button("Sign in", "signin", startSignIn));
    el.appendChild(actions);
  }

  function renderSigningIn(code) {
    const el = accountEl();
    if (!el) return;
    el.innerHTML = "";
    const note = document.createElement("div");
    note.className = "muted";
    note.textContent = "Waiting for approval… Enter this code on the FinalClues website:";
    el.appendChild(note);

    const userCode = document.createElement("div");
    userCode.className = "user-code";
    userCode.textContent = code && code.userCode ? code.userCode : "";
    el.appendChild(userCode);

    const actions = document.createElement("div");
    actions.className = "account-actions";
    if (code && code.verificationUriComplete) {
      actions.appendChild(button("Open the sign-in page", "signin", function () {
        invoke("open_sign_in_page", { url: code.verificationUriComplete }).catch(function (err) {
          setStatus("Could not open the sign-in page: " + err, false);
        });
      }));
    }
    actions.appendChild(button("Cancel", "cancel", cancelSignIn));
    el.appendChild(actions);
  }

  function renderSignedIn(status) {
    const el = accountEl();
    if (!el) return;
    el.innerHTML = "";
    appendRow(el, "Email", status.email);
    appendRow(el, "Balance", status.balance || "");

    const actions = document.createElement("div");
    actions.className = "account-actions";

    const buy = button("Add credits", "buy", function () {
      invoke("open_buy_page").catch(function (err) {
        setStatus("Could not open the account page: " + err, false);
      });
    });
    if (!status.buyUrl) {
      buy.disabled = true;
      buy.title = "Set account.site_url to add credits";
    }
    actions.appendChild(buy);
    actions.appendChild(button("Sign out", "signout", signOut));
    el.appendChild(actions);
  }

  function renderAccount(status) {
    if (!status || !status.loggedIn) {
      if (signingIn) renderSigningIn(signInCode);
      else renderSignedOut();
      return;
    }
    renderSignedIn(status);
  }

  async function startSignIn() {
    signingIn = true;
    signInCode = null;
    renderAccount(null);
    setStatus("Opening the sign-in page…");
    try {
      await invoke("account_sign_in");
    } catch (err) {
      signingIn = false;
      setStatus("Could not start sign in: " + err, false);
      loadAccount();
    }
  }

  async function cancelSignIn() {
    try {
      await invoke("account_sign_in_cancel");
    } catch (err) {
      setStatus("Could not cancel sign in: " + err, false);
    }
    signingIn = false;
    signInCode = null;
    setStatus("Sign in cancelled.");
    loadAccount();
  }

  async function signOut() {
    try {
      await invoke("account_sign_out");
      setStatus("Signed out.", true);
    } catch (err) {
      setStatus("Could not sign out: " + err, false);
    }
    signingIn = false;
    signInCode = null;
    loadAccount();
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
      // C8 §6: the background device login reports the code, then its progress
      // and result.
      event.listen("signin-code", function (e) {
        const payload = (e && e.payload) || {};
        signInCode = payload;
        signingIn = true;
        setStatus("Waiting for approval…");
        renderAccount(null);
      });

      event.listen("signin-status", function (e) {
        const payload = (e && e.payload) || {};
        if (payload.state === "slow_down") setStatus("Still waiting for approval…");
      });

      event.listen("signin-result", function (e) {
        const payload = (e && e.payload) || {};
        signingIn = false;
        signInCode = null;
        if (payload.ok) {
          setStatus("Signed in as " + (payload.email || "your account") + ".", true);
          loadAccount();
          loadNotice();
        } else if (payload.cancelled) {
          setStatus("Sign in cancelled.");
          loadAccount();
        } else {
          setStatus("Sign in failed: " + (payload.error || "unknown error"), false);
          loadAccount();
        }
      });

      // Signed out at start without tokens, or after a revoked 4401 (C3/C8 §4).
      event.listen("signed-out", function () {
        signingIn = false;
        signInCode = null;
        loadAccount();
      });

      // Another window asks this one to scroll to a section (the overlay's
      // Sign in button, C8 §6).
      event.listen("reveal-section", function (e) {
        const payload = (e && e.payload) || {};
        if (payload.section === "account") revealAccount();
        if (payload.section === "notice") {
          const section = document.getElementById("notice-section");
          if (section && section.scrollIntoView) section.scrollIntoView({ behavior: "smooth" });
        }
      });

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
        if (payload.section === "login" || payload.section === "account") {
          loadAccount();
          revealAccount();
        }
      });
    }
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }
})();
