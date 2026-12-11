package meron

type Account struct {
	ID                string  `json:"id"`
	Email             string  `json:"email"`
	DisplayName       string  `json:"display_name"`
	SenderName        string  `json:"sender_name"`
	AvatarURL         string  `json:"avatar_url,omitempty"`
	Provider          string  `json:"provider"`
	AuthType          string  `json:"auth_type"`
	IMAPHost          string  `json:"imap_host"`
	IMAPPort          uint16  `json:"imap_port"`
	SMTPHost          string  `json:"smtp_host"`
	SMTPPort          uint16  `json:"smtp_port"`
	TLS               bool    `json:"tls"`
	StartTLS          bool    `json:"starttls"`
	SMTPTLS           bool    `json:"smtp_tls"`
	SMTPStartTLS      bool    `json:"smtp_starttls"`
	LoadRemoteImages  bool    `json:"load_remote_images"`
	ConversationHTML  bool    `json:"conversation_html"`
	SaveSentCopy      *bool   `json:"save_sent_copy"`
	InviteCalendar    *string `json:"invite_calendar"` // "" this device, nil the app-wide choice
	ChatWallpaper     any     `json:"chat_wallpaper,omitempty"`
	Color             string  `json:"color,omitempty"`
	IncludedInUnified bool    `json:"included_in_unified"`
	Muted             bool    `json:"muted"`
	Paused            bool    `json:"paused"`
	NeedsReconnect    bool    `json:"needs_reconnect,omitempty"`
	FromSync          bool    `json:"from_sync,omitempty"`
	FeedURL           string  `json:"feed_url,omitempty"`
	// RSS accounts' sync interval and the article limit their feeds follow
	// (0 keeps all), as the core reports them.
	RSSSyncIntervalMinutes int     `json:"rss_sync_interval_minutes,omitempty"`
	RSSRetentionLimit      int64   `json:"rss_retention_limit,omitempty"`
	AccessToken            string  `json:"access_token,omitempty"`
	RefreshToken           string  `json:"refresh_token,omitempty"`
	TokenExpiresAt         int64   `json:"token_expires_at,omitempty"`
	SortOrder              int     `json:"sort_order"`
	Aliases                []Alias `json:"aliases,omitempty"`
	// Signature is the per-account override ({mode, html}); absent means the
	// account follows the app-wide signature. Passed through untyped, like
	// Proxy and ChatWallpaper — the engine owns its shape and validates it.
	Signature any `json:"signature,omitempty"`
	// Proxy is passed through untyped: the engine owns its shape, and the
	// bridge has no reason to interpret it.
	Proxy any `json:"proxy,omitempty"`
	// CertPin and SMTPCertPin are the server certificates this account
	// accepted, if any, so a reconnect keeps them instead of re-asking.
	CertPin     string `json:"cert_pin,omitempty"`
	SMTPCertPin string `json:"smtp_cert_pin,omitempty"`
}

// Alias is a send-as identity for an account: an address the user owns plus an
// optional From display name (blank falls back to the account's sender name).
type Alias struct {
	Email string `json:"email"`
	Name  string `json:"name,omitempty"`
	// SendVia is the id of another account whose SMTP server sends mail from
	// this alias; the alias's own account keeps the drafts and the Sent copy.
	SendVia string `json:"send_via,omitempty"`
	// SMTP is the alias's own submission server, when it has one. Its password
	// stays in the secret store; only account.setAliasSmtp changes it.
	SMTP *AliasSMTP `json:"smtp,omitempty"`
}

type AliasSMTP struct {
	Host     string `json:"host"`
	Port     int    `json:"port"`
	Security string `json:"security,omitempty"`
	User     string `json:"user,omitempty"`
}

type Folder struct {
	ID        string `json:"id"`
	AccountID string `json:"account_id"`
	Name      string `json:"name"`
	Role      string `json:"role"`
	Delimiter string `json:"delimiter"`
	Unread    uint32 `json:"unread"`
	// The user opted this folder in to live sync and new-mail notifications.
	Notify bool `json:"notify"`
	// The role advertised by the server. Role can also be inferred from the folder name.
	SpecialUse string `json:"special_use,omitempty"`
}

type Message struct {
	ID         string `json:"id"`
	AccountID  string `json:"account_id"`
	FolderID   string `json:"folder_id"`
	FolderRole string `json:"folder_role,omitempty"`
	ThreadID   string `json:"thread_id"`
	FromName   string `json:"from_name"`
	FromAddr   string `json:"from_addr"`
	To         string `json:"to"`
	ReplyTo    string `json:"reply_to,omitempty"`
	Cc         string `json:"cc,omitempty"`
	Bcc        string `json:"bcc,omitempty"`
	MessageID  string `json:"message_id,omitempty"`
	References string `json:"references,omitempty"`
	Subject    string `json:"subject"`
	Preview    string `json:"preview"`
	Body       string `json:"body"`
	BodyHTML   string `json:"body_html,omitempty"`
	Date       int64  `json:"date"`
	// Outgoing is classified by the core (own address or Sent-folder
	// provenance), so alias-sent mail renders as sent-by-me even when the
	// alias isn't configured in meron.
	Outgoing    bool   `json:"outgoing,omitempty"`
	Unread      bool   `json:"unread"`
	UnreadCount uint32 `json:"unread_count,omitempty"`
	// MessageCount is every message in the thread, read or not; 0 when the
	// core did not group (raw message rows, RSS items).
	MessageCount   uint32   `json:"message_count,omitempty"`
	Starred        bool     `json:"starred"`
	Tags           []string `json:"tags,omitempty"`
	HasDraft       bool     `json:"has_draft,omitempty"`
	HasAttachments bool     `json:"has_attachments"`
	Attachments    any      `json:"attachments,omitempty"`
	// Invite is the calendar event the message carries (meron-core/src/calendar.rs).
	Invite any `json:"invite,omitempty"`
	// Reply carries the core's reply and reply-all recipients for this message
	// (see meron-core/src/reply.rs), so every client addresses a reply the same
	// way. Absent on thread cards, which have no recipient headers to work from.
	Reply            *MessageReply `json:"reply,omitempty"`
	OriginalThreadID string        `json:"original_thread_id,omitempty"`
	// RecipientOverflow is the count of additional recipients beyond the one shown
	// on an outbound thread card (for a "+N" hint); 0 for inbound/single-recipient.
	RecipientOverflow uint32 `json:"recipient_overflow,omitempty"`
	// Senders lists each distinct sender of a thread card with more than one,
	// oldest first; SendersTruncated marks senders left out after the first.
	Senders          []ThreadSender `json:"senders,omitempty"`
	SendersTruncated bool           `json:"senders_truncated,omitempty"`
	// Files lists a thread card's attachments in thread order, for the chips
	// under the row; only messages whose body is cached are known.
	Files []ThreadFile `json:"files,omitempty"`
	// Encrypted is a thread card's lock: the trust of its newest message's
	// signature ("verified", "known", "unconfirmed") when that message was
	// end-to-end encrypted, empty otherwise.
	Encrypted string `json:"encrypted,omitempty"`
	// Crypto is a message's OpenPGP state as the core shapes it for display
	// (meron-core openpgp::mime::view_json).
	Crypto any `json:"crypto,omitempty"`
}

// ThreadFile is one attachment named on a thread card.
type ThreadFile struct {
	Filename string `json:"filename"`
	Mime     string `json:"mime"`
}

// ThreadSender is one sender on a thread card: a short name, or Me for the
// account itself (the UI says "me").
type ThreadSender struct {
	Name string `json:"name"`
	Me   bool   `json:"me"`
}

type AddPasswordAccountRequest struct {
	ID           string `json:"id"`
	Email        string `json:"email"`
	DisplayName  string `json:"display_name"`
	SenderName   string `json:"sender_name"`
	IMAPHost     string `json:"imap_host"`
	IMAPPort     uint16 `json:"imap_port"`
	SMTPHost     string `json:"smtp_host"`
	SMTPPort     uint16 `json:"smtp_port"`
	Username     string `json:"username"`
	Password     string `json:"password"`
	TLS          *bool  `json:"tls"`
	StartTLS     *bool  `json:"starttls"`
	SMTPTLS      *bool  `json:"smtp_tls"`
	SMTPStartTLS *bool  `json:"smtp_starttls"`
	// Hex SHA-256 of the server certificates the user inspected and accepted,
	// for servers whose certificate cannot be validated normally (a local
	// bridge with a self-signed leaf). Empty for everything else, and separate
	// per server: the two can be different daemons.
	CertPin     string `json:"cert_pin"`
	SMTPCertPin string `json:"smtp_cert_pin"`
}

// AddOAuthRequest saves a Gmail or Outlook account. When AvatarURL is empty
// the provider's profile photo is fetched.
type AddOAuthRequest struct {
	ID           string `json:"id"`
	Email        string `json:"email"`
	DisplayName  string `json:"display_name"`
	SenderName   string `json:"sender_name"`
	AvatarURL    string `json:"avatar_url"`
	AccessToken  string `json:"access_token"`
	RefreshToken string `json:"refresh_token"`
	ExpiresIn    int64  `json:"expires_in"`
}

type FolderListRequest struct {
	AccountID string `json:"account_id"`
	Refresh   bool   `json:"refresh"`
}

type FolderCreateRequest struct {
	AccountID string `json:"account_id"`
	Name      string `json:"name"`
}

type FolderDeleteRequest struct {
	AccountID string `json:"account_id"`
	FolderID  string `json:"folder_id"`
}

type FolderRenameRequest struct {
	AccountID string `json:"account_id"`
	FolderID  string `json:"folder_id"`
	Name      string `json:"name"`
}

type FolderSetNotifyRequest struct {
	AccountID string `json:"account_id"`
	FolderID  string `json:"folder_id"`
	Enabled   bool   `json:"enabled"`
}

type ThreadListRequest struct {
	AccountID string `json:"account_id"`
	FolderID  string `json:"folder_id"`
	// Unified view only: the role each account answers from (its own Sent,
	// Archive, …). Ignored for a single account, which names a real folder.
	FolderRole string `json:"folder_role"`
	Query      string `json:"query"`
	// Scope restricts a search to "folder" (only the requested folder) or "all"
	// (every folder in the account outside Trash/Junk; default when empty).
	Scope  string `json:"scope"`
	Filter string `json:"filter"`
	// Attachments keeps only threads with attachments; it combines with Filter.
	Attachments  bool   `json:"attachments"`
	BeforeCursor string `json:"before_cursor"`
	Refresh      bool   `json:"refresh"`
	// Limit is the page size; a reload of a column the user has scrolled asks
	// for every row it already shows. Zero means the default page.
	Limit int `json:"limit"`
}

type AttachmentInput struct {
	Filename string `json:"filename"`
	Mime     string `json:"mime"`
	Data     string `json:"data"` // base64 encoded, when there is no key
	// Key names the file in the media folder (composer_media.go).
	Key      string `json:"key,omitempty"`
	InlineID string `json:"inline_id"`
}

type SendMailRequest struct {
	AccountID  string `json:"account_id"`
	To         string `json:"to"`
	Cc         string `json:"cc"`
	Bcc        string `json:"bcc"`
	Subject    string `json:"subject"`
	Body       string `json:"body"`
	Html       string `json:"html"`
	InReplyTo  string `json:"in_reply_to"`
	References string `json:"references"`
	ReplyTo    string `json:"reply_to"`
	From       string `json:"from"`
	DraftID    string `json:"draft_id"`
	// PreviousDraftID: the provisional id the draft was saved under so far.
	PreviousDraftID string `json:"previous_draft_id,omitempty"`
	// SentPreview: the conversation's preview of a message being sent, which
	// keeps showing its files until the server's copy replaces it.
	SentPreview string            `json:"sent_preview,omitempty"`
	MessageID   string            `json:"message_id"`
	Attachments []AttachmentInput `json:"attachments"`
	// End-to-end encrypt (PGP/MIME). The core refuses rather than sending
	// unencrypted when a recipient has no key.
	Encrypt bool `json:"encrypt"`
	// Plain: the composer chose no encryption. Without it, a reply to encrypted
	// mail is encrypted by the core whatever Encrypt says.
	Plain bool `json:"plain"`
	// Sign: the composer's sign switch for a message that isn't encrypted.
	// Nil leaves it to the account's "Sign unencrypted mail" default.
	// On a draft it is only recorded, so the reopened draft keeps the choice.
	Sign *bool `json:"sign,omitempty"`
}

type ExchangedProfile struct {
	Email        string `json:"email"`
	DisplayName  string `json:"display_name"`
	AvatarURL    string `json:"avatar_url"`
	AccessToken  string `json:"access_token"`
	RefreshToken string `json:"refresh_token"`
	ExpiresIn    int64  `json:"expires_in"`
	// Scope is what the token covers, space-separated (Google only).
	Scope string `json:"scope"`
}

type ImapThreadIDs struct {
	Account   string
	Folder    string
	ThreadKey string
	UID       uint32
}
