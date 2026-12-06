# ui-common

What the two desktop apps share — the Lexi app (`lexi-desktop`, "the Studio")
and Lexi Code (`lexi-code`). See `docs/coding-app-design.md` §4 (step C5).

- `web/` — copied into each app's `frontend/common/` by its `build.rs`
  (`copy.rs`, `include!`d there; the copies are gitignored), so both apps
  serve it like their own files:
  - `lexi-ui.js` — a classic script defining `window.LexiUI`: `esc`,
    `copyText`, Markdown (`renderMarkdown`, `markdownHtml`; web links are
    marked `data-external` and `initExternalLinks(open)` sends them to the
    browser), the message area (`setStatus`, `clearStatus`, `initStatus`),
    hover help (`initHoverHelp({commands, runInCli})`: `data-tip`, and ">_"
    with an action's command line and Python), dialogs (`openDialog`,
    `confirmDialog`) and themes (`themeValue`, `themeScheme`,
    `applyThemeVars`, `onSchemeChange`);
  - `lexi-ui.css` — their styles, on the theme tokens both apps define;
  - `vendor/` — marked and DOMPurify.
- `themes.json` and `themes.rs` — the shipped themes and the code that seeds
  and reads `themes.json` in the Lexi home (`GET /api/themes` in both apps);
  `links.rs` — opening a web link in the browser (`/api/open-url`). Both
  apps include these with `#[path]`.

Edit the files here, never the copies in `frontend/common/` (a build
replaces them). Each app keeps what only it uses (the Studio's `DataTable`
and `ICONS`, its `CLI_COMMANDS`; Lexi Code's `CLI_COMMANDS`).
