# UI parity checklist

The old hand-written UI (`crates/foxai-app/ui/overlay.{html,js,css}`,
`settings-view.{js,css}`, `theme.css`, `icons.js`, `bridge.js`, `dom-helpers.js`,
`focus-targets.js`, `mathrender.js`, `markdown.js`, `vendor/`) was replaced by
the React + TypeScript + Tailwind v4 app in `crates/foxai-app/ui-src/`. This
file lists every Tauri command, every event and every DOM behaviour the old
files used, and where it lives now. **Every item is ticked.**

The build output (`crates/foxai-app/ui/`) is committed; `cargo build` never
needs Node.

## Tauri `invoke` commands

| Command | Old location | New location |
| --- | --- | --- |
| `overlay_state` | overlay.js `init` | `state/overlay.ts` `bootOverlay` |
| `overlay_retry` | overlay.js `retry` | `state/overlay.ts` `retry` |
| `overlay_toggle_voice` | overlay.js `bindButtons` | `state/overlay.ts` `toggleVoice` |
| `overlay_clear_session` | overlay.js `bindButtons` | `state/overlay.ts` `clearSession` |
| `overlay_dismiss` | overlay.js cards | `state/overlay.ts` `dismissOverlay` |
| `quit_app` | overlay.js `replaced` card | `state/overlay.ts` `quitApp` |
| `close_window` | overlay.js hide button / update card | `state/overlay.ts` `closeWindow` |
| `overlay_focus` | overlay.js ask/save-folder focus | `state/overlay.ts` `setOverlayFocus`, `requestAskFocus`, `releaseAskFocus`, `openSaveFolder`, `closeSaveFolder` |
| `overlay_fit` | overlay.js `ResizeObserver` | `App.tsx` `ResizeObserver` |
| `overlay_regions` | overlay.js `reportRegions` | `App.tsx` region reporter |
| `overlay_drag` | overlay.js statusbar `mousedown` | `App.tsx` statusbar `mousedown` |
| `overlay_page` | overlay.js `renderSections` | `MeetingRoute.tsx` sections |
| `overlay_navigate` | overlay.js `goBack`, `startMeeting`, `pickCallFolder`, `runCommand` | `state/overlay.ts` `goBack`, `startMeeting`, `runCommand` |
| `copy_text` | overlay.js `runCommand("copy")` | `state/overlay.ts` `copyText` |
| `permissions_check` | overlay.js + settings-view.js | `Cards.tsx` `PermissionsChecklist`, `state/settings.ts` `checkPermissions` |
| `settings_options` | settings-view.js `loadOptionsAndConfig` | `state/settings.ts` `loadOptionsAndConfig` |
| `meetings_list` | overlay.js `loadMeetings`, settings-view.js `loadFolderMemory` | `state/overlay.ts` `loadMeetings`, `state/settings.ts` `loadFolders` |
| `meeting_start` | overlay.js `startMeeting` | `state/overlay.ts` `startMeeting` |
| `meeting_end` | overlay.js `endMeeting` | `state/overlay.ts` `endMeeting` |
| `meeting_set_mode` | overlay.js `switchMode` | `state/overlay.ts` `switchMode` |
| `meeting_ask` | overlay.js `submitQuestion` | `state/overlay.ts` `submitQuestion` |
| `meeting_open` | overlay.js `openMeeting` | removed: the app no longer opens past meetings; history is on the website |
| `meeting_delete` | overlay.js `meetingRow` | removed: meetings are managed on the website |
| `meeting_rename` | overlay.js `renameMeeting` | removed: meetings are managed on the website |
| `meeting_move` | overlay.js `meetingRow` | removed: meetings are managed on the website |
| `meeting_dismiss_prompt` | overlay.js `dismissCallPrompt` | `state/overlay.ts` `dismissCallPrompt` |
| `meeting_save_as_folder` | overlay.js `saveMeetingAsFolder`, `saveAsFolder` | `state/overlay.ts` `saveMeetingAsFolder`, `saveAsFolder` |
| `folder_create` | overlay.js `createFolder`, `createFolderAndStart` | `state/overlay.ts` `createFolderAndStart` (`StartCard.tsx` step 2) |
| `folder_rename` | overlay.js `renameFolder` | removed: Series are managed on the website |
| `folder_delete` | overlay.js `groupSection` | removed: Series are managed on the website |
| `folder_set_memory` | settings-view.js `fieldFolderMemory` | `state/settings.ts` `setFolderMemory` |
| `memory_notice_accept` | overlay.js `memory-notice` card | `state/overlay.ts` `memoryNoticeAccept` |
| `mode_rates` | overlay.js `loadModeRates` | `state/overlay.ts` `loadModeRates` |
| `config_list` | settings-view.js, overlay.js `showHelp` | `state/settings.ts`, `MeetingRoute.tsx` `HelpPanel`, `lib/theme.ts` |
| `config_set` | settings-view.js `saveKey` | `state/settings.ts` `saveKey`, `lib/theme.ts` `setThemeChoice` |
| `account_status` | settings-view.js `loadAccount` | `state/settings.ts` `loadAccount` |
| `account_sign_in` | overlay.js `startSignIn`, settings-view.js | `state/overlay.ts`, `state/settings.ts` `startSignIn` |
| `account_sign_in_cancel` | overlay.js `cancelSignIn`, settings-view.js | `state/overlay.ts`, `state/settings.ts` `cancelSignIn` |
| `account_sign_out` | settings-view.js `signOut` | `state/settings.ts` `signOut` |
| `open_buy_page` | overlay.js, settings-view.js | `state/overlay.ts` `openBuyPage` |
| `open_url` | overlay.js sign-in, settings-view.js | `state/overlay.ts` `openUrl` |
| `open_settings` | overlay.js `openSettings` | `state/overlay.ts` `openSettings` |
| `open_privacy_settings` | overlay.js `openPrivacy`, settings-view.js | `state/overlay.ts` `openPrivacy` |
| `notice` | overlay.js `acceptNotice`, settings-view.js `loadNotice` | `state/overlay.ts` `acceptNotice`, `state/settings.ts` `loadNotice` |
| `notice_accept` | overlay.js, settings-view.js | `state/overlay.ts` `acceptNotice`, `state/settings.ts` `acceptNotice` |
| `credits_status` | **new** (C7 v4) | `state/settings.ts` `loadCredits` (Rust command in `commands.rs`) |
| `project_status` | **new** (project sharing) | `state/overlay.ts` `loadProjectStatus`; `SettingsRoute.tsx` `ProjectFolderField` |
| `share_accept` | **new** (project sharing) | `state/overlay.ts` `shareAccept`; `SharePrompt.tsx` |
| `share_pick_another` | **new** (project sharing) | `state/overlay.ts` `sharePickAnother`; `SharePrompt.tsx` (native picker) |
| `share_dismiss` | **new** (project sharing) | `state/overlay.ts` `shareDismiss`; `SharePrompt.tsx` |
| `workspace_change` | **new** (project sharing) | `state/overlay.ts` `workspaceChange`; `SettingsRoute.tsx` `ProjectFolderField` (native picker) |
| `workspace_stop` | **new** (project sharing) | `state/overlay.ts` `shareStop`; `SettingsRoute.tsx` `ProjectFolderField`; `ShareNotice.tsx` |
| `project_connect` | **new** (C14 code coach) | `state/overlay.ts` `projectConnect`; `ConnectPrompt.tsx`; `StatusBar.tsx` chip |
| `project_dismiss` | **new** (C14 code coach) | `state/overlay.ts` `projectDismiss`; `ConnectPrompt.tsx` |
| `board_select` | **new** (C13 design board) | `state/overlay.ts` `boardSelect`; `DesignBoard.tsx` board tabs |
| `board_focus` | **new** (C13 design board) | `state/overlay.ts` `boardFocus`; `DesignBoard.tsx` block cards |
| `panel_restore` | **new** (C15 panel history) | `state/overlay.ts` `restorePanel`; `PanelHistory.tsx` Earlier menu (`panel.restore`) |
| `camera_capture` | **new** (C15 camera) | `state/overlay.ts` `cameraCapture`; `StatusBar.tsx` camera button (`screenshot.add`, mode `new`) |
| `project_tree` | **new** (C15 project tree) | `state/project.ts` `loadProjectTree`; `ProjectPanel.tsx` (the scanner's synced file list and changed paths, never a rescan) |
| `open_project_file` | **new** (C15 project tree) | `state/project.ts` `openProjectFile`; `ProjectPanel.tsx` Open (editor URL, no writes) |
| `project_file_text` | **new** (C15 project tree preview) | `lib/project.ts` `projectFileText`; `ProjectFilePreview.tsx` (read-only text from the scanner's in-memory copy, no disk reads) |
| `telemetry_config` | **new** (C11 telemetry) | `lib/sentry.ts` `initWebSentry` (Sentry in the webview) |
| `track` | **new** (C11 telemetry) | `lib/sentry.ts` `track` (goes through the Rust catalog check) |

## Tauri `listen` events

| Event | Old location | New location |
| --- | --- | --- |
| `overlay-state` | overlay.js `bindEvents` | `state/overlay.ts` `initOverlay` |
| `route-changed` | overlay.js | `state/overlay.ts` |
| `overlay-cycle-tab` | overlay.js | `state/overlay.ts` `cycleTab` |
| `overlay-command` | overlay.js `runCommand` | `state/overlay.ts` `runCommand` |
| `memory-used` | overlay.js `applyMemoryUsed` | `state/overlay.ts` `applyMemoryUsed` |
| `board-snapshot` | **new** (C13 design board) | `state/overlay.ts` + `state/board.ts` `applySnapshot`; `DesignBoard.tsx` |
| `board-ops` | **new** (C13 design board) | `state/overlay.ts` + `state/board.ts` `applyOps`; `DesignBoard.tsx` |
| `board-active` | **new** (C13 design board) | `state/overlay.ts` + `state/board.ts` `applyActive`; `DesignBoard.tsx` |
| `coach-note` | **new** (C14 code coach) | `state/overlay.ts` + `state/coach.ts` `applyCoachNote`; `CoachNotes.tsx` |
| `coach-resolved` | **new** (C14 code coach) | `state/overlay.ts` + `state/coach.ts` `applyCoachResolved`; `CoachNotes.tsx` |
| `panel-history` | **new** (C15 panel history) | `state/overlay.ts` + `state/panel.ts` `applyPanelHistory`; `PanelHistory.tsx` Earlier menu |
| `panel-clear` | **new** (C15 panel history) | `state/overlay.ts` (clears tabs/notes, shows the "New topic" empty state; keeps the archive) |
| `camera-state` | **new** (C15 camera) | `state/overlay.ts` (spinner and short error toast); `StatusBar.tsx`, `CameraToast.tsx` |
| `project-files` | **new** (C15 project tree) | `state/overlay.ts` → `state/project.ts` `applyProjectFiles` (files + `changed`); `ProjectPanel.tsx` |
| `project-active-file` | **new** (C15 project tree) | `state/overlay.ts` → `state/project.ts` `applyProjectActiveFile`; `ProjectPanel.tsx` |
| `meeting-mode` | overlay.js | `state/overlay.ts` |
| `mode-notes` | overlay.js `showModeToast` | `state/overlay.ts` `showModeToast` |
| `panel-opacity` | overlay.js `applyOpacity` | `state/overlay.ts` + `App.tsx` |
| `llm-scroll` | overlay.js `scrollCurrent` | `state/overlay.ts` `scrollCurrent` |
| `llm-focus` | overlay.js `focusLLMNode` | `state/overlay.ts` `focusLLMNode` |
| `transcription-received` | overlay.js | `state/overlay.ts` `upsertTurn` |
| `transcript-partial` | overlay.js | `state/overlay.ts` `upsertTurn` |
| `transcription-llm-response-start` | overlay.js | `state/overlay.ts` |
| `transcription-llm-response-chunk` | overlay.js | `state/overlay.ts` |
| `transcription-llm-response` | overlay.js | `state/overlay.ts` |
| `script-error` | overlay.js | `state/overlay.ts` |
| `topic` | overlay.js `setMeetingTopic` | `state/overlay.ts` |
| `window-start` | overlay.js | `state/overlay.ts` |
| `window-delta` | overlay.js | `state/overlay.ts` |
| `display-llm-response` | overlay.js | `state/overlay.ts` |
| `session-cleared` | overlay.js `resetSession` | `state/overlay.ts` `resetSession` |
| `toast` | overlay.js | `state/overlay.ts` |
| `overlay-activity` | overlay.js | `state/overlay.ts` |
| `reveal-section` | overlay.js | `state/overlay.ts` |
| `meetings-changed` | overlay.js | `state/overlay.ts` |
| `signin-code` | settings-view.js | `state/settings.ts` |
| `signin-status` | settings-view.js | `state/settings.ts` |
| `signin-result` | settings-view.js | `state/settings.ts` |
| `signed-out` | settings-view.js | `state/settings.ts` |
| `refresh-account` | settings-view.js | `state/settings.ts` |
| `hello-error` | settings-view.js | `state/settings.ts` |
| `connection-status` | settings-view.js | `state/settings.ts` |

## DOM / window behaviour

| Feature | Old location | New location |
| --- | --- | --- |
| Transparent, always-on-top window + panel glass | overlay.css `.panel`, `windows.rs` | `styles/globals.css` `.panel`, `App.tsx` |
| Drag regions (status bar) | overlay.js statusbar `mousedown` | `App.tsx` + `StatusBar.tsx` |
| Click-through regions | overlay.js `reportRegions` | `App.tsx` region reporter |
| Hidden from screen share | `windows.rs` `content_protected` | unchanged (Rust) |
| Focus targets (`overlay_focus`) | overlay.js ask/save-folder | `state/overlay.ts` |
| Keyboard shortcuts (global → events) | `shortcuts.rs` → events | `state/overlay.ts` `runCommand`/`cycleTab`/`scrollCurrent`/`focusLLMNode` |
| Start card keys (N/C/S/F/Esc on step 1, arrows and Enter on step 2) | overlay.js `handleCallPromptKey` | `StartCard.tsx` + `lib/startCard.ts` `startKeyCommand` |
| Silence prompt keys (E/K/Esc) | overlay.js `handleCallPromptKey` | `CallPrompt.tsx` |
| Markdown rendering (raw HTML escaped) | overlay.js `renderMarkdown` | `lib/markdown.tsx` |
| Mermaid diagrams | overlay.js + `vendor/mermaid.min.js` | `lib/mermaid.ts` (lazy `public/vendor/mermaid.min.js`) |
| Code highlighting | `markdown.js` `highlightCode` | `lib/highlight.ts` |
| Math rendering | `mathrender.js` | `lib/math.ts` |
| Copy buttons on code blocks | overlay.js `addCopyButtons` | `lib/markdown.tsx` `addCopyButtons` |
| Diagram node focus (`window.focus`) | `focus-targets.js` | `lib/focus.ts` + `state/overlay.ts` |
| Streaming answers (settled blocks, no re-flow) | overlay.js rAF renderers | `state/overlay.ts` + `components/StreamingMarkdown.tsx` + `lib/settled.ts` |
| Transcript (heard, latest line) | overlay.js `upsertTurn`/`renderHeard` | `state/overlay.ts` + `MeetingRoute.tsx` |
| Notes / Assist modes | overlay.js `applyMeetingMode` | `state/overlay.ts` + `StatusBar.tsx` mode dropdown + `ModeToast.tsx` |
| Screenshot toast | overlay.js `toast` | `StatusBar.tsx` camera badge |
| Sign-in flow (device code) | overlay.js `buildSignIn`, settings-view.js | `SignInPanel.tsx`, `SignedOutScreen.tsx`; the Settings account section in `SettingsRoute.tsx` `AccountSection` |
| Signed-out window | overlay.js sign-in card | `SignedOutScreen.tsx` — the only thing shown while signed out, gated in `App.tsx` |
| Home start card (continue / quick / Series, then the Series list) | overlay.js `renderMeetings` + `renderFolderPicker` | `StartCard.tsx` (steps 1 and 2, in one card) + `lib/startCard.ts` (title, Series order, filter, keys) |
| Meeting history and Series management | overlay.js `renderMeetings`, `meetingRow`, `groupSection` | moved out of the app: the Dashboard link in the start card's footer opens `<account.site_url>/account/` |
| Edge-state cards | overlay.js `buildCard`/`buildActions` | `Cards.tsx` |
| Permission checklist | overlay.js `buildPermissions` | `Cards.tsx` `PermissionsChecklist` |
| Series picker (search, create-and-start in the same card) | overlay.js `renderFolderPicker` | `StartCard.tsx` step 2 (`filterSeries`, `createFolderAndStart`) |
| Save-as-folder panel | overlay.js `openSaveFolder` | `MeetingRoute.tsx` `SaveFolderPanel` |
| Help / shortcut list | overlay.js `showHelp` | `MeetingRoute.tsx` `HelpPanel` |
| Answer detail tabs + sections | overlay.js `renderTab`/`renderSections` | `MeetingRoute.tsx` + `ui/Tabs.tsx` + `ui/SegmentedControl.tsx` |
| Detail auto-fit font size | overlay.js `fitDetails` | `MeetingRoute.tsx` `useFitDetails` |
| Settings sections | settings-view.js `buildSkeleton` | `SettingsRoute.tsx` (form + `SETTINGS_SECTIONS` in `ui/Sidebar.tsx`, Back returns to the start card) |
| Settings fields (toggle/select/path/text/slider) | settings-view.js | `SettingsRoute.tsx` |
| Folder memory switches | settings-view.js `fieldFolderMemory` | `SettingsRoute.tsx` `FolderMemory` |
| Account card (email, credits, add credits, sign out) | settings-view.js `renderAccount` | `SettingsRoute.tsx` `AccountSection` + `CreditsSummary` |
| Privacy notice card | settings-view.js `renderAccount` | `SettingsRoute.tsx` `AccountSection` |
| Status line | settings-view.js `setStatus` | `state/settings.ts` + `SettingsRoute.tsx` |
| Icons (1.75 stroke; the AI mark) | `icons.js` | `lucide-react` used directly in components; the AI mark is `ui/AiMark.tsx` |
| Tauri bridge (`invoke`/`listen`/clipboard) | `bridge.js` | `lib/bridge.ts` |
| `escapeHtml` / `attachCopy` | `dom-helpers.js` | `lib/pretty.ts`, `lib/markdown.tsx` |
| Design tokens | `theme.css` | `styles/globals.css` (copied from fox-site `app/globals.css`) |
| Light / Dark / System theme | **new** | `lib/theme.ts` + `SettingsRoute.tsx` `ThemeField` (config `ui.theme`) |
| Credits (total / plan + reset / pack / minutes) | **new** (C7 v4) | `SettingsRoute.tsx` `CreditsSummary` (Rust `credits_status`) |
| Project share prompt (S/P/Esc) | **new** (project sharing) | `SharePrompt.tsx` (from the `sharePrompt` overlay state) |
| Shared-folder chip + Stop sharing | **new** (project sharing) | `StatusBar.tsx` (the `shared` overlay state) |
| Automatic-share notice + Stop sharing | **new** (project sharing) | `ShareNotice.tsx` (the `shareNotice` overlay state) |
| Design board (tabs, group frames, block cards, arrows, detail diagrams, focus) | overlays `workflow` Mermaid document | `DesignBoard.tsx` + `lib/boardLayout.ts` (`@dagrejs/dagre`) + `state/board.ts`; replaces the diagram in the Design tab when boards arrive |
| Coach notes stack (severity, path:line, resolved collapsed) | **new** (C14 code coach) | `CoachNotes.tsx` + `state/coach.ts` for the no-project Code tab; with a project, `code/NoteCallout.tsx` + `code/CodeNotesRail.tsx` show file notes inline and fold resolved ones into "Done" |
| Project view (tree, active-file mark, mention highlights, Open, Commands strip) | **new** (C15 project tree) | `ProjectPanel.tsx` + `lib/codeTab.ts` + `state/project.ts`; the compact IDE: 200 px collapsible tree, changed / coach-named / open-note markers, auto-expanding folders, keyboard rows, commands strip and a one-line coach status |
| Project file preview (line numbers, highlighting, marked agent lines, Open, close) | **new** (C15 project tree preview) | `ProjectFilePreview.tsx` + `lib/highlight.ts` (`highlightCode`, `highlightedLines`) + `project_file_text`; fills the viewer height, path breadcrumb, Open in editor, inline note callouts per line and collapsed "Suggested change" fences |
| Code tab project mode (auto-select, no answer prose, suggested changes) | **new** (C15 project tree polish) | `lib/codeTab.ts` (`autoSelectTarget`, `extractSuggestedChanges`, `codeTabMode`) + `ProjectPanel.tsx`; a coach note or change opens its file unless the reader picked one in the last 20 s, and the answer markdown is not rendered (the Say panel keeps it) |
| Tab focus requests (new board, restored board, new answer selects its tab) | overlay.js (a tab was shown only when the current one was empty) | `state/focus.ts` + `state/overlay.ts` `focusTab`; the effect in `MeetingRoute.tsx` selects it once per request |
| Panel history ("New topic" empty state, "Earlier" menu, restore) | **new** (C15 panel history) | `state/panel.ts` + `PanelHistory.tsx` + `state/overlay.ts`; the header row in `MeetingRoute.tsx` |
| Camera button (spinner, error toast, shortcut tooltip) | **new** (C15 camera) | `StatusBar.tsx` + `state/overlay.ts` + `CameraToast.tsx`; runs the screenshot shortcut's `screenshot.add` path |
| Transparency of inner surfaces (cards, diagrams, code, notes, tree, menus) | **new** (C15 overlay polish) | `styles/globals.css`: `.inner-surface`, `.inner-surface-strong`, `.surface-info`, `.surface-warning`, `--code-surface`, `--popover-surface` |
| Click-through speed: 6 px padding, re-report on layout changes, 100 ms interval | **new** (C15 overlay polish) | `App.tsx` region reporter (subscribes to the overlay/project stores) + `windows.rs` `accept_first_mouse` |
| 28 px hit areas for tabs, board tabs, Earlier and tree rows | **new** (C15 overlay polish) | `ui/Tabs.tsx`, `DesignBoard.tsx`, `PanelHistory.tsx`, `ProjectPanel.tsx` |
| Project status chip + Connect prompt | **new** (C14 code coach) | `StatusBar.tsx` chip (connected / detected / none) and `ConnectPrompt.tsx` (`overlay.projectPrompt`) |

## Notes

- **Devices**: the old settings view never rendered the device list (only
  `finalclues whoami` does, in the CLI). There is no UI parity item to port; the
  account card shows email and credits.
- The old `overlay.html` static markup (brand logo, breadcrumb, toolbar, cards,
  folder picker, save-folder panel, tabs) is now the React tree in
  `components/`.
- **Naming**: the UI calls a meeting group a **Series** everywhere (a recurring
  meeting that remembers earlier meetings). The data and field names are
  unchanged (`folder`, `folderId`, `folderAuto`), only the text the user sees.
- **Home is one card**: while signed out the window is only the sign-in screen
  (`SignedOutScreen.tsx`). Once signed in, the `home` route is the compact
  `StartCard` — continue the suggested Series, start a quick meeting, or pick
  (or name) a Series in the card's second step. Meeting history and Series
  management are on the website; the card's footer links to the Dashboard
  (`<account.site_url>/account/`, from `account_status.buyUrl`). The live
  meeting keeps the full-width `MeetingRoute`, and Settings is still the real
  `settings` route (with its own section sidebar and a Back control), so the
  CLI, the tray and `reveal-section` reach it unchanged.
- **Window width**: `crates/foxai-app/src/layout.rs` gives the overlay its
  reading width (55% of the work area, 560–960 px) except on the home route,
  where `OverlayStore::is_compact()` picks `OVERLAY_COMPACT_WIDTH` (460 px).
  The window stays centred near the top; only its width changes, and the height
  is still fitted to the page via `overlay_fit`.
- `finalclues`-style wording (the `fclues` command hint) is unchanged.
- **Project sharing**: the overlay gains a once-per-call "Share <folder>?" card
  (`SharePrompt.tsx`), a compact `<name> · N files` chip with Stop sharing in
  the status bar, and a non-blocking "Sharing <name> (from this Series)" notice
  (`ShareNotice.tsx`). All three read new optional fields on the overlay state
  (`sharePrompt`, `shared`, `shareNotice`); no new `listen` event is involved.
  Settings shows the effective folder (`ProjectFolderField`) above the manual
  `project.workspace_dir` field, which still works with `fclues config`.
- **Manual listen chooser**: when a listen request (`fclues listen`, the
  `toggle_voice` shortcut, the tray or the microphone button) arrives with no
  active meeting, the Rust side sets the `call` overlay state with
  `source: "manual"`, and the `home` route's `StartCard` is titled "Start
  listening" (a `"detected"` call is titled after the app). Neither prompt
  starts anything on its own. No new Tauri command or event is involved;
  `meeting.ask_on_listen` (default `true`) turns the chooser off, and the second
  press starts a quick meeting. `CallPrompt.tsx` now renders only the
  `"silence"` prompt (on the meeting route).
