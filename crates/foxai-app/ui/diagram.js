    (function () {
      "use strict";

      const contentEl = document.getElementById("content");
      const scrollEl = document.getElementById("scroll");
      const fileNameEl = document.getElementById("file-name");

      const MIN_SCALE = 0.2;
      const MAX_SCALE = 4;
      const ZOOM_STEP = 1.15;

      let currentScale = 1;
      let hasFitted = false;
      let diagramSvgs = [];
      let loadToken = 0;
      let mermaidReady = false;

      function clamp(value, min, max) {
        return Math.max(min, Math.min(max, value));
      }

      function escapeHtml(text) {
        return String(text)
          .replace(/&/g, "&amp;")
          .replace(/</g, "&lt;")
          .replace(/>/g, "&gt;")
          .replace(/"/g, "&quot;")
          .replace(/'/g, "&#39;");
      }

      function renderMarkdown(text) {
        if (!text || !text.trim()) return null;

        const wrapper = document.createElement("div");
        wrapper.className = "markdown-part";

        try {
          if (typeof marked !== "undefined") {
            if (typeof marked.setOptions === "function") {
              marked.setOptions({ gfm: true, breaks: true });
            }
            wrapper.innerHTML = typeof marked.parse === "function"
              ? marked.parse(text)
              : marked(text);
            return wrapper;
          }
        } catch (error) {
          console.warn("[DIAGRAM] marked failed, using plain text:", error);
        }

        wrapper.innerHTML = escapeHtml(text).replace(/\r?\n/g, "<br>");
        return wrapper;
      }

      function initMermaid() {
        if (mermaidReady || typeof mermaid === "undefined") return;
        try {
          mermaid.initialize({
            startOnLoad: false,
            theme: "dark",
            securityLevel: "loose",
            flowchart: { htmlLabels: true, useMaxWidth: false },
            maxTextSize: 200000
          });
          mermaidReady = true;
        } catch (error) {
          console.error("[DIAGRAM] mermaid.initialize failed:", error);
        }
      }

      function showMermaidError(container, code, error) {
        container.innerHTML = "";

        const box = document.createElement("div");
        box.className = "diagram-error";

        const title = document.createElement("p");
        title.className = "diagram-error-title";
        title.textContent = "Mermaid render error";

        const message = document.createElement("p");
        message.className = "diagram-error-message";
        message.textContent = String((error && (error.message || error.str)) || error || "Unknown error");

        const pre = document.createElement("pre");
        const codeEl = document.createElement("code");
        codeEl.textContent = code;
        pre.appendChild(codeEl);

        box.appendChild(title);
        box.appendChild(message);
        box.appendChild(pre);
        container.appendChild(box);
      }

      function showRawMermaid(container, code, reason) {
        container.innerHTML = "";

        const box = document.createElement("div");
        box.className = "diagram-error";

        const title = document.createElement("p");
        title.className = "diagram-error-title";
        title.textContent = reason;

        const pre = document.createElement("pre");
        const codeEl = document.createElement("code");
        codeEl.textContent = code;
        pre.appendChild(codeEl);

        box.appendChild(title);
        box.appendChild(pre);
        container.appendChild(box);
      }

      function getNaturalSize(svg) {
        try {
          if (svg.viewBox && svg.viewBox.baseVal && svg.viewBox.baseVal.width) {
            return {
              width: svg.viewBox.baseVal.width,
              height: svg.viewBox.baseVal.height
            };
          }
        } catch (_) { /* ignore */ }
        try {
          if (svg.width && svg.width.baseVal && svg.width.baseVal.value) {
            return {
              width: svg.width.baseVal.value,
              height: svg.height && svg.height.baseVal ? svg.height.baseVal.value : 0
            };
          }
        } catch (_) { /* ignore */ }
        const rect = svg.getBoundingClientRect();
        return { width: rect.width || 0, height: rect.height || 0 };
      }

      function applyScale(scale) {
        currentScale = clamp(scale, MIN_SCALE, MAX_SCALE);

        for (const entry of diagramSvgs) {
          const svg = entry.svg;
          if (!svg || !svg.isConnected) continue;
          const natural = entry.width;
          if (!natural || natural <= 0) continue;
          svg.style.width = Math.max(1, natural * currentScale) + "px";
          svg.style.height = entry.height > 0
            ? Math.max(1, entry.height * currentScale) + "px"
            : "auto";
          svg.style.maxWidth = "none";
        }
      }

      function fitToWidth() {
        if (diagramSvgs.length === 0) {
          applyScale(1);
          return;
        }

        const style = window.getComputedStyle(contentEl);
        const horizontalPadding = (parseFloat(style.paddingLeft) || 0) +
          (parseFloat(style.paddingRight) || 0);
        const available = Math.max(120, scrollEl.clientWidth - horizontalPadding - 2);
        const widest = Math.max.apply(null, diagramSvgs.map((entry) => entry.width || 0));

        if (!widest || widest <= 0) {
          applyScale(1);
          return;
        }
        applyScale(available / widest);
      }

      async function renderMermaidBlock(container, code, index) {
        const block = document.createElement("div");
        block.className = "diagram-block";
        container.appendChild(block);

        if (typeof mermaid === "undefined") {
          showRawMermaid(block, code, "Mermaid library failed to load");
          return;
        }

        initMermaid();

        const id = "diagram-svg-" + Date.now() + "-" + index + "-" +
          Math.floor(Math.random() * 100000);

        try {
          const result = await mermaid.render(id, code);
          // A newer reload may have cleared the content while we were
          // rendering; don't resurrect a detached block.
          if (!block.isConnected) return;

          const svgText = result && result.svg ? result.svg : String(result || "");
          if (!svgText) {
            throw new Error("Mermaid returned an empty diagram");
          }

          block.innerHTML = svgText;
          const svg = block.querySelector("svg");
          if (svg) {
            const size = getNaturalSize(svg);
            if (size.width > 0) {
              svg.style.maxWidth = "none";
              diagramSvgs.push({ svg: svg, width: size.width, height: size.height });
            }
            if (result && typeof result.bindFunctions === "function") {
              try { result.bindFunctions(block); } catch (_) { /* ignore */ }
            }
          }
        } catch (error) {
          if (!block.isConnected) return;
          console.error("[DIAGRAM] Mermaid render failed:", error);
          showMermaidError(block, code, error);
        } finally {
          // mermaid.render may leave a temporary node behind (especially on
          // error). Remove stray nodes only when they are not the SVG we just
          // inserted into this block.
          try {
            const selector = '[id="' + id + '"], [id="d' + id + '"]';
            document.querySelectorAll(selector).forEach((el) => {
              if (!block.contains(el)) el.remove();
            });
          } catch (_) { /* ignore */ }
        }
      }

      function splitMarkdown(source) {
        const segments = [];
        const pattern = /```mermaid[^\n]*\r?\n([\s\S]*?)```/gi;
        let lastIndex = 0;
        let match;

        while ((match = pattern.exec(source)) !== null) {
          if (match.index > lastIndex) {
            segments.push({ type: "markdown", text: source.slice(lastIndex, match.index) });
          }
          segments.push({ type: "mermaid", code: match[1].replace(/\s+$/, "") });
          lastIndex = pattern.lastIndex;
        }

        if (lastIndex < source.length) {
          segments.push({ type: "markdown", text: source.slice(lastIndex) });
        }

        if (segments.length === 0) {
          segments.push({ type: "markdown", text: source });
        }
        return segments;
      }

      async function loadDiagram() {
        const token = ++loadToken;
        const keepScroll = { left: scrollEl.scrollLeft, top: scrollEl.scrollTop };
        diagramSvgs = [];
        contentEl.innerHTML = "";

        if (!window.electronAPI || typeof window.electronAPI.getDiagram !== "function") {
          const note = document.createElement("div");
          note.className = "empty-note";
          note.textContent = "Diagram API unavailable.";
          contentEl.appendChild(note);
          return;
        }

        let result;
        try {
          result = await window.electronAPI.getDiagram();
        } catch (error) {
          result = { ok: false, path: "", content: "", error: String(error && error.message || error) };
        }

        if (token !== loadToken) return;

        const filePath = result && result.path ? result.path : "";
        const fileName = filePath ? filePath.split(/[\\/]/).pop() : "diagram.md";
        fileNameEl.textContent = fileName;
        fileNameEl.title = filePath || fileName;

        const source = result && typeof result.content === "string" ? result.content : "";
        const segments = splitMarkdown(source);
        let mermaidIndex = 0;

        for (const segment of segments) {
          if (token !== loadToken) return;

          if (segment.type === "mermaid") {
            await renderMermaidBlock(contentEl, segment.code, mermaidIndex++);
          } else {
            const rendered = renderMarkdown(segment.text);
            if (rendered) contentEl.appendChild(rendered);
          }
        }

        if (token !== loadToken) return;

        if (!contentEl.firstChild) {
          const note = document.createElement("div");
          note.className = "empty-note";
          note.textContent = result && result.error
            ? String(result.error)
            : "This diagram file is empty.";
          contentEl.appendChild(note);
        }

        // First load fits to width; later reloads keep the zoom and scroll position.
        requestAnimationFrame(() => {
          if (token !== loadToken) return;
          if (!hasFitted) { hasFitted = true; fitToWidth(); return; }
          applyScale(currentScale);
          scrollEl.scrollLeft = keepScroll.left;
          scrollEl.scrollTop = keepScroll.top;
        });
      }

      function zoomBy(factor) {
        applyScale(currentScale * factor);
      }

      function initEvents() {
        if (window.electronAPI) {
          if (typeof window.electronAPI.onDiagramReload === "function") {
            window.electronAPI.onDiagramReload(() => { loadDiagram(); });
          }
          if (typeof window.electronAPI.onDiagramZoom === "function") {
            window.electronAPI.onDiagramZoom((_event, payload) => {
              const action = payload && payload.action;
              if (action === "in") zoomBy(ZOOM_STEP);
              else if (action === "out") zoomBy(1 / ZOOM_STEP);
              else if (action === "fit") fitToWidth();
            });
          }
          if (typeof window.electronAPI.onDiagramScroll === "function") {
            window.electronAPI.onDiagramScroll((_event, payload) => {
              const dx = Number(payload && payload.dx) || 0;
              const dy = Number(payload && payload.dy) || 0;
              scrollEl.scrollLeft += dx * scrollEl.clientWidth;
              scrollEl.scrollTop += dy * scrollEl.clientHeight;
            });
          }
        }

        // Ctrl+wheel (or trackpad pinch, which reports ctrlKey) zooms.
        // A normal wheel keeps the browser's native scrolling behaviour.
        scrollEl.addEventListener("wheel", (event) => {
          if (!event.ctrlKey) return;
          event.preventDefault();
          zoomBy(event.deltaY < 0 ? ZOOM_STEP : 1 / ZOOM_STEP);
        }, { passive: false });
      }

      function start() {
        initMermaid();
        initEvents();
        loadDiagram();
      }

      if (document.readyState === "loading") {
        document.addEventListener("DOMContentLoaded", start);
      } else {
        start();
      }
    })();
