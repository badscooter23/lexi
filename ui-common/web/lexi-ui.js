// The UI both Lexi apps share (the Studio, lexi-desktop, and Lexi Code,
// lexi-code; docs/coding-app-design.md §4, step C5). Each app's build.rs
// copies ui-common/web to its frontend/common/; this is a classic script
// (the Studio's page is one inline script, Lexi Code's an ES module), loaded
// before the app's own code, and it only defines `window.LexiUI`:
//
// - esc, copyText;
// - Markdown: renderMarkdown (an element) / markdownHtml (a string), with
//   web links marked `data-external` and opened in the browser by
//   initExternalLinks(open);
// - the message area: setStatus(text, tone), clearStatus, initStatus;
// - hover help: initHoverHelp({commands, runInCli}) — `data-tip` text, and a
//   ">_" with the command line (and Python) for a `data-cmd` action;
// - dialogs: openDialog, confirmDialog (never window.confirm);
// - themes: themeValue, themeScheme, applyThemeVars, onSchemeChange.
(function () {
  'use strict';

  // Escape text for HTML content *and* attribute values.
  function esc(value) {
    return String(value ?? '').replace(/[&<>"']/g, (c) => (
      { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]
    ));
  }

  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      ta.remove();
    }
  }

  // --- Markdown (marked + DOMPurify, from common/vendor/) ------------------
  let markdownReady = false;
  function setupMarkdown() {
    if (markdownReady) return;
    markdownReady = true;
    if (typeof window.marked !== 'undefined') {
      window.marked.setOptions({
        gfm: true,        // tables, autolinks for bare URLs, strikethrough
        breaks: true,     // newline → <br>, as models write
        headerIds: false,
        mangle: false,
      });
    }
    if (typeof window.DOMPurify !== 'undefined') {
      window.DOMPurify.addHook('afterSanitizeAttributes', (node) => {
        if (node.tagName === 'A') {
          node.setAttribute('target', '_blank');
          node.setAttribute('rel', 'noopener noreferrer');
        }
      });
    }
  }

  // Rendered, sanitized Markdown in a `.markdown-body` element. Web links
  // get `data-external` (initExternalLinks opens them in the browser:
  // clicking one must never take the app's own window away); any other
  // link isn't a link here.
  function renderMarkdown(text) {
    setupMarkdown();
    if (typeof window.marked === 'undefined' || typeof window.DOMPurify === 'undefined') {
      const pre = document.createElement('div');
      pre.style.whiteSpace = 'pre-wrap';
      pre.textContent = text || '';
      return pre;
    }
    const div = document.createElement('div');
    div.className = 'markdown-body';
    div.innerHTML = window.DOMPurify.sanitize(window.marked.parse(text || ''));
    div.querySelectorAll('a[href]').forEach((a) => {
      if (/^https?:\/\//i.test(a.getAttribute('href'))) a.setAttribute('data-external', '');
      else a.removeAttribute('href');
    });
    return div;
  }
  // The same, as HTML for a template string.
  function markdownHtml(text) {
    return renderMarkdown(text).outerHTML;
  }

  // Clicking a link marked `data-external` calls `open(url)` (the app's
  // "open in the browser") instead of navigating the app's window.
  function initExternalLinks(open) {
    document.addEventListener('click', (e) => {
      const a = e.target.closest && e.target.closest('a[data-external]');
      if (!a) return;
      e.preventDefault();
      open(a.getAttribute('href'));
    });
  }

  // --- The message area (top right): every action reports here -----------
  // Tones: success, error, warn, muted (information) and busy (work in
  // progress: shown, but not kept in the recent-messages list). The page has
  // `#status` (a button) and `#msgLog` (the list, hidden) inside `.msg-area`.
  const messageLog = []; // newest first: {text, tone, at}
  const statusEl = () => document.getElementById('status');
  const logEl = () => document.getElementById('msgLog');
  function setStatus(text, tone = 'muted') {
    const el = statusEl();
    if (!text || !el) return;
    el.textContent = text;
    el.dataset.tone = tone;
    // Flash it (restarting the animation), so a repeat is seen to be new.
    el.classList.remove('fresh');
    void el.offsetWidth;
    el.classList.add('fresh');
    if (tone !== 'busy') {
      const last = messageLog[0];
      if (last && last.text === text && last.tone === tone) last.at = new Date();
      else messageLog.unshift({ text, tone, at: new Date() });
      if (messageLog.length > 100) messageLog.length = 100;
      if (logEl() && !logEl().hidden) renderMessageLog();
    }
  }
  // Back to "Ready"; the recent-messages list keeps everything.
  function clearStatus() {
    const el = statusEl();
    if (!el) return;
    el.textContent = 'Ready';
    el.dataset.tone = 'muted';
    el.classList.remove('fresh');
  }
  function renderMessageLog() {
    const time = (d) => d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
    logEl().innerHTML = '<div class="msg-log-head"><strong>Recent messages</strong><button type="button" class="link-btn" id="msgLogClear">Clear</button></div>'
      + (messageLog.length
        ? messageLog.map((m) => `<div class="msg-log-row"><time>${time(m.at)}</time><span class="tone-${m.tone}">${esc(m.text)}</span></div>`).join('')
        : '<div class="msg-log-empty">No messages yet.</div>');
  }
  function toggleMessageLog(open) {
    logEl().hidden = !open;
    statusEl().setAttribute('aria-expanded', String(open));
    if (open) renderMessageLog();
  }
  function initStatus() {
    const el = statusEl();
    const log = logEl();
    if (!el || !log) return;
    el.addEventListener('click', () => toggleMessageLog(log.hidden));
    log.addEventListener('click', (e) => {
      if (e.target.id === 'msgLogClear') { messageLog.length = 0; renderMessageLog(); }
    });
    document.addEventListener('click', (e) => {
      if (!log.hidden && !e.target.closest('.msg-area')) toggleMessageLog(false);
    });
    document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !log.hidden) toggleMessageLog(false); });
  }

  // --- Hover help ------------------------------------------------------------
  // Any element with `data-tip="…"` shows that text after a short delay,
  // drawn by the page (native `title` tooltips don't reliably show in the
  // apps' web view). Inside an open dialog the tip moves into the dialog so
  // it renders above it.
  //
  // `commands(el)` gives an action's `{cli: [lines], py?: [lines], note?}`
  // (from the element's `data-cmd`), or null: the tip then gets a ">_" that
  // shows them, filled in with what's on screen; holding ⌥ (Alt) shows them
  // at once. Such a tip stays open while the pointer is on it, so it can be
  // clicked and its text copied. `runInCli(text)`, when given, adds "▶ CLI".
  function initHoverHelp({ commands = () => null, runInCli = null } = {}) {
    const safeCommands = (el) => {
      try { return commands(el) || null; } catch (err) { console.error('data-cmd', err); return null; }
    };
    const tip = document.createElement('div');
    tip.className = 'lexi-tip';
    tip.setAttribute('role', 'tooltip');
    document.body.appendChild(tip);
    let target = null;
    let timer = null;
    let leaveTimer = null;

    function hide() {
      clearTimeout(timer);
      clearTimeout(leaveTimer);
      timer = null;
      leaveTimer = null;
      target = null;
      tip.classList.remove('show', 'has-cmd', 'expanded');
    }
    function place(el) {
      const r = el.getBoundingClientRect();
      const t = tip.getBoundingClientRect();
      let left = r.left + r.width / 2 - t.width / 2;
      left = Math.max(8, Math.min(left, window.innerWidth - t.width - 8));
      let top = r.bottom + 6;
      if (top + t.height > window.innerHeight - 8) top = r.top - t.height - 6;
      tip.style.left = `${Math.round(left)}px`;
      tip.style.top = `${Math.round(Math.max(8, top))}px`;
    }
    function show(el, expand) {
      const text = el.getAttribute('data-tip');
      if (!text || !el.isConnected) return;
      const host = el.closest('dialog[open]') || document.body;
      if (tip.parentNode !== host) host.appendChild(tip);
      tip.textContent = text;
      tip.classList.remove('has-cmd', 'expanded');
      const cmds = safeCommands(el);
      if (cmds) {
        tip.classList.add('has-cmd');
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'tip-cmd-toggle';
        btn.textContent = '>_';
        btn.setAttribute('aria-label', 'Show the command line for this');
        btn.addEventListener('click', () => { renderCommands(cmds); place(el); });
        tip.appendChild(btn);
        if (expand) renderCommands(cmds);
      }
      tip.style.left = '0px';
      tip.style.top = '0px';
      tip.classList.add('show');
      place(el);
    }
    function renderCommands({ cli = [], py, note }) {
      tip.querySelector('.tip-cmd-toggle')?.remove();
      tip.querySelector('.tip-cmds')?.remove();
      tip.classList.add('expanded');
      const box = document.createElement('div');
      box.className = 'tip-cmds';
      const section = (label, text) => {
        const head = document.createElement('div');
        head.className = 'tip-cmds-head';
        head.innerHTML = `<span>${esc(label)}</span>`;
        const copy = document.createElement('button');
        copy.type = 'button';
        copy.className = 'tip-copy';
        copy.textContent = 'Copy';
        copy.addEventListener('click', async () => {
          await copyText(text);
          copy.textContent = 'Copied';
          setStatus(`Copied the ${label.toLowerCase()}.`, 'success');
        });
        head.appendChild(copy);
        if (label === 'Command line' && runInCli) {
          const run = document.createElement('button');
          run.type = 'button';
          run.className = 'tip-copy';
          run.textContent = '▶ CLI';
          run.setAttribute('aria-label', 'Open in the CLI tab');
          run.addEventListener('click', () => { hide(); runInCli(text); });
          head.insertBefore(run, copy);
        }
        const pre = document.createElement('pre');
        pre.textContent = text;
        box.append(head, pre);
      };
      section('Command line', cli.join('\n'));
      if (py && py.length) section('Python', ['import lexi', ...py].join('\n'));
      if (note) {
        const n = document.createElement('div');
        n.className = 'tip-cmds-note';
        n.textContent = note;
        box.appendChild(n);
      }
      tip.appendChild(box);
    }
    // Leaving the element for its tip (across the small gap) keeps it open.
    function leaveSoon() {
      clearTimeout(leaveTimer);
      leaveTimer = setTimeout(hide, tip.classList.contains('has-cmd') ? 250 : 0);
    }
    tip.addEventListener('mouseover', () => clearTimeout(leaveTimer));
    tip.addEventListener('mouseout', (e) => {
      if (!tip.contains(e.relatedTarget) && !(target && target.contains(e.relatedTarget))) leaveSoon();
    });
    document.addEventListener('mouseover', (e) => {
      if (tip.contains(e.target)) return;
      const el = e.target.closest ? e.target.closest('[data-tip]') : null;
      if (el === target) { clearTimeout(leaveTimer); return; }
      if (tip.classList.contains('has-cmd') && tip.classList.contains('show') && !el) return; // crossing the gap
      hide();
      if (!el) return;
      target = el;
      timer = setTimeout(() => show(el, e.altKey), 450);
    });
    document.addEventListener('mouseout', (e) => {
      if (target && !target.contains(e.relatedTarget) && !tip.contains(e.relatedTarget)) leaveSoon();
    });
    document.addEventListener('focusin', (e) => {
      if (tip.contains(e.target)) return;
      const el = e.target.closest ? e.target.closest('[data-tip]') : null;
      if (el && e.target.matches(':focus-visible')) { hide(); target = el; show(el, false); }
    });
    document.addEventListener('focusout', (e) => {
      if (!tip.contains(e.relatedTarget) && !tip.contains(e.target)) hide();
    });
    document.addEventListener('mousedown', (e) => { if (!tip.contains(e.target)) hide(); }, true);
    document.addEventListener('keydown', (e) => {
      if (tip.contains(e.target) && e.key !== 'Escape') return;
      if (e.key === 'Alt' && target && tip.classList.contains('show')) {
        const cmds = safeCommands(target);
        if (cmds && !tip.classList.contains('expanded')) { renderCommands(cmds); place(target); }
        return;
      }
      hide();
    }, true);
    document.addEventListener('scroll', (e) => { if (!tip.contains(e.target)) hide(); }, true);
  }

  // --- Dialogs -------------------------------------------------------------
  // A modal dialog. `body` is HTML or a Node; `onOk(dialog)` runs on OK and
  // may throw to keep the dialog open with the error shown. Resolves with
  // onOk's result (or true), or null when cancelled. `cancel: false` leaves
  // out the Cancel button (a dialog that only informs); `className` is added
  // to the dialog (e.g. `wide`).
  function openDialog({ title, body, okLabel = 'OK', danger = false, cancel = true, cancelLabel = 'Cancel', className = '', onOk, onOpen }) {
    return new Promise((resolve) => {
      const dlg = document.createElement('dialog');
      dlg.className = `lexi-dialog ${className}`.trim();
      dlg.innerHTML = `
        <form method="dialog" novalidate>
          <div class="lexi-dialog-head">
            <h3></h3>
            <button type="button" class="modal-close dlg-x" data-cmd="none" aria-label="Close" data-tip="Close without saving (Esc)">&times;</button>
          </div>
          <div class="lexi-dialog-body"></div>
          <div class="lexi-dialog-error" role="alert"></div>
          <div class="lexi-dialog-actions">
            ${cancel ? '<button type="button" class="btn btn-ghost dlg-cancel"></button>' : ''}
            <button type="submit" class="btn ${danger ? 'btn-danger' : 'btn-primary'} dlg-ok"></button>
          </div>
        </form>`;
      dlg.querySelector('h3').textContent = title;
      dlg.querySelector('.dlg-ok').textContent = okLabel;
      if (cancel) dlg.querySelector('.dlg-cancel').textContent = cancelLabel;
      const bodyEl = dlg.querySelector('.lexi-dialog-body');
      if (typeof body === 'string') bodyEl.innerHTML = body; else if (body) bodyEl.appendChild(body);
      const errEl = dlg.querySelector('.lexi-dialog-error');
      const okBtn = dlg.querySelector('.dlg-ok');
      let result = null;
      const finish = (value) => { result = value; dlg.close(); };
      dlg.addEventListener('close', () => { dlg.remove(); resolve(result); });
      dlg.querySelector('.dlg-cancel')?.addEventListener('click', () => finish(null));
      dlg.querySelector('.dlg-x').addEventListener('click', () => finish(null));
      dlg.querySelector('form').addEventListener('submit', async (e) => {
        e.preventDefault();
        errEl.textContent = '';
        okBtn.disabled = true;
        try {
          const value = onOk ? await onOk(dlg) : true;
          finish(value === undefined ? true : value);
        } catch (err) {
          errEl.textContent = (err && err.message) || String(err);
        } finally {
          okBtn.disabled = false;
        }
      });
      // The first field (else OK) has the focus, not the × the browser
      // would pick; `onOpen` may move it.
      const first = dlg.querySelector('.lexi-dialog-body input:not([readonly]):not([type=checkbox]):not([type=radio]), .lexi-dialog-body select, .lexi-dialog-body textarea');
      (first || okBtn).setAttribute('autofocus', '');
      document.body.appendChild(dlg);
      dlg.showModal();
      (first || okBtn).focus();
      if (onOpen) onOpen(dlg);
    });
  }

  // Yes/no in the app's own dialog (resolves true or false).
  async function confirmDialog(title, message, okLabel = 'OK', danger = true) {
    const r = await openDialog({ title, body: `<p>${esc(message)}</p>`, okLabel, danger });
    return r === true;
  }

  // --- Themes (themes.json in the Lexi home: ui-common/themes.rs) ----------
  // A theme value is a CSS value or a list of them; the first one this web
  // engine supports is used (e.g. a macOS system colour, then a fallback).
  function themeValue(v, prop = 'color') {
    if (!Array.isArray(v)) return v == null ? '' : String(v);
    const ok = v.find((x) => typeof x === 'string' && CSS.supports(prop, x));
    return ok !== undefined ? ok : String(v[v.length - 1] ?? '');
  }
  // "auto" themes follow the system's Light/Dark setting.
  const systemDark = window.matchMedia('(prefers-color-scheme: dark)');
  function themeScheme(theme) {
    if (theme.scheme === 'auto') return systemDark.matches ? 'dark' : 'light';
    return theme.scheme === 'light' ? 'light' : 'dark';
  }
  // Put `theme` on the page: its CSS custom properties (and none of
  // `allVars` it doesn't set), `data-theme`, `data-scheme`, the native
  // controls' colour scheme and the background.
  function applyThemeVars(id, theme, allVars = []) {
    const root = document.documentElement;
    allVars.forEach((k) => { if (!(k in theme.vars)) root.style.removeProperty(k); });
    // Only CSS custom properties: the file can't set arbitrary styles.
    Object.entries(theme.vars).forEach(([k, v]) => { if (k.startsWith('--')) root.style.setProperty(k, themeValue(v)); });
    root.dataset.theme = id;
    root.dataset.scheme = themeScheme(theme);
    root.style.colorScheme = theme.scheme === 'auto' ? 'light dark' : themeScheme(theme);
    root.style.background = themeValue(theme.background, 'background') || themeValue(theme.vars['--bg']);
  }
  // When the system's Light/Dark setting changes: `current()` is the theme
  // shown; an "auto" one updates `data-scheme`.
  function onSchemeChange(current) {
    systemDark.addEventListener('change', () => {
      const theme = current();
      if (theme && theme.scheme === 'auto') document.documentElement.dataset.scheme = themeScheme(theme);
    });
  }

  window.LexiUI = {
    esc,
    copyText,
    renderMarkdown,
    markdownHtml,
    initExternalLinks,
    setStatus,
    clearStatus,
    initStatus,
    initHoverHelp,
    openDialog,
    confirmDialog,
    themeValue,
    themeScheme,
    applyThemeVars,
    onSchemeChange,
  };
})();
