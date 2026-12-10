// The Settings view inside the single overlay window.
//
// The old standalone settings page is merged here: Meeting / About you /
// Overlay / Shortcuts / Permissions / Account groups with plain labels, short
// help and real controls (toggles, select, path fields, a slider and shortcut
// fields). Internal keys (server URLs, device id, download URL, notice version)
// are never rendered.
(function () {
  "use strict";

  const api = window.fclues;

  const INTERNAL_KEYS = new Set([
    "account.api_base_url",
    "account.realtime_url",
    "account.download_url",
    "account.device_id",
    "account.email",
    "account.site_url",
    "notice.accepted_version",
    "memory.acknowledged",
  ]);

  const INTERNAL_PREFIXES = ["notice."];

  let root = null;
  let mounted = false;
  let currentSection = null;
  let options = { languages: [], shortcuts: [] };
  let config = {};
  let account = null;
  let notice = null;
  let signIn = { active: false, code: null, status: "", failed: "" };
  let permissionState = {};
  let permissionBusy = "";
  let permissionTimer = null;
  let permissionDrawn = "";

  // ── DOM helpers ────────────────────────────────────────────────────────

  function div(className) {
    const el = document.createElement("div");
    if (className) el.className = className;
    return el;
  }

  function span(className, text) {
    const el = document.createElement("span");
    if (className) el.className = className;
    if (text !== undefined) el.textContent = text;
    return el;
  }

  function paragraph(className, text) {
    const el = document.createElement("p");
    if (className) el.className = className;
    if (text !== undefined) el.textContent = text;
    return el;
  }

  // Help/description paragraph with a stable id, so a field can point its
  // aria-describedby at it.
  function describedParagraph(className, text, id) {
    const el = paragraph(className, text);
    if (id) el.id = id;
    return el;
  }

  function helpIdFor(key) {
    return "settings-help-" + key.replace(/\./g, "-");
  }

  function button(label, variant, onClick) {
    const el = document.createElement("button");
    el.type = "button";
    el.className = "button button-" + variant;
    el.textContent = label;
    if (onClick) el.addEventListener("click", onClick);
    return el;
  }

  function setStatus(text, ok) {
    if (!root) return;
    const line = root.querySelector("#settings-status");
    if (!line) return;
    line.textContent = text || "";
    line.className = "status-line" + (ok === true ? " is-ok" : ok === false ? " is-error" : "");
  }

  function humanAction(action) {
    const words = String(action || "").replace(/_/g, " ");
    return words.charAt(0).toUpperCase() + words.slice(1);
  }

  function configValue(key) {
    return config[key] ? config[key].value : "";
  }

  function saveKey(key, value, input, onSaved) {
    return api.invoke("config_set", { key: key, value: value }).then(function (saved) {
      if (config[key]) config[key].value = saved;
      if (input) input.value = saved;
      setStatus("Saved " + friendlyName(key) + ".", true);
      if (onSaved) onSaved(saved);
      return saved;
    }).catch(function (err) {
      setStatus("Could not save " + friendlyName(key) + ": " + err, false);
      throw err;
    });
  }

  const FRIENDLY = {
    "meeting.folder_mode": "folder meeting mode",
    "meeting.quick_mode": "quick meeting mode",
    "voice.programming_language": "answer language",
    "voice.capture_mic": "microphone capture",
    "voice.auto_screenshot": "automatic screenshots",
    "voice.stt_keyterms": "words to recognise",
    "profile.resume_path": "résumé file",
    "profile.profile_path": "profile file",
    "project.workspace_dir": "project folder",
    "ui.opacity": "opacity",
    "ui.click_through": "stealth mode",
    "ui.detect_calls": "call detection",
    "ui.suggest_folders": "folder suggestions",
  };

  const LANGUAGE_LABELS = {
    python: "Python",
    cpp: "C++",
    java: "Java",
    javascript: "JavaScript",
    typescript: "TypeScript",
    rust: "Rust",
    c: "C",
  };

  function languageLabel(value) {
    return LANGUAGE_LABELS[value] || humanAction(value);
  }

  function modeName(value) {
    return value === "notes" ? "Notes (transcribing only)" : "Assist (live answers)";
  }

  function friendlyName(key) {
    return FRIENDLY[key] || humanAction(key.split(".").pop());
  }

  // ── Controls ───────────────────────────────────────────────────────────

  function toggleField(key, label, help) {
    const field = div("field");
    const row = div("field-row");
    const name = span("field-label", label);
    row.appendChild(name);

    const toggle = document.createElement("label");
    toggle.className = "toggle";
    const input = document.createElement("input");
    input.type = "checkbox";
    input.checked = configValue(key) === "true";
    input.setAttribute("role", "switch");
    input.setAttribute("aria-checked", input.checked ? "true" : "false");
    input.setAttribute("aria-label", label);
    const helpId = helpIdFor(key);
    if (help) input.setAttribute("aria-describedby", helpId);
    const track = span("toggle-track");
    track.appendChild(span("toggle-thumb"));
    const state = span("toggle-state", input.checked ? "On" : "Off");
    toggle.append(input, track, state);
    toggle.title = key;

    input.addEventListener("change", function () {
      const wanted = input.checked;
      input.setAttribute("aria-checked", wanted ? "true" : "false");
      input.disabled = true;
      saveKey(key, wanted ? "true" : "false").then(function () {
        state.textContent = wanted ? "On" : "Off";
      }).catch(function () {
        input.checked = !wanted;
        input.setAttribute("aria-checked", input.checked ? "true" : "false");
        state.textContent = input.checked ? "On" : "Off";
      }).finally(function () {
        input.disabled = false;
      });
    });
    row.appendChild(toggle);
    field.appendChild(row);
    if (help) field.appendChild(describedParagraph("field-desc", help, helpId));
    return field;
  }

  function selectField(key, label, help, values, labels) {
    const field = div("field");
    const row = div("field-row");
    const id = "settings-input-" + key.replace(/\./g, "-");
    const name = document.createElement("label");
    name.className = "field-label";
    name.htmlFor = id;
    name.textContent = label;
    const select = document.createElement("select");
    select.className = "field-input field-select";
    select.id = id;
    values.forEach(function (value) {
      const option = document.createElement("option");
      option.value = value;
      option.textContent = labels ? labels(value) : humanAction(value);
      select.appendChild(option);
    });
    select.value = configValue(key);
    const helpId = helpIdFor(key);
    if (help) select.setAttribute("aria-describedby", helpId);
    select.addEventListener("change", function () {
      saveKey(key, select.value).catch(function () {});
    });
    row.append(name, select);
    field.appendChild(row);
    if (help) field.appendChild(describedParagraph("field-desc", help, helpId));
    return field;
  }

  function pathField(key, label, help, placeholder) {
    const field = div("field");
    const row = div("field-row");
    const id = "settings-input-" + key.replace(/\./g, "-");
    const name = document.createElement("label");
    name.className = "field-label";
    name.htmlFor = id;
    name.textContent = label;
    const input = document.createElement("input");
    input.type = "text";
    input.className = "field-input";
    input.id = id;
    input.value = configValue(key);
    input.placeholder = placeholder || "";
    input.autocomplete = "off";
    input.spellcheck = false;
    const helpId = helpIdFor(key);
    if (help) input.setAttribute("aria-describedby", helpId);
    const save = button("Save", "secondary", function () {
      saveKey(key, input.value, input).catch(function () {});
    });
    input.addEventListener("keydown", function (event) {
      if (event.key === "Enter") {
        event.preventDefault();
        save.click();
      }
    });
    row.append(name, input, save);
    field.appendChild(row);
    if (help) field.appendChild(describedParagraph("field-desc", help, helpId));
    return field;
  }

  function textField(key, label, help) {
    const field = div("field");
    const row = div("field-row");
    const id = "settings-input-" + key.replace(/\./g, "-");
    const name = document.createElement("label");
    name.className = "field-label";
    name.htmlFor = id;
    name.textContent = label;
    const input = document.createElement("input");
    input.type = "text";
    input.className = "field-input";
    input.id = id;
    input.value = configValue(key);
    input.autocomplete = "off";
    input.spellcheck = false;
    const helpId = helpIdFor(key);
    if (help) input.setAttribute("aria-describedby", helpId);
    const save = button("Save", "secondary", function () {
      saveKey(key, input.value, input).catch(function () {});
    });
    input.addEventListener("keydown", function (event) {
      if (event.key === "Enter") {
        event.preventDefault();
        save.click();
      }
    });
    row.append(name, input, save);
    field.appendChild(row);
    if (help) field.appendChild(describedParagraph("field-desc", help, helpId));
    return field;
  }

  function sliderField(key, label, help) {
    const field = div("field");
    const row = div("field-row");
    const name = span("field-label", label);
    const value = span("slider-value", Math.round(Number(configValue(key) || 0.95) * 100) + "%");
    const input = document.createElement("input");
    input.type = "range";
    input.className = "field-slider";
    input.min = "0.1";
    input.max = "1";
    input.step = "0.05";
    input.value = String(Number(configValue(key) || 0.95));
    input.setAttribute("aria-label", label);
    const helpId = helpIdFor(key);
    if (help) input.setAttribute("aria-describedby", helpId);
    input.addEventListener("input", function () {
      const alpha = Number(input.value);
      value.textContent = Math.round(alpha * 100) + "%";
      document.documentElement.style.setProperty("--panel-alpha", (alpha * 100) + "%");
    });
    input.addEventListener("change", function () {
      saveKey(key, input.value).catch(function () {});
    });
    row.append(name, input, value);
    field.appendChild(row);
    if (help) field.appendChild(describedParagraph("field-desc", help, helpId));
    return field;
  }

  // ── Groups ─────────────────────────────────────────────────────────────

  function group(id, title, icon, hint) {
    const section = document.createElement("section");
    section.className = "settings-group";
    section.id = "settings-section-" + id;
    section.setAttribute("aria-labelledby", "settings-title-" + id);
    const heading = document.createElement("h2");
    heading.className = "group-title";
    heading.id = "settings-title-" + id;
    if (icon && window.Icons) heading.appendChild(window.Icons.svg(icon, { size: 14 }));
    heading.appendChild(document.createTextNode(title));
    section.appendChild(heading);
    if (hint) section.appendChild(paragraph("group-hint", hint));
    const host = div("fields");
    host.id = "settings-fields-" + id;
    section.appendChild(host);
    return { section: section, host: host };
  }

  function buildSkeleton() {
    root.replaceChildren();
    const heading = div("settings-heading");
    heading.appendChild(paragraph("settings-title", "Settings"));
    heading.appendChild(paragraph("settings-subtitle",
      "Everything here is stored in your local configuration file."));
    root.appendChild(heading);

    const meeting = group("meeting", "Meeting", "mic",
      "How FinalClues listens and what the answers assume.");
    root.appendChild(meeting.section);

    const about = group("about", "About you", "user",
      "Files FinalClues may use to personalise answers.");
    root.appendChild(about.section);

    const overlay = group("overlay", "Overlay", "eye",
      "How the panel looks and behaves over other apps.");
    root.appendChild(overlay.section);

    const shortcuts = group("shortcuts", "Shortcuts", "keyboard",
      "Global accelerators. Use CmdOrCtrl, Shift and Alt, for example Alt+R.");
    root.appendChild(shortcuts.section);

    const permissions = group("permissions", "Permissions", "shield-check",
      "macOS asks once for each; you can change them later in System Settings.");
    root.appendChild(permissions.section);

    const account = group("account", "Account", "user", "");
    root.appendChild(account.section);

    const footer = div("settings-footer");
    const status = paragraph("status-line", "");
    status.id = "settings-status";
    footer.appendChild(status);
    root.appendChild(footer);

    return {
      meeting: meeting.host,
      about: about.host,
      overlay: overlay.host,
      shortcuts: shortcuts.host,
      permissions: permissions.host,
      account: account.host,
    };
  }

  let hosts = null;

  // ── Configuration groups ───────────────────────────────────────────────

  function renderMeeting() {
    if (!hosts) return;
    hosts.meeting.replaceChildren();
    const languages = options.languages && options.languages.length
      ? options.languages
      : ["python", "cpp", "java", "javascript", "typescript", "rust", "c"];
    hosts.meeting.appendChild(selectField(
      "meeting.folder_mode",
      "Default mode for Folder meetings",
      "Notes transcribes only; Assist answers live. Switch any meeting with the toggle_mode shortcut.",
      ["notes", "assist"],
      modeName,
    ));
    hosts.meeting.appendChild(selectField(
      "meeting.quick_mode",
      "Default mode for Quick meetings",
      "Quick meetings start in Assist unless you change this.",
      ["notes", "assist"],
      modeName,
    ));
    hosts.meeting.appendChild(selectField(
      "voice.programming_language",
      "Answer language",
      "Language used for code samples and technical answers.",
      languages,
      languageLabel,
    ));
    hosts.meeting.appendChild(toggleField(
      "voice.capture_mic",
      "Capture my microphone",
      "Include your own voice alongside the call audio.",
    ));
    hosts.meeting.appendChild(toggleField(
      "voice.auto_screenshot",
      "Automatic screenshots",
      "Let FinalClues look at your screen when a question refers to it.",
    ));
    hosts.meeting.appendChild(toggleField(
      "ui.detect_calls",
      "Detect calls and ask me",
      "Offer to start a meeting when Zoom, Teams, Meet or another call is active. The app never records automatically.",
    ));
    hosts.meeting.appendChild(toggleField(
      "ui.suggest_folders",
      "Suggest folders",
      "When a call starts, offer the folder you last used for that app first.",
    ));
    hosts.meeting.appendChild(textField(
      "voice.stt_keyterms",
      "Words to recognise",
      "Names, products or jargon, separated by commas.",
    ));

    // Per-folder memory: stored in the account or local only.
    const folders = div("field folder-memory");
    folders.appendChild(describedParagraph("field-desc",
      "Remember this folder's meetings: transcripts, answers and summaries are stored in your account.",
      "settings-folder-memory-desc"));
    const list = div("folder-memory-list");
    list.id = "settings-folder-memory";
    folders.appendChild(list);
    hosts.meeting.appendChild(folders);
    loadFolderMemory(list);
  }

  // The per-folder "Remember this folder's meetings" switches. Folder edits
  // are local first; the cloud copy is reconciled in the background.
  function loadFolderMemory(host) {
    if (!host) return;
    api.invoke("meetings_list").then(function (view) {
      const folders = view && Array.isArray(view.folders) ? view.folders : [];
      host.replaceChildren();
      if (!folders.length) {
        host.appendChild(paragraph("folder-memory-empty",
          "Create a folder on Home to choose whether its meetings are remembered."));
        return;
      }
      folders.forEach(function (folder) {
        fieldFolderMemory(host, folder);
      });
    }).catch(function (err) {
      host.replaceChildren(paragraph("folder-memory-empty",
        "Could not load folders: " + err));
    });
  }

  function fieldFolderMemory(host, folder) {
    const field = div("field folder-memory-row");
    const row = div("field-row");
    const label = span("field-label", folder.name || "Folder");
    row.appendChild(label);

    const toggle = document.createElement("label");
    toggle.className = "toggle";
    const input = document.createElement("input");
    input.type = "checkbox";
    input.checked = folder.memory !== false;
    input.setAttribute("role", "switch");
    input.setAttribute("aria-checked", input.checked ? "true" : "false");
    input.setAttribute("aria-label", "Remember meetings in " + (folder.name || "this folder"));
    input.setAttribute("aria-describedby", "settings-folder-memory-desc");
    const track = span("toggle-track");
    track.appendChild(span("toggle-thumb"));
    const state = span("toggle-state", input.checked ? "On" : "Off");
    toggle.append(input, track, state);
    input.addEventListener("change", function () {
      const wanted = input.checked;
      input.setAttribute("aria-checked", wanted ? "true" : "false");
      input.disabled = true;
      api.invoke("folder_set_memory", { id: folder.id, memory: wanted }).then(function () {
        folder.memory = wanted;
        state.textContent = wanted ? "On" : "Off";
        setStatus("Saved " + (folder.name || "folder") + ".", true);
      }).catch(function (err) {
        input.checked = !wanted;
        input.setAttribute("aria-checked", input.checked ? "true" : "false");
        state.textContent = input.checked ? "On" : "Off";
        setStatus("Could not save " + (folder.name || "folder") + ": " + err, false);
      }).finally(function () {
        input.disabled = false;
      });
    });
    row.appendChild(toggle);
    field.appendChild(row);
    host.appendChild(field);
  }

  function renderAbout() {
    if (!hosts) return;
    hosts.about.replaceChildren();
    hosts.about.appendChild(pathField(
      "profile.resume_path",
      "Résumé file",
      "Full path to a PDF, Markdown or text file, attached when relevant.",
      "/Users/you/Documents/resume.pdf",
    ));
    hosts.about.appendChild(pathField(
      "profile.profile_path",
      "Profile file",
      "Full path to a short bio or notes about you.",
      "/Users/you/Documents/profile.md",
    ));
    hosts.about.appendChild(pathField(
      "project.workspace_dir",
      "Project folder",
      "Folder shared for code answers. Leave empty to turn project mode off.",
      "/Users/you/Code/project",
    ));
  }

  function renderOverlay() {
    if (!hosts) return;
    hosts.overlay.replaceChildren();
    hosts.overlay.appendChild(sliderField(
      "ui.opacity",
      "Panel opacity",
      "Lower values are more see-through over the app behind the panel.",
    ));
    hosts.overlay.appendChild(toggleField(
      "ui.click_through",
      "Stealth mode",
      "Clicks pass through the panel; use the shortcuts to drive it.",
    ));
  }

  function renderShortcuts() {
    if (!hosts) return;
    hosts.shortcuts.replaceChildren();
    const list = options.shortcuts || [];
    if (!list.length) {
      hosts.shortcuts.appendChild(paragraph("group-hint", "No shortcuts are configured."));
      return;
    }
    list.forEach(function (entry) {
      const field = div("field");
      const row = div("field-row");
      const id = "settings-input-" + entry.key.replace(/\./g, "-");
      const name = document.createElement("label");
      name.className = "field-label";
      name.htmlFor = id;
      name.textContent = humanAction(entry.action);
      const input = document.createElement("input");
      input.type = "text";
      input.className = "field-input";
      input.id = id;
      input.value = entry.accelerator || "";
      input.placeholder = "Not set";
      input.autocomplete = "off";
      input.spellcheck = false;
      const helpId = helpIdFor(entry.key);
      if (entry.description) input.setAttribute("aria-describedby", helpId);
      input.addEventListener("keydown", function (event) {
        if (event.key === "Enter") {
          event.preventDefault();
          input.blur();
        }
      });
      input.addEventListener("change", function () {
        if (input.value === entry.accelerator) return;
        saveKey(entry.key, input.value, input).then(function (saved) {
          entry.accelerator = saved;
        }).catch(function () {});
      });
      row.append(name, input);
      field.appendChild(row);
      if (entry.description) field.appendChild(describedParagraph("field-desc", entry.description, helpId));
      hosts.shortcuts.appendChild(field);
    });
  }

  // ── Permissions ────────────────────────────────────────────────────────

  const PERMISSIONS = [
    { key: "microphone", id: "microphone", icon: "mic", name: "Microphone",
      why: "Hears your side of the call.", pane: "microphone" },
    { key: "systemAudio", id: "system-audio", icon: "ear", name: "System audio",
      why: "Hears the other person. Play any sound, then test.", pane: "screen" },
    { key: "screen", id: "screen", icon: "camera", name: "Screen recording",
      why: "Reads questions on your screen. After allowing, run `fclues restart`.", pane: "screen" },
  ];

  function checkPermissions(request) {
    if (request) permissionBusy = request;
    renderPermissions();
    return api.invoke("permissions_check", { request: request || null }).then(function (result) {
      permissionState.microphone = result.microphone;
      permissionState.screen = result.screen;
      if (request === "system-audio") permissionState.systemAudio = result.systemAudio;
      return result;
    }).catch(function (err) {
      setStatus("Could not check permissions: " + err, false);
    }).finally(function () {
      permissionBusy = "";
      renderPermissions();
    });
  }

  function renderPermissions() {
    if (!hosts) return;
    // Redraw only on change, so polling never steals focus or flickers.
    const drawn = JSON.stringify([permissionState, permissionBusy]);
    if (drawn === permissionDrawn && hosts.permissions.childElementCount) return;
    permissionDrawn = drawn;
    hosts.permissions.replaceChildren();
    const list = div("permission-list");
    PERMISSIONS.forEach(function (item) {
      const state = permissionState[item.key] || "unknown";
      const row = div("permission");
      row.dataset.state = state;
      const icon = div("permission-icon");
      icon.appendChild(window.Icons.svg(state === "granted" ? "check" : item.icon, { size: 14 }));
      row.appendChild(icon);

      const text = div("permission-text");
      text.appendChild(paragraph("permission-name", item.name));
      const why = paragraph("permission-why");
      why.innerHTML = escapeHtml(state === "silent"
        ? "No sound heard. Play something and test again, or check System Settings."
        : item.why).replace(/`([^`]+)`/g, "<code>$1</code>");
      text.appendChild(why);
      row.appendChild(text);

      const actions = div("permission-actions");
      const busy = permissionBusy === item.id;
      if (state === "granted") {
        actions.appendChild(paragraph("permission-done", "Allowed"));
      } else {
        if (state === "denied" || state === "silent") {
          actions.appendChild(button("Open Settings", "secondary", function () {
            api.invoke("open_privacy_settings", { kind: item.pane }).catch(function (err) {
              setStatus("Could not open System Settings: " + err, false);
            });
          }));
        }
        if (state !== "denied" || item.id === "screen") {
          const label = item.id === "system-audio" ? (busy ? "Listening…" : "Test") : "Allow";
          const act = button(label, "primary", function () { checkPermissions(item.id); });
          act.disabled = Boolean(permissionBusy);
          actions.appendChild(act);
        }
      }
      row.appendChild(actions);
      list.appendChild(row);
    });
    hosts.permissions.appendChild(list);
  }

  // ── Account ────────────────────────────────────────────────────────────

  function renderAccount() {
    if (!hosts || !hosts.account) return;
    const host = hosts.account;
    host.replaceChildren();

    const card = div("card account-card");
    card.id = "settings-account-card";
    if (!account || !account.loggedIn) {
      if (signIn.active) {
        card.appendChild(paragraph("muted", signIn.status || "Waiting for approval…"));
        if (signIn.code && signIn.code.userCode) {
          const code = div("user-code");
          code.textContent = signIn.code.userCode;
          card.appendChild(code);
        }
        let errorId = "";
        if (signIn.failed) {
          errorId = "settings-signin-error";
          const error = describedParagraph("field-error", signIn.failed, errorId);
          error.setAttribute("role", "alert");
          card.appendChild(error);
        }
        const actions = div("actions");
        if (signIn.code && signIn.code.verificationUriComplete) {
          const open = button("Open the sign-in page", "primary", function () {
            api.invoke("open_url", { url: signIn.code.verificationUriComplete }).catch(function (err) {
              setStatus("Could not open the sign-in page: " + err, false);
            });
          });
          if (errorId) open.setAttribute("aria-describedby", errorId);
          actions.appendChild(open);
        }
        actions.appendChild(button("Cancel", "secondary", cancelSignIn));
        card.appendChild(actions);
      } else {
        card.appendChild(paragraph("muted",
          "You are not signed in. Sign in here or run `fclues login` in a terminal."));
        const actions = div("actions");
        actions.appendChild(button("Sign in", "primary", startSignIn));
        card.appendChild(actions);
      }
    } else {
      const email = div("account-row");
      email.append(span("muted", "Email"), span("value", account.email || "—"));
      card.appendChild(email);
      const balance = div("account-row");
      balance.append(span("muted", "Balance"), span("value", account.balance || "—"));
      card.appendChild(balance);
      const actions = div("actions");
      const buy = button("Add credits", "primary", function () {
        api.invoke("open_buy_page").catch(function (err) {
          setStatus("Could not open the account page: " + err, false);
        });
      });
      if (!account.buyUrl) {
        buy.disabled = true;
        buy.title = "Set account.site_url to add credits";
      }
      actions.appendChild(buy);
      actions.appendChild(button("Sign out", "danger", signOut));
      card.appendChild(actions);
    }
    host.appendChild(card);

    // Privacy & usage notice (C5).
    const noticeCard = div("card notice-card");
    noticeCard.id = "settings-notice-card";
    const title = document.createElement("h3");
    title.className = "card-title";
    if (window.Icons) title.appendChild(window.Icons.svg("shield-check", { size: 14 }));
    title.appendChild(document.createTextNode("Privacy & usage notice"));
    noticeCard.appendChild(title);
    const content = div("notice-content");
    content.id = "settings-notice-content";
    if (!notice) {
      content.textContent = "Loading…";
    } else if (notice.markdown && notice.markdown.trim()) {
      content.innerHTML = renderNoticeMarkdown(notice.markdown);
    } else if (notice.url) {
      content.textContent = "Could not download the notice text. Read it at " + notice.url;
    } else {
      content.textContent = "No notice available.";
    }
    noticeCard.appendChild(content);
    const actions = div("actions");
    const accept = button("Accept", "primary", acceptNotice);
    accept.disabled = !notice || typeof notice.version !== "number";
    actions.appendChild(accept);
    if (notice && notice.url) {
      actions.appendChild(button("Open the notice page", "secondary", function () {
        api.invoke("open_url", { url: notice.url }).catch(function (err) {
          setStatus("Could not open the notice: " + err, false);
        });
      }));
    }
    noticeCard.appendChild(actions);
    host.appendChild(noticeCard);
  }

  function renderNoticeMarkdown(markdown) {
    if (typeof marked !== "undefined" && typeof marked.parse === "function") {
      if (!marked.__fcluesSettingsConfigured && marked.use) {
        marked.use({
          renderer: {
            html(token) {
              const raw = typeof token === "string" ? token : (token.raw || token.text || "");
              const holder = document.createElement("div");
              holder.textContent = raw;
              return holder.innerHTML;
            },
          },
        });
        marked.__fcluesSettingsConfigured = true;
      }
      return marked.parse(markdown);
    }
    return escapeHtml(markdown);
  }

  async function startSignIn() {
    signIn = { active: true, code: null, status: "Requesting a sign-in code…", failed: "" };
    renderAccount();
    setStatus("Opening the sign-in page…");
    try {
      await api.invoke("account_sign_in");
    } catch (err) {
      signIn.active = false;
      signIn.failed = "Could not start sign in: " + err;
      setStatus(signIn.failed, false);
      renderAccount();
    }
  }

  async function cancelSignIn() {
    try {
      await api.invoke("account_sign_in_cancel");
    } catch (err) {
      setStatus("Could not cancel sign in: " + err, false);
    }
    signIn = { active: false, code: null, status: "", failed: "" };
    renderAccount();
  }

  async function signOut() {
    try {
      await api.invoke("account_sign_out");
      setStatus("Signed out.", true);
    } catch (err) {
      setStatus("Could not sign out: " + err, false);
    }
    signIn = { active: false, code: null, status: "", failed: "" };
    loadAccount();
    loadNotice();
  }

  async function acceptNotice() {
    if (!notice || typeof notice.version !== "number") return;
    try {
      const version = await api.invoke("notice_accept", { version: notice.version });
      notice.acceptedVersion = version;
      setStatus("Notice accepted.", true);
    } catch (err) {
      setStatus("Could not accept the notice: " + err, false);
    }
  }

  // ── Loading ────────────────────────────────────────────────────────────

  function loadOptionsAndConfig() {
    return api.invoke("settings_options").then(function (result) {
      options = result || { languages: [], shortcuts: [] };
      return api.invoke("config_list");
    }).then(function (entries) {
      config = {};
      (entries || []).forEach(function (entry) {
        if (!visibleKey(entry.key)) return;
        config[entry.key] = entry;
      });
      renderMeeting();
      renderAbout();
      renderOverlay();
      renderShortcuts();
    }).catch(function (err) {
      setStatus("Could not load the configuration: " + err, false);
    });
  }

  function visibleKey(key) {
    if (INTERNAL_KEYS.has(key)) return false;
    return !INTERNAL_PREFIXES.some(function (prefix) { return key.startsWith(prefix); });
  }

  function loadAccount() {
    return api.invoke("account_status").then(function (status) {
      account = status;
      renderAccount();
    }).catch(function (err) {
      account = null;
      renderAccount();
      setStatus("Could not load the account: " + err, false);
    });
  }

  function loadNotice() {
    return api.invoke("notice").then(function (result) {
      notice = result;
      renderAccount();
    }).catch(function (err) {
      notice = null;
      renderAccount();
      setStatus("Could not load the notice: " + err, false);
    });
  }

  // ── Lifecycle ──────────────────────────────────────────────────────────

  function mount(host, section) {
    if (!host) return;
    root = host;
    mounted = true;
    currentSection = section || null;
    hosts = buildSkeleton();
    permissionDrawn = "";
    if (window.Icons) window.Icons.hydrate(root);
    loadOptionsAndConfig();
    loadAccount();
    loadNotice();
    checkPermissions(null);
    clearInterval(permissionTimer);
    permissionTimer = setInterval(function () {
      if (mounted && !permissionBusy) checkPermissions(null);
    }, 3000);
    if (currentSection) reveal(currentSection);
    // The window becomes focusable when the settings route opens; put the
    // keyboard in the view so typing works immediately.
    setTimeout(function () {
      if (!mounted) return;
      const target = root.querySelector("input, select, button");
      if (target) target.focus();
    }, 60);
  }

  function unmount() {
    mounted = false;
    if (root && root.contains(document.activeElement)) document.activeElement.blur();
    root = null;
    hosts = null;
    clearInterval(permissionTimer);
    permissionTimer = null;
    permissionBusy = "";
  }

  function reveal(section) {
    currentSection = section || currentSection;
    if (!root || !currentSection) return;
    // The notice and account details live in the Account group.
    const id = currentSection === "notice" || currentSection === "account"
      ? "account"
      : currentSection;
    const target = root.querySelector("#settings-section-" + id);
    if (target && target.scrollIntoView) {
      target.scrollIntoView({ block: "start", behavior: "auto" });
    }
  }

  function loadAccountSoon() {
    if (mounted) loadAccount();
  }

  function bindEvents() {
    api.listen("signin-code", function (payload) {
      signIn.active = true;
      signIn.code = payload || null;
      signIn.status = "Waiting for approval… Enter this code on the FinalClues website:";
      signIn.failed = "";
      if (mounted) renderAccount();
    });
    api.listen("signin-status", function (payload) {
      if (payload && payload.state === "slow_down") signIn.status = "Still waiting for approval…";
      if (mounted) renderAccount();
    });
    api.listen("signin-result", function (payload) {
      const result = payload || {};
      signIn = { active: false, code: null, status: "", failed: "" };
      if (result.ok) {
        setStatus("Signed in as " + (result.email || "your account") + ".", true);
        loadAccount();
        loadNotice();
      } else if (result.cancelled) {
        setStatus("Sign-in cancelled.");
        loadAccount();
      } else {
        setStatus("Sign-in failed: " + (result.error || "unknown error"), false);
        loadAccount();
      }
    });
    api.listen("signed-out", loadAccountSoon);
    api.listen("refresh-account", loadAccountSoon);
    api.listen("hello-error", function (payload) {
      const code = payload && payload.code;
      if (code === "notice") loadNotice();
      if (code === "plan" || code === "limit") loadAccount();
    });
    api.listen("connection-status", function (payload) {
      const connected = payload && payload.state === "connected";
      if (mounted) setStatus("Connection: " + (connected ? "connected" : "disconnected"), connected);
    });
  }

  bindEvents();

  window.SettingsView = {
    mount: mount,
    unmount: unmount,
    reveal: reveal,
  };
})();
