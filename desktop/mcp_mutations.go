package meron

import (
	"errors"
	"fmt"
	"net/mail"
	"strings"
	"unicode"

	"github.com/google/uuid"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

type mcpOrganizeArgs struct {
	AccountID      string   `json:"account_id"`
	FolderID       string   `json:"folder_id" jsonschema:"Exact folder_id of the selected messages"`
	UIDs           []uint32 `json:"uids" jsonschema:"1–1000 message UIDs in this account and folder. The UID is the final numeric component of each message id from read_thread."`
	Action         string   `json:"action" jsonschema:"One of mark_read, mark_unread, star, unstar, archive, trash, move"`
	TargetFolderID string   `json:"target_folder_id,omitempty" jsonschema:"Required for move; within the same account"`
}
type mcpTagArgs struct {
	AccountID string   `json:"account_id"`
	FolderID  string   `json:"folder_id" jsonschema:"Exact folder_id of the selected messages"`
	UIDs      []uint32 `json:"uids" jsonschema:"1–1000 message UIDs in this account and folder. The UID is the final numeric component of each message id from read_thread."`
	Add       []string `json:"add,omitempty" jsonschema:"Tags to add: short text of letters, numbers, dots, dashes and underscores. Case is ignored."`
	Remove    []string `json:"remove,omitempty" jsonschema:"Tags to remove"`
}
type mcpCreateFolderArgs struct {
	AccountID string `json:"account_id"`
	Name      string `json:"name" jsonschema:"Full name of the folder. To nest it, give the whole path with the account's delimiter from list_folders, such as Work/Invoices."`
}
type mcpSendArgs struct {
	mcpMessageArgs
	Body      string `json:"body" jsonschema:"Plain text body"`
	RequestID string `json:"request_id" jsonschema:"Unique ID for this operation. Reuse it unchanged for retries; retained for one hour while Meron stays running."`
}
type mcpDeleteArgs struct {
	AccountID string   `json:"account_id"`
	FolderID  string   `json:"folder_id"`
	UIDs      []uint32 `json:"uids" jsonschema:"Exact message UIDs to delete, 1–1000. The UID is the final numeric component of each message id from read_thread."`
	RequestID string   `json:"request_id"`
}
type mcpEmptyTrashArgs struct {
	AccountID string `json:"account_id"`
	FolderID  string `json:"folder_id" jsonschema:"The actual Trash folder ID returned by list_folders"`
	RequestID string `json:"request_id"`
}
type mcpOperationArgs struct {
	OperationID string `json:"operation_id"`
}

func validateMCPSelection(account, folder string, uids []uint32, empty bool) error {
	if account == "" || account == "unified" || isRSSAccountID(account) {
		return errors.New("A mail account is required")
	}
	if strings.TrimSpace(folder) == "" || len(folder) > 1024 || strings.ContainsAny(folder, "\r\n\x00") {
		return errors.New("A valid folder_id is required")
	}
	if empty {
		return nil
	}
	if len(uids) == 0 || len(uids) > 1000 {
		return errors.New("Select 1–1000 message UIDs")
	}
	seen := map[uint32]bool{}
	for _, uid := range uids {
		if uid == 0 || seen[uid] {
			return errors.New("Invalid or duplicate UID")
		}
		seen[uid] = true
	}
	return nil
}

// replyEncrypted says whether a send answers encrypted mail, which the core
// then sends encrypted whatever the tool asked. Shown in the
// approval preview only; the core enforces it, so a failed lookup shows nothing.
func (s *mcpService) replyEncrypted(account, inReplyTo string) bool {
	if strings.TrimSpace(inReplyTo) == "" {
		return false
	}
	res, err := s.coreCall("pgp.reply.encrypted", map[string]any{"account": account, "in_reply_to": inReplyTo})
	if err != nil {
		return false
	}
	m, _ := res.(map[string]any)
	encrypted, _ := m["encrypted"].(bool)
	return encrypted
}

func (s *mcpService) coreCall(method string, args any) (any, error) {
	if s.app.sidecar == nil || !s.app.sidecar.Started() {
		return nil, s.app.engineUnavailable()
	}
	return s.app.sidecar.Call(method, args)
}
func (s *mcpService) registerMutationTools(server *mcp.Server, c mcpClient) {
	// Kept available after a permission is removed so the client can learn the
	// outcome of its own earlier request without reissuing the mutation.
	mcpRegister(s, server, c, "operation_status", "Check an operation returned by send_message, delete_permanently, empty_trash or run_rule. pending_approval and running are not success; poll again. Approval can only happen inside Meron. Do not retry a failed send with a new request_id without checking Sent: a network failure can leave its outcome uncertain.", mcpRead, func(mcpOperationArgs) string { return "" }, func(a mcpOperationArgs, grant mcpClient) (any, error) {
		s.expireOperations()
		op := s.operations[a.OperationID]
		if op == nil || op.client.ID != grant.ID || op.client.TokenHash != grant.TokenHash || (op.Account != "" && !mcpAllows(grant, op.Account)) {
			return nil, errors.New("Operation not found")
		}
		return op.response(), nil
	})
	if c.Organize {
		mcpRegister(s, server, c, "organize_messages", "Mark selected mail messages read/unread, star/unstar, archive, move to trash or move to another folder in the same account. Trash always moves; it never permanently deletes, including from Drafts. Moving requires IMAP MOVE or UIDPLUS.", mcpOrganize, func(a mcpOrganizeArgs) string { return a.AccountID }, func(a mcpOrganizeArgs, _ mcpClient) (any, error) {
			if err := validateMCPSelection(a.AccountID, a.FolderID, a.UIDs, false); err != nil {
				return nil, err
			}
			switch a.Action {
			case "mark_read", "mark_unread", "star", "unstar", "archive", "trash", "move":
			default:
				return nil, errors.New("Unknown organization action")
			}
			if a.Action == "move" && (strings.TrimSpace(a.TargetFolderID) == "" || strings.ContainsAny(a.TargetFolderID, "\r\n\x00")) {
				return nil, errors.New("A target folder is required")
			}
			result, err := s.coreCall("mcp.organize", map[string]any{"account": a.AccountID, "folder": a.FolderID, "uids": a.UIDs, "action": a.Action, "target_folder": a.TargetFolderID})
			s.notifyMailChanged(a.AccountID)
			return result, err
		})
	}
	if c.Organize {
		mcpRegister(s, server, c, "tag_messages", "Add or remove tags on selected mail messages, in every folder holding a copy. Tagging never moves mail and is safe to undo, so prefer it to moving when sorting. Saved locally at once and synced to the server as IMAP keywords where it supports them. Returns the tags the messages now carry. Find tagged mail with the tag:name query of search_messages.", mcpOrganize, func(a mcpTagArgs) string { return a.AccountID }, func(a mcpTagArgs, _ mcpClient) (any, error) {
			if err := validateMCPSelection(a.AccountID, a.FolderID, a.UIDs, false); err != nil {
				return nil, err
			}
			if len(a.Add)+len(a.Remove) == 0 {
				return nil, errors.New("Name a tag to add or remove")
			}
			if len(a.Add)+len(a.Remove) > 50 {
				return nil, errors.New("Change at most 50 tags at once")
			}
			if a.Add == nil {
				a.Add = []string{}
			}
			if a.Remove == nil {
				a.Remove = []string{}
			}
			result, err := s.coreCall("messages.setTags", map[string]any{"account": a.AccountID, "folder": a.FolderID, "uids": a.UIDs, "add": a.Add, "remove": a.Remove})
			s.notifyMailChanged(a.AccountID)
			return result, err
		})
	}
	if c.Organize {
		mcpRegister(s, server, c, "create_folder", "Create a folder in a mail account, to move messages into with organize_messages. On Gmail this creates a label. Returns the new folder, whose id is the target_folder_id for a move. Fails if the folder exists. Check list_folders first; renaming and deleting folders is done in Meron.", mcpOrganize, func(a mcpCreateFolderArgs) string { return a.AccountID }, func(a mcpCreateFolderArgs, _ mcpClient) (any, error) {
			if a.AccountID == "" || a.AccountID == "unified" || isRSSAccountID(a.AccountID) || isLocalAccountID(a.AccountID) {
				return nil, errors.New("A mail account is required")
			}
			name := strings.TrimSpace(a.Name)
			if name == "" || len(name) > 1024 || strings.ContainsFunc(name, unicode.IsControl) {
				return nil, errors.New("A valid folder name is required")
			}
			if s.app.sidecar == nil || !s.app.sidecar.Started() {
				return nil, s.app.engineUnavailable()
			}
			result, err := s.app.coreCommand("mail.folderCreate", map[string]any{"account_id": a.AccountID, "name": name})
			s.notifyMailChanged(a.AccountID)
			return result, err
		})
	}
	if c.Send {
		mcpRegister(s, server, c, "send_message", "Send a plain text email, reply or forward. Usually returns pending_approval for review inside Meron; poll operation_status until completed. Sending is separate from draft permission. Reuse request_id unchanged for retries. No attachments.", mcpSend, func(a mcpSendArgs) string { return a.AccountID }, func(a mcpSendArgs, grant mcpClient) (any, error) {
			if a.AccountID == "" || isRSSAccountID(a.AccountID) {
				return nil, errors.New("A mail account is required")
			}
			if len(a.Body) > 128*1024 {
				return nil, errors.New("Message body exceeds 128 KiB")
			}
			for _, header := range []string{a.To, a.Cc, a.Bcc, a.Subject, a.InReplyTo, a.References} {
				if len(header) > 8192 || strings.ContainsAny(header, "\r\n\x00") {
					return nil, errors.New("Invalid message header")
				}
			}
			if strings.TrimSpace(a.To) == "" {
				return nil, errors.New("At least one To recipient is required")
			}
			if err := mcpValidateThreading(a.InReplyTo, a.References); err != nil {
				return nil, err
			}
			for _, addresses := range []string{a.To, a.Cc, a.Bcc} {
				if addresses != "" {
					if _, err := mail.ParseAddressList(addresses); err != nil {
						return nil, errors.New("Invalid recipient address")
					}
				}
			}
			previous, fingerprint, err := s.previousOperation(grant, "send_message", a.RequestID, a)
			if err != nil {
				return nil, err
			}
			if previous != nil {
				return previous.response(), nil
			}
			from, err := s.mcpSender(a.AccountID, a.From)
			if err != nil {
				return nil, err
			}
			// What is approved is what is sent, the signature included, whatever
			// becomes of the signature meanwhile.
			composed := map[string]any{}
			if err := s.mcpCompose(composed, a.AccountID, a.Body, "", a.Signature); err != nil {
				return nil, err
			}
			body := composed["body"]
			messageID := fmt.Sprintf("<%s@meron.local>", uuid.NewString())
			preview := map[string]any{"kind": "send", "from": from, "to": a.To, "cc": a.Cc, "bcc": a.Bcc, "subject": a.Subject, "body": body, "in_reply_to": a.InReplyTo, "references": a.References, "encrypted": s.replyEncrypted(a.AccountID, a.InReplyTo)}
			return s.newOperation(grant, "send_message", a.AccountID, a.RequestID, fingerprint, mcpSend, !grant.SendWithoutConfirmation, preview, func() (any, error) {
				message := map[string]any{"account_id": a.AccountID, "to": a.To, "cc": a.Cc, "bcc": a.Bcc, "subject": a.Subject, "body": body, "in_reply_to": a.InReplyTo, "references": a.References, "message_id": messageID}
				if from != "" {
					message["from"] = from
				}
				return s.app.mailSend(message)
			}), nil
		})
	}
	if c.Delete {
		mcpRegister(s, server, c, "delete_permanently", "Permanently delete the exact selected messages, skipping Trash. Usually returns pending_approval; poll operation_status. Preview is fetched from the server. Requires IMAP UIDPLUS. Reuse request_id unchanged for retries.", mcpDelete, func(a mcpDeleteArgs) string { return a.AccountID }, func(a mcpDeleteArgs, grant mcpClient) (any, error) {
			return s.prepareDelete(grant, "delete_permanently", a.AccountID, a.FolderID, a.UIDs, a.RequestID, false, a)
		})
		mcpRegister(s, server, c, "empty_trash", "Snapshot and permanently delete messages currently in Trash (maximum 1000). New arrivals after the snapshot are excluded. Usually returns pending_approval; poll operation_status. Requires IMAP UIDPLUS. Reuse request_id unchanged for retries.", mcpDelete, func(a mcpEmptyTrashArgs) string { return a.AccountID }, func(a mcpEmptyTrashArgs, grant mcpClient) (any, error) {
			return s.prepareDelete(grant, "empty_trash", a.AccountID, a.FolderID, nil, a.RequestID, true, a)
		})
	}
}
func (s *mcpService) prepareDelete(c mcpClient, tool, account, folder string, uids []uint32, requestID string, empty bool, args any) (any, error) {
	if err := validateMCPSelection(account, folder, uids, empty); err != nil {
		return nil, err
	}
	previous, fingerprint, err := s.previousOperation(c, tool, requestID, args)
	if err != nil {
		return nil, err
	}
	if previous != nil {
		return previous.response(), nil
	}
	if uids == nil {
		uids = []uint32{}
	}
	snapshot, err := s.coreCall("mcp.prepareDelete", map[string]any{"account": account, "folder": folder, "uids": uids, "empty_trash": empty})
	if err != nil {
		return nil, err
	}
	preview := map[string]any{"kind": "delete", "selection": snapshot}
	return s.newOperation(c, tool, account, requestID, fingerprint, mcpDelete, !c.DeleteWithoutConfirmation, preview, func() (any, error) { return s.coreCall("mcp.delete", snapshot) }), nil
}
