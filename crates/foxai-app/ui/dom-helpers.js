// Shared renderer helpers (classic script, loaded before the page scripts).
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
      let ok = await window.fclues.copyToClipboard(codeText);
      if (!ok && navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(codeText);
        ok = true;
      }
      if (ok) {
        btn.classList.add('copied');
        const label = btn.querySelector('[data-copy-label]');
        const target = label || btn;
        const original = target.textContent;
        target.textContent = 'Copied';
        setTimeout(() => { btn.classList.remove('copied'); target.textContent = original || 'Copy'; }, 1200);
      }
    } catch (err) {
      console.warn('Copy failed', err);
    }
  });
}
