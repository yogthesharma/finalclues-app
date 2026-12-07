/* global escapeHtml, attachCopy, mermaidNodeMatches */
// Page-level functions kept as globals for this page (not called from this
// file any more, but still reachable from other scripts / devtools).
/* exported disableScrolling, renderCopyButtonsInFullMarkdown, displaySplitLayout */

        // Global variables
        let currentLayout = 'split';
        let hasCode = false;
        let isInteractive = false;
        let scrollableElements = [];
        let initialized = false;
        let mermaidReady = false;

        // Fit-to-window: overlays cannot be scrolled by the user, so shrink the
        // content font until it fits instead of leaving text out of view, but
        // never below a size that is readable at a glance (~13.6 px). Content
        // limits in the backend prompts keep answers inside that size.
        const FIT_MIN_REM = 0.85;
        const FIT_STEP = 0.95;
        let fitFrame = null;

        // Primary window.* streaming state. The old answer stays on screen
        // until the first delta of a new turn arrives.
        let streamBuffer = '';
        let streamStarted = false;
        let streamFrame = null;

        // In-place diagram focus (window.focus): mermaid node id from the
        // backend, or ''. Kept when the diagram has not rendered yet.
        let pendingFocus = '';

        // Immediate logging to verify script execution
        console.log('[LLM-RESPONSE] Script tag executed');
        
        window.onerror = function(msg, url, line, _col, _error) {
            console.error('[LLM-RESPONSE] Window error:', msg, 'at line', line);
            return false;
        };
        
        document.addEventListener('DOMContentLoaded', function() {
            console.log('[LLM-RESPONSE] DOMContentLoaded fired');
            initLLMResponseWindow();
        });
        
        // Also try immediate init in case DOMContentLoaded already fired
        if (document.readyState === 'complete' || document.readyState === 'interactive') {
            console.log('[LLM-RESPONSE] Document already ready, initializing now');
            setTimeout(initLLMResponseWindow, 0);
        }
        
        function initLLMResponseWindow() {
            if (initialized) return;
            initialized = true;
            
            console.log('[LLM-RESPONSE] Initializing window...');

            // Prefer marked when available, but fall back to the bundled markdown.js parser.
            if (typeof marked !== 'undefined') {
                marked.setOptions({
                    highlight: function(code, lang) {
                        if (typeof Prism !== 'undefined' && Prism.languages[lang]) {
                            return Prism.highlight(code, Prism.languages[lang], lang);
                        }
                        return code;
                    },
                    breaks: true,
                    gfm: true
                });
                console.log('[LLM-RESPONSE] marked configured');
            } else if (typeof markdown !== 'undefined' && typeof markdown.toHTML === 'function') {
                console.log('[LLM-RESPONSE] using bundled markdown.js renderer');
            } else {
                console.error('[LLM-RESPONSE] no markdown renderer available, falling back to plain text');
            }

            console.log('[LLM-RESPONSE] electronAPI exists:', !!window.electronAPI);
            console.log('[LLM-RESPONSE] onDisplayLlmResponse method:', typeof window.electronAPI?.onDisplayLlmResponse);
            
            // Set up event listeners using electronAPI from preload script
            if (window.electronAPI) {
                console.log('[LLM-RESPONSE] Setting up IPC listeners...');
                
                // Set up show-loading event listener
                window.electronAPI.onShowLoading(() => {
                    console.log('[LLM-RESPONSE] show-loading received');
                    showLoadingState();
                });
                
                // Listen for LLM response
                window.electronAPI.onDisplayLlmResponse(function() {
                    console.log('[LLM-RESPONSE] ===== display-llm-response received! =====');
                    console.log('[LLM-RESPONSE] arguments count:', arguments.length);
                    
                    try {
                        // Get the data - could be first or second argument
                        let actualData = null;
                        if (arguments.length >= 2 && arguments[1] && typeof arguments[1] === 'object') {
                            actualData = arguments[1];
                        } else if (arguments.length >= 1 && arguments[0] && typeof arguments[0] === 'object') {
                            actualData = arguments[0];
                        }
                        
                        console.log('[LLM-RESPONSE] actualData keys:', actualData ? Object.keys(actualData) : 'null');
                        
                        const response = actualData?.content || actualData?.response;
                        console.log('[LLM-RESPONSE] response found:', !!response, 'length:', response?.length);
                        
                        if (!response) {
                            console.error('[LLM-RESPONSE] No response content found!');
                            hideLoadingState();
                            return;
                        }
                        
                        hideLoadingState();
                        displayResponse(actualData);
                        setupScrolling();
                        setTimeout(verifyDisplayState, 500);
                        console.log('[LLM-RESPONSE] Handler completed successfully');
                    } catch (err) {
                        console.error('[LLM-RESPONSE] Error in handler:', err.message, err.stack);
                        hideLoadingState();
                    }
                });
                
                // A new primary turn starts a fresh stream buffer but must not
                // blank the panel: the previous answer stays until real content
                // (a delta or the final done payload) arrives. Project turns
                // have their deltas suppressed by main.js and show loading.
                if (typeof window.electronAPI.receive === 'function') {
                    window.electronAPI.receive('window.start', () => {
                        streamBuffer = '';
                        streamStarted = false;
                    });
                    window.electronAPI.receive('window.done', () => {
                        streamStarted = false;
                        scheduleFit();
                    });
                }

                // Streamed deltas: rebuild plain markdown at most once per frame.
                // Mermaid and the split code layout are rendered on the final
                // display-llm-response event only.
                if (typeof window.electronAPI.onWindowDelta === 'function') {
                    window.electronAPI.onWindowDelta((_event, data) => {
                        const delta = data && data.delta ? String(data.delta) : '';
                        if (!delta) return;
                        if (!streamStarted) {
                            streamStarted = true;
                            if (streamFrame !== null) {
                                cancelAnimationFrame(streamFrame);
                                streamFrame = null;
                            }
                            const responseElement = document.getElementById('response-content');
                            if (responseElement) responseElement.classList.remove('hidden');
                        }
                        streamBuffer += delta;
                        scheduleStreamRender();
                    });
                }

                // Cmd+Shift+\ flushes the conversation: blank this panel but
                // leave the window open, so the next question starts clean.
                if (typeof window.electronAPI.onSessionCleared === 'function') {
                    window.electronAPI.onSessionCleared(() => {
                        clearPanel();
                    });
                }

                // PANEL_OPACITY from the main process (0.1 - 1).
                if (typeof window.electronAPI.onPanelOpacity === 'function') {
                    window.electronAPI.onPanelOpacity((_event, data) => {
                        const alpha = data && parseFloat(data.alpha);
                        if (Number.isFinite(alpha)) {
                            // --panel-alpha is a <percentage> so it can feed
                            // color-mix() for the panel background.
                            document.documentElement.style.setProperty(
                                '--panel-alpha', (Math.max(0.1, Math.min(1, alpha)) * 100) + '%');
                        }
                    });
                }

                // The backend names the diagram node the interviewer is asking
                // about ('' clears it): highlight it in place.
                if (typeof window.electronAPI.onLlmFocus === 'function') {
                    window.electronAPI.onLlmFocus((_event, data) => {
                        focusLLMNode(data && data.node);
                    });
                }

                // Connection status (small header dot) and fatal/capture
                // banners, from the Rust session.
                if (typeof window.electronAPI.receive === 'function') {
                    window.electronAPI.receive('connection-status', (_event, data) => {
                        const indicator = document.getElementById('connection-indicator');
                        if (!indicator) return;
                        const connected = !!(data && data.state === 'connected');
                        indicator.className = connected ? 'conn-connected' : 'conn-disconnected';
                        indicator.title = connected ? 'Connected' : 'Disconnected';
                    });
                    window.electronAPI.receive('overlay-notice', (_event, data) => {
                        showOverlayNotice(data);
                    });
                }

                console.log('[LLM-RESPONSE] IPC listeners set up successfully');
            } else {
                console.error('[LLM-RESPONSE] electronAPI not available!');
            }
        } // end initLLMResponseWindow

        function showLoadingState() {
            resetFit();  // a new response starts at the default font size
            const loadingElement = document.getElementById('loading');
            const responseElement = document.getElementById('response-content');
            
            if (loadingElement) {
                loadingElement.classList.remove('hidden');
                loadingElement.style.display = ''; // Remove any forced display styles
            }
            
            if (responseElement) {
                responseElement.classList.add('hidden');
            }
            
            console.log('Loading state shown - should see Analyzing...');
        }

        function hideLoadingState() {
            const loadingElement = document.getElementById('loading');
            if (loadingElement) {
                loadingElement.classList.add('hidden');
                loadingElement.style.display = 'none'; // Force hide
                console.log('Loading state hidden');
            } else {
                console.error('Loading element not found!');
            }
        }

        // Model output is untrusted (a screenshot of a hostile page can put
        // markup in it): raw HTML is shown as text, never rendered.
        let markedConfigured = false;
        function configureMarked() {
            if (markedConfigured || typeof marked === 'undefined' || !marked.use) return;
            marked.use({
                gfm: true,
                breaks: false,
                renderer: {
                    html(token) {
                        const raw = typeof token === 'string' ? token : (token.raw || token.text || '');
                        return escapeHtml(raw);
                    }
                }
            });
            markedConfigured = true;
        }

        function renderMarkdown(text) {
            if (typeof marked !== 'undefined') {
                configureMarked();
                return marked.parse ? marked.parse(text) : marked(text);
            }

            if (typeof markdown !== 'undefined' && typeof markdown.toHTML === 'function') {
                return markdown.toHTML(text);
            }

            return escapeHtml(text).replace(/\n/g, '<br>');
        }

        // --- Mermaid support -------------------------------------------------
        // Keep the loading/initialization options in sync with diagram.html.
        function initMermaid() {
            if (mermaidReady || typeof mermaid === 'undefined') return;
            try {
                mermaid.initialize({
                    startOnLoad: false,
                    theme: 'dark',
                    securityLevel: 'loose',
                    // Larger labels and tighter spacing: the diagram is scaled
                    // down to the panel width, so compact layouts stay legible.
                    themeVariables: { fontSize: '17px' },
                    flowchart: { htmlLabels: true, useMaxWidth: false, nodeSpacing: 28, rankSpacing: 36, padding: 10 },
                    maxTextSize: 200000
                });
                mermaidReady = true;
            } catch (error) {
                console.warn('[LLM-RESPONSE] mermaid.initialize failed', error);
            }
        }

        function mermaidToken(index) {
            return 'FINALCLUESMERMAIDTOKEN' + index + 'END';
        }

        // Pull fenced mermaid blocks out of the source before markdown parsing
        // so it works with either renderer (marked or the bundled markdown.js).
        function extractMermaidBlocks(text) {
            const blocks = [];
            const source = String(text || '');
            const prepared = source.replace(/```mermaid([^\n]*)\r?\n([\s\S]*?)```/gi, (match, info, body) => {
                // Models sometimes put the diagram type on the fence line
                // (```mermaid flowchart TD); keep it as the first line.
                const head = String(info || '').trim();
                const code = head ? head + '\n' + body : body;
                const index = blocks.push(String(code).replace(/\s+$/, '')) - 1;
                return '\n\n' + mermaidToken(index) + '\n\n';
            });
            return { text: prepared, blocks };
        }

        function renderMermaidDiagram(block, code, index) {
            if (typeof mermaid === 'undefined' || typeof mermaid.render !== 'function') return;
            initMermaid();

            const id = 'llm-mermaid-' + Date.now() + '-' + index + '-' + Math.floor(Math.random() * 100000);
            let rendered;
            try {
                rendered = mermaid.render(id, code);
            } catch (error) {
                // Syntax error: leave the code block in place.
                console.warn('[LLM-RESPONSE] mermaid render failed, keeping code block', error && error.message);
                try { const stray = document.getElementById('d' + id); if (stray) stray.remove(); } catch (_) { /* stray node may already be gone */ }
                return;
            }

            Promise.resolve(rendered).then((result) => {
                if (!block.isConnected) return;
                const svgText = result && result.svg ? result.svg : String(result || '');
                if (!svgText) return; // never replace a code block with an empty area
                block.innerHTML = svgText;
                const svg = block.querySelector('svg');
                if (svg) {
                    svg.style.maxWidth = '100%';
                    svg.style.maxHeight = '55vh';
                    svg.style.height = 'auto';
                    svg.setAttribute('preserveAspectRatio', 'xMidYMid meet');
                }
                if (result && typeof result.bindFunctions === 'function') {
                    try { result.bindFunctions(block); } catch (_) { /* ignore */ }
                }
                // A focus frame may have arrived before this diagram rendered.
                applyPendingFocus();
            }).catch((error) => {
                // Keep showing the code block instead of an error bomb.
                console.warn('[LLM-RESPONSE] mermaid render failed, keeping code block',
                    error && (error.message || error.str));
                try { const stray = document.getElementById('d' + id); if (stray) stray.remove(); } catch (_) { /* stray node may already be gone */ }
            }).finally(() => {
                // mermaid.render can leave a stray temporary node behind.
                try {
                    const selector = '[id="' + id + '"], [id="d' + id + '"]';
                    document.querySelectorAll(selector).forEach((el) => {
                        if (!block.contains(el)) el.remove();
                    });
                } catch (_) { /* ignore */ }
                scheduleFit();  // diagram (or its code fallback) may change the height
            });
        }

        // --- In-place diagram focus -----------------------------------------
        // The backend names one mermaid node in `window.focus`; highlight it
        // without re-rendering, re-laying-out, scrolling or refitting. A node
        // that is not in the DOM yet (mermaid renders asynchronously) stays
        // pending and is applied after the next successful render.
        function clearFocusClasses() {
            document.querySelectorAll('.fox-focus').forEach((el) => el.classList.remove('fox-focus'));
        }

        function focusNodeMatches(node, group) {
            if (typeof mermaidNodeMatches === 'function') {
                return mermaidNodeMatches(node, group.getAttribute('data-id'), group.id);
            }
            return group.getAttribute('data-id') === node;
        }

        // Returns true when the focus was applied (including the clear case),
        // false when the target node is not rendered yet.
        function applyFocus(node) {
            clearFocusClasses();
            if (!node) return true;
            let matched = false;
            document.querySelectorAll('svg g.node').forEach((group) => {
                if (!focusNodeMatches(node, group)) return;
                group.classList.add('fox-focus');
                matched = true;
            });
            return matched;
        }

        function focusLLMNode(node) {
            const wanted = String(node || '');
            pendingFocus = applyFocus(wanted) ? '' : wanted;
        }

        function applyPendingFocus() {
            if (!pendingFocus) return;
            if (applyFocus(pendingFocus)) pendingFocus = '';
        }

        function clearLLMFocus() {
            pendingFocus = '';
            clearFocusClasses();
        }

        function renderMermaidBlocks(container, blocks) {
            if (!container || !blocks.length) return;
            blocks.forEach((code, index) => {
                const token = mermaidToken(index);
                const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT, null);
                let node;
                while ((node = walker.nextNode())) {
                    const value = node.nodeValue || '';
                    const at = value.indexOf(token);
                    if (at === -1) continue;

                    // Start with a plain code block: on error (or if mermaid is
                    // unavailable) that is exactly what the user keeps seeing.
                    const block = document.createElement('div');
                    block.className = 'mermaid-block';
                    const pre = document.createElement('pre');
                    const codeEl = document.createElement('code');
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
                    renderMermaidDiagram(block, code, index);
                    break;
                }
            });
        }

        function calculateContentMetrics(response, codeBlocks) {
            // Count lines in the response
            const lineCount = response.split('\n').length;
            
            // Check for long lines (over 80 characters)
            const hasLongLines = response.split('\n').some(line => line.length > 80);
            
            // Count code blocks
            const codeBlockCount = codeBlocks.length;
            
            // Estimate content complexity
            const hasCode = codeBlockCount > 0;
            const isLongContent = lineCount > 30;
            const hasMultipleCodeBlocks = codeBlockCount > 2;
            
            return {
                lineCount,
                hasLongLines,
                codeBlocks: codeBlockCount,
                hasCode,
                isLongContent,
                hasMultipleCodeBlocks,
                complexity: isLongContent || hasMultipleCodeBlocks ? 'high' : hasCode ? 'medium' : 'low'
            };
        }

        // Content containers whose font size we may scale (visible layout only).
        function fitTargets() {
            return Array.from(document.querySelectorAll('.markdown-content, #code-content'))
                .filter((el) => el.offsetParent !== null && el.closest('.panel-content, .full-content-inner'));
        }

        function fitBaseSize(el) {
            if (!el.dataset.fitBase) {
                const inline = el.style.fontSize;
                el.style.fontSize = '';
                el.dataset.fitBase = String(parseFloat(getComputedStyle(el).fontSize) || 14);
                el.style.fontSize = inline;
            }
            return parseFloat(el.dataset.fitBase);
        }

        // Step the font size down until every visible panel fits its content.
        function fitToWindow() {
            const rootSize = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
            const minSize = FIT_MIN_REM * rootSize;
            fitTargets().forEach((el) => {
                const scroller = el.closest('.panel-content, .full-content-inner');
                const base = fitBaseSize(el);
                let size = base;
                el.style.fontSize = base + 'px';
                let guard = 0;
                while (scroller.scrollHeight > scroller.clientHeight + 1 &&
                       size > minSize + 0.5 && guard < 24) {
                    size = Math.max(minSize, size * FIT_STEP);
                    el.style.fontSize = size + 'px';
                    guard++;
                }
            });
        }

        function scheduleFit() {
            if (fitFrame !== null) return;  // debounce streaming deltas to one frame
            fitFrame = requestAnimationFrame(() => {
                fitFrame = null;
                fitToWindow();
            });
        }

        function resetFit() {
            if (fitFrame !== null) {
                cancelAnimationFrame(fitFrame);
                fitFrame = null;
            }
            fitTargets().forEach((el) => { el.style.fontSize = ''; });
        }

        // Coalesce bursts of primary deltas into one markdown render per frame.
        function scheduleStreamRender() {
            if (streamFrame !== null) return;
            streamFrame = requestAnimationFrame(() => {
                streamFrame = null;
                renderStreaming(streamBuffer);
            });
        }

        function renderStreaming(text) {
            const responseElement = document.getElementById('response-content');
            if (responseElement) responseElement.classList.remove('hidden');
            const split = document.getElementById('split-layout');
            const full = document.getElementById('full-content');
            if (split) split.classList.add('hidden');
            if (full) full.classList.remove('hidden');
            const el = document.getElementById('full-markdown');
            if (el) el.innerHTML = renderMarkdown(text);
            // Keep the shrunk-to-fit behaviour in sync with every delta.
            scheduleFit();
        }

        // Blank the context panel and drop every in-flight stream buffer.
        function clearPanel() {
            if (streamFrame !== null) {
                cancelAnimationFrame(streamFrame);
                streamFrame = null;
            }
            streamBuffer = '';
            streamStarted = false;
            hasCode = false;
            resetFit();
            clearLLMFocus();
            hideLoadingState();
            const responseElement = document.getElementById('response-content');
            if (responseElement) responseElement.classList.add('hidden');
            ['text-content', 'full-markdown', 'code-content'].forEach((id) => {
                const el = document.getElementById(id);
                if (el) el.innerHTML = '';
            });
        }

        // Short banner for connection/fatal/capture messages. An empty message
        // hides it again.
        function showOverlayNotice(data) {
            const banner = document.getElementById('overlay-banner');
            if (!banner) return;
            const message = data && data.message ? String(data.message) : '';
            banner.innerHTML = '';
            if (!message) {
                banner.classList.add('hidden');
                return;
            }
            banner.appendChild(document.createTextNode(message));
            if (data && data.link) {
                banner.appendChild(document.createElement('br'));
                const link = document.createElement('a');
                link.href = String(data.link);
                link.textContent = String(data.link);
                banner.appendChild(link);
            }
            // C8 §6: the signed-out banner carries a Sign in button that opens
            // the settings window on the Account section.
            if (data && data.button) {
                const buttonData = data.button;
                const button = document.createElement('button');
                button.textContent = String(buttonData.label || 'Open settings');
                button.addEventListener('click', function () {
                    if (typeof window.electronAPI.openAccountSettings === 'function') {
                        window.electronAPI.openAccountSettings();
                    }
                });
                banner.appendChild(button);
            }
            banner.classList.remove('hidden');
        }

        // Scrollable areas of the answer window (split layout panels or full view).
        function visibleScrollers() {
            return Array.from(document.querySelectorAll('.panel-content, .full-content-inner'))
                .filter((el) => el.offsetParent !== null && el.scrollHeight > el.clientHeight);
        }
        function scrollAllToBottom() {
            visibleScrollers().forEach((el) => { el.scrollTop = el.scrollHeight; });
        }
        if (window.electronAPI && typeof window.electronAPI.onLlmScroll === 'function') {
            window.electronAPI.onLlmScroll((_event, msg) => {
                if (!msg) return;
                if (msg.toBottom) { scrollAllToBottom(); return; }
                let target = null;
                if (Number.isFinite(msg.x) && Number.isFinite(msg.y) &&
                    msg.x >= 0 && msg.y >= 0 && msg.x <= window.innerWidth && msg.y <= window.innerHeight) {
                    const el = document.elementFromPoint(msg.x, msg.y);
                    target = el && el.closest('.panel-content, .full-content-inner');
                }
                const scrollers = visibleScrollers();
                if (!target || !scrollers.includes(target)) target = scrollers[0] || null;
                if (target) {
                    target.scrollBy({
                        top: Number(msg.dy) || 0,
                        left: Number(msg.dx) || 0,
                        behavior: 'auto'
                    });
                }
            });
        }

        function displayResponse(data) {
            // The final payload replaces whatever the stream was showing.
            if (streamFrame !== null) {
                cancelAnimationFrame(streamFrame);
                streamFrame = null;
            }
            streamBuffer = '';
            streamStarted = false;
            resetFit();  // new content starts at the default size
            clearLLMFocus();
            // Show content
            const responseElement = document.getElementById('response-content');
            
            if (responseElement) {
                responseElement.classList.remove('hidden');
            }

            // Parse the response - check both content and response properties for compatibility
            const response = data.content || data.response;
            
            if (!response) {
                console.error('No response data received', {
                    dataKeys: Object.keys(data),
                    hasContent: !!data.content,
                    hasResponse: !!data.response
                });
                return;
            }
            
            // Check if response contains code blocks
            const codeBlocks = extractCodeBlocks(response);
            hasCode = codeBlocks.length > 0;

            // Calculate content metrics for dynamic sizing
            const contentMetrics = calculateContentMetrics(response, codeBlocks);

            // Always the full layout: content stays in its original order (a
            // project's file tabs above its code) inside one area that the
            // fit-to-window logic can shrink. The split layout moved code into
            // a separate fixed-height box that clipped long files.
            displayFullLayout(response);
            scheduleFit();  // fit immediately after render
            
            // Screenshot thread (chat view): jump to the newest answer at the bottom.
            const threadSize = (data.metadata && data.metadata.threadSize) || 0;
            if (threadSize > 1) {
                setTimeout(() => scrollAllToBottom(), 80);
            }

            // Request dynamic window sizing based on content
            setTimeout(() => {
                window.electronAPI.resizeLlmWindowForContent(contentMetrics)
                    .then(() => {
                        scheduleFit();  // refit once the window has its final size
                    })
                    .catch(error => {
                        console.error('Failed to resize window:', error);
                        scheduleFit();
                    });
            }, 200);
        }

        function setupScrolling() {
            // Set up scrollable elements based on current layout
            setTimeout(() => {
                if (hasCode) {
                    scrollableElements = [
                        document.querySelector('.text-panel .panel-content'),
                        document.querySelector('.code-panel .panel-content')
                    ].filter(el => el !== null);
                } else {
                    scrollableElements = [
                        document.querySelector('.full-content-inner')
                    ].filter(el => el !== null);
                }
                // Reset scroll positions and ensure elements are focusable
                scrollableElements.forEach(element => {
                    element.scrollTop = 0;
                    element.scrollLeft = 0;
                    element.setAttribute('tabindex', '0');
                });

                // Enable scrolling if interactive mode is on
                if (isInteractive) {
                    enableScrolling();
                }
            }, 100);
        }

        function enableScrolling() {
            scrollableElements.forEach(element => {
                if (element) {
                    // Enable mouse/trackpad scrolling with smooth behavior
                    element.style.scrollBehavior = 'smooth';
                    
                    // Add mouse enter handler to ensure focus for scrolling
                    element.addEventListener('mouseenter', handleMouseEnter, { passive: true });
                    element.addEventListener('mouseleave', handleMouseLeave, { passive: true });
                    
                    // Add wheel event for enhanced scrolling
                    element.addEventListener('wheel', handleWheelScroll, { passive: false });
                    
                }
            });
        }

        function disableScrolling() {
            scrollableElements.forEach(element => {
                if (element) {
                    element.removeEventListener('mouseenter', handleMouseEnter);
                    element.removeEventListener('mouseleave', handleMouseLeave);
                    element.removeEventListener('wheel', handleWheelScroll);
                }
            });
        }

        function handleMouseEnter(e) {
            // Focus the element for keyboard scrolling and ensure it's ready for mouse scrolling
            e.target.focus({ preventScroll: true });
            e.target.style.cursor = 'grab';
        }

        function handleMouseLeave(e) {
            e.target.style.cursor = 'default';
        }

        function handleWheelScroll(_e) {
            // Allow natural scrolling behavior
            // Don't prevent default to maintain smooth native scrolling
            console.log('Wheel scroll detected on element');
        }

        function extractCodeBlocks(text) {
            const blocks = [];
            if (!text) return blocks;
            const regex = /(```|~~~)([^\n]*)\n([\s\S]*?)\1/g; // supports ```lang and ~~~lang
            let match;
            while ((match = regex.exec(text)) !== null) {
                const info = (match[2] || '').trim();
                const langToken = info.split(/\s+/)[0] || 'text';
                // Mermaid is a diagram, not code: leave it in the text panel.
                if (langToken.toLowerCase() === 'mermaid') continue;
                blocks.push({ language: langToken, code: match[3], fullMatch: match[0] });
            }
            return blocks;
        }

        function renderCopyButtonsInFullMarkdown(container) {
            // Add copy buttons to all code blocks in full markdown view
            const pres = container.querySelectorAll('pre');
            pres.forEach(pre => {
                // Avoid duplicate buttons
                if (pre.querySelector('.copy-btn')) return;
                const code = pre.querySelector('code');
                const text = code ? code.textContent : pre.textContent;
                const btn = document.createElement('button');
                btn.className = 'copy-btn';
                btn.textContent = 'Copy';
                attachCopy(btn, text || '');
                pre.style.position = 'relative';
                pre.appendChild(btn);
            });
        }

        function displaySplitLayout(response, codeBlocks) {
            // Show split layout, hide full layout
            document.getElementById('split-layout').classList.remove('hidden');
            document.getElementById('full-content').classList.add('hidden');

            // Remove code blocks from text content
            let textContent = response;
            codeBlocks.forEach(block => {
                textContent = textContent.replace(block.fullMatch, '');
            });

            // Clean up text content
            textContent = textContent.replace(/\n\s*\n\s*\n/g, '\n\n').trim();

            // Render text content (mermaid blocks stay here and become diagrams)
            const prepared = extractMermaidBlocks(textContent);
            const textHtml = renderMarkdown(prepared.text);
            const textEl = document.getElementById('text-content');
            textEl.innerHTML = textHtml;
            if (window.renderMathInElement) window.renderMathInElement(textEl);
            renderMermaidBlocks(textEl, prepared.blocks);

            // Render code blocks
            const codeContainer = document.getElementById('code-content');
            codeContainer.innerHTML = '';

            if (codeBlocks.length === 0) {
                codeContainer.innerHTML = '<div class="no-code">No code examples found</div>';
            } else {
                codeBlocks.forEach((block) => {
                    const codeBlock = document.createElement('div');
                    codeBlock.className = 'code-block';
                    codeBlock.innerHTML = `
                        <div class="code-header">${block.language.toUpperCase()}</div>
                        <div class="code-content">
                            <pre><code class="language-${block.language}">${escapeHtml(block.code)}</code></pre>
                        </div>
                    `;
                    const pre = codeBlock.querySelector('pre');
                    pre.style.position = 'relative';
                    const btn = document.createElement('button');
                    btn.className = 'copy-btn';
                    btn.textContent = 'Copy';
                    attachCopy(btn, block.code || '');
                    pre.appendChild(btn);

                    codeContainer.appendChild(codeBlock);
                });
            }

            // Highlight code if Prism is available
            if (typeof Prism !== 'undefined') {
                Prism.highlightAll();
            }
        }

        function displayFullLayout(response) {
            // Show full layout, hide split layout
            document.getElementById('split-layout').classList.add('hidden');
            document.getElementById('full-content').classList.remove('hidden');

            // Render full markdown, then swap mermaid placeholders for diagrams
            const prepared = extractMermaidBlocks(response);
            const html = renderMarkdown(prepared.text);
            const full = document.getElementById('full-markdown');
            full.innerHTML = html;
            if (window.renderMathInElement) window.renderMathInElement(full);
            renderMermaidBlocks(full, prepared.blocks);

            // Highlight any code if Prism is available
            if (typeof Prism !== 'undefined') {
                Prism.highlightAll();
            }

            // Add copy buttons to code blocks in full view
            const pres = full.querySelectorAll('pre');
            pres.forEach(pre => {
                if (pre.querySelector('.copy-btn')) return;
                const code = pre.querySelector('code');
                const text = code ? code.textContent : pre.textContent;
                const btn = document.createElement('button');
                btn.className = 'copy-btn';
                btn.textContent = 'Copy';
                attachCopy(btn, text || '');
                pre.style.position = 'relative';
                pre.appendChild(btn);
            });
        }

        // Handle window focus
        window.addEventListener('focus', () => {
            console.log('LLM Response window focused');
        });

        // Handle window close
        window.addEventListener('beforeunload', () => {
            console.log('LLM Response window closing');
        });

        // Add keyboard scrolling support for when interactive
        document.addEventListener('keydown', (e) => {
            if (!isInteractive) return;
            
            const activeElement = document.activeElement;
            let targetElement = null;
            
            // Find the currently focused scrollable element
            for (let element of scrollableElements) {
                if (element === activeElement || element.contains(activeElement)) {
                    targetElement = element;
                    break;
                }
            }
            
            // Default to first scrollable element if none focused
            if (!targetElement && scrollableElements.length > 0) {
                targetElement = scrollableElements[0];
            }
            
            if (!targetElement) return;
            
            const scrollAmount = 50; // Pixels to scroll
            
            switch(e.key) {
                case 'ArrowUp':
                    e.preventDefault();
                    targetElement.scrollBy({ top: -scrollAmount, behavior: 'smooth' });
                    break;
                case 'ArrowDown':
                    e.preventDefault();
                    targetElement.scrollBy({ top: scrollAmount, behavior: 'smooth' });
                    break;
                case 'ArrowLeft':
                    e.preventDefault();
                    targetElement.scrollBy({ left: -scrollAmount, behavior: 'smooth' });
                    break;
                case 'ArrowRight':
                    e.preventDefault();
                    targetElement.scrollBy({ left: scrollAmount, behavior: 'smooth' });
                    break;
                case 'PageUp':
                    e.preventDefault();
                    targetElement.scrollBy({ top: -targetElement.clientHeight * 0.8, behavior: 'smooth' });
                    break;
                case 'PageDown':
                    e.preventDefault();
                    targetElement.scrollBy({ top: targetElement.clientHeight * 0.8, behavior: 'smooth' });
                    break;
                case 'Home':
                    e.preventDefault();
                    targetElement.scrollTo({ top: 0, behavior: 'smooth' });
                    break;
                case 'End':
                    e.preventDefault();
                    targetElement.scrollTo({ top: targetElement.scrollHeight, behavior: 'smooth' });
                    break;
            }
        });

        // Add verification function to ensure content is properly displayed
        function verifyDisplayState() {
            const loadingElement = document.getElementById('loading');
            const responseElement = document.getElementById('response-content');
            
            const isLoadingHidden = loadingElement ? loadingElement.classList.contains('hidden') : true;
            const isContentVisible = responseElement ? !responseElement.classList.contains('hidden') : false;
            
            console.log('Display state verification:', {
                loadingHidden: isLoadingHidden,
                contentVisible: isContentVisible,
                windowVisible: !document.hidden
            });
            
            if (!isLoadingHidden || !isContentVisible) {
                console.warn('Display state inconsistent - forcing correction');
                if (loadingElement) {
                    loadingElement.classList.add('hidden');
                    loadingElement.style.display = 'none';
                }
                if (responseElement) {
                    responseElement.classList.remove('hidden');
                }
            }
        }

        // Add global debugging function
        window.debugLLMWindow = function() {
            console.log('=== LLM Window Debug Info ===');
            console.log('Current layout:', currentLayout);
            console.log('Has code:', hasCode);
            console.log('Is interactive:', isInteractive);
            console.log('Scrollable elements:', scrollableElements.length);
        };

        // Close button handler
        (function(){
            const btn = document.getElementById('close-window-btn');
            if (btn) {
                btn.addEventListener('click', () => {
                    try {
                        if (window.electronAPI && window.electronAPI.closeWindow) {
                            window.electronAPI.closeWindow();
                        } else if (window.api && window.api.send) {
                            window.api.send('quit-app');
                        } else {
                            window.close();
                        }
                    } catch {
                        try { window.close(); } catch (_) { /* already closing */ }
                    }
                });
            }
        })();
