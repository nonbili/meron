# Mail rules

In Settings → Rules, choose the conditions, actions, and **When to run**.

## Conditions

Each condition is a row: pick what to look at (From, To, Subject, Body, Subject or body, Attachment name, Folder, Tag, Has attachment, Unread, Starred), whether it should or shouldn't match (**contains** / **doesn't contain**, **matches pattern** / **doesn't match pattern**, or **Yes** / **No**), and the value. From, To, Subject and Attachment name take several values separated by commas, any of which matches. With more than one row, **Match** chooses whether all conditions must hold or any one is enough. A rule with no conditions takes all mail. Tags are picked from those you have.

**matches pattern** reads the value as one regular expression, ignoring case, so its commas are part of it: `^order #\d{5}` matches a subject that starts with an order number. From is tried against the sender's name, their address, and both as `Name <address>`; To against each To and Cc addressee the same way; Attachment name against each attachment's filename. Patterns use [Rust's syntax](https://docs.rs/regex/latest/regex/#syntax), which has no lookaround or backreferences. A pattern that isn't valid can't be saved.

**Ignore accents** compares text without accents and diacritics, so `lodz` finds "Łódź" and `strasse` finds "Straße". It works with **contains** and with patterns.

**Skip quoted text**, on Body and Subject or body, checks only what the sender wrote: the earlier mail a reply quotes, and lines quoted with `>` where they answered inline, are left out. A forward keeps what it quotes, since that is what it passes on.

**Folder** matches mail in that folder. Rules for received mail run on mail that arrives in any folder this device syncs except Sent, Drafts, Trash and Junk, so a folder condition can pick out mail your provider files on its own, such as a mailing list folder. **Run on existing mail** also looks in the folders a rule's folder conditions name.

A rule that checks **Body** or **Subject or body** waits until the message is downloaded: sync downloads the bodies such rules are waiting on, so **Right away** means as soon as the body is in. Once a **Right away** rule checks the body, the other **Right away** rules for that account wait for it too, so they all still run together, in their order: the first to move a message decides where it goes, and two forwarding to one address send it once. A message whose body never downloads, or is encrypted mail that couldn't be opened, is never acted on, whether the row says contains or doesn't. **Run on existing mail** skips mail whose body isn't on this device yet, and says how much. Rules for mail you send can't check the body.

A rule saved before conditions were rows keeps any search it can't split into rows as one **Search** row, which works as the search box does on headers.

For newsletters from a shop except its receipts, add **From contains shop.example** and **Subject doesn't contain receipt**, matching all conditions.

## When to run

Every choice except **Right away** takes an amount in minutes, hours, or days:

- **Right away** runs as new mail arrives.
- **After it arrives** starts the wait when new mail is observed. Existing rules keep their immediate arrival behavior. The initial mailbox download does not count as new mail.
- **After it's read** starts the wait when this device observes an unread message becoming read, including changes synced from another client. Already-read mail on the initial download does not start a delay. Marking it unread before the deadline cancels the clock; reading it again starts a new one.
- **When it's older than** uses the email's date and includes older mail cached in the Inbox. Mail with an unknown date is skipped.

For one-time codes, match the sender or subject, choose **After it's read**, enter **5** minutes, and choose **Move to → Trash**. For automatic archiving after 30 days, choose **When it's older than**, enter **30** days, and choose **Move to → Archive**.

Rules are checked during mailbox sync, so actions can occur later than their deadline while the app is closed, offline, or waiting for its next sync. Event clocks survive restarts and envelope refreshes. Conditions and account scope are checked when the rule is due. Arrival and read rules only consider events that happen after the rule is created, re-enabled, has its account scope expanded, or has its trigger or delay changed. Expanding account scope starts a fresh event window for all accounts covered by that rule. Each delayed rule runs once per cached message. Nonmatches are cached until the conditions, event, or message state change. Read state, star, tag, attachment, and header changes invalidate cached checks so the next sync evaluates them again. Sent, Drafts, Trash, and Junk are excluded; mail you send has [rules of its own](#rules-for-mail-you-send).

## Rules for mail you send

Set **Run on** to **Mail I send** to act on your own mail instead of mail that arrives. The rule runs when a message you sent shows up in the account's Sent folder, whether you sent it from Meron or from another client. Use it to tag everything you send to a client, or to copy what you send to a project folder.

A rule for sent mail always runs right away, and can add tags, star, and copy. It can't move the message or mark it read: the copy stays in Sent. Mail already in Sent when the folder is first downloaded does not count as newly sent; use **Run on existing mail**, which for these rules looks through the cached Sent folder instead of the Inbox.

Rules for received mail never run on Sent, and rules for sent mail never run anywhere else.

## Local folders

On desktop, choose a folder under **Local Folders** for **Copy to** or **Move to**. Copy keeps the server original and also works for sent mail. Move verifies the copy on this computer before moving the server original to Trash. Once server Trash is emptied, the archived message is available on this computer and in any local folders backups you make.

## Changing and running rules

Editing or disabling a rule before it becomes due changes what will run. Once actions are queued, they use the existing retry mechanism. **Run on existing mail** applies the rule immediately to cached Inbox mail, and to the folders its folder conditions name, independently of its trigger and delay. AI assistants connected over [MCP](mcp.md#managing-mail-rules) can test a rule against existing mail without changing anything, and ask you to approve running it.
