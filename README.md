# OpenCode Session Editor

A fast, local desktop app written in Rust + egui (`eframe`) for browsing OpenCode sessions in the local SQLite database, reading messages, and editing user/assistant text.

![OpenCode Session Editor icon](assets/icon.png)

## Features

- Lists all OpenCode sessions with title, directory, and last update time; searches title, directory, or ID.
- Shows the selected session's messages in order:
  - **User text**, **assistant text**, **assistant reasoning (thinking) text**, and **compaction summaries** are editable.
  - **Tool**, **system/synthetic**, and **status (`idle`)** records are read-only and appear in collapsible sections.
- Moves a text into the right-hand editor panel; **Save** writes it to the database.
- **Edit with OpenCode:** rewrites selected user/assistant texts using a model available in OpenCode. Choose a model and instruction, mark one or more texts, and optionally apply validated suggestions automatically through a safe queue.
- Saving runs in the background with a single-row SQLite `UPDATE`; it does not copy the whole database. If the database is busy, the app waits without freezing the window (`busy_timeout`, 5 seconds).
- Before every text edit, the changed record's previous value is appended as one line to `opencode.db.undo.jsonl` next to the database (a lightweight undo record). Full database backups are taken before imports and **Export and delete from here**: `opencode.db.bak-YYYYMMDD-HHMMSS` (with `-1`, `-2` suffixes on name collisions; a failed backup never leaves a partial file).
- Loading the message list avoids parsing large `native`/tool JSON blobs; only the required fields are read through SQLite `json_extract`. After saving, only the affected text is updated in memory instead of reloading the whole session.
- If a save fails (locked database, deleted record, read-only target, invalid JSON, and so on), the edit buffer is kept and the error is shown in the status bar.
- Switching sessions, opening another text, or clicking **Refresh** is blocked while there are unsaved changes; click **Save** or **Cancel** first.
- **Export...** writes the selected session in OpenCode's session transfer shape (`info` + `messages`) to a readable JSON file. Text is plain text in the file and can be edited with any text editor.
- **Import...** adds a JSON file as a new session: it generates new `ses_...` and `msg_...` IDs, preserves message/part order and types, creates a missing project, and leaves existing sessions untouched. A full database backup is taken before importing. Compaction summaries are stored with a `summary` field in the exported file and can be edited before importing. OpenCode API's `{"data": {...}}` envelope is also accepted.

## Database location

1. The `OPENCODE_DB` environment variable, if set.
2. `opencode.db` next to the app executable (portable sidecar mode), if present.
3. Otherwise `%USERPROFILE%\.local\share\opencode\opencode.db` (`$HOME` outside Windows).

The app only reads and writes the local database file; it does not use a network connection for this. The optional AI feature connects only to the local OpenCode service described below.

## Build and run

Requirements: Rust (MSVC toolchain) and internet access for the first dependency build. To embed the Windows executable icon, the Windows SDK `rc.exe` is used automatically when available.

```powershell
cd opencode-editor
cargo run --release
```

Ready-to-run executable: `target\release\opencode-editor.exe`.

**Portable version (no installation required):** `dist\opencode-editor-portable-1.7.1\opencode-editor.exe` (or the compressed archive `dist\opencode-editor-portable-1.7.1.zip`). It is a single file; the Visual C++ runtime is not installed separately (the CRT is linked statically). It has no dependencies beyond Windows system DLLs. Put an `opencode.db` next to it to use that database; otherwise it opens OpenCode's database in the user profile.

To try another database file:

```powershell
$env:OPENCODE_DB = "C:\path\opencode.db"
.\target\release\opencode-editor.exe
```

To rebuild the portable version from scratch:

```powershell
cargo build --release
```

To rebuild the generated icon assets (`assets/icon.png`, `assets/icon.ico`, `assets/icon-512.png`):

```powershell
node tools/make-icon.cjs
```

## Usage

The reading view keeps the conversation and session list visible. **Open latest session** opens the most recently updated session. **Edit** and **Edit with OpenCode** open a contextual panel on the right. Below 1,100 logical pixels the session list temporarily hides while that panel is open. Save, cancel or close the panel to return to the session list.

**Transfer** groups whole-session import/export and partial message transfers. In the AI panel, **Compose** holds model search, text selection and instructions. **Queue** holds progress, review, retry and **Show Changes**. Reopen it from **AI queue** in the toolbar.

Consecutive assistant messages appear in one card. Open the **Thinking and steps** section to inspect or edit intermediate steps. Export-and-delete from a group starts at the group's first message.

1. Select a session from the left list (the search box at the top filters by title, ID, or directory). Opening a session scrolls to the bottom automatically so the newest messages are visible; scroll up for older messages.
2. Click **Edit** below an editable text in the center message cards.
3. Edit the text in the right panel and click **Save**, or click **Cancel** to discard the changes.
4. The status bar shows the save/backup result. **Refresh** reloads the session list and the selected session's messages.
5. **Transfer → Export** writes the selected session to a file. **Transfer → Import** creates a new session and selects it.
6. Change the number in the **Last [10] messages** box and click **Export messages**. Each user or assistant message counts as one. The message search filter is not applied. If the number exceeds the available chat messages, all of them are exported. Thinking and tool parts stay inside their response. Use a full export for system, status, synthetic, and compaction records.
7. To export without counting, hover over a user or assistant message. **Export and delete from here** at the top right of the card shows the number of messages from the selected message through the end of the conversation. Chat messages hidden by the current search are included. System, status, synthetic, and compaction records stay in place. Confirm and choose a new JSON file. The exported messages are deleted only after the full backup and file verification succeed. On cancel or error, the messages are kept. If another connection wrote to the database (even in another session), use **Refresh** and select the message again. If deletion fails, the JSON file may remain on disk; check the session before appending it again.
8. Select a target session and use **Append to end** to open that JSON file. The **Last** field shows the resulting message count after a successful export-and-delete or append. A full backup is taken before every import. Messages are appended with their original timestamps, new message IDs, and sequence numbers continuing from the end of the selected session. Appending the same file again creates new copies. The file (`opencode-tail-v1`) contains no source session info or message IDs, but the content may include private text, tool call IDs, and model information. Keep the file private.

Long lists render only cards near the viewport. The selected session's full title, directory, and ID appear on hover. The database path is shown in **About**.

### AI editing with OpenCode

1. Click **Edit with OpenCode** below a user message, assistant response, or Thinking text. The right panel turns into the AI workspace without opening a separate window and marks the text you clicked.
2. In the **Model** section, choose an enabled chat model from OpenCode's local service. The app never chooses a model for you and does not automatically start a paid provider. Model pricing and usage quotas belong to your OpenCode/provider account. If a model hits its free quota, the panel shows a clear error; choose another model and click **Retry with selected model**.
3. In the **Texts to edit** section, mark one or more texts from the same session. Tool, system, compaction, and status records are not listed. Enter the instruction in **Instruction** (for example, "Make it shorter and clearer; keep the technical details."). If **Apply automatically when ready** is enabled, the suggestion is validated and applied; otherwise the job waits in **Ready for review** until you approve it with **Apply**.
4. The **Queue** tab runs jobs one at a time. If OpenCode is writing to the target session or the database is locked, the app does not fail and give up; it keeps the job in **Waiting to apply** and retries at short intervals. If you selected another message, only that message's target is touched; unselected messages are unchanged.
5. Before writing, each target's text is compared with the content from when the agent started. If OpenCode or you changed a target in the meantime, an old suggestion is never written over newer content: in automatic mode it is regenerated up to twice from the latest text, and if the result still conflicts the job stops as a **Conflict**. In manual mode, click **Retry** to regenerate it from the current content. All targets are written in one SQLite transaction with a lightweight undo record per text; if anything fails, none are written.
6. **Show Changes** opens the original and edited text side by side, or stacked in narrow windows. Removed words appear in red and additions in green. Use **Previous** and **Next** to browse changed messages. Comparisons remain available after automatic application until the job is removed or the editor closes. Use the queue buttons to cancel or remove a job. Closing the panel does not stop the queue while the app stays open; if the app is closed, queued jobs and the in-progress helper session are not guaranteed.
7. The agent runs in a separate temporary OpenCode helper session and a temporary folder. All tool permissions are denied for that session; only your selected texts and instruction are sent, never other messages. For selections of 4,000 characters or more, the editor requests compact find/replace patches. Each fragment must occur exactly once in its original and patches cannot overlap. If the model reports an output limit, the editor discards the truncated response and can retry once with compact patches. If the provider ID is local and both attempts fail to produce usable edits, the editor can split the selection into smaller groups in fresh sessions, with up to 12 additional requests. Single-message recovery uses exact matches on numbered lines. Each group sees only its own texts, so review cross-message edits with Show Changes. Cancellation or a failed group prevents the entire batch from being saved. For shorter selections, the agent returns JSON text in the shape `{"edits":[{"key":"K1","text":"..."}]}`; the app validates the JSON, target keys, and text types and requests one repair attempt if validation fails. The instruction is the highest-priority rule: it may change the text's style, length, content, or topic, and the agent rewrites the target from start to finish according to the instruction instead of preserving the old text and appending to it. If the instruction or a fragment of it is copied into the new text (for example "to myself ...", "instruction: ..."), or the new text starts with a task-describing lead-in such as "Okay, to myself:", the response is rejected and the agent is asked to repair it once. Quoted literal text is treated as intentional content. Returned text is never executed as code or a command. The helper session is deleted when the job finishes.
8. The app connects to the local OpenCode service only through the address and credential from the local service registry file (`service.json`; it checks `~/.local/state/opencode` first, then other standard OpenCode data/state folders). The address must be `127.0.0.1` or `localhost`. Passwords are not saved or displayed. No version number check is performed. `data`/`messages`/`items` response envelopes, session IDs, and model fields are parsed flexibly, and equivalent route names are tried. Agent responses are tracked by polling the message list instead of relying on an experimental wait endpoint; if a response does not provide a completion field, the editor waits for a stable, complete edit batch with all expected keys. Selected texts are sent through OpenCode to the model provider you chose; do not use a model that is unsuitable for private text.

## Visibility in OpenCode

The change is written directly to the `text` field of `session_message.data` (user messages) or `session_part.data` (assistant `text` or `reasoning` parts) JSON inside `opencode.db`. In a live check with OpenCode v2.6.7, a new user-message text written to a temporary session's database appeared immediately in the OpenCode server's `GET /api/session/{id}/message` response (assistant and reasoning parts use the same `session_part` path).

Important notes:

- A session already open in the OpenCode TUI may not refresh by itself. Switch to another session and back, or restart OpenCode, to see the change.
- During manual editing, if the database is busy, the app waits 5 seconds and shows an error. The AI queue instead waits and retries without overwriting the target while OpenCode is writing; if OpenCode keeps changing the selected target, it reports a conflict. The TUI view of an open session may not refresh by itself.
- Because edited text changes the database content of the session, it is also seen in that form in later reads and model context.

## Rendering and performance

**About → Graphics** reports the active DirectX 12 renderer. The operating system selects the GPU, including high-performance GPUs such as NVIDIA RTX. The editor uses the GPU for drawing; SQLite, search and UI layout run on the CPU. Model inference runs through the selected provider. DirectX 12 avoids the first-frame OpenGL stall observed on some Windows hybrid-GPU systems.

Opening a session from the list uses a background reader. Rapid clicks coalesce, and stale reads are discarded. The reader loads messages and assistant parts in at most two queries. Session and message filters and assistant groups are cached. Only visible AI selection rows build previews, and the editor releases the selection list when the panel closes. Queued jobs keep their own snapshots.

To reproduce the synthetic database and UI measurements (CPU time, excluding frame presentation):

```powershell
cargo test --release -- session_load_batch long_history --nocapture --test-threads=1
```

## Tests

```powershell
cargo test
```

92 unit tests plus 4 optional live model tests (`#[ignore]`: forced recovery, a five-message patch and a natural rewrite with `local/qwen4`, one connection/error-reading check with a free cloud model). They cover temporary-database session listing/search (including Turkish I/ı), message loading and search, AI prompt/JSON validation, tolerant recovery from malformed model JSON (prose with braces, raw newlines/control characters, unescaped quotes, trailing commas, and bare edit arrays), provider error messages, the local HTTP/chunked response parser, the prompt → message polling flow without an experimental wait endpoint, queue waiting on a locked database, atomic multi-target writes and conflict/retry handling, instruction-leak prevention and meta lead-in rejection, editing user text, assistant `text`/`reasoning` parts, and compaction summaries, preserving other JSON fields, lightweight undo records, rejecting read-only targets, skipping corrupt JSON/column rows, friendly error mapping, wait/failure behavior on a locked database, background saving, full backups (collision-free names), unsaved-change protection, export/import (new IDs, project creation/reuse, edited texts and compaction summaries, invalid file rejection), and the app state machine.

## Known limitations

- The schema targets OpenCode v2.6.7's database; a future schema change may require an update.
- Wait for an active response to finish and refresh the session before deleting. **Append to end** adds messages at the end with new IDs; if new messages arrived in between, the old order changes.
- User text, assistant `text` and `reasoning` parts, and compaction summaries are editable.
- Only local databases are supported. The AI feature requires OpenCode's local service to be running and the selected model's provider to be reachable. The app does not lock itself to a specific OpenCode version, but if OpenCode fully changes basic API contracts such as session creation or prompting, adaptation may be needed. If the local service moves to HTTPS, this client cannot connect. Closing the app stops the queue and any in-flight request.
- The UI may pause briefly during full backup and transfer on large databases.
