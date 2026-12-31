# MCP server reference

Technical reference for Meron's local MCP server: protocol details, tool
behavior, and what clients can rely on. For setting it up, permissions, and
approvals as a user, see
[Connect an AI assistant](https://meron.im/docs/mcp).

A Meron server offers the mail tools below at its own `/mcp`; what differs there
is in [its README](../server/README.md#ai-assistants).

## Transport

The endpoint is `http://127.0.0.1:43827/mcp`, using Streamable HTTP with a bearer
credential. The port is settable in **Settings → MCP access** for the one case
that cannot be fixed otherwise — another program already holding the default.
Clients then need the new URL, so it stays fixed by default rather than moving
on its own. If the port is occupied, enabling fails, settings shows the error,
and the listener is left exactly as it was.

The client must support custom authorization headers. The generated
`mcpServers` example contains the URL and header to transfer to the client's
equivalent settings. There is no OAuth discovery, remote access, browser
connection, or stdio transport. Requests are answered as JSON, so a client that
asks only for `application/json` is accepted; it need not also offer
`text/event-stream`. Client notifications Meron has no use for, such as
`notifications/roots/list_changed`, are accepted and ignored rather than
failing the session.

## Grants

Every approved client can read its selected accounts, or every current and
future account when **All accounts, including future accounts** is enabled.
That scope enables no action or configuration permission. Organizing, drafts,
sending and permanent deletion each have their own permission, limited to the
selected accounts. **Manage accounts**, **Manage app settings** and **Manage
mail rules** are app-wide and work without selecting accounts. Grants are
checked when each tool runs, not when the session starts.

Changing grants waits for short tool operations already in progress; it cannot
undo a completed read, draft, send, move or deletion. Any change to MCP settings
or grants cancels approval requests still waiting; the client sees them as
`cancelled`. Revoking deletes the grant and invalidates its credential.
Removing an account removes it from explicit account selections, so re-adding
the address does not restore access for selected-account grants; all-account
grants cover re-added accounts.

Account creation releases the MCP control lock before connecting, so settings,
revocation and approval resolution remain available while a server is
unreachable. Only one MCP account setup can be in flight at a time. Revocation
blocks new dispatches but does not cancel an already dispatched connection or
roll back its account. A client granted both Manage accounts and All accounts
can create accounts and use its existing mail permissions on them, including
re-added addresses; selected-account grants still require separate mail
approval.

## Agent-assisted setup and migration

Meron provides receiving interfaces; the agent interprets backups or other
configuration sources and maps them to Meron's capabilities:

1. Call `configuration_capabilities` to discover supported keys and value types.
2. Use `list_account_configurations` to inspect existing accounts and avoid duplicates.
3. Call `create_password_account` with IMAP/SMTP settings and a password or app
   password. Both servers must use validated TLS or STARTTLS. Plaintext and
   caller-supplied certificate pins are not accepted over MCP; certificate
   exceptions use Meron's interactive account dialog. This connects and saves
   the account; it refuses to overwrite an
   existing account. OAuth authentication and changing existing connection
   settings are currently done inside Meron.
4. Use `set_account_setting` for account labels, sender names, aliases,
   signatures, image/display preferences, unified inclusion, mute, pause and
   sent-copy behavior.
5. Use `get_app_settings` and `set_app_setting` for the supported app-wide
   signature, composition, display and font preferences.

Each settings call changes one key and leaves other settings alone. Unsupported
keys and invalid values fail before writing. No source-specific backup parser,
arbitrary preference storage or MCP permission-management tool is exposed.
An account can keep several named signatures, for example one per language or
role. `list_account_configurations` returns them under the account's
`signature.signatures` (`[{id, name, html}]`), with `signature.defaultId` naming
the one new messages and replies start with. To change them, pass the complete
list to `set_account_setting` with key `signature`, together with `defaultId`
and a mode: `custom` starts messages with the default signature, while `none`
and `global` start them with no signature or the app signature. Every
signature stays selectable in Meron's composer and quick reply. A signature
value without `signatures` keeps the stored list, and its `html` edits the
default signature. To remove them all, pass `{mode: "global", signatures: []}`.
MCP signature HTML is limited to 256 KiB per signature and checked against an
HTML allowlist. If the allowlist would change the input, the call fails without
saving anything: arbitrary inline CSS, data-URI logos, active content, unsupported
attributes and unsafe URLs are not supported. Use simplified, normalized HTML (double-quoted attributes
and escaped entities), HTTPS image URLs, or Meron's signature editor. Links may use `tel:`
for telephone numbers, as in Meron's composer, and are
not automatically given `rel="nofollow"`. Reading and writing an unsupported
existing signature therefore fails explicitly rather than silently rewriting it.
Text spans support a limited subset of inline CSS: simple colors (hex, RGB, or
common named colors) readable on a white background, font sizes in px or pt, and font family lists (names unquoted or in
double quotes, written `&quot;` in the attribute).
Update-check preferences are not exposed through MCP.

### Side rail images

`list_side_rail_items` lists the Kanban boards and smart folders (with
**Manage settings**) and the accounts (with **Manage accounts**) whose image
can be changed, by ID and name. `set_side_rail_image` sets or removes one, by
`kind` (`board`, `view` or `account`) and `id`, from exactly one of:

- `svg`: SVG markup whose root carries `xmlns="http://www.w3.org/2000/svg"`,
  ideally with a square `viewBox`. This is how an agent hands over an icon it
  drew, as for "generate an icon for my board".
- `data`: base64 PNG, JPEG, GIF or WebP bytes (a `data:` URL is accepted too).
- `url`: an HTTPS URL of such an image on a public address, which Meron
  downloads without following redirects away from HTTPS.
- `remove: true`: back to the default icon or initials.

Images are limited to 5 MiB (SVG to 1 MiB), kept on this device and shown only
as images, so scripts and external resources in an SVG never run or load. A
smart folder's image syncs with the folder, but the file stays on this device:
other devices show its initials instead.

## Approving sends and deletions

Unless the grant allows them without confirmation, `send_message`,
`delete_permanently` and `empty_trash` do not act immediately. They return
`status: "pending_approval"` with an `operation_id`, and Meron shows the exact
recipients, subject and body, or the exact messages to be deleted, in a dialog.
Only that dialog can approve; no tool can. Requests expire after five minutes,
and a client may hold at most eight of them at once. The client polls
`operation_status` for `completed`, `failed`, `denied`, `expired` or
`cancelled`; `pending_approval` is not success.

Each of these tools takes a `request_id`. Reusing the same `request_id` returns
the original operation instead of sending or deleting a second time, so a client
that loses a response can retry safely; reusing one with different arguments is
rejected. A `request_id` whose operation was denied, cancelled or expired keeps
returning that outcome, so asking again needs a new one. Operations and their
results are kept for one hour while Meron runs.

## Tools

| Tool | Behavior |
| --- | --- |
| `list_accounts` | Approved account IDs, names, email addresses, provider and action permission flags, and with a drafts or send permission the addresses each can send from (`send_as`); no credentials or server settings. |
| `list_folders` | Folders for one approved account. |
| `search_messages` | Up to 50 conversations, from one account or from every approved account at once when `account_id` is omitted; defaults to INBOX and cached results. `filter: "unread"` or `"starred"` narrows the page before it is returned. Inbox text search covers the account outside Trash and Junk. Text search from other folders includes the selected folder and Sent; `tag:name` finds tagged mail anywhere in the account outside Trash and Junk, and is answered from the local cache. Use `server_search: true` with a query to search the mail server. RSS searches use the local cache. |
| `list_tags` | The tags in use in one approved account, with how many messages carry each. |
| `list_rules` | Lists saved mail rules in evaluation order, including their IDs and full definitions. Requires **Manage mail rules**. |
| `list_rule_targets` | Lists mail account and cached folder IDs and names for rules. Requires **Manage mail rules**. |
| `create_rule` | Appends a rule and returns the saved definition with its new ID. Requires **Manage mail rules**. |
| `import_rules` | Appends up to 100 rules at once, all or none, and returns them with their new IDs. Requires **Manage mail rules**. |
| `test_rule` | Dry run: counts the mail on this device in approved accounts that a saved rule or an unsaved draft matches, and lists the newest matches. Changes nothing. Requires **Manage mail rules**. |
| `run_rule` | Applies an enabled rule to matching mail already on this device, as **Run on existing mail** does. Usually returns `pending_approval`. Requires **Manage mail rules**. |
| `update_rule` | Edits the supplied fields of a rule by `rule_id`, keeping its ID and position. Requires **Manage mail rules**. |
| `delete_rule` | Removes one rule by `rule_id`. Requires **Manage mail rules**. |
| `read_thread` | Up to 50 messages using an exact thread ID from search; accepts a pagination cursor. Each message carries a `reply` object with the recipients a reply to it should use. Missing bodies may be filled in the background, so a subsequent read may be needed. |
| `read_attachment` | Returns one cached attachment from an approved account as base64, up to 5 MiB. The key comes from `read_thread`; bytes exist only after that call cached the message. |
| `open_message` | Shows a conversation in Meron and brings its window to the front, by `thread_id` from search or `read_thread`. With `message_id` (a message's `id` or `message_id` from `read_thread`), it scrolls to that message and expands it. `window: "new"` opens a separate reader window instead of the main one. Returns `opened: true`, or an error when the thread or message is no longer there. Changes nothing in the mailbox; mail is marked read only as the user views it. |
| `list_signatures` | With a drafts or send permission: the signatures messages from one approved account can end with, as `id`, `name`, the first 200 characters of `text`, and whether new messages start with it (`default`). |
| `create_upload` | With the drafts permission: returns a one-time URL (`upload_url`) to send a file to and the `upload_id` to attach it to a draft with. See [Attaching files](#attaching-files). |
| `create_draft` | Optional: creates a new draft with recipients, subject and a plain text `body` or formatted `html`, optionally `from` one of the account's aliases, plus `in_reply_to` and `references` to keep a reply in its thread. Review and send it in Meron. |
| `update_draft` | Optional: replaces an existing draft, addressed by its Message-ID — one `create_draft` returned, or one started in Meron and reported as `message_id` by `read_thread`. The text and headers are overwritten; its attached files stay unless `keep_attachments` is `false`. |
| `organize_messages` | Optional: marks selected messages read/unread, stars, archives, trashes or moves them within one account. Trash always moves; it never deletes permanently, including from Drafts. Moving needs IMAP MOVE or UIDPLUS. |
| `create_folder` | Optional, under the organizing permission: creates a folder (a label on Gmail) by its full `name`, nested with the `delimiter` `list_folders` reports, and returns it. Its `id` is the `target_folder_id` for a move. Fails if the folder exists. Renaming and deleting folders is done in Meron. |
| `tag_messages` | Optional, under the organizing permission: adds or removes tags on selected messages, in every folder holding a copy. Tags never move mail. They are saved locally at once and synced as IMAP keywords where the server supports them. |
| `send_message` | Optional: sends a plain text message, reply or forward, optionally `from` one of the account's aliases. Usually returns `pending_approval`. |
| `delete_permanently` | Optional: permanently deletes the exact selected UIDs, skipping Trash. Requires IMAP UIDPLUS. Usually returns `pending_approval`. |
| `empty_trash` | Optional: snapshots the Trash folder (at most 1000 messages) and permanently deletes that snapshot; later arrivals are excluded. Usually returns `pending_approval`. |
| `operation_status` | Reports the outcome of an operation from `send_message`, `delete_permanently`, `empty_trash` or `run_rule`. Remains available after a permission is removed so a client can learn its own result. |

The `list_accounts` response includes `can_create_draft`, `can_organize`,
`can_send` and `can_delete_permanently` for each approved account. These
flags reflect the client's current grants; all four are false for RSS accounts.
They do not guarantee server support, successful execution or approval of an
individual action. Configuration grants are separate and app-wide (see
**Agent-assisted setup and migration** above).

### Managing mail rules

**Manage mail rules** is described for users in
[Mail rules](https://meron.im/docs/mcp#mail-rules). The rule list includes
account IDs and forwarding addresses; the target list includes account IDs,
display names or email addresses, and cached folder names.

New MCP rules are disabled by default for review in Settings → Rules. Set
`disabled: false` to activate an arrival or read rule. Age rules can apply to
existing Inbox mail on the next sync, so save them disabled and enable them in
Meron. To change an enabled age rule over MCP, include `disabled: true` in the
update and review it in Meron before enabling it again.

Pass a `rule` object to `create_rule`. This example stages a rule that tags
mail from the given domain.

```json
{
  "rule": {
    "conditions": [{"field": "from", "value": "billing.example"}],
    "tags": ["receipts"]
  }
}
```

To edit a rule, pass its `id` from `list_rules` as `rule_id` and send only the
fields you want to change in `rule`. Omitted fields keep their saved values,
including `disabled` and `accounts`. Pass `accounts: []` explicitly to apply
the rule to all mail accounts, or `conditions: []` to match all mail in scope.
An MCP edit starts a fresh event window for the changed rule. It evaluates
arrival and read events recorded after the edit. Work already queued can
finish after an edit or deletion.
Each rule needs at least one action. Use `list_rule_targets` for mail account
IDs and cached folder IDs, even when the client has no direct mail grants.
Open the corresponding account in Meron to refresh folders that are missing
from the cache. See the
[mail rules guide](https://meron.im/docs/mail-rules) for condition, timing, and action behavior.
Each create call appends a rule, so check the list before retrying after a
lost response.

A condition can match text as a regular expression with `regex: true`, compare
without accents with `ignore_accents: true`, and, on `body` or
`subject_or_body`, leave out what a reply quotes with `skip_quoted: true`.
`participant` matches anyone in From, To, Cc or Bcc, `attachment_name`
attachment filenames and `folder` the folder the
mail is in; see the [mail rules guide](https://meron.im/docs/mail-rules#choose-what-matches). This draft tags
Polish invoices whatever their accents, sent as PDFs, and ignores quoted
replies that mention them:

```json
{
  "rule": {
    "conditions": [
      {"field": "subject", "value": "^faktura\\b", "regex": true, "ignore_accents": true},
      {"field": "attachment_name", "value": "\\.pdf$", "regex": true},
      {"field": "body", "value": "zaplacono", "ignore_accents": true, "skip_quoted": true, "negate": true}
    ],
    "tags": ["invoices"]
  }
}
```

Pass it as `rule` to `test_rule` to see what it would take before saving it,
or pass a saved rule's `rule_id`. Looking only at accounts the client can
read, the answer gives the total, the count per account and folder, how many
messages were skipped as their body isn't downloaded, and up to `limit` newest
matches (20 by default). `import_rules` takes the definitions `list_rules` returns, so
a rule set can be exported and restored as one batch; if any rule is invalid,
none is saved and the error names it.

`run_rule` applies an enabled rule to the mail already on this device, as
**Run on existing mail** does in Settings → Rules. Meron shows the rule, how
many messages it takes and the newest of them, and asks the user to approve.
It runs the rule as shown, on the messages counted then: one edited in the
meantime is refused, and mail that arrives while the approval waits is left
alone. Unlike a dry run, the approval covers every account the rule runs on. A rule with
no matches returns `completed` at once with a `count` of 0, unless it covers
accounts the client can't read: then the user decides either way, so the answer
says nothing about that mail. Pass a fresh
`request_id` and poll `operation_status`; its result gives how many messages
were queued.

### Searching and acting on mail

Omitting `account_id` searches the inboxes of every approved account and merges
them newest first. The fan-out happens in the MCP layer rather than through the
app's unified view, because that view spans every configured account, including
ones a client was never granted. A merged page has no cursor of its own: it
reports each account's own `next_cursor`, and paging deeper means calling that
account by ID. `folder_id` and `before_cursor` therefore require an
`account_id`, since both are per account. An account that cannot be reached is
reported with its error beside the accounts that answered, rather than failing
the whole search. Keep pagination cursors with their original account, folder
and query. Search responses identify their source; later search pages may use a
server search or its cached snapshot. Cached results are not a complete
inventory of a mailbox.

Tools that act on selected messages take one account and 1–1000 exact UIDs. The UID
is the final numeric component of a message ID from `read_thread`. Draft
creation always generates a new message ID and never touches an existing draft.
`update_draft` replaces a draft wholesale, so every field must be sent again;
anything omitted is cleared. It writes only in the Drafts folder, so a message
ID from elsewhere in the mailbox adds a draft rather than replacing that
message. The files attached to the draft are the exception: they stay unless
`keep_attachments` is `false`, and those in `attachments` are added after them.

`from` is one of the addresses in the account's `send_as` list: its own or an
alias. Any other address is refused before anything is saved or put up for
approval. Mail from an alias goes out through the server set for that alias in
Meron. Without `from`, a draft or message goes from the account's own address,
also when `update_draft` replaces a draft that had another. The approval dialog
shows the chosen address.

`signature` ends the message with one of the account's signatures: `default` for
the one it starts new messages with, or an ID from `list_signatures`. It is
added as the composer adds it, so a draft opened in Meron can still have it
switched or taken out. Without `signature` none is added, also when
`update_draft` replaces a draft that had one, and `default` adds none where the
account starts messages without. An unknown ID fails and saves nothing. In a
plain text message it is added as text, so one that is only an image fails
there. In a formatted draft it keeps its formatting and images, which are the
user's own. A body read from an existing draft may already end with the
signature: leave that part out when passing `signature`. The approval dialog
shows the message with its signature, and that is what is sent even if the
signature is changed before it is approved.

A draft takes either `body` or `html`, whose plain text version Meron makes.
HTML is limited to 128 KiB and to what Meron's composer keeps when the draft is
opened: paragraphs, headings, lists, links, quotes, rules, code, bold, italic,
underline and strikethrough. Other elements, such as tables, fail the call by
name and save nothing. Images are among them, since opening the draft would load
them from an address the client chose. Inline styles and other attributes are
dropped, as are links other than `http`, `https`, `mailto` and `tel`.
`send_message` stays plain text, so the approval dialog shows exactly what is
sent.

A reply draft threads the same way a sent reply does: pass the `message_id`
`read_thread` reports as `in_reply_to`, and that message's references plus its
own ID as `references`. The recipients come from the same message's `reply`
object — `to`/`cc` for a reply, `all_to`/`all_cc` for a reply to everyone —
which the app decides with the rule its own composer uses, with the user's
addresses already excluded. Deriving recipients from the raw To and Cc headers
instead risks copying the user back into their own reply. `send_message` is plain text
only, without attachments, and is separate from the draft permission.
Attachments are read from Meron's own media cache, one file per call, and only
from within the approved account's subtree; a larger file stays available
through save and open in Meron. Supported account settings are available only
through the separate configuration grants and tools described above. Arbitrary
filesystem operations are not exposed.

### Attaching files

A tool call can't carry a file: base64 of any size has to pass through the
model. A path would be the client's, which Meron can't read when either runs in
a sandbox. So the client uploads the file:

1. `create_upload` with the `account_id` and the `filename` the attachment is to
   have returns `upload_id` and `upload_url`.
2. The client sends the file's bytes as the body of a `PUT` (or `POST`), for
   example `curl --fail-with-body -T report.pdf <upload_url>`. The URL is on the
   MCP server's own address. It needs no `Authorization` header, so the
   credential need not reach a shell. A form (`multipart/form-data`) and
   requests with an `Origin` are refused.
3. `create_draft` or `update_draft` takes the `upload_id` in `attachments`.

An upload is the client's that asked for it, takes one file, and is used up by
the draft saved with it. When the upload or the save fails, the same one can be
used again. It expires an hour after it was last used, and stops working when
the client loses its access or drafts permission or its credential is replaced.
A file is at most 50 MB, a draft's files 64 MB together when files are added,
and a client has at most 32 uploads waiting. On desktop the files that wait take
at most 64 MB, in the system's temporary folder, and go when Meron quits. On the
server they count among the user's composer uploads.

To keep a draft's files, `update_draft` reads the saved draft back from the mail
server first. If that fails, or the draft is encrypted and can't be opened, the
call fails and the draft stays as it was. A draft saved encrypted stays
encrypted. Images shown in the text of the draft are part of that text, and go
when it is replaced.

`send_message` can't attach files.

## Local storage and activity

Client grants and SHA-256 credential hashes are stored in `mcp.json` in Meron's
configuration directory. Plaintext credentials are not persisted and cannot be
shown again; **Replace credential** issues a new one and invalidates the old
one at once.

The activity list in Settings keeps the most recent 100 tool calls since
launch: client, tool, account, timestamp, and outcome. It follows the backend's
own change events, so neither the panel nor the approval prompt polls while
nothing is happening. Bodies, subjects, recipients, search queries and
credentials are excluded.

The listener binds only to IPv4 loopback, validates the Host header, rejects
browser Origin headers, limits request size, and checks current account grants
at tool execution. MCP tool annotations are descriptive; server-side checks
provide enforcement.

Developing this integration requires Go 1.25 or newer, as required by the
pinned official MCP Go SDK.
