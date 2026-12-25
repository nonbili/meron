# Chat service support

What Meron does with each chat service, as of December 2026. Taken from the
code in `meron-core/src/chat`, `desktop/frontend/src/components/chats` and
`mobile/ui`, not
from tests against live accounts. Update it when an adapter or the chat view
gains something.

✅ works · 🟡 partial · ❌ not supported · — doesn't apply

| | Telegram | Signal | Matrix |
|---|---|---|---|
| **Account** | | | |
| Sign in by QR code | ✅ | ✅ (as a linked device) | ❌ |
| Sign in by phone number | ✅ code, plus two-step password | ❌ | ❌ |
| Sign in by password or web page | — | — | ✅ whichever the server offers |
| Encryption | — | ✅ always | ✅ in rooms that have it on |
| Verify this device | — | — | ✅ by emoji or recovery key, at sign-in or later; no QR code |
| Create a new account | ❌ | ❌ | ❌ |
| **Chats** | | | |
| Direct chats and groups | ✅ | ✅ | ✅ encrypted or not |
| Write to somebody new | ✅ by username, phone number or `t.me` link | 🟡 by username only | ✅ by ID or link; encrypted if they have a device that can read it |
| Join by address | ✅ by username, `t.me` or invitation link | ❌ | ✅ also by `matrix.to` and `matrix:` link |
| Accept or decline invitations | — | — | ✅ listed under Requests |
| Answer strangers who write first | ❌ shown as any other chat | ✅ listed under Requests; accept, delete or block, on all devices; a group is left. No unblocking, no reporting | — see invitations |
| Chat with oneself, by the service's name for it | ✅ | ✅ | — |
| List who is in a group, and write to one of them | ✅ the first 200, others by searching; not in channels | ✅ | ✅ |
| Leave | ✅ groups and channels | ❌ | ✅ |
| Channels | ✅ | — | — |
| Forum topics | 🟡 messages show in one timeline; can't pick a topic | — | — |
| Threads | — | — | ✅ in the timeline, and on their own |
| Spaces | — | — | ✅ to narrow the list; only chats you are in |
| Secret chats | ❌ | — | — (encrypted rooms are ordinary chats) |
| Stories, calls | ❌ | ❌ | ❌ |
| Pin, archive, mute | ✅ mutes until undone | 🟡 shown, can't be changed | ✅ pin and mute; mentions-only is shown, can't be changed; there is no archive |
| Pictures of people and chats | ✅ | ✅ looked up once a day; the account's own as soon as it changes | ✅ a direct chat without one has the other person's |
| Older history | ✅ fetched on demand | ❌ only from linking onwards | ✅ fetched on demand; encrypted messages need their key |
| **Messages** | | | |
| Send, reply, edit own | ✅ | ✅ (up to 2,048 bytes of text) | ✅ |
| Forward to another chat, of any account | ✅ within an account Telegram forwards it, and shows whose it was; elsewhere a copy is sent | 🟡 sends a copy, which doesn't say whose it was | 🟡 same |
| Delete for me | ✅ except channels and large groups | ✅ | ❌ |
| Delete for everyone | ✅ others' too, in direct chats or as admin | 🟡 own only | ✅ others' too, as moderator |
| React | ✅ eight preset emoji, or join an existing reaction | ✅ same | ✅ same |
| Show formatting | ✅ | ✅ | ✅ |
| Add formatting | ✅ as typed (below), or from the formatting menu | ✅ same, without links and quotes, which Signal doesn't have | ✅ |
| Link previews | ✅ as Telegram has them | 🟡 those that came with a message; none are made for what is sent from Meron | 🟡 from the server, in unencrypted rooms; in encrypted ones only what the sender's app included |
| Mention people | ✅ | ✅ | ✅ |
| Read receipts, both ways | ✅ | ✅ follows the account setting | ✅ always sent |
| Typing indicator, both ways | ✅ | ✅ follows the account setting; not sent to strangers or groups over 20 | ✅ |
| Disappearing messages | 🟡 honoured, can't set the timer | 🟡 honoured, can't set the timer | — |
| Polls, contacts, view-once | 🟡 placeholder | 🟡 placeholder | 🟡 placeholder for polls |
| Locations | 🟡 placeholder | — | 🟡 placeholder |
| Keep unsent text for the next start | ✅ on this device only, without attachments | ✅ same | ✅ same |
| **Attachments** | | | |
| View and download | ✅ | ✅ | ✅ |
| Send files | ✅ up to 2 GB | ✅ up to 100 MB | ✅ up to the server's limit |
| Several files at once | 🟡 one message each | 🟡 one message each | 🟡 one message each |
| Record voice messages | ✅ | ✅ | ✅ |
| Send stickers | ❌ | ❌ | ❌ |
| Animated stickers | 🟡 only image or video formats show inline | 🟡 same | 🟡 same |
| **App** | | | |
| Search downloaded messages, of all chats or the open one | ✅ | ✅ | ✅ |
| Notifications, cleared once read elsewhere | ✅ | ✅ | ✅ |
| Mute an account, on this computer only | ✅ | ✅ | ✅ |
| Pause an account: disconnected, and only read | ✅ | ✅ | ✅ |
| Desktop | ✅ | ✅ | ✅ |
| On Kanban boards and in smart folders | ✅ desktop only | ✅ same | ✅ same |
| Through the proxy set in Settings | ✅ | ❌ always connects directly | ✅ |
| Android | ✅ tried only on Matrix | ✅ same | ✅ same |
| iOS | 🟡 tried only on Matrix; no notifications | 🟡 same | 🟡 same |
| On a [Meron server](../server/README.md#chat) | ❌ | ❌ | 🟡 where its administrator turned chat on; on its web page, and in the desktop and Android apps, with notifications |

## Formatting

Marks become formatting when a message is sent, and are there again when it is
edited:

| Typed | Becomes |
|---|---|
| `**words**` | bold |
| `_words_` | italic |
| `~~words~~` | struck through |
| `\|\|words\|\|` | hidden until clicked |
| `` `words` `` | code |
| lines between two of ` ``` ` | a block of code |
| `[words](https://example.org)` | a link |
| lines that begin with `> ` | a quote |

Marks inside words, as in `snake_case`, are only characters. The parser is
`meron-core/src/chat/markup.rs`. A message with formatting that can't be typed
this way, such as bold inside a word, is edited as plain text and keeps its looks
where the words stay.

## Known limits

- Signal goes past the proxy set in Settings: libsignal-service makes its own
  HTTP client and gRPC channels, and has no way to give them one. It needs a
  change there.
- A smart folder that keeps a search lists only mail. Phones keep the chats that
  a board or smart folder has on desktop, but don't show them there.
- On Android, chats stay connected only while the app is open or live push is
  on, which the Chats page offers once. Otherwise a background sync, some 15
  minutes apart at best, finds what is new, and messages up to a day old are
  still announced then.
- On iOS, chats are connected only while the app is open, and new messages are
  not announced. What came meanwhile is fetched when the app is opened again.
- Meron's Telegram API ID is in `meron-core/src/chat/telegram/mod.rs`. A fork
  needs one of its own. `MERON_TELEGRAM_API_ID` and `MERON_TELEGRAM_API_HASH`,
  when both are set, replace it.
- Signal texts over 2,048 bytes can't be sent. The full text of a longer one
  that comes in is a `message.txt` attachment.
- Joining, leaving and other changes to a Matrix room aren't shown in its
  timeline. Only chats with one person can be created from Meron, not groups,
  and a space doesn't list the rooms in it that you haven't joined.
- Signal keeps what is pinned, archived and muted in encrypted records that hold
  more than Meron knows of. Changing one from here could lose the rest, so that
  is left to the phone. So is leaving a group.
- An account paused for long may have missed more than its service still sends.
  Signal keeps messages for a linked device for a limited time, and unlinks one
  that stays away for weeks. Telegram and Matrix history shows as a gap to load.
- Signal phone numbers can't be looked up: what does that needs BoringSSL, which
  clashes with the database's OpenSSL.
- A chat left from Meron goes from the list and from search. Its messages stay
  on this computer until the account is signed out, and show again on rejoining.
- Unread messages in threads count with the chat, so reading its main timeline
  in another Matrix app marks them read as well.
- A forwarded copy has no mentions, and in a Signal chat no quotes; links under
  other words are written out there. A message with several files becomes one
  message each. What Telegram says is not to be forwarded can't be.
- Two people of the same name in a Telegram or Signal group, neither with a
  username, can't both be mentioned in one message.
- In a Matrix room that notifies about mentions only, a mention added by an edit,
  or in a message whose key comes late, isn't announced.
- Pictures are fetched once a window shows whose they are. They are in the
  `files` folder of the account, as `picture.*`.
- A Matrix user who has another name or picture in each room has the last one
  seen in all of them.
- Meron never opens a link by itself to make a preview, as that would tell the
  page who is reading. In an encrypted Matrix room it doesn't ask the server
  either, which would tell it what was written.
- Matrix devices are verified against the account's own other devices. Other
  people can't be verified, nor devices by QR code, which takes a camera.
- A Matrix account without a recovery key and keys to verify with isn't given
  them. Without the recovery key or another verified device, encrypted messages
  from before signing in stay closed.
