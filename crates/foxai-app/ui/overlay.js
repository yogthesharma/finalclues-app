// The FinalClues overlay page: one window with three routes.
//
//   home      the meetings list (new meeting + past meetings by folder)
//   meeting   the live overlay content (status cards, heard, say, details) or
//             a saved meeting opened read-only
//   settings  configuration, permissions, shortcuts and account as one view
//
// The page asks the Rust side for the current state on load (`overlay_state`)
// and then follows `overlay-state` events, so nothing emitted while the page
// was still loading is lost.
(function () {
  "use strict";

  const api = window.fclues;
  const TABS = ["design", "code", "notes"];
  const MAX_HEARD_TURNS = 8;
  const NEAR_BOTTOM_PX = 48;
  const ROUTES = ["home", "meeting", "settings"];

  const els = {};
  const tabs = {
    design: { content: "", streamed: "", loading: false, sections: [], section: 0 },
    code: { content: "", streamed: "", loading: false, sections: [], section: 0 },
    notes: { content: "", streamed: "", loading: false, sections: [], section: 0 },
  };
  const heard = [];
  let topicText = "";
  let meetingTopic = "";
  let activityText = "";
  const say = { final: "", buffer: "", live: false };
  let overlayState = {};
  let activeTab = "design";
  let pendingFocus = "";
  let sayFrame = null;
  let heardFrame = null;
  let tabFrames = { design: null, code: null, notes: null };
  let mermaidReady = false;

  // Routing.
  let currentRoute = "";
  let currentSection = null;
  const routeStack = [];
  let meetingsView = { folders: [], meetings: [] };
  let meetingsLoaded = false;
  let meetingReadOnly = false;
  let homeBusy = false;
  let callPromptDrawn = "";
  let memoryUsed = null;
  // Meeting mode and the optional per-mode rate hint.
  let currentMode = "assist";
  let modeRates = null;
  let modeRatesLoaded = false;
  let modeToastTimer = null;
  let askFocused = false;

  // ── Small DOM helpers ──────────────────────────────────────────────────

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

  function button(label, variant, onClick) {
    const el = document.createElement("button");
    el.type = "button";
    el.className = "button button-" + variant;
    el.textContent = label;
    if (onClick) el.addEventListener("click", onClick);
    return el;
  }

  function iconButton(iconName, label, onClick) {
    const el = document.createElement("button");
    el.type = "button";
    el.className = "icon-button";
    el.setAttribute("aria-label", label);
    el.dataset.tooltip = label;
    el.appendChild(window.Icons.svg(iconName, { size: 14 }));
    if (onClick) el.addEventListener("click", onClick);
    return el;
  }

  function actionsRow(children) {
    const row = div("card-actions");
    children.forEach(function (child) { row.appendChild(child); });
    return row;
  }

  function invoke(command, args) {
    return api.invoke(command, args).catch(function (err) {
      console.warn("[overlay] " + command + " failed", err);
      throw err;
    });
  }

  function copyText(buttonEl, text) {
    api.copyToClipboard(text).then(function (ok) {
      if (!ok) return;
      const label = buttonEl.querySelector("[data-copy-label]") || buttonEl;
      const original = label.textContent;
      label.textContent = "Copied";
      buttonEl.classList.add("copied");
      setTimeout(function () {
        label.textContent = original;
        buttonEl.classList.remove("copied");
      }, 1400);
    });
  }

  // "CmdOrCtrl+Shift+V" reads as "⌘⇧V" on a Mac.
  function prettyKeys(text) {
    if (!/Mac/.test(navigator.platform)) return text.replace(/CmdOrCtrl/g, "Ctrl");
    const symbols = { CmdOrCtrl: "⌘", Cmd: "⌘", Command: "⌘", Control: "⌃", Ctrl: "⌃", Shift: "⇧", Alt: "⌥", Option: "⌥" };
    return text.replace(/\b(CmdOrCtrl|Command|Cmd|Control|Ctrl|Shift|Alt|Option)\+/g, function (_m, key) {
      return symbols[key];
    });
  }

  // Render a hint that may contain `inline code`.
  function hintHtml(text) {
    return escapeHtml(prettyKeys(String(text || ""))).replace(/`([^`]+)`/g, "<code>$1</code>");
  }

  // ── Meeting mode ───────────────────────────────────────────────────────

  function liveMeeting() {
    return currentRoute === "meeting" && !meetingReadOnly;
  }

  function meetingMode() {
    const meeting = overlayState.meeting;
    const mode = meeting && meeting.mode ? String(meeting.mode) : "assist";
    return mode === "notes" ? "notes" : "assist";
  }

  function isNotesMode() {
    return liveMeeting() && meetingMode() === "notes";
  }

  function otherMode() {
    return meetingMode() === "notes" ? "assist" : "notes";
  }

  function modeLabel(mode) {
    return mode === "notes" ? "Notes" : "Assist";
  }

  // The configured toggle shortcut, ready to show in a sentence.
  function modeShortcutLabel() {
    return prettyKeys(String(overlayState.modeShortcut || "").trim());
  }

  function notesEmptyText() {
    const shortcut = modeShortcutLabel();
    return shortcut
      ? "Notes mode — transcribing. Press " + shortcut + " for live answers."
      : "Notes mode — transcribing. Switch to Assist for live answers.";
  }

  // Integer cents per minute -> $0.08; never a guessed value.
  function rateLabel(cents) {
    const value = Number(cents);
    if (!Number.isFinite(value) || value <= 0) return "";
    return "$" + (value / 100).toFixed(2) + "/min";
  }

  // `-1` is C7's unlimited marker; a missing value shows nothing.
  function minutesLeftLabel(minutes) {
    if (minutes === null || minutes === undefined) return "";
    const value = Number(minutes);
    if (!Number.isFinite(value)) return "";
    if (value < 0) return "unlimited";
    return value + " min left";
  }

  function currentRateHint() {
    if (!modeRates) return "";
    const notes = meetingMode() === "notes";
    const rate = rateLabel(notes ? modeRates.notesCentsPerMinute : modeRates.assistCentsPerMinute);
    const left = minutesLeftLabel(notes ? modeRates.minsLeftNotes : modeRates.minsLeftAssist);
    if (!rate && !left) return "";
    const parts = [];
    if (rate) parts.push("≈ " + rate);
    if (left) parts.push(left);
    return modeLabel(meetingMode()) + " " + parts.join(" · ");
  }

  function loadModeRates() {
    if (modeRatesLoaded) return Promise.resolve();
    modeRatesLoaded = true;
    return invoke("mode_rates").then(function (rates) {
      modeRates = rates || null;
      updateModeButton();
    }).catch(function () {
      modeRates = null;
      updateModeButton();
    });
  }

  function updateModeButton() {
    const el = els.modeButton;
    if (!el) return;
    const live = liveMeeting();
    el.hidden = !live;
    if (!live) return;
    const mode = meetingMode();
    const notes = mode === "notes";
    el.dataset.mode = mode;
    el.setAttribute("aria-pressed", notes ? "true" : "false");
    el.setAttribute("aria-label", modeLabel(mode) + " mode. Switch to " + modeLabel(otherMode()) + ".");
    const base = "Notes — transcribing only · Assist — live answers";
    const rate = currentRateHint();
    el.dataset.tooltip = rate ? base + " · " + rate : base;
    const icon = notes ? "pencil-line" : "sparkles";
    if (el.dataset.icon !== icon) {
      el.dataset.icon = icon;
      el.replaceChildren(window.Icons.svg(icon, { size: 14 }));
    }
  }

  async function switchMode(mode) {
    if (!liveMeeting()) return;
    try {
      await invoke("meeting_set_mode", { mode: mode });
      hideModeToast();
    } catch (err) {
      console.warn("[overlay] could not switch mode", err);
    }
  }

  function showModeToast(message) {
    const host = els.modeToast;
    if (!host) return;
    els.modeToastText.textContent = message || "Switch to Assist to ask";
    const alreadyAssist = meetingMode() === "assist";
    els.modeToastSwitch.hidden = alreadyAssist;
    host.hidden = false;
    clearTimeout(modeToastTimer);
    modeToastTimer = setTimeout(hideModeToast, 8000);
  }

  function hideModeToast() {
    clearTimeout(modeToastTimer);
    modeToastTimer = null;
    if (els.modeToast) els.modeToast.hidden = true;
  }

  // The live meeting is non-focusable (clicks pass through); taking the
  // keyboard is explicit and only while the question field is used.
  function requestAskFocus() {
    if (!liveMeeting()) return;
    if (isNotesMode()) showModeToast();
    if (askFocused) return;
    askFocused = true;
    invoke("overlay_focus", { focusable: true }).then(function () {
      if (els.askInput && document.activeElement !== els.askInput) els.askInput.focus();
    }).catch(function () {});
  }

  function releaseAskFocus() {
    if (!askFocused) return;
    askFocused = false;
    // A saved meeting keeps the keyboard; a live one goes back to pass-through.
    invoke("overlay_focus", { focusable: !liveMeeting() }).catch(function () {});
  }

  async function submitQuestion() {
    const text = String(els.askInput.value || "").trim();
    if (!text) {
      els.askInput.focus();
      return;
    }
    if (isNotesMode()) {
      showModeToast();
      return;
    }
    try {
      await invoke("meeting_ask", { text: text });
      els.askInput.value = "";
      clearSayError();
    } catch (err) {
      if (String(err).indexOf("mode_notes") >= 0) showModeToast();
      else showModeToast("Could not ask just now. Try again in a moment.");
    }
  }

  // Reset anything that was waiting for an answer when Notes starts; switch to
  // Assist needs no client-side work beyond dropping the empty state.
  function applyMeetingMode() {
    const next = meetingMode();
    if (next === currentMode) {
      updateModeButton();
      return;
    }
    currentMode = next;
    if (next === "notes") {
      TABS.forEach(function (name) {
        tabs[name].loading = false;
        tabs[name].streamed = "";
      });
      say.live = false;
      say.buffer = "";
      clearSayError();
      renderSay();
      TABS.forEach(function (name) { renderTab(name); });
      updateDetailVisibility();
    } else {
      hideModeToast();
      renderSay();
      updateDetailVisibility();
    }
    updateModeButton();
  }

  function formatDate(ms) {
    if (!ms) return "";
    const date = new Date(Number(ms));
    if (Number.isNaN(date.getTime())) return "";
    try {
      return date.toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        year: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      });
    } catch (_) {
      return date.toISOString().slice(0, 16).replace("T", " ");
    }
  }

  // ── Markdown and diagrams ──────────────────────────────────────────────

  let markedConfigured = false;

  // Model output is untrusted (a hostile screenshot can put markup in it): raw
  // HTML is shown as text, never rendered.
  function configureMarked() {
    if (markedConfigured || typeof marked === "undefined" || !marked.use) return;
    marked.use({
      gfm: true,
      breaks: false,
      renderer: {
        html(token) {
          const raw = typeof token === "string" ? token : (token.raw || token.text || "");
          return escapeHtml(raw);
        },
      },
    });
    markedConfigured = true;
  }

  function renderMarkdown(text) {
    const source = String(text || "");
    if (typeof marked !== "undefined") {
      configureMarked();
      return marked.parse ? marked.parse(source) : marked(source);
    }
    if (typeof markdown !== "undefined" && typeof markdown.toHTML === "function") {
      return markdown.toHTML(source);
    }
    return escapeHtml(source).replace(/\n/g, "<br>");
  }

  function initMermaid() {
    if (mermaidReady || typeof mermaid === "undefined") return;
    try {
      mermaid.initialize({
        startOnLoad: false,
        theme: "dark",
        securityLevel: "loose",
        themeVariables: { fontSize: "16px" },
        flowchart: {
          htmlLabels: true,
          useMaxWidth: true,
          nodeSpacing: 26,
          rankSpacing: 32,
          padding: 8,
        },
        maxTextSize: 200000,
      });
      mermaidReady = true;
    } catch (error) {
      console.warn("[overlay] mermaid.initialize failed", error);
    }
  }

  function mermaidToken(index) {
    return "FINALCLUESMERMAIDTOKEN" + index + "END";
  }

  // Pull fenced mermaid blocks out before markdown parsing so both renderers
  // work; each becomes a placeholder that is replaced by a code block (the
  // fallback) or the rendered diagram.
  function extractMermaidBlocks(text) {
    const blocks = [];
    const source = String(text || "");
    const prepared = source.replace(/```mermaid([^\n]*)\r?\n([\s\S]*?)```/gi, function (_match, info, body) {
      const head = String(info || "").trim();
      const code = head ? head + "\n" + body : body;
      const index = blocks.push(String(code).replace(/\s+$/, "")) - 1;
      return "\n\n" + mermaidToken(index) + "\n\n";
    });
    return { text: prepared, blocks: blocks };
  }

  function renderMermaidBlock(block, code, index) {
    if (typeof mermaid === "undefined" || typeof mermaid.render !== "function") return;
    initMermaid();
    const id = "fc-mermaid-" + Date.now() + "-" + index + "-" + Math.floor(Math.random() * 100000);
    let rendered;
    try {
      rendered = mermaid.render(id, code);
    } catch (error) {
      console.warn("[overlay] mermaid render failed, keeping the code block", error && error.message);
      return;
    }
    Promise.resolve(rendered)
      .then(function (result) {
        if (!block.isConnected) return;
        const svgText = result && result.svg ? result.svg : String(result || "");
        if (!svgText) return;
        block.innerHTML = svgText;
        const svg = block.querySelector("svg");
        if (svg) {
          svg.removeAttribute("height");
          svg.setAttribute("preserveAspectRatio", "xMidYMid meet");
        }
        if (result && typeof result.bindFunctions === "function") {
          try { result.bindFunctions(block); } catch (_) { /* ignore */ }
        }
        applyPendingFocus();
      })
      .catch(function (error) {
        console.warn("[overlay] mermaid render failed, keeping the code block",
          error && (error.message || error.str));
      })
      .finally(function () {
        try {
          document
            .querySelectorAll('[id="' + id + '"], [id="d' + id + '"]')
            .forEach(function (stray) { if (!block.contains(stray)) stray.remove(); });
        } catch (_) { /* ignore */ }
      });
  }

  function renderMermaidBlocks(container, blocks) {
    if (!container || !blocks.length) return;
    blocks.forEach(function (code, index) {
      const token = mermaidToken(index);
      const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT, null);
      let node;
      while ((node = walker.nextNode())) {
        const value = node.nodeValue || "";
        const at = value.indexOf(token);
        if (at === -1) continue;

        const block = div("mermaid-block");
        const pre = document.createElement("pre");
        const codeEl = document.createElement("code");
        codeEl.textContent = code;
        pre.appendChild(codeEl);
        block.appendChild(pre);

        const parent = node.parentNode;
        if (parent && value.trim() === token && parent.childNodes.length === 1) {
          parent.parentNode.replaceChild(block, parent);
        } else {
          const before = value.slice(0, at);
          const after = value.slice(at + token.length);
          if (before) parent.insertBefore(document.createTextNode(before), node);
          parent.insertBefore(block, node);
          if (after) parent.insertBefore(document.createTextNode(after), node);
          parent.removeChild(node);
        }
        renderMermaidBlock(block, code, index);
        break;
      }
    });
  }

  function addCopyButtons(container) {
    container.querySelectorAll("pre").forEach(function (pre) {
      if (pre.closest(".mermaid-block") || pre.querySelector(".copy-btn")) return;
      const code = pre.querySelector("code");
      const text = code ? code.textContent : pre.textContent;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "copy-btn";
      btn.textContent = "Copy";
      btn.setAttribute("aria-label", "Copy the code block");
      attachCopy(btn, text || "");
      pre.style.position = "relative";
      pre.insertBefore(btn, pre.firstChild);
    });
  }

  // Minimal, dependency-free highlighting for fenced code blocks. The
  // tokenizer lives in markdown.js; unknown languages stay plain.
  function highlightCodeBlocks(container) {
    if (!container || typeof markdown === "undefined" || !markdown ||
        typeof markdown.highlightCode !== "function") return;
    container.querySelectorAll("pre > code").forEach(function (codeEl) {
      if (codeEl.closest(".mermaid-block")) return;
      const langClass = Array.prototype.find.call(codeEl.classList, function (name) {
        return name.indexOf("language-") === 0;
      });
      if (!langClass) return;
      const highlighted = markdown.highlightCode(
        codeEl.textContent || "",
        langClass.slice("language-".length),
      );
      if (highlighted) codeEl.innerHTML = highlighted;
    });
  }

  // Render markdown into `container`; `withMermaid` is off while streaming (a
  // half-written fence is not a diagram yet).
  function renderInto(container, text, withMermaid) {
    const source = String(text || "");
    if (withMermaid) {
      const prepared = extractMermaidBlocks(source);
      container.innerHTML = renderMarkdown(prepared.text);
      renderMermaidBlocks(container, prepared.blocks);
    } else {
      container.innerHTML = renderMarkdown(source);
    }
    highlightCodeBlocks(container);
    if (window.renderMathInElement) {
      try { window.renderMathInElement(container); } catch (_) { /* ignore */ }
    }
    addCopyButtons(container);
  }

  // ── Diagram focus (`window.focus`) ─────────────────────────────────────

  function clearFocusClasses() {
    document.querySelectorAll(".fox-focus").forEach(function (el) {
      el.classList.remove("fox-focus");
    });
  }

  function focusNodeMatches(node, group) {
    if (typeof mermaidNodeMatches === "function") {
      return mermaidNodeMatches(node, group.getAttribute("data-id"), group.id);
    }
    return group.getAttribute("data-id") === node;
  }

  // Returns true when the focus was applied (including the clear case).
  function applyFocus(node) {
    clearFocusClasses();
    if (!node) return true;
    let matched = false;
    const scope = els.tabDesign || document;
    scope.querySelectorAll("svg g.node").forEach(function (group) {
      if (!focusNodeMatches(node, group)) return;
      group.classList.add("fox-focus");
      matched = true;
    });
    return matched;
  }

  function focusLLMNode(node) {
    const wanted = String(node || "");
    pendingFocus = applyFocus(wanted) ? "" : wanted;
  }

  function applyPendingFocus() {
    if (!pendingFocus) return;
    if (applyFocus(pendingFocus)) pendingFocus = "";
  }

  // ── Heard (live transcription) ─────────────────────────────────────────

  function upsertTurn(turnId, text, partial) {
    const value = String(text || "").trim();
    if (!value) return;
    const id = String(turnId || "");
    let turn = heard.find(function (entry) { return entry.id === id && id !== ""; });
    if (!turn) {
      turn = { id: id, text: value, partial: partial };
      heard.push(turn);
    } else {
      turn.text = value;
      turn.partial = partial;
    }
    while (heard.length > MAX_HEARD_TURNS) heard.shift();
    scheduleHeard();
  }

  function scheduleHeard() {
    if (heardFrame !== null) return;
    heardFrame = requestAnimationFrame(function () {
      heardFrame = null;
      renderHeard();
    });
  }

  function renderHeard() {
    const list = els.heard;
    if (!list) return;
    list.replaceChildren();
    // Only the latest heard line is shown; the strip has a fixed height, so
    // nothing moves when a new line arrives.
    const latest = heard[heard.length - 1];
    const hasLine = Boolean(latest && String(latest.text || "").trim());
    if (hasLine) {
      const line = paragraph(
        latest.partial ? "heard-line heard-line-partial" : "heard-line",
        latest.text,
      );
      list.appendChild(line);
    }
    els.heardSection.hidden = !hasLine;
    showActivity();
    updateDetailVisibility();
    renderCards();
  }

  // ── Say (the spoken answer) ────────────────────────────────────────────

  // What the app is doing right now; it is surfaced in the status tooltip.
  function showActivity() {
    const writing = TABS.find(function (name) { return tabs[name].loading; });
    const last = heard[heard.length - 1];
    if (isNotesMode()) activityText = "Notes mode — transcribing";
    else if (writing) activityText = { design: "Drawing the design…", code: "Writing code…", notes: "Writing notes…" }[writing];
    else if (say.live) activityText = "Writing your answer…";
    else if (last && last.partial) activityText = "Hearing the question…";
    else activityText = "";
    updateConnectionStatus();
  }

  function renderSay() {
    showActivity();
    const text = say.live ? say.buffer : say.final;
    const hasText = String(text || "").trim().length > 0;
    const notes = isNotesMode();
    els.saySection.hidden = !hasText && els.sayError.hidden && !notes;
    els.say.hidden = !hasText;
    if (els.sayEmpty) {
      els.sayEmpty.hidden = !notes || hasText;
      els.sayEmpty.textContent = notes && !hasText ? notesEmptyText() : "";
    }
    if (hasText) {
      const nearBottom = els.say.scrollHeight - els.say.scrollTop - els.say.clientHeight < NEAR_BOTTOM_PX;
      renderInto(els.say, text, !say.live);
      if (nearBottom) els.say.scrollTop = els.say.scrollHeight;
    } else {
      els.say.replaceChildren();
    }
    renderCards();
  }

  function scheduleSay() {
    if (sayFrame !== null) return;
    sayFrame = requestAnimationFrame(function () {
      sayFrame = null;
      renderSay();
    });
  }

  function clearSayError() {
    els.sayError.hidden = true;
    els.sayErrorMessage.textContent = "";
  }

  function showSayError(message) {
    els.sayErrorMessage.textContent = String(message || "The answer failed.");
    els.sayError.hidden = false;
    renderSay();
  }

  // ── Detail tabs ────────────────────────────────────────────────────────

  function tabElement(name) {
    return els.panels[name] || null;
  }

  function tabText(name) {
    const tab = tabs[name];
    return tab.streamed || tab.content;
  }

  // The current answer's sections as one button group.
  let shownSections = "";
  function renderSections() {
    const tab = tabs[activeTab];
    const titles = tab.sections || [];
    const key = JSON.stringify([titles, tab.section]);
    if (key === shownSections) return;
    shownSections = key;
    const group = document.getElementById("sections");
    group.hidden = titles.length < 2;
    group.replaceChildren.apply(group, titles.map(function (title, index) {
      const sectionButton = document.createElement("button");
      sectionButton.type = "button";
      sectionButton.textContent = title;
      sectionButton.setAttribute("aria-pressed", index === tab.section ? "true" : "false");
      sectionButton.addEventListener("click", function () {
        for (let step = tab.section; step !== index; step += index > tab.section ? 1 : -1) {
          api.invoke("overlay_page", { next: index > tab.section }).catch(function () {});
        }
      });
      return sectionButton;
    }));
  }

  function updateDetailVisibility() {
    renderSections();
    const anyContent = TABS.some(function (name) {
      return tabText(name).trim().length > 0;
    });
    const notes = isNotesMode();
    const anyLoading = TABS.some(function (name) {
      return tabs[name].loading && !notes;
    });
    els.detail.hidden = !anyContent && !anyLoading;
    // Only the sections this answer filled get a tab, and one alone needs none.
    let shown = 0;
    TABS.forEach(function (name) {
      const tabButton = els.tabButtons[name];
      if (tabButton) {
        const filled = tabText(name).trim().length > 0;
        const loading = tabs[name].loading && !notes;
        tabButton.hidden = !filled && !loading;
        if (!tabButton.hidden) shown += 1;
        tabButton.dataset.hasContent = filled && name !== activeTab ? "true" : "false";
      }
    });
    els.detail.querySelector(".tabs").hidden = shown < 2;
    showActivity();
  }

  function setActiveTab(name) {
    if (!TABS.includes(name)) return;
    activeTab = name;
    TABS.forEach(function (each) {
      const panel = tabElement(each);
      const tabButton = els.tabButtons[each];
      const selected = each === name;
      if (panel) panel.hidden = !selected;
      if (tabButton) {
        tabButton.setAttribute("aria-selected", selected ? "true" : "false");
        tabButton.tabIndex = selected ? 0 : -1;
      }
    });
    updateDetailVisibility();
    renderCards();
  }

  function renderTab(name) {
    const panel = tabElement(name);
    if (!panel) return;
    const text = tabText(name);
    const tab = tabs[name];
    if (!String(text || "").trim()) {
      const hint = tab.loading
        ? (isNotesMode() ? "Notes mode — transcribing." : "Preparing the answer…")
        : (panel.dataset.hint || "");
      panel.replaceChildren(paragraph("tab-hint", hint));
      return;
    }
    renderInto(panel, text, !tab.streamed);
    // The panel is rebuilt, so a focus that arrived first is re-applied.
    if (pendingFocus) applyPendingFocus();
  }

  function scheduleTabRender(name) {
    if (tabFrames[name] !== null) return;
    tabFrames[name] = requestAnimationFrame(function () {
      tabFrames[name] = null;
      renderTab(name);
    });
  }

  function cycleTab() {
    const withContent = TABS.filter(function (name) {
      return tabText(name).trim().length > 0;
    });
    if (!withContent.length) return;
    const at = withContent.indexOf(activeTab);
    const next = withContent[(at + 1) % withContent.length];
    setActiveTab(next);
  }

  // ── Edge-state cards ───────────────────────────────────────────────────

  const CARD_META = {
    permissions: { icon: "shield-check", tone: "info" },
    "signed-out": { icon: "log-in", tone: "info" },
    notice: { icon: "shield-check", tone: "info" },
    "memory-notice": { icon: "shield-check", tone: "info" },
    "out-of-credits": { icon: "wallet", tone: "warning" },
    reconnecting: { icon: "refresh-cw", tone: "info" },
    offline: { icon: "wifi-off", tone: "warning" },
    microphone: { icon: "mic-off", tone: "warning" },
    "screen-recording": { icon: "camera", tone: "warning" },
    "helper-missing": { icon: "folder", tone: "warning" },
    replaced: { icon: "log-out", tone: "warning" },
    "update-required": { icon: "refresh-cw", tone: "warning" },
    problem: { icon: "triangle-alert", tone: "warning" },
    idle: { icon: "ear", tone: "idle" },
  };

  function hasContent() {
    return (
      heard.length > 0 ||
      say.live ||
      String(say.final || "").trim().length > 0 ||
      TABS.some(function (name) { return tabText(name).trim().length > 0; })
    );
  }

  function retry() {
    return invoke("overlay_retry");
  }

  function openPrivacy(pane) {
    return invoke("open_privacy_settings", { kind: pane });
  }

  function renderCards() {
    const host = els.cards;
    if (!host || !overlayState) return;
    host.replaceChildren();
    const card = overlayState.card;
    if (!card) return;
    // The idle hint only belongs to the live meeting view, and never covers a
    // session that is already on screen.
    if (card.kind === "idle" && (currentRoute !== "meeting" || hasContent() || isNotesMode())) return;
    host.appendChild(buildCard(card));
  }

  function buildCard(card) {
    const meta = CARD_META[card.kind] || CARD_META.problem;
    const wrapper = div("card");
    wrapper.dataset.tone = meta.tone;
    wrapper.dataset.kind = card.kind;

    const icon = div("card-icon");
    icon.appendChild(window.Icons.svg(meta.icon, { size: 14 }));
    wrapper.appendChild(icon);

    const body = div("card-body");
    body.appendChild(paragraph("card-message", card.message));
    if (card.hint) {
      const hint = paragraph("card-hint");
      hint.innerHTML = hintHtml(card.hint);
      body.appendChild(hint);
    }
    if (card.kind === "permissions") {
      body.appendChild(buildPermissions(body));
    } else if (card.kind === "signed-out" && overlayState.signIn) {
      body.appendChild(buildSignIn(overlayState.signIn));
    } else {
      const actions = buildActions(card, body);
      if (actions) body.appendChild(actions);
    }
    if (overlayState.stealth && card.kind !== "idle" && currentRoute === "meeting" && !meetingReadOnly) {
      body.appendChild(paragraph("card-hint", prettyKeys(
        "Stealth mode: CmdOrCtrl+Shift+Enter presses the main button, CmdOrCtrl+Shift+Backspace closes.")));
    }
    wrapper.appendChild(body);
    return wrapper;
  }

  function buildActions(card, body) {
    const row = div("card-actions");
    const add = function (el) { row.appendChild(el); return el; };

    switch (card.kind) {
      case "signed-out":
        add(button("Sign in", "primary", startSignIn));
        add(button("Open settings", "secondary", openSettings));
        break;
      case "notice":
        add(button("Accept notice", "primary", function () { acceptNotice(body); }));
        add(button("Read in settings", "secondary", function () {
          invoke("open_settings", { section: "notice" });
        }));
        break;
      case "memory-notice":
        add(button("I understand", "primary", function () {
          invoke("memory_notice_accept").catch(function (err) {
            showCardError(body, "Could not save the acknowledgement: " + err);
          });
        }));
        break;
      case "out-of-credits":
        add(button("Add credits", "primary", function () {
          invoke("open_buy_page").catch(function (err) {
            showCardError(body, "Could not open the account page: " + err);
          });
        }));
        add(button("Retry", "secondary", function () { retry().catch(function () {}); }));
        break;
      case "reconnecting":
      case "offline":
        add(button("Retry now", "primary", function () { retry().catch(function () {}); }));
        break;
      case "microphone":
        add(button("Open System Settings", "primary", function () {
          openPrivacy("microphone").catch(function (err) {
            showCardError(body, "Could not open System Settings: " + err);
          });
        }));
        add(button("Retry", "secondary", function () {
          invoke("overlay_toggle_voice").catch(function () {});
        }));
        break;
      case "screen-recording":
        add(button("Open System Settings", "primary", function () {
          openPrivacy("screen").catch(function (err) {
            showCardError(body, "Could not open System Settings: " + err);
          });
        }));
        add(button("Dismiss", "secondary", function () { invoke("overlay_dismiss"); }));
        break;
      case "helper-missing":
        add(copyButton("Copy build command", "native/macos-audio-tap/build.sh"));
        add(button("Retry", "secondary", function () {
          invoke("overlay_toggle_voice").catch(function () {});
        }));
        break;
      case "replaced":
        add(button("Quit FinalClues", "primary", function () { invoke("quit_app"); }));
        add(button("Dismiss", "secondary", function () { invoke("overlay_dismiss"); }));
        break;
      case "update-required":
        add(copyButton("Copy `fclues update`", "fclues update"));
        add(button("Hide", "secondary", function () { invoke("close_window"); }));
        break;
      case "problem":
        add(button("Retry", "primary", function () { retry().catch(function () {}); }));
        add(button("Dismiss", "secondary", function () { invoke("overlay_dismiss"); }));
        break;
      case "idle":
      default:
        return null;
    }
    return row;
  }

  // ── Permission checklist ───────────────────────────────────────────────

  const PERMISSIONS = [
    { key: "microphone", id: "microphone", icon: "mic", name: "Microphone",
      why: "Hears your side of the call.", pane: "microphone" },
    { key: "systemAudio", id: "system-audio", icon: "ear", name: "System audio",
      why: "Hears the other person. Play any sound, then test.", pane: "screen" },
    { key: "screen", id: "screen", icon: "camera", name: "Screen recording",
      why: "Reads questions on your screen. After allowing, run `fclues restart`.", pane: "screen" },
  ];
  const permissionState = {};
  let permissionBusy = "";
  let permissionTimer = null;
  let permissionList = null;
  let permissionDrawn = "";

  function buildPermissions(body) {
    const wrapper = div("permissions");
    permissionList = div("permission-list");
    wrapper.appendChild(permissionList);
    wrapper.appendChild(actionsRow([
      button("Done", "secondary", function () { invoke("overlay_dismiss"); }),
    ]));
    permissionDrawn = "";
    renderPermissions();
    checkPermissions(null, body);
    // Picks up changes made in System Settings while the list is open.
    clearInterval(permissionTimer);
    permissionTimer = setInterval(function () {
      if (!overlayState.card || overlayState.card.kind !== "permissions") {
        clearInterval(permissionTimer);
      } else if (!permissionBusy) {
        checkPermissions(null, body);
      }
    }, 2000);
    return wrapper;
  }

  function checkPermissions(request, body) {
    if (request) {
      permissionBusy = request;
      renderPermissions();
    }
    invoke("permissions_check", { request: request }).then(function (result) {
      permissionState.microphone = result.microphone;
      permissionState.screen = result.screen;
      // Only a test says anything about system audio; keep the last result.
      if (request === "system-audio") permissionState.systemAudio = result.systemAudio;
    }).catch(function (err) {
      showCardError(body, "Could not check permissions: " + err);
    }).finally(function () {
      if (request) permissionBusy = "";
      renderPermissions();
    });
  }

  function renderPermissions() {
    if (!permissionList) return;
    // Redraw only on change, so polling never steals focus or flickers.
    const drawn = JSON.stringify([permissionState, permissionBusy]);
    if (drawn === permissionDrawn && permissionList.childElementCount) return;
    permissionDrawn = drawn;
    permissionList.replaceChildren();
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
      why.innerHTML = hintHtml(state === "silent"
        ? "No sound heard. Play something and test again, or check System Settings."
        : item.why);
      text.appendChild(why);
      row.appendChild(text);

      const actions = div("permission-actions");
      const busy = permissionBusy === item.id;
      if (state === "granted") {
        actions.appendChild(paragraph("permission-done", "Allowed"));
      } else {
        if (state === "denied" || state === "silent") {
          actions.appendChild(button("Open Settings", "secondary", function () {
            openPrivacy(item.pane).catch(function () {});
          }));
        }
        if (state !== "denied" || item.id === "screen") {
          const label = item.id === "system-audio" ? (busy ? "Listening…" : "Test") : "Allow";
          const act = button(label, "primary", function () {
            checkPermissions(item.id, permissionList.closest(".card-body"));
          });
          act.disabled = Boolean(permissionBusy);
          actions.appendChild(act);
        }
      }
      row.appendChild(actions);
      permissionList.appendChild(row);
    });
  }

  // ── Keyboard commands (global shortcuts and the menu bar) ──────────────

  function runCommand(name) {
    const help = document.getElementById("help");
    if (name === "help") {
      if (currentRoute !== "meeting") {
        invoke("overlay_navigate", { route: "settings", section: "shortcuts" }).catch(function () {});
        return;
      }
      if (help.hidden) showHelp(help);
      else help.hidden = true;
    } else if (name === "confirm") {
      const primary = document.querySelector("#cards .button-primary:not(:disabled)");
      if (primary) primary.click();
    } else if (name === "dismiss") {
      if (!help.hidden) {
        help.hidden = true;
        return;
      }
      const close = Array.from(document.querySelectorAll("#cards .button")).find(function (el) {
        return /^(Done|Dismiss|Cancel|Hide)$/.test(el.textContent.trim());
      });
      if (close) close.click();
    } else if (name === "copy") {
      const code = activeTab === "code" && document.querySelector("#tab-code pre code");
      const text = code ? code.textContent : say.final || say.buffer;
      if (text) invoke("copy_text", { text: text }).catch(function () {});
    }
  }

  function showHelp(help) {
    invoke("config_list").then(function (entries) {
      help.replaceChildren(paragraph("card-message", "Keyboard shortcuts"));
      const list = div("help-list");
      entries.forEach(function (entry) {
        if (entry.key.indexOf("shortcuts.") !== 0 || !entry.value) return;
        const row = div("help-row");
        const keys = document.createElement("kbd");
        keys.textContent = prettyKeys(entry.value);
        const what = document.createElement("span");
        what.textContent = entry.description;
        row.append(what, keys);
        list.appendChild(row);
      });
      help.appendChild(list);
      help.hidden = false;
    }).catch(function () {});
  }

  function copyButton(label, text) {
    const el = button(label, "primary", function () { copyText(el, text); });
    const inner = document.createElement("span");
    inner.dataset.copyLabel = "";
    inner.textContent = label;
    el.replaceChildren(inner);
    return el;
  }

  function showCardError(body, message) {
    if (!body) return;
    let error = body.querySelector(".card-error");
    if (!error) {
      error = document.createElement("p");
      error.className = "card-error";
      body.appendChild(error);
    }
    error.textContent = String(message);
  }

  function startSignIn() {
    invoke("account_sign_in").catch(function (err) {
      const body = document.querySelector(".card .card-body");
      showCardError(body, "Could not start sign in: " + err);
    });
  }

  function cancelSignIn() {
    invoke("account_sign_in_cancel").catch(function (err) {
      const body = document.querySelector(".card .card-body");
      showCardError(body, "Could not cancel: " + err);
    });
  }

  function openSettings() {
    invoke("open_settings", {});
  }

  async function acceptNotice(body) {
    try {
      const notice = await invoke("notice");
      await invoke("notice_accept", { version: notice.version });
    } catch (err) {
      showCardError(body, "Could not accept the notice: " + err);
    }
  }

  function buildSignIn(info) {
    const wrap = div("signin");
    const failed = ["denied", "expired", "cancelled", "error"].includes(info.phase);

    if (info.phase === "starting") {
      wrap.appendChild(paragraph("signin-status", "Requesting a sign-in code…"));
      wrap.appendChild(actionsRow([button("Cancel", "secondary", cancelSignIn)]));
      return wrap;
    }

    if (failed) {
      wrap.appendChild(paragraph("signin-status is-error", failureText(info)));
      wrap.appendChild(actionsRow([
        button("Try again", "primary", startSignIn),
        button("Dismiss", "secondary", cancelSignIn),
      ]));
      return wrap;
    }

    wrap.appendChild(paragraph("signin-label", "Enter this code on the FinalClues website:"));
    const codeRow = div("signin-code");
    const code = span("signin-code-value", info.userCode || "");
    codeRow.appendChild(code);
    codeRow.appendChild(iconButton("copy", "Copy the sign-in code", function () {
      copyText(codeRow, code.textContent || "");
    }));
    wrap.appendChild(codeRow);

    const openUrl = info.verificationUriComplete || info.verificationUri;
    const openLabel = "Open the sign-in page";
    const open = openUrl
      ? button(openLabel, "primary", function () {
          invoke("open_url", { url: openUrl }).catch(function (err) {
            console.warn("[overlay] could not open the sign-in page", err);
          });
        })
      : button(openLabel, "primary", function () {});
    if (!openUrl) open.disabled = true;
    wrap.appendChild(actionsRow([
      open,
      button("Cancel", "secondary", cancelSignIn),
    ]));
    wrap.appendChild(paragraph(
      "signin-status",
      info.phase === "slow-down" ? "Still waiting for approval…" : "Waiting for approval…",
    ));
    return wrap;
  }

  function failureText(info) {
    if (info.phase === "denied") return "The sign-in was denied on the website. Try again.";
    if (info.phase === "expired") return "The code expired before it was approved. Try again.";
    if (info.phase === "cancelled") return "Sign-in cancelled.";
    return info.error || "Sign-in failed. Try again.";
  }

  // ── Home route (meetings) ──────────────────────────────────────────────

  function tabFromView(view) {
    const name = String(view || "").toLowerCase();
    if (name === "workflow") return "design";
    if (name === "code" || name === "project") return "code";
    return "notes";
  }

  // A folder group; `folder` is null for the synthetic "Quick meetings" group
  // (meetings in hidden auto folders).
  function groupSection(folder, items) {
    const group = div("meeting-group");
    const head = div("meeting-group-head");
    const title = div("meeting-group-title");
    title.appendChild(span("meeting-folder-name", folder ? folder.name : "Quick meetings"));
    title.appendChild(span("meeting-count", String(items.length)));
    head.appendChild(title);
    if (folder) {
      const actions = div("meeting-group-actions");
      actions.appendChild(iconButton("pencil", "Rename folder", function () {
        renameFolder(folder, head);
      }));
      actions.appendChild(iconButton("trash-2", "Delete folder", function () {
        confirmInline(head, "Delete this folder? Its meetings stay in automatic folders.", function () {
          invoke("folder_delete", { id: folder.id }).then(applyMeetings).catch(showHomeError);
        });
      }));
      head.appendChild(actions);
    }
    group.appendChild(head);

    if (!items.length) {
      group.appendChild(paragraph(
        "group-empty",
        folder ? "No meetings in this folder yet." : "Quick meetings appear here.",
      ));
      return group;
    }
    items.forEach(function (meeting) {
      group.appendChild(meetingRow(meeting));
    });
    return group;
  }

  function meetingRow(meeting) {
    const row = div("meeting-row");
    const open = document.createElement("button");
    open.type = "button";
    open.className = "meeting-open";
    open.appendChild(span("meeting-name", meeting.title || "Meeting"));
    const bits = [formatDate(meeting.created)];
    if (meeting.turns) bits.push(meeting.turns + (meeting.turns === 1 ? " turn" : " turns"));
    if (meeting.topic) bits.push(meeting.topic);
    open.appendChild(span("meeting-meta", bits.filter(Boolean).join(" · ")));
    open.addEventListener("click", function () { openMeeting(meeting.id); });
    row.appendChild(open);

    const actions = div("meeting-actions");
    const folderSelect = document.createElement("select");
    folderSelect.className = "meeting-folder-select";
    folderSelect.setAttribute("aria-label", "Folder for " + (meeting.title || "this meeting"));
    const none = document.createElement("option");
    none.value = "";
    none.textContent = "Automatic folder";
    folderSelect.appendChild(none);
    (meetingsView.folders || []).forEach(function (folder) {
      const option = document.createElement("option");
      option.value = folder.id;
      option.textContent = folder.name;
      folderSelect.appendChild(option);
    });
    folderSelect.value = meeting.folderAuto ? "" : (meeting.folderId || "");
    folderSelect.addEventListener("change", function () {
      invoke("meeting_move", { id: meeting.id, folder: folderSelect.value || null })
        .then(applyMeetings)
        .catch(showHomeError);
    });
    actions.appendChild(folderSelect);
    if (meeting.folderAuto) {
      actions.appendChild(iconButton("folder", "Save as folder", function () {
        saveMeetingAsFolder(meeting, row);
      }));
    }
    actions.appendChild(iconButton("pencil", "Rename meeting", function () {
      renameMeeting(meeting, row);
    }));
    actions.appendChild(iconButton("trash-2", "Delete meeting", function () {
      confirmInline(row, "Delete this meeting?", function () {
        invoke("meeting_delete", { id: meeting.id }).then(applyMeetings).catch(showHomeError);
      });
    }));
    row.appendChild(actions);
    return row;
  }

  function inlineEditor(value, onSave, placeholder) {
    const wrapper = div("inline-edit");
    const input = document.createElement("input");
    input.type = "text";
    input.className = "field-input";
    input.value = value || "";
    input.placeholder = placeholder || "";
    input.autocomplete = "off";
    input.spellcheck = false;
    input.setAttribute("aria-label", placeholder || "Name");
    const save = button("Save", "primary", function () {
      const next = input.value.trim();
      if (!next) {
        input.focus();
        return;
      }
      onSave(next);
    });
    input.addEventListener("keydown", function (event) {
      if (event.key === "Enter") {
        event.preventDefault();
        save.click();
      } else if (event.key === "Escape") {
        event.preventDefault();
        loadMeetings();
      }
    });
    wrapper.appendChild(input);
    wrapper.appendChild(save);
    wrapper.appendChild(button("Cancel", "secondary", function () { loadMeetings(); }));
    setTimeout(function () { input.focus(); input.select(); }, 0);
    return wrapper;
  }

  function renameMeeting(meeting, row) {
    const editor = inlineEditor(meeting.title, function (title) {
      invoke("meeting_rename", { id: meeting.id, title: title }).then(applyMeetings).catch(showHomeError);
    }, "Meeting name");
    row.replaceChildren(editor);
  }

  function renameFolder(folder, head) {
    const editor = inlineEditor(folder.name, function (next) {
      invoke("folder_rename", { id: folder.id, to: next }).then(applyMeetings).catch(showHomeError);
    }, "Folder name");
    head.replaceChildren(editor);
  }

  function saveMeetingAsFolder(meeting, row) {
    const editor = inlineEditor(meeting.folderName || meeting.title, function (name) {
      invoke("meeting_save_as_folder", { id: meeting.id, name: name })
        .then(applyMeetings)
        .catch(showHomeError);
    }, "Folder name");
    row.replaceChildren(editor);
  }

  function confirmInline(container, question, action) {
    const wrapper = div("inline-confirm");
    wrapper.appendChild(paragraph("inline-confirm-text", question));
    const actions = div("inline-confirm-actions");
    actions.appendChild(button("Delete", "danger", action));
    actions.appendChild(button("Cancel", "secondary", function () { loadMeetings(); }));
    wrapper.appendChild(actions);
    container.replaceChildren(wrapper);
  }

  function renderMeetings() {
    if (!els.meetingList) return;
    const list = els.meetingList;
    list.replaceChildren();
    const view = meetingsView || {};
    const meetings = Array.isArray(view.meetings) ? view.meetings : [];
    const folders = Array.isArray(view.folders) ? view.folders.slice() : [];
    folders.sort(function (a, b) {
      return String(a.name || "").localeCompare(String(b.name || ""));
    });
    meetingsView.folders = folders;
    els.homeEmpty.hidden = meetings.length > 0;
    // Meetings in hidden auto folders (and any orphan) share one synthetic
    // "Quick meetings" group; the auto folders themselves are never shown.
    const visibleIds = new Set(folders.map(function (folder) { return folder.id; }));
    const quick = meetings.filter(function (meeting) {
      return meeting.folderAuto || !visibleIds.has(meeting.folderId);
    });
    if (quick.length) list.appendChild(groupSection(null, quick));
    folders.forEach(function (folder) {
      list.appendChild(groupSection(folder, meetings.filter(function (meeting) {
        return !meeting.folderAuto && meeting.folderId === folder.id;
      })));
    });
  }

  function applyMeetings(view) {
    meetingsView = view && typeof view === "object" ? view : { folders: [], meetings: [] };
    meetingsLoaded = true;
    renderMeetings();
    renderCallPrompt();
    updateChrome();
  }

  function loadMeetings() {
    return invoke("meetings_list")
      .then(applyMeetings)
      .catch(function (err) {
        showHomeError(err);
        meetingsLoaded = true;
      });
  }

  function showHomeError(err) {
    if (!els.homeError) return;
    els.homeError.textContent = "Could not load meetings: " + err;
    els.homeError.hidden = false;
  }

  function createFolder() {
    if (!els.meetingList) return;
    const editor = inlineEditor("", function (name) {
      invoke("folder_create", { name: name }).then(applyMeetings).catch(showHomeError);
    }, "Folder name");
    els.meetingList.prepend(editor);
  }

  // ── Folder picker (Folder meeting) ─────────────────────────────────────

  function openFolderPicker() {
    if (!els.folderPicker) return;
    els.folderPicker.hidden = false;
    els.folderPickerName.value = "";
    renderFolderPicker();
    if (!meetingsLoaded) loadMeetings().then(renderFolderPicker);
    setTimeout(function () { els.folderPickerName.focus(); }, 0);
  }

  function closeFolderPicker() {
    if (els.folderPicker) els.folderPicker.hidden = true;
  }

  function renderFolderPicker() {
    if (!els.folderPickerList) return;
    els.folderPickerList.replaceChildren();
    const folders = Array.isArray(meetingsView.folders) ? meetingsView.folders : [];
    const meetings = Array.isArray(meetingsView.meetings) ? meetingsView.meetings : [];
    els.folderPickerEmpty.hidden = folders.length > 0;
    folders.forEach(function (folder) {
      const pick = document.createElement("button");
      pick.type = "button";
      pick.className = "folder-pick";
      pick.appendChild(window.Icons.svg("folder", { size: 14 }));
      pick.appendChild(span("folder-pick-name", folder.name));
      const count = meetings.filter(function (meeting) {
        return !meeting.folderAuto && meeting.folderId === folder.id;
      }).length;
      pick.appendChild(span("folder-pick-count", String(count)));
      pick.addEventListener("click", function () {
        startMeeting(folder.id, detectedApp(), detectedTitle());
      });
      els.folderPickerList.appendChild(pick);
    });
  }

  async function createFolderAndStart() {
    const name = els.folderPickerName.value.trim();
    if (!name) {
      els.folderPickerName.focus();
      return;
    }
    try {
      const view = await invoke("folder_create", { name: name });
      applyMeetings(view);
      const folder = (view.folders || []).find(function (entry) {
        return entry.name === name;
      });
      if (!folder) {
        showHomeError("Could not find the new folder.");
        return;
      }
      await startMeeting(folder.id, detectedApp(), detectedTitle());
    } catch (err) {
      showHomeError("Could not create the folder: " + err);
    }
  }

  // The detected call app for source_app, empty when nothing was detected.
  function detectedApp() {
    return overlayState.call && overlayState.call.app ? String(overlayState.call.app) : "";
  }

  // The title a detected-call meeting should use, for example "Zoom call".
  function detectedTitle() {
    return overlayState.call && overlayState.call.title ? String(overlayState.call.title) : "";
  }

  async function startMeeting(folderId, sourceApp, title) {
    if (homeBusy) return;
    homeBusy = true;
    closeFolderPicker();
    try {
      resetSession();
      await invoke("meeting_start", {
        title: title || null,
        folder: folderId || null,
        sourceApp: sourceApp || null,
      });
      applyRoute("meeting", null, { push: false });
      // The state event with the new header may still be in flight; do not let
      // a stale header decide the glass/solid route.
      meetingReadOnly = false;
      syncRouteClasses();
      updateChrome();
    } catch (err) {
      // A folder meeting before the first-run notice shows the card instead.
      if (String(err).indexOf("memory-notice") < 0) {
        showHomeError("Could not start the meeting: " + err);
      }
    } finally {
      homeBusy = false;
    }
  }

  // ── Save as folder (the meeting route) ─────────────────────────────────

  async function openSaveFolder() {
    const meeting = overlayState.meeting;
    if (!els.saveFolderPanel || !meeting || !meeting.folderAuto) return;
    els.saveFolderName.value = meeting.folderName || meeting.title || "";
    els.saveFolderError.hidden = true;
    els.saveFolderPanel.hidden = false;
    // The live meeting is normally non-focusable; the name field needs keys.
    try {
      await invoke("overlay_focus", { focusable: true });
    } catch (_) {
      // Focus is best-effort; the field still works when the window has it.
    }
    els.saveFolderName.focus();
    els.saveFolderName.select();
  }

  function closeSaveFolder() {
    if (!els.saveFolderPanel) return;
    els.saveFolderPanel.hidden = true;
    els.saveFolderError.hidden = true;
    // A live meeting goes back to non-focusable; a saved one keeps the keyboard.
    const live = currentRoute === "meeting" && !meetingReadOnly;
    invoke("overlay_focus", { focusable: !live }).catch(function () {});
  }

  async function saveAsFolder() {
    const meeting = overlayState.meeting;
    const name = els.saveFolderName.value.trim();
    if (!meeting) return;
    if (!name) {
      els.saveFolderName.focus();
      return;
    }
    try {
      const view = await invoke("meeting_save_as_folder", { id: meeting.id, name: name });
      applyMeetings(view);
      closeSaveFolder();
    } catch (err) {
      els.saveFolderError.textContent = "Could not save the folder: " + err;
      els.saveFolderError.hidden = false;
    }
  }

  async function endMeeting() {
    try {
      await invoke("meeting_end");
      modeRates = null;
      modeRatesLoaded = false;
      applyRoute("home", null, { push: false });
    } catch (err) {
      showHomeError("Could not end the meeting: " + err);
    }
  }

  async function openMeeting(id) {
    try {
      const meeting = await invoke("meeting_open", { id: id });
      renderStoredMeeting(meeting);
      applyRoute("meeting", null, { push: true });
      meetingReadOnly = true;
      syncRouteClasses();
      updateChrome();
    } catch (err) {
      showHomeError("Could not open the meeting: " + err);
    }
  }

  function renderStoredMeeting(meeting) {
    resetSession();
    meetingReadOnly = true;
    const turns = Array.isArray(meeting.transcript) ? meeting.transcript : [];
    turns.slice(-MAX_HEARD_TURNS).forEach(function (turn) {
      heard.push({ id: String(turn.turnId || turn.at || ""), text: turn.text, partial: false });
    });
    const topics = Array.isArray(meeting.topics) ? meeting.topics : [];
    meetingTopic = topics.length ? String(topics[topics.length - 1]) : "";
    topicText = meetingTopic;
    (Array.isArray(meeting.answers) ? meeting.answers : []).forEach(function (answer) {
      const text = String(answer.text || "");
      if (!text.trim()) return;
      if (String(answer.view) === "say") {
        say.final = text;
        return;
      }
      const name = tabFromView(answer.view);
      tabs[name].content = tabs[name].content ? tabs[name].content + "\n\n---\n\n" + text : text;
    });
    renderHeard();
    renderSay();
    TABS.forEach(function (name) {
      renderTab(name);
    });
    // Show the tab that has content, preferring the answer view.
    const first = TABS.find(function (name) { return tabText(name).trim().length > 0; });
    setActiveTab(first || "notes");
    updateDetailVisibility();
    renderBreadcrumb();
  }

  function callActionButton(label, variant, shortcut, onClick) {
    const el = button(label, variant, onClick);
    if (shortcut) {
      const key = document.createElement("kbd");
      key.textContent = shortcut;
      key.setAttribute("aria-hidden", "true");
      el.appendChild(key);
      el.setAttribute("aria-keyshortcuts", shortcut === "Esc" ? "Escape" : shortcut.toUpperCase());
    }
    return el;
  }

  function renderCallPrompt() {
    if (!els.callPrompt) return;
    const call = overlayState.call;
    if (!call) {
      els.callPrompt.hidden = true;
      callPromptDrawn = "";
      return;
    }
    els.callPrompt.hidden = false;
    const title = String(call.title || ((call.app || "A call") + " call"));
    els.callPromptText.textContent = title + " detected";

    const suggested = call.suggestedFolder;
    const drawn = JSON.stringify([title, call.app || "", suggested || null]);
    if (drawn === callPromptDrawn && els.callPromptActions.childElementCount) return;
    callPromptDrawn = drawn;

    const actions = [];
    if (suggested && suggested.id) {
      // The most likely action comes first.
      actions.push(callActionButton(
        "Continue \u201c" + (suggested.name || "folder") + "\u201d",
        "primary",
        "C",
        function () { continueCall(suggested); },
      ));
      actions.push(callActionButton("New meeting", "secondary", "N", newCallMeeting));
    } else {
      actions.push(callActionButton("New meeting", "primary", "N", newCallMeeting));
    }
    actions.push(callActionButton("Pick folder\u2026", "secondary", "F", pickCallFolder));
    actions.push(callActionButton("Dismiss", "secondary", "Esc", dismissCallPrompt));
    els.callPromptActions.replaceChildren.apply(els.callPromptActions, actions);
  }

  function callApp() {
    return overlayState.call && overlayState.call.app ? String(overlayState.call.app) : "";
  }

  function callTitle() {
    return overlayState.call && overlayState.call.title ? String(overlayState.call.title) : "";
  }

  function newCallMeeting() {
    return startMeeting(null, callApp(), callTitle());
  }

  function continueCall(folder) {
    return startMeeting(folder.id, callApp(), callTitle());
  }

  function pickCallFolder() {
    // The folder picker lives on Home; bring that route up first when the
    // prompt was shown over another route.
    if (currentRoute !== "home") {
      invoke("overlay_navigate", { route: "home", section: null }).catch(function () {});
    }
    openFolderPicker();
  }

  function dismissCallPrompt() {
    return invoke("meeting_dismiss_prompt").catch(function () {});
  }

  // N/C/F/Escape while the call prompt is up. Fields keep their own keys.
  function handleCallPromptKey(event) {
    if (!overlayState.call || !els.callPrompt || els.callPrompt.hidden) return;
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const target = event.target;
    if (target && (target.isContentEditable ||
        (typeof target.closest === "function" &&
          target.closest("input, textarea, select, [contenteditable]")))) return;
    const suggested = overlayState.call.suggestedFolder;
    if (event.key === "Escape") {
      event.preventDefault();
      dismissCallPrompt();
    } else if ((event.key === "n" || event.key === "N")) {
      event.preventDefault();
      newCallMeeting();
    } else if ((event.key === "c" || event.key === "C") && suggested && suggested.id) {
      event.preventDefault();
      continueCall(suggested);
    } else if (event.key === "f" || event.key === "F") {
      event.preventDefault();
      pickCallFolder();
    }
  }

  // ── Memory used chip ───────────────────────────────────────────────────

  function applyMemoryUsed(payload) {
    if (!payload) return;
    const list = function (value) {
      if (Array.isArray(value)) {
        return value.map(function (entry) {
          if (typeof entry === "string") return entry;
          if (entry && typeof entry === "object") {
            return String(entry.title || entry.date || "");
          }
          return "";
        }).filter(Boolean);
      }
      return typeof value === "string" && value ? [value] : [];
    };
    let titles = list(payload.titles);
    let dates = list(payload.dates);
    // Be tolerant of a server shape that sends one array of meetings.
    if (!titles.length && Array.isArray(payload.meetings)) {
      titles = payload.meetings.map(function (meeting) {
        return meeting && meeting.title ? String(meeting.title) : "";
      }).filter(Boolean);
      dates = payload.meetings.map(function (meeting) {
        return meeting && meeting.date ? String(meeting.date) : "";
      });
    }
    const count = Number(payload.count) || titles.length || 0;
    memoryUsed = count > 0 ? { count: count, titles: titles, dates: dates } : null;
    updateMemoryChip();
  }

  function updateMemoryChip() {
    const chip = els.memoryChip;
    if (!chip) return;
    const live = currentRoute === "meeting" && !meetingReadOnly;
    const show = live && Boolean(memoryUsed && memoryUsed.count > 0);
    chip.hidden = !show;
    if (!show) return;
    const count = memoryUsed.count;
    els.memoryChipCount.textContent = String(count);
    const lines = [
      "Used notes from " + count + " earlier " + (count === 1 ? "meeting" : "meetings"),
    ];
    memoryUsed.titles.forEach(function (title, index) {
      const date = memoryUsed.dates[index] || "";
      lines.push("\u2022 " + title + (date ? " \u2014 " + date : ""));
    });
    const text = lines.join("\n");
    chip.dataset.tooltip = text;
    chip.setAttribute("aria-label", text);
  }

  // ── Routes ─────────────────────────────────────────────────────────────

  // The root carries the route so the CSS can keep the glass look on the live
  // meeting only. Home, Settings and a saved meeting are solid.
  function syncRouteClasses() {
    const root = document.documentElement;
    const inMeeting = currentRoute === "meeting";
    const live = inMeeting && !meetingReadOnly;
    root.classList.toggle("route-home", currentRoute === "home");
    root.classList.toggle("route-meeting", inMeeting);
    root.classList.toggle("route-settings", currentRoute === "settings");
    root.classList.toggle("is-live-meeting", live);
    if (!live && els.panel) els.panel.classList.remove("is-active");
  }

  function applyRoute(route, section, options) {
    const opts = options || {};
    const next = ROUTES.includes(route) ? route : "home";
    if (next === currentRoute && next !== "settings") {
      currentSection = section || null;
      syncRouteClasses();
      updateChrome();
      return;
    }
    if (next === currentRoute && next === "settings") {
      currentSection = section || currentSection;
      if (window.SettingsView) window.SettingsView.reveal(currentSection);
      return;
    }
    if (opts.push !== false && next !== currentRoute) {
      if (next === "home") routeStack.length = 0;
      else if (currentRoute) routeStack.push(currentRoute);
    }
    const previous = currentRoute;
    currentRoute = next;
    currentSection = section || null;

    els.routeHome.hidden = next !== "home";
    els.routeMeeting.hidden = next !== "meeting";
    els.routeSettings.hidden = next !== "settings";
    if (next !== "home") closeFolderPicker();
    if (next !== "meeting" && els.saveFolderPanel) {
      els.saveFolderPanel.hidden = true;
    }

    if (previous === "settings" && next !== "settings" && window.SettingsView) {
      window.SettingsView.unmount();
    }
    if (next === "settings" && window.SettingsView) {
      window.SettingsView.mount(els.settingsBody, currentSection);
    }
    if (next === "home") loadMeetings();
    if (next === "home") renderMeetings();
    renderCallPrompt();
    renderCards();
    syncRouteClasses();
    updateMeetingHeader();
    updateChrome();
    reportRegionsSoon();
  }

  function goBack() {
    const target = routeStack.pop() || "home";
    applyRoute(target, null, { push: false });
    // Keep the Rust side in step (window focusability, overlay state).
    invoke("overlay_navigate", { route: target, section: null }).catch(function () {});
  }

  function updateChrome() {
    const inMeeting = currentRoute === "meeting";
    const inSettings = currentRoute === "settings";
    // A live meeting ends with the End meeting icon; only a read-only meeting
    // needs a back button.
    els.backButton.hidden = currentRoute === "home" || (inMeeting && !meetingReadOnly);
    els.settingsButton.hidden = inSettings;
    els.listenButton.hidden = !inMeeting || meetingReadOnly;
    els.clearButton.hidden = !inMeeting || meetingReadOnly;
    els.endMeetingButton.hidden = !inMeeting || meetingReadOnly;
    // "Save as folder" only while the meeting is in a hidden auto folder.
    const canSaveFolder = inMeeting && Boolean(overlayState.meeting && overlayState.meeting.folderAuto);
    els.saveFolderButton.hidden = !canSaveFolder;
    if (!canSaveFolder && els.saveFolderPanel) els.saveFolderPanel.hidden = true;
    const askLive = inMeeting && !meetingReadOnly;
    if (!askLive) hideModeToast();
    if (!askLive && askFocused) releaseAskFocus();
    if (els.askForm) {
      els.askForm.hidden = !askLive;
      els.askInput.placeholder = isNotesMode() ? "Notes mode — switch to Assist to ask" : "Ask a question";
      els.askInput.setAttribute("aria-label", els.askInput.placeholder);
    }
    updateModeButton();
    const shortcut = prettyKeys(overlayState.listenShortcut || "");
    els.quickMeetingButton.dataset.tooltip = shortcut
      ? "Start now in an automatic folder (" + shortcut + ")"
      : "Start now in an automatic folder";
    if (overlayState.listenShortcut) {
      els.quickMeetingButton.setAttribute("aria-keyshortcuts", overlayState.listenShortcut);
    } else {
      els.quickMeetingButton.removeAttribute("aria-keyshortcuts");
    }
    const stealth = Boolean(overlayState.stealth);
    const live = inMeeting && !meetingReadOnly;
    els.stealthPill.hidden = !(stealth && live);
    els.panel.classList.toggle("is-stealth", stealth && live);
    const slow = els.slowSpeechPill;
    slow.hidden = !(inMeeting && overlayState.listening && overlayState.speechSlow);
    const engine = overlayState.speechEngine || "Speech engine";
    const slowTip = engine + ": words appear after each pause";
    slow.dataset.tooltip = slowTip;
    slow.setAttribute("aria-label", slowTip);
    els.balanceWarning.hidden = !overlayState.balanceWarning;
    if (overlayState.balanceWarning) {
      const balance = overlayState.balance || "Out of credits";
      els.balanceText.textContent = balance;
      const balanceTip = balance + " — add credits";
      els.balanceAdd.dataset.tooltip = balanceTip;
      els.balanceAdd.setAttribute("aria-label", balanceTip);
    }
    updateMemoryChip();
    syncRouteClasses();
    renderBreadcrumb();
    updateConnectionStatus();
  }

  // The meeting name is the user's title when it is meaningful, otherwise the
  // latest AI topic. Default titles ("Meeting 2026-12-09", "New meeting") are
  // never shown.
  const PLACEHOLDER_TITLE = /^(?:meeting|new meeting|meeting\s+\d{4}-\d{2}-\d{2})$/i;
  // A title generated from a detected call ("Zoom call") yields to the AI topic.
  const CALL_TITLE = /^(?:zoom|microsoft teams|teams|webex|facetime|slack huddle|google meet) call$/i;

  function isPlaceholderTitle(title) {
    const value = String(title || "").trim();
    return PLACEHOLDER_TITLE.test(value) || CALL_TITLE.test(value);
  }

  function meetingDisplayName() {
    const meeting = overlayState.meeting;
    const title = meeting && meeting.title ? String(meeting.title).trim() : "";
    if (title && !isPlaceholderTitle(title)) return title;
    return meetingTopic;
  }

  function renderBreadcrumb() {
    if (!els.breadcrumb) return;
    const inMeeting = currentRoute === "meeting";
    const name = inMeeting ? meetingDisplayName() : "";
    const question = inMeeting ? String(topicText || "").trim() : "";
    // Never repeat the same text in two crumbs.
    const showName = Boolean(name) && name !== question;
    const showQuestion = Boolean(question);
    els.brand.hidden = inMeeting;
    els.breadcrumb.hidden = !inMeeting;
    els.crumbMeeting.hidden = !showName;
    els.crumbMeetingSep.hidden = !showName;
    els.crumbMeeting.textContent = showName ? name : "";
    els.crumbMeeting.dataset.tooltip = showName ? name : "";
    els.crumbQuestion.hidden = !showQuestion;
    els.crumbQuestionSep.hidden = !showQuestion;
    els.crumbQuestion.textContent = showQuestion ? question : "";
    els.crumbQuestion.dataset.tooltip = showQuestion ? question : "";
    els.readonlyBadge.hidden = !(inMeeting && meetingReadOnly);
  }

  // One icon carries both the connection and listening state. The tooltip also
  // mentions activity, slow transcription and the balance.
  function updateConnectionStatus() {
    const el = els.connection;
    if (!el) return;
    const connection = String(overlayState.connection || "connecting");
    const inMeeting = currentRoute === "meeting";
    const listening = inMeeting && Boolean(overlayState.listening);
    const readOnly = inMeeting && meetingReadOnly;
    let mode = "paused";
    let icon = "mic-off";
    if (connection === "reconnecting" || connection === "offline") {
      mode = "error";
      icon = "wifi-off";
    } else if (connection === "connecting") {
      mode = "connecting";
      icon = "loader-circle";
    } else if (listening) {
      mode = "listening";
      icon = "mic";
    } else if (connection === "connected") {
      mode = "connected";
      icon = "wifi";
    }
    el.dataset.state = connection;
    el.dataset.mode = mode;
    if (els.connectionGlyph && window.Icons && els.connectionGlyph.dataset.icon !== icon) {
      els.connectionGlyph.dataset.icon = icon;
      els.connectionGlyph.replaceChildren(window.Icons.svg(icon, { size: 15 }));
    }
    const label = CONNECTION_LABELS[connection] || "Connecting…";
    if (els.connectionLabel) els.connectionLabel.textContent = label;
    const stateParts = [label];
    if (readOnly) stateParts.push("Read-only");
    else if (listening) stateParts.push("Listening");
    else if (inMeeting) stateParts.push("Paused");
    if (inMeeting && !readOnly) stateParts.push(modeLabel(meetingMode()) + " mode");
    const stateTitle = stateParts.filter(Boolean).join(" · ");
    if (el.getAttribute("aria-label") !== stateTitle) el.setAttribute("aria-label", stateTitle);
    const tooltip = stateParts.slice();
    if (listening && activityText) tooltip.push(activityText);
    if (listening && overlayState.speechSlow) tooltip.push("Slow transcription");
    if (inMeeting && !readOnly && currentRateHint()) tooltip.push(currentRateHint());
    if (overlayState.balanceWarning) tooltip.push(overlayState.balance || "Out of credits");
    const title = tooltip.filter(Boolean).join(" · ");
    if (el.dataset.tooltip !== title) el.dataset.tooltip = title;
  }

  function updateMeetingHeader() {
    const meeting = overlayState.meeting;
    if (meeting) meetingReadOnly = Boolean(meeting.readOnly);
    syncRouteClasses();
    applyMeetingMode();
    renderBreadcrumb();
    updateConnectionStatus();
  }

  // ── Overlay state ──────────────────────────────────────────────────────

  const CONNECTION_LABELS = {
    connecting: "Connecting…",
    connected: "Connected",
    reconnecting: "Reconnecting…",
    offline: "Offline",
  };

  function applyState(state) {
    overlayState = state || {};
    const connection = String(overlayState.connection || "connecting");
    els.connection.dataset.state = connection;
    updateConnectionStatus();

    const listening = Boolean(overlayState.listening);
    const label = listening ? "Pause listening" : "Start listening";
    els.listenButton.setAttribute("aria-label", label);
    els.listenButton.dataset.tooltip = label;
    els.listenButton.replaceChildren(window.Icons.svg(listening ? "mic" : "mic-off", { size: 16 }));

    const route = String(overlayState.route || "home");
    if (route !== currentRoute) {
      applyRoute(route, null, { push: true });
    } else {
      updateMeetingHeader();
      updateChrome();
    }
    renderCallPrompt();
    renderCards();
    if (liveMeeting()) loadModeRates();
  }

  function applyOpacity(alpha) {
    const value = Number(alpha);
    if (!Number.isFinite(value)) return;
    const percent = Math.max(10, Math.min(100, value * 100));
    document.documentElement.style.setProperty("--panel-alpha", percent + "%");
  }

  // ── Scrolling (`scroll_*` shortcuts) ───────────────────────────────────

  function currentScroller() {
    if (!els.detail.hidden) return tabElement(activeTab);
    if (!els.saySection.hidden) return els.say;
    if (!els.heardSection.hidden) return els.heard;
    return null;
  }

  function scrollCurrent(message) {
    if (!message) return;
    if (message.toBottom) {
      document.querySelectorAll("[data-scroll]").forEach(function (el) {
        if (!el.hidden && el.offsetParent !== null) el.scrollTop = el.scrollHeight;
      });
      return;
    }
    const target = currentScroller();
    if (!target) return;
    target.scrollBy({
      top: Number(message.dy) || 0,
      left: Number(message.dx) || 0,
      behavior: "auto",
    });
  }

  // ── Wiring ─────────────────────────────────────────────────────────────

  function collectElements() {
    els.panel = document.getElementById("panel");
    els.cards = document.getElementById("cards");
    els.connection = document.getElementById("connection");
    els.connectionGlyph = document.getElementById("connection-glyph");
    els.connectionLabel = document.getElementById("connection-label");
    els.slowSpeechPill = document.getElementById("slow-speech-pill");
    els.stealthPill = document.getElementById("stealth-pill");
    els.balanceWarning = document.getElementById("balance-warning");
    els.balanceText = document.getElementById("balance-text");
    els.balanceAdd = document.getElementById("balance-add");
    els.backButton = document.getElementById("back-button");
    els.brand = document.getElementById("brand");
    els.breadcrumb = document.getElementById("breadcrumb");
    els.crumbMeeting = document.getElementById("crumb-meeting");
    els.crumbMeetingSep = document.getElementById("crumb-meeting-sep");
    els.crumbQuestion = document.getElementById("crumb-question");
    els.crumbQuestionSep = document.getElementById("crumb-question-sep");
    els.readonlyBadge = document.getElementById("readonly-badge");
    els.listenButton = document.getElementById("listen-button");
    els.clearButton = document.getElementById("clear-button");
    els.settingsButton = document.getElementById("settings-button");
    els.hideButton = document.getElementById("hide-button");
    els.heardSection = document.getElementById("heard-section");
    els.heard = document.getElementById("heard");
    els.saySection = document.getElementById("say-section");
    els.say = document.getElementById("say");
    els.sayEmpty = document.getElementById("say-empty");
    els.sayError = document.getElementById("say-error");
    els.sayErrorMessage = document.getElementById("say-error-message");
    els.askForm = document.getElementById("ask-form");
    els.askInput = document.getElementById("ask-input");
    els.askSubmit = document.getElementById("ask-submit");
    els.modeButton = document.getElementById("mode-button");
    els.modeToast = document.getElementById("mode-toast");
    els.modeToastText = document.getElementById("mode-toast-text");
    els.modeToastSwitch = document.getElementById("mode-toast-switch");
    els.modeToastDismiss = document.getElementById("mode-toast-dismiss");
    els.detail = document.getElementById("detail");
    els.tabDesign = document.getElementById("tab-design");
    els.panels = {
      design: els.tabDesign,
      code: document.getElementById("tab-code"),
      notes: document.getElementById("tab-notes"),
    };
    els.tabButtons = {
      design: document.getElementById("tab-button-design"),
      code: document.getElementById("tab-button-code"),
      notes: document.getElementById("tab-button-notes"),
    };
    Object.keys(els.panels).forEach(function (name) {
      const panel = els.panels[name];
      const hint = panel.querySelector(".tab-hint");
      panel.dataset.hint = hint ? hint.textContent : "";
    });

    els.routeHome = document.getElementById("route-home");
    els.routeMeeting = document.getElementById("route-meeting");
    els.routeSettings = document.getElementById("route-settings");
    els.settingsBody = document.getElementById("settings-body");
    els.meetingList = document.getElementById("meeting-list");
    els.homeEmpty = document.getElementById("home-empty");
    els.homeError = document.getElementById("home-error");
    els.quickMeetingButton = document.getElementById("quick-meeting-button");
    els.folderMeetingButton = document.getElementById("folder-meeting-button");
    els.folderPicker = document.getElementById("folder-picker");
    els.folderPickerList = document.getElementById("folder-picker-list");
    els.folderPickerEmpty = document.getElementById("folder-picker-empty");
    els.folderPickerName = document.getElementById("folder-picker-name");
    els.folderPickerCreate = document.getElementById("folder-picker-create");
    els.folderPickerCancel = document.getElementById("folder-picker-cancel");
    els.newFolderButton = document.getElementById("new-folder-button");
    els.callPrompt = document.getElementById("call-prompt");
    els.callPromptText = document.getElementById("call-prompt-text");
    els.callPromptHint = document.getElementById("call-prompt-hint");
    els.callPromptActions = document.getElementById("call-prompt-actions");
    els.memoryChip = document.getElementById("memory-chip");
    els.memoryChipCount = document.getElementById("memory-chip-count");
    els.endMeetingButton = document.getElementById("end-meeting-button");
    els.saveFolderButton = document.getElementById("save-folder-button");
    els.saveFolderPanel = document.getElementById("save-folder-panel");
    els.saveFolderName = document.getElementById("save-folder-name");
    els.saveFolderConfirm = document.getElementById("save-folder-confirm");
    els.saveFolderCancel = document.getElementById("save-folder-cancel");
    els.saveFolderError = document.getElementById("save-folder-error");
  }

  function bindButtons() {
    els.listenButton.addEventListener("click", function () {
      invoke("overlay_toggle_voice").catch(function () {});
    });
    els.clearButton.addEventListener("click", function () {
      invoke("overlay_clear_session").catch(function () {});
    });
    els.settingsButton.addEventListener("click", openSettings);
    els.hideButton.addEventListener("click", function () {
      invoke("close_window").catch(function () {});
    });
    els.backButton.addEventListener("click", goBack);
    els.modeButton.addEventListener("click", function () {
      switchMode(otherMode());
    });
    els.modeToastSwitch.addEventListener("click", function () {
      switchMode("assist");
    });
    els.modeToastDismiss.addEventListener("click", hideModeToast);
    els.askForm.addEventListener("submit", function (event) {
      event.preventDefault();
      submitQuestion();
    });
    els.askInput.addEventListener("focus", requestAskFocus);
    els.askInput.addEventListener("pointerdown", requestAskFocus);
    els.askInput.addEventListener("input", function () {
      if (isNotesMode() && els.askInput.value.trim()) showModeToast();
    });
    els.askInput.addEventListener("blur", releaseAskFocus);
    els.balanceAdd.addEventListener("click", function () {
      invoke("open_buy_page").catch(function (err) { console.warn(err); });
    });
    els.quickMeetingButton.addEventListener("click", function () { startMeeting(null); });
    els.folderMeetingButton.addEventListener("click", openFolderPicker);
    els.folderPickerCreate.addEventListener("click", createFolderAndStart);
    els.folderPickerCancel.addEventListener("click", closeFolderPicker);
    els.folderPickerName.addEventListener("keydown", function (event) {
      if (event.key === "Enter") {
        event.preventDefault();
        createFolderAndStart();
      } else if (event.key === "Escape") {
        event.preventDefault();
        closeFolderPicker();
      }
    });
    els.folderPicker.addEventListener("keydown", function (event) {
      if (event.key === "Escape") {
        event.preventDefault();
        closeFolderPicker();
      }
    });
    els.newFolderButton.addEventListener("click", createFolder);
    els.endMeetingButton.addEventListener("click", endMeeting);
    els.saveFolderButton.addEventListener("click", openSaveFolder);
    els.saveFolderConfirm.addEventListener("click", saveAsFolder);
    els.saveFolderCancel.addEventListener("click", closeSaveFolder);
    els.saveFolderName.addEventListener("keydown", function (event) {
      if (event.key === "Enter") {
        event.preventDefault();
        saveAsFolder();
      } else if (event.key === "Escape") {
        event.preventDefault();
        closeSaveFolder();
      }
    });
  }

  function bindTabs() {
    TABS.forEach(function (name, index) {
      const tabButton = els.tabButtons[name];
      tabButton.addEventListener("click", function () { setActiveTab(name); });
      tabButton.addEventListener("keydown", function (event) {
        if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
        event.preventDefault();
        const step = event.key === "ArrowRight" ? 1 : TABS.length - 1;
        const next = TABS[(index + step) % TABS.length];
        setActiveTab(next);
        els.tabButtons[next].focus();
      });
    });
  }

  function bindEvents() {
    api.listen("overlay-state", applyState);
    api.listen("route-changed", function (payload) {
      if (!payload || !payload.route) return;
      applyRoute(String(payload.route), payload.section || null, { push: true });
    });
    api.listen("overlay-cycle-tab", cycleTab);
    api.listen("overlay-command", function (payload) { runCommand(payload && payload.name); });
    api.listen("memory-used", applyMemoryUsed);
    api.listen("meeting-mode", function (payload) {
      if (!payload || !payload.mode || !overlayState.meeting) return;
      overlayState.meeting.mode = String(payload.mode);
      applyMeetingMode();
      updateChrome();
    });
    api.listen("mode-notes", function (payload) {
      showModeToast(payload && payload.message);
    });
    document.addEventListener("keydown", handleCallPromptKey);
    api.listen("panel-opacity", function (payload) {
      applyOpacity(payload && payload.alpha);
    });
    api.listen("llm-scroll", scrollCurrent);
    api.listen("llm-focus", function (payload) {
      focusLLMNode(payload && payload.node);
    });

    api.listen("transcription-received", function (payload) {
      if (!payload) return;
      upsertTurn(payload.turn_id, payload.text, false);
    });
    api.listen("transcript-partial", function (payload) {
      if (!payload) return;
      upsertTurn(payload.turn_id, payload.text, true);
    });

    api.listen("transcription-llm-response-start", function () {
      say.live = false;
      say.buffer = "";
      clearSayError();
    });
    api.listen("transcription-llm-response-chunk", function (payload) {
      const delta = payload && payload.delta ? String(payload.delta) : "";
      if (!delta) return;
      if (!say.live) {
        say.live = true;
        say.final = "";
        clearSayError();
      }
      say.buffer += delta;
      scheduleSay();
    });
    api.listen("transcription-llm-response", function (payload) {
      say.live = false;
      say.buffer = "";
      say.final = payload && payload.response ? String(payload.response) : "";
      clearSayError();
      renderSay();
    });
    api.listen("script-error", function (payload) {
      const message = payload && payload.message ? String(payload.message) : "The answer failed.";
      showSayError(message);
    });

    // `topic` is the AI's name for the meeting; `window-start.title` is the
    // current question line. Both feed the breadcrumb.
    function setMeetingTopic(payload) {
      const title = String((payload && payload.title) || "").trim();
      if (!title) return;
      meetingTopic = title;
      topicText = title;
      renderBreadcrumb();
    }
    function setQuestion(payload) {
      const title = String((payload && payload.title) || "").trim();
      if (!title) return;
      topicText = title;
      renderBreadcrumb();
    }
    api.listen("topic", setMeetingTopic);
    api.listen("window-start", function (payload) {
      setQuestion(payload);
      const name = tabName(payload);
      tabs[name].streamed = "";
      tabs[name].loading = true;
      setActiveTab(name);
      updateDetailVisibility();
      renderTab(name);
    });
    api.listen("window-delta", function (payload) {
      if (!payload) return;
      const name = tabName(payload);
      const delta = payload.delta ? String(payload.delta) : "";
      if (!delta) return;
      const tab = tabs[name];
      if (payload.first) tab.streamed = "";
      tab.streamed += delta;
      tab.loading = true;
      updateDetailVisibility();
      scheduleTabRender(name);
    });
    api.listen("display-llm-response", function (payload) {
      if (!payload) return;
      const name = tabName(payload);
      const tab = tabs[name];
      tab.content = payload.content ? String(payload.content) : tab.streamed;
      // A paged answer starts with "**Diagram** · API · Trade-offs  (1/3)".
      const paged = tab.content.match(/^((?:[^\n]*›[^\n]*\n\n)?)([^\n]+?)\s+\((\d+)\/(\d+)\)\s*\n/);
      const titles = paged ? paged[2].split(" · ") : [];
      if (paged && titles.length === Number(paged[4])) {
        tab.sections = titles.map(function (title) { return title.replace(/\*\*/g, ""); });
        tab.section = Number(paged[3]) - 1;
        // Keeps the drill-down breadcrumb, if there was one.
        tab.content = paged[1] + tab.content.slice(paged[0].length).replace(/^\n+/, "");
      } else {
        tab.sections = [];
      }
      tab.streamed = "";
      tab.loading = false;
      setActiveTab(name);
      renderTab(name);
      updateDetailVisibility();
    });

    api.listen("session-cleared", resetSession);

    let toastTimer = null;
    api.listen("toast", function (payload) {
      const toast = document.getElementById("toast");
      const message = (payload && payload.message) || "";
      toast.dataset.tooltip = message;
      toast.hidden = false;
      clearTimeout(toastTimer);
      toastTimer = setTimeout(function () { toast.hidden = true; }, 2500);
    });
    api.listen("overlay-activity", function (payload) {
      const live = currentRoute === "meeting" && !meetingReadOnly;
      els.panel.classList.toggle("is-active", live && Boolean(payload && payload.active));
    });
    api.listen("reveal-section", function (payload) {
      if (payload && payload.section && currentRoute === "settings" && window.SettingsView) {
        window.SettingsView.reveal(payload.section);
      }
    });
    api.listen("meetings-changed", function () {
      if (currentRoute === "home") loadMeetings();
    });
  }

  function tabName(payload) {
    const name = payload && payload.tab ? String(payload.tab) : "";
    return TABS.includes(name) ? name : "notes";
  }

  function resetSession() {
    heard.length = 0;
    topicText = "";
    meetingTopic = "";
    activityText = "";
    meetingReadOnly = false;
    say.final = "";
    say.buffer = "";
    say.live = false;
    // A new meeting reads fresh rates (the Rust cache is dropped on meeting
    // end, and again after a top-up).
    modeRates = null;
    modeRatesLoaded = false;
    clearSayError();
    hideModeToast();
    if (els.askInput) els.askInput.value = "";
    TABS.forEach(function (name) {
      tabs[name].content = "";
      tabs[name].sections = [];
      tabs[name].section = 0;
      tabs[name].streamed = "";
      tabs[name].loading = false;
      renderTab(name);
    });
    pendingFocus = "";
    memoryUsed = null;
    clearFocusClasses();
    renderHeard();
    renderSay();
    updateDetailVisibility();
    renderCards();
    renderBreadcrumb();
    updateMemoryChip();
    updateConnectionStatus();
  }

  function init() {
    collectElements();
    if (window.Icons) window.Icons.hydrate(document);
    bindButtons();
    bindTabs();
    bindEvents();
    setActiveTab(activeTab);
    updateDetailVisibility();
    applyRoute("home", null, { push: false });
    // Ask for the current state: anything emitted before this page finished
    // loading (a signed-out prompt, a notice, a dropped connection) is in it.
    invoke("overlay_state")
      .then(applyState)
      .catch(function (err) {
        console.warn("[overlay] could not load the state", err);
      });
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }

  // Only controls and the header take the mouse; the rest clicks through. The
  // native side ignores these regions on the home and settings routes, where
  // the whole window takes the mouse.
  let sentRegions = "";
  let regionsQueued = false;

  function reportRegions() {
    regionsQueued = false;
    const regions = Array.from(document.querySelectorAll(".statusbar, button, a[href], input, select, textarea"))
      // Details that overflow take the mouse too, so the wheel scrolls them.
      .concat(Array.from(document.querySelectorAll(".tab-panel")).filter(function (el) {
        return el.scrollHeight > el.clientHeight + 1;
      }))
      .map(function (el) { return el.getBoundingClientRect(); })
      .filter(function (box) { return box.width > 0 && box.height > 0; })
      .map(function (box) { return [box.x, box.y, box.width, box.height]; });
    const next = JSON.stringify(regions);
    if (next === sentRegions) return;
    sentRegions = next;
    api.invoke("overlay_regions", { regions: regions }).catch(function () {});
  }

  function reportRegionsSoon() {
    if (regionsQueued) return;
    regionsQueued = true;
    requestAnimationFrame(reportRegions);
  }

  setInterval(reportRegions, 150);
  document.querySelector(".statusbar").addEventListener("mousedown", function (event) {
    if (event.button !== 0 || event.target.closest("button, a, input, select, textarea, [contenteditable]")) return;
    api.invoke("overlay_drag").catch(function () {});
  });

  // Shrink the details' text until they fit, down to a size still readable.
  let fitFrame = null;
  function fitDetails() {
    fitFrame = null;
    document.querySelectorAll(".tab-panel:not([hidden])").forEach(function (box) {
      let size = 13;
      box.style.setProperty("--detail-size", size + "px");
      while (size > 10 && box.scrollHeight > box.clientHeight + 1) {
        size -= 0.5;
        box.style.setProperty("--detail-size", size + "px");
      }
    });
  }
  new MutationObserver(function () {
    if (fitFrame === null) fitFrame = requestAnimationFrame(fitDetails);
  }).observe(document.getElementById("detail"), { subtree: true, childList: true, characterData: true, attributeFilter: ["hidden"] });

  // The native window follows the panel's height (see windows::fit_overlay).
  const panel = document.getElementById("panel");
  document.documentElement.style.setProperty(
    "--max-height", Math.round(window.screen.availHeight * 0.92) + "px");
  let fitted = 0;
  new ResizeObserver(function () {
    const height = Math.ceil(panel.getBoundingClientRect().height);
    if (height === fitted) return;
    fitted = height;
    api.invoke("overlay_fit", { height: height }).catch(function () {});
    reportRegionsSoon();
  }).observe(panel);
})();
