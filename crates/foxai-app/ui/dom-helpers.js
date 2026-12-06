// Shared renderer helpers (classic script, loaded before the page scripts).
// Kept in the global scope exactly like the copies these replace.
/* exported escapeHtml, attachCopy */

function escapeHtml(str) {
  const div = document.createElement('div');
  div.textContent = str ?? '';
  return div.innerHTML;
}

function attachCopy(btn, codeText) {
  if (!btn) return;
  btn.addEventListener('click', async (e) => {
    e.stopPropagation();
    try {
      let ok = false;
      if (window.electronAPI && typeof window.electronAPI.copyToClipboard === 'function') {
        ok = await window.electronAPI.copyToClipboard(codeText);
      }
      if (!ok) {
        if (navigator.clipboard && navigator.clipboard.writeText) {
          await navigator.clipboard.writeText(codeText);
          ok = true;
        } else {
          const ta = document.createElement('textarea');
          ta.value = codeText;
          document.body.appendChild(ta);
          ta.select();
          document.execCommand('copy');
          ta.remove();
          ok = true;
        }
      }
      if (ok) {
        btn.classList.add('copied');
        const original = btn.textContent;
        btn.textContent = 'Copied';
        setTimeout(() => { btn.classList.remove('copied'); btn.textContent = original || 'Copy'; }, 1200);
      }
    } catch (err) {
      console.warn('Copy failed', err);
    }
  });
}
