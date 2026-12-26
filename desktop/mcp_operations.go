package meron

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"time"

	"github.com/google/uuid"
	wailsRuntime "meron/internal/desktopruntime"
)

type mcpPermission string

const (
	mcpRead              mcpPermission = "read"
	mcpDraft             mcpPermission = "draft"
	mcpOrganize          mcpPermission = "organize"
	mcpSend              mcpPermission = "send"
	mcpDelete            mcpPermission = "delete"
	mcpManageAccounts    mcpPermission = "manage_accounts"
	mcpManageSettings    mcpPermission = "manage_settings"
	mcpManageRules       mcpPermission = "manage_rules"
	mcpReadRules         mcpPermission = "read_rules"
	mcpReadSignatures    mcpPermission = "read_signatures"
	mcpReadAccounts      mcpPermission = "read_accounts"
	mcpReadSettings      mcpPermission = "read_settings"
	mcpReadConfiguration mcpPermission = "read_configuration"
	mcpCreateAccount     mcpPermission = "create_account"
	// Side rail images: accounts' need Manage accounts, boards' and views'
	// Manage settings, which the tool checks per item.
	mcpManageRail mcpPermission = "manage_rail"
)

func mcpPermitted(c mcpClient, p mcpPermission) bool {
	switch p {
	case mcpRead:
		return true
	case mcpDraft:
		return c.Drafts
	case mcpOrganize:
		return c.Organize
	case mcpSend:
		return c.Send
	case mcpDelete:
		return c.Delete
	case mcpReadSignatures:
		return c.Drafts || c.Send
	case mcpManageAccounts, mcpReadAccounts, mcpCreateAccount:
		return c.ManageAccounts
	case mcpReadConfiguration, mcpManageRail:
		return c.ManageAccounts || c.ManageSettings
	case mcpManageSettings, mcpReadSettings:
		return c.ManageSettings
	case mcpManageRules, mcpReadRules:
		return c.ManageRules
	}
	return false
}

type mcpOperation struct {
	ID          string    `json:"id"`
	ClientName  string    `json:"client"`
	Account     string    `json:"account"`
	Tool        string    `json:"tool"`
	Status      string    `json:"status"`
	ExpiresAt   time.Time `json:"expires_at"`
	Preview     any       `json:"preview,omitempty"`
	client      mcpClient
	permission  mcpPermission
	requestID   string
	fingerprint string
	created     time.Time
	execute     func() (any, error)
	result      any
	failure     string
}

func (op *mcpOperation) response() map[string]any {
	return map[string]any{"operation_id": op.ID, "status": op.Status, "expires_at": op.ExpiresAt, "result": op.result, "error": op.failure}
}

// Caller holds s.mu. Results remain available for one hour in this process;
// request IDs prevent network retries from repeating sends or deletions.
func (s *mcpService) previousOperation(c mcpClient, tool, requestID string, args any) (*mcpOperation, string, error) {
	if len(requestID) < 1 || len(requestID) > 128 {
		return nil, "", errors.New("request_id must contain 1–128 characters")
	}
	encoded, err := json.Marshal(args)
	if err != nil {
		return nil, "", err
	}
	hash := sha256.Sum256(encoded)
	fingerprint := hex.EncodeToString(hash[:])
	s.expireOperations()
	for _, op := range s.operations {
		if op.client.ID == c.ID && op.requestID == requestID {
			if op.Tool != tool || op.fingerprint != fingerprint {
				return nil, "", errors.New("request_id was already used with different arguments")
			}
			return op, fingerprint, nil
		}
	}
	pending := 0
	for _, op := range s.operations {
		if op.client.ID == c.ID && op.Status == "pending_approval" {
			pending++
		}
	}
	if pending >= 8 {
		return nil, "", errors.New("Resolve pending approvals before requesting more")
	}
	if len(s.operations) >= 64 {
		return nil, "", errors.New("Too many recent operations; try again later")
	}
	return nil, fingerprint, nil
}
func (s *mcpService) newOperation(c mcpClient, tool, account, requestID, fingerprint string, p mcpPermission, ask bool, preview any, execute func() (any, error)) any {
	if s.operations == nil {
		s.operations = map[string]*mcpOperation{}
	}
	op := &mcpOperation{ID: uuid.NewString(), ClientName: c.Name, Account: account, Tool: tool, Status: "pending_approval", ExpiresAt: time.Now().Add(5 * time.Minute), Preview: preview, client: c, permission: p, requestID: requestID, fingerprint: fingerprint, created: time.Now(), execute: execute}
	s.operations[op.ID] = op
	if ask {
		s.notifyApprovals()
	} else {
		s.executeOperation(op)
	}
	return op.response()
}

// An operation without an account, such as running a mail rule, rests on a
// device-wide grant alone.
func mcpOperationAllows(c mcpClient, op *mcpOperation) bool {
	if op.Account == "" {
		return mcpPermitted(c, op.permission)
	}
	return mcpAllows(c, op.Account)
}
func (s *mcpService) expireOperations() {
	now := time.Now()
	expired := false
	for id, op := range s.operations {
		if op.Status == "pending_approval" && !now.Before(op.ExpiresAt) {
			op.Status = "expired"
			op.execute = nil
			op.Preview = nil
			expired = true
		}
		if now.Sub(op.created) > time.Hour {
			delete(s.operations, id)
		}
	}
	if expired {
		s.notifyApprovals()
	}
}
func (s *mcpService) cancelPending() {
	cancelled := false
	for _, op := range s.operations {
		if op.Status == "pending_approval" {
			op.Status = "cancelled"
			op.execute = nil
			op.Preview = nil
			cancelled = true
		}
	}
	if cancelled {
		s.notifyApprovals()
	}
}
func (s *mcpService) pendingApprovals() any {
	s.expireOperations()
	pending := []*mcpOperation{}
	for _, op := range s.operations {
		if op.Status == "pending_approval" {
			pending = append(pending, op)
		}
	}
	// Return values detached from mutable backend state before releasing the lock.
	data, _ := json.Marshal(pending)
	var out any
	_ = json.Unmarshal(data, &out)
	return out
}
func (s *mcpService) resolveOperation(id string, approve bool) (any, error) {
	s.expireOperations()
	op := s.operations[id]
	if op == nil {
		return nil, errors.New("Request no longer exists")
	}
	if op.Status != "pending_approval" {
		return op.response(), nil
	}
	if !approve {
		op.Status = "denied"
		op.execute = nil
		op.Preview = nil
		s.notifyApprovals()
		return op.response(), nil
	}
	// No MCP tool exposes this method. The trusted Wails UI alone can approve.
	allowed := false
	for _, c := range s.config.Clients {
		if c.ID == op.client.ID && c.TokenHash == op.client.TokenHash && mcpOperationAllows(c, op) && mcpPermitted(c, op.permission) {
			allowed = true
			break
		}
	}
	if !s.config.Enabled || !allowed {
		op.Status = "cancelled"
		op.execute = nil
		op.Preview = nil
		s.notifyApprovals()
		return op.response(), nil
	}
	s.executeOperation(op)
	return op.response(), nil
}

// mcpOperationWait is how long a call waits for its operation before
// answering "running" and leaving the client to poll operation_status: well
// inside the HTTP server's WriteTimeout, which a slow SMTP send can outlast.
var mcpOperationWait = 20 * time.Second

// Caller holds s.mu. It is released while the operation runs, so a send that
// takes minutes doesn't hold up every other MCP request and the settings
// panel. The operation stays in s.operations as "running" meanwhile, so a
// retry with the same request_id finds it instead of running it again.
func (s *mcpService) executeOperation(op *mcpOperation) {
	op.Status = "running"
	execute := op.execute
	op.execute = nil
	done := make(chan struct{})
	go func() {
		defer close(done)
		result, err := execute()
		s.mu.Lock()
		defer s.mu.Unlock()
		op.result = result
		op.Preview = nil
		if err != nil {
			op.Status = "failed"
			op.failure = err.Error()
		} else {
			op.Status = "completed"
		}
		s.record(op.client, op.Tool, op.Account, err)
		s.notifyApprovals()
		// A failed transport can still mean the mutation landed; refresh either way.
		s.notifyMailChanged(op.Account)
	}()
	s.mu.Unlock()
	defer s.mu.Lock()
	select {
	case <-done:
	case <-time.After(mcpOperationWait):
	}
}

// The approval prompt and the settings panel listen for these instead of
// polling: an idle Meron should not be asking the backend anything at all.
func (s *mcpService) notifyApprovals() {
	if s.app != nil && s.app.ctx != nil {
		wailsRuntime.EventsEmit(s.app.ctx, "mcp.approvals")
	}
}
func (s *mcpService) notifyActivity() {
	if s.app != nil && s.app.ctx != nil {
		wailsRuntime.EventsEmit(s.app.ctx, "mcp.activity")
	}
}
func (s *mcpService) notifyMailChanged(account string) {
	if s.app.ctx != nil {
		wailsRuntime.EventsEmit(s.app.ctx, "mail.synced", map[string]any{"account": account, "folders": true})
	}
	// Mail an MCP client read, moved or deleted may still be announced on screen.
	s.app.requestNotificationReconcile()
}
