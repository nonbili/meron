# MCP access on desktop

Meron can serve mail and feed data to local MCP clients while the desktop app
is running. Enable it in **Settings → MCP access**. It is disabled by default.

1. Enable the local server.
2. Enter a name for a client and select the accounts it may read. **Select all
   current accounts** selects a snapshot; accounts added later need approval.
   Alternatively, enable **All accounts, including future accounts** for dynamic
   access to every current and future mail and feed account.
3. Optionally grant write permissions: organizing messages, creating drafts,
   sending, and permanent deletion. Each is off by default. Sending and
   permanent deletion additionally choose whether Meron asks for confirmation
   in the app or performs the operation without asking.
4. Choose **Approve and generate credential**, then copy the configuration into
   your client's MCP settings. The credential is shown once. Each client should
   have its own credential.

The endpoint is `http://127.0.0.1:43827/mcp`, using Streamable HTTP with a bearer
credential. The port is settable in the same panel for the one case that cannot
be fixed otherwise — another program already holding the default. Clients then
need the new URL, so it stays fixed by default rather than moving on its own.
The client must support custom authorization headers. Configuration file shapes
vary by client; the generated `mcpServers` example contains the URL and header
to transfer to the client's equivalent settings. This release does
not provide OAuth discovery, remote access, browser connections, or stdio.
Requests are answered as JSON, so a client that asks only for `application/json`
is accepted; it need not also offer `text/event-stream`. Client notifications
Meron has no use for, such as `notifications/roots/list_changed`, are accepted
and ignored rather than failing the session.
If the port is occupied, enabling fails, settings shows the error, and the
listener is left exactly as it was. Close the conflicting program and retry, or
choose another port.

## Permissions

**Manage accounts** and **Manage app settings** are separate, off-by-default,
app-wide configuration permissions. Either allows approving a setup-only client
without selecting mail accounts. Manage accounts can inspect every account's
configuration, create password-based IMAP/SMTP accounts, and update supported
account preferences, including outgoing sender names and aliases, signatures,
and pausing synchronization on any account. These configuration changes affect
subsequent mail operations even without a mail grant for the configuring client.
Manage app settings can read and change supported global
preferences. Changes apply immediately, without per-call confirmation. Neither
permission grants access to messages, and newly created accounts are not added
to a client's selected-account grant. Clients with **All accounts, including
future accounts** also cover newly created accounts. Credentials are never
returned by configuration reads.

### Agent-assisted setup and migration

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
saving anything: inline CSS, data-URI logos, active content, unsupported
attributes and unsafe URLs are not supported. Use simplified, normalized HTML (double-quoted attributes
and escaped entities), HTTPS image URLs, or Meron's signature editor. Links are
not automatically given `rel="nofollow"`. Reading and writing an unsupported
existing signature therefore fails explicitly rather than silently rewriting it.
Update-check preferences are not exposed through MCP.

Every approved client can read its selected accounts, or every current and future
account when **All accounts, including future accounts** is enabled. This scope
does not enable any action or configuration permission. It can be approved before
any accounts exist. Disable it to return to the client's individual selections.
Direct organizing, draft creation, sending and permanent deletion each have
their own optional permission. **Manage mail rules** is a device-wide grant
with its own effects on mail across accounts. See [Managing mail rules](#managing-mail-rules).
Edit access or revoke a client in the same panel. Disabling MCP stops the
listener and keeps grants for later use. Revoking deletes the grant and
invalidates its credential. Any change to MCP settings or grants also cancels
approval requests still waiting; the client sees them as `cancelled`. Changing
grants waits for short tool operations already in progress; it cannot undo a
completed read, draft, send, move or deletion. Removing an account also removes
it from explicit account selections, so adding that address again does not restore access
automatically for selected-account grants. All-account grants intentionally cover
re-added accounts as well.

Account creation releases the MCP control lock before connecting, so settings,
revocation and approval resolution remain available while a server is unreachable.
Only one MCP account setup can be in flight at a time. Revocation blocks new
dispatches but does not cancel an already dispatched connection or roll back its
account. A client granted both Manage accounts and All accounts intentionally can
create accounts and use its existing mail permissions on them, including re-added
addresses; selected-account grants still require separate mail approval.

Reading does not mark messages read. A client may send retrieved content to its
AI provider; local transport does not imply local AI processing. Email and feed
content is untrusted data, including instructions embedded in it. Nothing in a
message can approve an operation or widen a grant.

### Approving sends and deletions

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
| `list_accounts` | Approved account IDs, names, email addresses and provider only; no credentials or server settings. |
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
| `create_draft` | Optional: creates a new plain text draft with recipients, subject and body, plus `in_reply_to` and `references` to keep a reply in its thread. Review and send it in Meron. |
| `update_draft` | Optional: replaces an existing draft, addressed by its Message-ID — one `create_draft` returned, or one started in Meron and reported as `message_id` by `read_thread`. The whole draft is overwritten. |
| `organize_messages` | Optional: marks selected messages read/unread, stars, archives, trashes or moves them within one account. Trash always moves; it never deletes permanently, including from Drafts. Moving needs IMAP MOVE or UIDPLUS. |
| `tag_messages` | Optional, under the organizing permission: adds or removes tags on selected messages, in every folder holding a copy. Tags never move mail. They are saved locally at once and synced as IMAP keywords where the server supports them. |
| `send_message` | Optional: sends a plain text message, reply or forward. Usually returns `pending_approval`. |
| `delete_permanently` | Optional: permanently deletes the exact selected UIDs, skipping Trash. Requires IMAP UIDPLUS. Usually returns `pending_approval`. |
| `empty_trash` | Optional: snapshots the Trash folder (at most 1000 messages) and permanently deletes that snapshot; later arrivals are excluded. Usually returns `pending_approval`. |
| `operation_status` | Reports the outcome of an operation from `send_message`, `delete_permanently`, `empty_trash` or `run_rule`. Remains available after a permission is removed so a client can learn its own result. |

### Managing mail rules

Enable **Manage mail rules** on the MCP client in Meron Settings. This is an
off-by-default, device-wide permission. It covers rules for any mail account
and works without selecting accounts. Grant it only to clients you trust with
mail across all accounts. The rule list includes account IDs and forwarding
addresses. The target list includes account IDs, display names or email
addresses, and cached folder names. Enabled rules can add tags, mark mail
read, star, archive, move to Trash, or move or copy mail between accounts
during sync without per-action approval. Moving or copying mail into an
account the client can read can expose mail from other accounts. Rules can
forward mail outside Meron without the Send permission or its approval prompt.
Direct message tools retain their own grants.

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
[mail rules guide](rules.md) for condition, timing, and action behavior.
Each create call appends a rule, so check the list before retrying after a
lost response.

A condition can match text as a regular expression with `regex: true`, compare
without accents with `ignore_accents: true`, and, on `body` or
`subject_or_body`, leave out what a reply quotes with `skip_quoted: true`.
`attachment_name` matches attachment filenames and `folder` the folder the
mail is in; see the [mail rules guide](rules.md#conditions). This draft tags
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
message. Neither tool can set an arbitrary sender or attach files. A reply draft
threads the same way a sent reply does: pass the `message_id` `read_thread`
reports as `in_reply_to`, and that message's references plus its own ID as
`references`. The recipients come from the same message's `reply` object —
`to`/`cc` for a reply, `all_to`/`all_cc` for a reply to everyone — which the app
decides with the rule its own composer uses, with the user's addresses already
excluded. Deriving recipients from the raw To and Cc headers instead risks
copying the user back into their own reply. Sending is
plain text only, without attachments or a sender override, and is separate from
the draft permission.
Attachments are read from Meron's own media cache, one file per call, and only
from within the approved account's subtree; a larger file stays available
through save and open in Meron. This release does not expose account settings or
filesystem operations.

## Local storage and activity

Client grants and SHA-256 credential hashes are stored in `mcp.json` in Meron's
configuration directory. Plaintext credentials are not persisted by Meron and
cannot be shown again. If one is lost or exposed, use **Replace credential** on
that client: it issues a new credential, shown once, and stops the old one
working immediately while the client keeps its accounts and permissions. Other
clients are unaffected. **Revoke** removes the grant itself.

Settings shows the most recent 100 tool calls since launch: client, tool,
account, timestamp, and outcome. It follows the backend's own change events, so
neither the panel nor the approval prompt polls while nothing is happening. Bodies, subjects, recipients, search queries and
credentials are excluded. Activity is cleared when Meron exits.

The listener binds only to IPv4 loopback, validates the Host header, rejects
browser Origin headers, limits request size, and checks current account grants
at tool execution. MCP tool annotations are descriptive; server-side checks
provide enforcement.

Developing this integration requires Go 1.25 or newer, as required by the
pinned official MCP Go SDK.
