<p align="center">
  <a href="https://github.com/Mspy1/opencode-session-editor/releases/latest">
    <img src="assets/banner.png" alt="OpenCode Session Editor" width="100%">
  </a>
</p>

<p align="center">
  <a href="https://github.com/Mspy1/opencode-session-editor/releases/latest"><img src="https://img.shields.io/github/v/release/Mspy1/opencode-session-editor?style=for-the-badge&label=release&color=5b6ee1" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/tests-139%20passing-2ea043?style=for-the-badge" alt="139 tests passing">
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11-0078d4?style=for-the-badge&logo=windows&logoColor=white" alt="Windows 10/11">
  <img src="https://img.shields.io/badge/local--only-your%20data%20stays%20yours-0f9d58?style=for-the-badge" alt="Local-only">
</p>

<p align="center">
  <a href="https://github.com/Mspy1/opencode-session-editor/releases/latest"><img src="https://img.shields.io/badge/Download%20for%20Windows-v2.4.1-5b6ee1?style=for-the-badge&logo=windows&logoColor=white" alt="Download for Windows"></a>
  <a href="#how-it-works"><img src="https://img.shields.io/badge/How%20it%20works-1f2937?style=for-the-badge" alt="How it works"></a>
  <a href="#tests--quality"><img src="https://img.shields.io/badge/Tests%20%26%20quality-1f2937?style=for-the-badge" alt="Tests and quality"></a>
</p>

<h3 align="center">A fast, local desktop studio for your OpenCode sessions.</h3>

<p align="center">
  Read long conversations comfortably. Fix wording in place. Rewrite selected texts with your own model.<br>
  Search everything, clean up old sessions and keep 600&nbsp;MB backups under control — all from one calm, native Windows app.
</p>

---

## Why you'll like it

| Read without the noise | Edit with confidence | Own your data |
| --- | --- | --- |
| A focused reading view for sessions, thinking steps and tool calls. Search all sessions with **Ctrl+K**, filter messages instantly and jump straight to the text you need. | Edit user messages, assistant text, reasoning and compaction summaries. Save one row at a time, keep drafts on conflicts and step back through history when needed. | Everything runs against your local `opencode.db`. No account, no installer, no telemetry. Full SQLite backups are verified before destructive actions, and old backups are one tab away. |

**Also built in**

- **AI rewriting through OpenCode** — choose a model and variant, select one or more texts, write an instruction, review the diff and apply atomically.
- **Live sync** — new, changed and deleted sessions appear while OpenCode is still open.
- **Search that shows its work** — matches are highlighted inside messages, with occurrence counts, **Prev/Next** buttons and **Up/Down** arrow navigation.
- **Busy protection** — a session that is mid-turn shows **Working** and blocks saves, deletes and renames until the turn finishes.
- **Session details & subagents** — inspect metadata, cost and tokens, rename the session, and jump between parent and subagent sessions.
- **Bulk session cleanup** — **Ctrl+click** sessions to select several and delete them together with one backup.
- **Message delete** — remove a single message and its parts with a backup first.
- **Backup manager + retention** — see every backup, its size and total disk usage; delete one or keep only the last N automatically.
- **Restart OpenCode** — relaunch OpenCode from the Transfer menu after confirming.
- **Transfer tools** — JSON import/export, Markdown transcripts, append-to-end and export-and-delete.
- **Themed in-app dialogs** — confirmations match the app, not a generic Windows message box.

## See it in action

<p align="center">
  <img src="assets/screenshot-main.png" alt="OpenCode Session Editor reading view" width="100%">
</p>

<p align="center"><sub><b>Read</b> — sessions on the left, the conversation in the middle, thinking steps folded neatly out of the way.</sub></p>

<table>
<tr>
<td width="50%"><img src="assets/screenshot-editor.png" alt="Editing a message in the right-hand panel"></td>
<td width="50%"><img src="assets/screenshot-backups.png" alt="Backups tab showing backup sizes and delete action"></td>
</tr>
<tr>
<td align="center"><sub><b>Edit</b> — open any editable text in the side panel, save once, keep your place.</sub></td>
<td align="center"><sub><b>Clean up</b> — every backup with its size and total usage; hover a row to delete it.</sub></td>
</tr>
</table>

<table>
<tr>
<td width="56%"><img src="assets/screenshot-confirm.png" alt="In-app delete confirmation modal"></td>
<td width="44%">
<h3>Destructive actions, done properly</h3>
<p>Deleting a session is never a surprise. The app asks with its own themed modal, takes a full verified SQLite backup first, then removes the session and its messages in one transaction.</p>
<p>Need to clear out a pile of old sessions? Hold <b>Ctrl</b> and click to select several. They are deleted together with a single backup.</p>
<p><sub>Backups live beside your database as <code>opencode.db.bak-YYYYMMDD-HHMMSS</code>. The <b>Backups</b> tab makes short work of the 600&nbsp;MB files.</sub></p>
</td>
</tr>
</table>

## Get started in 30 seconds

1. **[Download the latest release](https://github.com/Mspy1/opencode-session-editor/releases/latest)** — grab `opencode-editor-portable-2.4.1.zip`.
2. Extract it anywhere. There is no installer.
3. Run `opencode-editor.exe`.

That's it. The portable build is a single executable with the C runtime linked statically: no extra DLLs, no admin rights, no background service. It opens OpenCode's database from your user profile automatically, or a database placed next to the executable.

> **Requirements:** 64-bit Windows 10/11 with DirectX 12. The app is built in Rust with `eframe`/`egui` and renders through `wgpu`.

### Where is my database?

The app looks for, in order:

1. The `OPENCODE_DB` environment variable, if set.
2. `opencode.db` next to `opencode-editor.exe` (portable sidecar mode).
3. `%USERPROFILE%\.local\share\opencode\opencode.db` (default OpenCode location).

To try another database for one run:

```powershell
$env:OPENCODE_DB = "C:\path\to\opencode.db"
.\opencode-editor.exe
```

## How it works

**Direct SQLite, no schema changes.** The editor reads and updates the same `opencode.db` that OpenCode uses. Message text lives in the `text` field of `session_message.data` for user messages and `session_part.data` for assistant text/reasoning parts. Tool, system and status records stay read-only. Nothing is uploaded anywhere by the editor itself.

**Live sync that stays out of your way.** A read-only background connection checks SQLite's `data_version` every 500 ms. When something changes, the session list and open conversation refresh together in one read transaction. Unchanged checks skip work entirely, and a busy database retries automatically. If OpenCode changes the text you are editing, your draft is kept and stale saves are blocked until you review the conflict.

**Edits are small, safe and reversible.** Saving updates a single row in the background with a 5-second busy timeout instead of copying the whole database. Before each text change, the previous value is appended to `opencode.db.undo.jsonl` so **History** can compare and restore earlier versions. Full backups are taken before imports, session deletion and export-and-delete; each backup is checked with SQLite `quick_check` before the destructive step continues.

**AI only sees what you select.** **Edit with OpenCode** talks to your local OpenCode service, never stores its credentials, and sends only the marked texts plus your instruction to a temporary helper session. All tool permissions are denied for that session. Suggestions are validated, conflicts are detected against the original text, and all targets are applied in one SQLite transaction with an undo record per text. You choose the model and variant — the app never picks a paid provider for you.

**Fast where it matters.** Session opens use background reads with stale-result cancellation. The message list reads parts in at most two queries, skips large tool blobs with SQLite `json_extract`, and only lays out cards near the viewport. **About → Graphics** shows the active DirectX 12 renderer.

## How to use it

1. **Browse** — pick a session on the left, or press **Ctrl+K** to search across every session. **Ctrl+F** filters the current session's messages, highlights every hit and shows `current / total matches`; use **Prev/Next** or Up/Down arrows while the search field is focused.
2. **Edit** — click **Edit** under a message, change the text in the right panel and press **Save** (or **Ctrl+S**). Press **Cancel** to discard.
3. **Rewrite with AI** — click **Edit with OpenCode**, choose a model and variant, mark the texts you want, write an instruction and review the result in **Show Changes** before applying.
4. **Inspect and rename** — click **Details** to see session metadata, cost, tokens and status. Rename the title there; use the Parent/Subagents links to move between related sessions.
5. **Clean up** — hover a message for **Delete** or **Export and delete from here**. Select sessions and press **Delete** (**Ctrl+click** for multiple) to remove them with one backup. Busy sessions are protected until their turn ends.
6. **Manage storage** — open the **Backups** tab to see every backup and its size. Hover a backup row to reveal **Delete**, or set **Keep last** to prune older backups automatically. **Transfer → Restart OpenCode** relaunches OpenCode after confirmation.
6. **Move sessions around** — use **Transfer** for whole-session JSON import/export, Markdown transcripts, recent-message export, append-to-end and manual backups.

### Keyboard shortcuts

| Action | Shortcut or control |
| --- | --- |
| Search all sessions | **Ctrl+K** or **Search all** |
| Filter current messages / sessions | **Ctrl+F** |
| Save the open edit | **Ctrl+S** |
| Reload from disk | **F5** |
| Close a search, preview or modal | **Esc** |
| Select multiple sessions | **Ctrl+click** |
| Compare or restore an earlier version | **Edit → History → Use as draft** |
| Export a readable transcript | **Transfer → Export Markdown** |
| Create a full SQLite backup | **Transfer → Back up database** |

## Safety & privacy

- **Local-only by default.** No account, no telemetry, no remote server. The only network path is the optional AI feature talking to OpenCode's local service, which may then call the provider you chose.
- **No silent overwrites.** Imports, session deletion and export-and-delete require a full SQLite backup. Manual edits keep an undo log. Drafts survive conflicts and are protected when closing the window.
- **Exports never clobber files.** JSON and Markdown are written to a temporary file in the destination folder, flushed, then published without replacing an existing file. A failed export leaves the original untouched.
- **Readable, editable exports.** Whole-session JSON follows OpenCode's transfer shape (`info` + `messages`) and can be edited with any text editor before importing. Imports generate fresh IDs and leave existing sessions alone.
- **Private data stays private.** Backups, undo logs, JSON exports and Markdown transcripts can contain your conversation text. Keep them somewhere safe and review Markdown before sharing it.

## Tests & quality

<p>
  <img src="https://img.shields.io/badge/automated%20tests-139%20passing-2ea043?style=flat-square" alt="139 automated tests passing">
  <img src="https://img.shields.io/badge/optional%20live%20tests-5%20ignored-6b7280?style=flat-square" alt="5 optional live tests">
</p>

```powershell
cargo test
```

The suite covers SQLite edits and rollbacks, live sync, conflict handling, busy-session guards, session details and renaming, subagent links, undo history, highlighted search with occurrence counting and navigation, keyboard navigation, JSON/Markdown transfer, session and message deletion, backup listing/deletion/retention, backup verification, UI interactions, OpenCode restart scripting, AI validation and retry behavior. Four live-model tests plus one live restart-target check are opt-in (`#[ignore]`).

Performance checks for the synthetic database and UI layout are available too:

```powershell
cargo test --release -- session_load_batch long_history --nocapture --test-threads=1
```

## Build from source

Requirements: Rust (MSVC toolchain) and internet access for the first dependency build. To embed the Windows executable icon, the Windows SDK `rc.exe` is used automatically when available.

```powershell
cargo run --release
```

Ready-to-run executable: `target\release\opencode-editor.exe`.

Build and verify the versioned portable archive:

```powershell
python tools/package.py
```

The script reads the version from `Cargo.toml`, builds with `--locked`, and verifies both files in the ZIP against their SHA-256 hashes. Only the executable and this guide enter the archive, even if a local database sits next to the EXE.

<details>
<summary><b>Detailed usage guide</b></summary>

### Reading, search and history

Search uses a separate read-only connection and waits 280 ms after typing. Results include user messages, assistant replies and compaction summaries. Enable **Include thinking** to search reasoning. Tool records are excluded. The editor shows up to 100 matching parts, newest sessions first. Use the arrow keys and Enter, or click a result, to open its session filtered by message ID. **Clear** returns to the full conversation. Search scans local data without installing a database index; uncommon phrases can take longer in large archives.

**History** reads up to 50 previous values for the current message or part from the last 16 MiB of the adjacent undo log. These are snapshots taken before editor writes; they can include repeated values or an attempted save that rolled back. OpenCode writes outside the editor do not create history entries. The comparison highlights words that would be removed or added. **Copy version** leaves your draft intact. **Use as draft** requires a clean editor. Review the restored text and press **Save** to commit it.

When closing the window, the editor warns about unsaved text and pending AI jobs. It blocks a normal close while saving, applying edits or transferring files. Drafts are held in memory; force-quitting or losing power can still discard them.

### Live sync details

Start the editor alongside OpenCode. With a local database open, the toolbar shows **Live** after the first successful sync. New, renamed and deleted sessions appear automatically. Open a conversation once to follow committed messages, assistant text, thinking and status updates. The current selection and search stay in place. The message pane follows the bottom only when already there.

The editor checks SQLite's `data_version` every 500 ms on a read-only background connection. Unchanged checks skip full reads. Each detected change refreshes the session list and the open conversation in a single read transaction. A busy database triggers an automatic retry. Large histories and locks can increase latency. Text still buffered in OpenCode appears when OpenCode commits it. No API key, server, or specific OpenCode version is required for sync.

**Conflicts:** If another writer changes the text you are editing, the editor keeps your draft and blocks stale saves. Choose **Review conflict** to compare the latest text with your draft. **Keep my draft** updates the comparison baseline only. Review your text and click **Save** separately. A second change invalidates that comparison. Deleting the session also preserves unsaved text. **Refresh** remains available for a manual reload and may be required before **Export and delete** because live previews omit some tool metadata.

Live sync reads the configured database into this editor. It does not refresh the OpenCode TUI, synchronize between computers or change the database schema. Restart the editor after replacing the database file. See the [implementation plan](docs/superpowers/plans/2026-12-29-live-sync.md) in the source repository.

### Files and transfer

- Markdown includes the session title and nonempty user and assistant text. It omits separate reasoning, tools, IDs, paths from metadata and system records. The message text itself can still contain secrets, links or embedded Markdown. Review it before sharing. Use JSON for re-import.
- Choose a **new file name** for exports. JSON and Markdown are written to a temporary file in the destination directory, flushed and published without replacing an existing file. JSON export reports malformed records. Full imports reject malformed chat content.
- Full backups are stored beside the active database. The editor runs SQLite `quick_check` on each backup before proceeding with a destructive transfer or import. **About** shows the most recent successful backup path for this run. Backups and history contain private data.
- If the configured database cannot be opened, use **Retry** or **Choose database**. The selected file must have a compatible session schema. This choice lasts only for the current run.

### Export, import and export-and-delete

- **Transfer → Export** writes the selected session in OpenCode's session transfer shape (`info` + `messages`) to a readable JSON file. Text is plain text in the file and can be edited with any text editor.
- **Transfer → Import** adds a JSON file as a new session: it generates new `ses_...` and `msg_...` IDs, preserves message/part order and types, creates a missing project, and leaves existing sessions untouched. A full database backup is taken before importing. Compaction summaries are stored with a `summary` field in the exported file and can be edited before importing. OpenCode API's `{"data": {...}}` envelope is also accepted.
- Change the number in the **Last [10] messages** box and click **Export messages**. Each user or assistant message counts as one. The message search filter is not applied. If the number exceeds the available chat messages, all of them are exported. Thinking and tool parts stay inside their response. Use a full export for system, status, synthetic, and compaction records.
- To export without counting, hover over a user or assistant message. **Export and delete from here** at the top right of the card shows the number of messages from the selected message through the end of the conversation. Chat messages hidden by the current search are included. System, status, synthetic, and compaction records stay in place. Confirm and choose a new JSON file. The exported messages are deleted only after the full backup and file verification succeed. On cancel or error, the messages are kept. If another connection wrote to the database (even in another session), use **Refresh** and select the message again. If deletion fails, the JSON file may remain on disk; check the session before appending it again.
- Select a target session and use **Append to end** to open that JSON file. The **Last** field shows the resulting message count after a successful export-and-delete or append. A full backup is taken before every import. Messages are appended with their original timestamps, new message IDs, and sequence numbers continuing from the end of the selected session. Appending the same file again creates new copies. The file (`opencode-tail-v1`) contains no source session info or message IDs, but the content may include private text, tool call IDs, and model information. Keep the file private.

### Interface notes

Use **Dark mode** or **Light mode** in the toolbar to switch without closing the current edit. The preference is saved in `%LOCALAPPDATA%/OpenCodeSessionEditor/theme`.

The reading view keeps the conversation and session list visible. **Open latest session** opens the most recently updated session. **Edit** and **Edit with OpenCode** open a contextual panel on the right. Below 1,100 logical pixels the session list temporarily hides while that panel is open. Save, cancel or close the panel to return to the session list.

**Transfer** groups whole-session import/export and partial message transfers. In the AI panel, **Compose** holds model search, text selection and instructions. **Queue** holds progress, review, retry and **Show Changes**. Reopen it from **AI queue** in the toolbar.

Consecutive assistant messages appear in one card. Open the **Thinking and steps** section to inspect or edit intermediate steps. Export-and-delete from a group starts at the group's first message. Long lists render only cards near the viewport. The selected session's full title, directory, and ID appear on hover. The database path is shown in **About**.

</details>

<details>
<summary><b>AI editing with OpenCode — full details</b></summary>

1. Click **Edit with OpenCode** below a user message, assistant response, or Thinking text. The right panel turns into the AI workspace without opening a separate window and marks the text you clicked.
2. In the **Model** section, choose an enabled chat model from OpenCode's local service. The app never chooses a model for you and does not automatically start a paid provider. If the selected model reports variants, the **Variant** menu lists them (for example Low, High, Max). **Default** is selected initially and leaves the choice to OpenCode; picking a variant sends it explicitly when the helper session is created for new jobs and retries. Changing the model returns the variant to **Default**. Model pricing and usage quotas belong to your OpenCode/provider account. If a model hits its free quota, the panel shows a clear error; choose another model and click **Retry with selected model**.
3. In the **Texts to edit** section, mark one or more texts from the same session. Tool, system, compaction, and status records are not listed. Enter the instruction in **Instruction** (for example, "Make it shorter and clearer; keep the technical details."). If **Apply automatically when ready** is enabled, the suggestion is validated and applied; otherwise the job waits in **Ready for review** until you approve it with **Apply**.
4. The **Queue** tab runs jobs one at a time. If OpenCode is writing to the target session or the database is locked, the app does not fail and give up; it keeps the job in **Waiting to apply** and retries at short intervals. If you selected another message, only that message's target is touched; unselected messages are unchanged.
5. Before writing, each target's text is compared with the content from when the agent started. If OpenCode or you changed a target in the meantime, an old suggestion is never written over newer content: in automatic mode it is regenerated up to twice from the latest text, and if the result still conflicts the job stops as a **Conflict**. In manual mode, click **Retry** to regenerate it from the current content. All targets are written in one SQLite transaction with a lightweight undo record per text; if anything fails, none are written.
6. **Show Changes** opens the original and edited text side by side, or stacked in narrow windows. Removed words appear in red and additions in green. Use **Previous** and **Next** to browse changed messages. Comparisons remain available after automatic application until the job is removed or the editor closes. Use the queue buttons to cancel or remove a job. Closing the panel does not stop the queue while the app stays open; if the app is closed, queued jobs and the in-progress helper session are not guaranteed.
7. The agent runs in a separate temporary OpenCode helper session and a temporary folder. All tool permissions are denied for that session; only your selected texts and instruction are sent, never other messages. For selections of 4,000 characters or more, the editor requests compact find/replace patches. Each fragment must occur exactly once in its original and patches cannot overlap. If the model reports an output limit, the editor discards the truncated response and can retry once with compact patches. If the provider ID is local and both attempts fail to produce usable edits, the editor can split the selection into smaller groups in fresh sessions, with up to 12 additional requests. Single-message recovery uses exact matches on numbered lines. Each group sees only its own texts, so review cross-message edits with Show Changes. Cancellation or a failed group prevents the entire batch from being saved. For shorter selections, the agent returns JSON text in the shape `{"edits":[{"key":"K1","text":"..."}]}`; the app validates the JSON, target keys, and text types and requests one repair attempt if validation fails. The instruction is the highest-priority rule: it may change the text's style, length, content, or topic, and the agent rewrites the target from start to finish according to the instruction instead of preserving the old text and appending to it. If the instruction or a fragment of it is copied into the new text (for example "to myself ...", "instruction: ..."), or the new text starts with a task-describing lead-in such as "Okay, to myself:", the response is rejected and the agent is asked to repair it once. Quoted literal text is treated as intentional content. Returned text is never executed as code or a command. The helper session is deleted when the job finishes.
8. The app connects to the local OpenCode service only through the address and credential from the local service registry file (`service.json`; it checks `~/.local/state/opencode` first, then other standard OpenCode data/state folders). The address must be `127.0.0.1` or `localhost`. Passwords are not saved or displayed. No version number check is performed. `data`/`messages`/`items` response envelopes, session IDs, and model fields are parsed flexibly, and equivalent route names are tried. Agent responses are tracked by polling the message list instead of relying on an experimental wait endpoint; if a response does not provide a completion field, the editor waits for a stable, complete edit batch with all expected keys. Selected texts are sent through OpenCode to the model provider you chose; do not use a model that is unsuitable for private text.

</details>

<details>
<summary><b>Visibility in OpenCode, performance and known limitations</b></summary>

### Visibility in OpenCode

The change is written directly to the `text` field of `session_message.data` (user messages) or `session_part.data` (assistant `text` or `reasoning` parts) JSON inside `opencode.db`. In a live check with OpenCode v2.6.7, a new user-message text written to a temporary session's database appeared immediately in the OpenCode server's `GET /api/session/{id}/message` response (assistant and reasoning parts use the same `session_part` path).

- A session already open in the OpenCode TUI may not refresh by itself. Switch to another session and back, or restart OpenCode, to see the change.
- During manual editing, if the database is busy, the app waits 5 seconds and shows an error. The AI queue instead waits and retries without overwriting the target while OpenCode is writing; if OpenCode keeps changing the selected target, it reports a conflict. The TUI view of an open session may not refresh by itself.
- Because edited text changes the database content of the session, it is also seen in that form in later reads and model context.

### Rendering and performance

**About → Graphics** reports the active DirectX 12 renderer. The operating system selects the GPU, including high-performance GPUs such as NVIDIA RTX. The editor uses the GPU for drawing; SQLite, search and UI layout run on the CPU. Model inference runs through the selected provider. DirectX 12 avoids the first-frame OpenGL stall observed on some Windows hybrid-GPU systems.

Opening a session from the list uses a background reader. Rapid clicks coalesce, and stale reads are discarded. The reader loads messages and assistant parts in at most two queries. Session and message filters and assistant groups are cached. A cumulative height index locates visible message groups without scanning the entire history on each frame. Show Changes shares the active formatted preview across frames and refreshes it on theme changes. Only visible AI selection rows build previews, and the editor releases the selection list when the panel closes. Queued jobs keep their own snapshots.

### Known limitations

- The schema targets OpenCode v2.6.7's database; a future schema change may require an update.
- Wait for an active response to finish and refresh the session before deleting. **Append to end** adds messages at the end with new IDs; if new messages arrived in between, the old order changes.
- User text, assistant `text` and `reasoning` parts, and compaction summaries are editable.
- Only local databases are supported. The AI feature requires OpenCode's local service to be running and the selected model's provider to be reachable. The app does not lock itself to a specific OpenCode version, but if OpenCode fully changes basic API contracts such as session creation or prompting, adaptation may be needed. If the local service moves to HTTPS, this client cannot connect. Closing the app stops the queue and any in-flight request.
- Large transfers and backups run on a worker. A progress screen temporarily blocks editing and live updates until the job finishes. Keep the app open.

</details>

---

<p align="center">
  <sub>Built with Rust, egui and SQLite. If this makes your OpenCode workflow nicer, a star helps.</sub>
</p>
