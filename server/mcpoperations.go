package main

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"slices"
	"time"
)

// What an MCP client asks to send or delete is an operation: approved by the
// user on a page or app of theirs, unless they let the client act without
// asking, and then run once however often the client asks for it again under
// its request_id. Kept in memory for an hour: a restart of the gateway forgets
// them, those still waiting with them.

const (
	// mcpApprovalWait is how long an operation waits for its user.
	mcpApprovalWait = 5 * time.Minute
	// mcpOperationLife is how long the outcome of one is kept.
	mcpOperationLife = time.Hour
	// mcpRunWait is how long a request waits for the operation it had run
	// before it answers that it is running.
	mcpRunWait = 20 * time.Second
	// The most operations of one client waiting for approval, and of one user
	// kept at all.
	maxMCPPending    = 8
	maxMCPOperations = 64
)

const (
	mcpPending   = "pending_approval"
	mcpRunning   = "running"
	mcpCompleted = "completed"
	mcpFailed    = "failed"
	mcpDenied    = "denied"
	mcpExpired   = "expired"
	mcpCancelled = "cancelled"
)

type mcpOperation struct {
	id, user string
	client   mcpClient
	tool     string
	account  string
	// requestID is the client's name for it, and fingerprint what it asked,
	// so the same name isn't taken for something else.
	requestID, fingerprint string
	permission             mcpPermission
	created                time.Time
	// preview is what the user sees, and execute what approving it does;
	// both dropped once it no longer waits.
	preview any
	execute func(context.Context) (any, error)
	status  string
	result  any
	failure string
}

func (op *mcpOperation) expires() time.Time { return op.created.Add(mcpApprovalWait) }

// settle ends the operation's wait. Called with the MCP's lock held.
func (op *mcpOperation) settle(status string) {
	op.status, op.preview, op.execute = status, nil, nil
}

// response is what the client, and the page that resolves it, get. Called
// with the MCP's lock held.
func (op *mcpOperation) response() map[string]any {
	response := map[string]any{"operation_id": op.id, "status": op.status, "expires_at": op.expires().UTC()}
	if op.result != nil {
		response["result"] = op.result
	}
	if op.failure != "" {
		response["error"] = op.failure
	}
	return response
}

func randomID() string {
	id := make([]byte, 16)
	if _, err := rand.Read(id); err != nil {
		panic(err)
	}
	return hex.EncodeToString(id)
}

// mcpFingerprint identifies a tool's call by what it asks.
func mcpFingerprint(tool string, args any) string {
	encoded, _ := json.Marshal(args)
	sum := sha256.Sum256(append([]byte(tool+"\x00"), encoded...))
	return hex.EncodeToString(sum[:])
}

// expire ends operations nobody answered in time and forgets old ones, and
// reports whether any of user's stopped waiting. Called with m.mu held.
func (m *MCP) expire(user string) (changed bool) {
	now := time.Now()
	for id, op := range m.operations {
		if op.status == mcpPending && !now.Before(op.expires()) {
			op.settle(mcpExpired)
			changed = changed || op.user == user
		}
		if op.status != mcpRunning && now.Sub(op.created) > mcpOperationLife {
			delete(m.operations, id)
		}
	}
	return changed
}

// previous is the operation a client already asked for under requestID, if
// any; an error if that was another, or there is no room for one more.
// Called with m.mu held.
func (m *MCP) previous(user string, client mcpClient, requestID, fingerprint string) (*mcpOperation, error) {
	if len(requestID) < 1 || len(requestID) > 128 {
		return nil, userErrorf("request_id must contain 1–128 characters")
	}
	m.expire(user)
	all, waiting := 0, 0
	for _, op := range m.operations {
		if op.user != user {
			continue
		}
		all++
		if op.client.ID != client.ID {
			continue
		}
		if op.requestID == requestID {
			if op.fingerprint != fingerprint {
				return nil, userErrorf("request_id was already used with different arguments")
			}
			return op, nil
		}
		if op.status == mcpPending {
			waiting++
		}
	}
	if waiting >= maxMCPPending {
		return nil, userErrorf("have the user resolve pending approvals before requesting more")
	}
	if all >= maxMCPOperations {
		return nil, userErrorf("too many recent operations; try again later")
	}
	return nil, nil
}

// asked answers a request made before under the same requestID, if it was.
func (m *MCP) asked(user string, client mcpClient, requestID, fingerprint string) (map[string]any, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	op, err := m.previous(user, client, requestID, fingerprint)
	if op == nil || err != nil {
		return nil, err
	}
	return op.response(), nil
}

// startMCP takes up an operation: to wait for the user, or to run at once
// where they let the client act without asking.
func (s *Server) startMCP(op *mcpOperation) (map[string]any, error) {
	m := s.mcp
	m.mu.Lock()
	// Looked up again: the same request may have come twice at once, and
	// what the client may do changed while this was prepared.
	before, err := m.previous(op.user, op.client, op.requestID, op.fingerprint)
	if before != nil {
		defer m.mu.Unlock()
		return before.response(), nil
	}
	if err == nil {
		var allowed bool
		op.client, allowed = m.allowed(op)
		if !allowed {
			err = errMCPDenied
		}
	}
	if err != nil {
		m.mu.Unlock()
		return nil, err
	}
	op.id, op.created, op.status = randomID(), time.Now(), mcpPending
	m.operations[op.id] = op
	if op.permission.asks(op.client) {
		defer s.mcpChanged(op.user, "mcp.approvals")
		defer m.mu.Unlock()
		return op.response(), nil
	}
	run := s.beginMCP(op)
	m.mu.Unlock()
	return run(), nil
}

// allowed reports whether the operation's client may still do it, and the
// client as it is now. Called with m.mu held.
func (m *MCP) allowed(op *mcpOperation) (mcpClient, bool) {
	clients, err := m.clients(op.user)
	if err != nil {
		return op.client, false
	}
	i := slices.IndexFunc(clients, func(c mcpClient) bool { return c.ID == op.client.ID && c.Session == op.client.Session })
	if i < 0 {
		return op.client, false
	}
	return clients[i], op.permission.given(clients[i]) && clients[i].reads(op.account)
}

// beginMCP marks the operation as running, with m.mu held, and returns what
// runs it, to be called without: it waits a while for the outcome and answers
// what is known by then.
func (s *Server) beginMCP(op *mcpOperation) func() map[string]any {
	execute := op.execute
	op.settle(mcpRunning)
	return func() map[string]any {
		done := make(chan struct{})
		go func() {
			defer close(done)
			// Nobody hanging up stops it half done.
			result, err := execute(context.Background())
			s.mcp.mu.Lock()
			op.status, op.result = mcpCompleted, result
			if err != nil {
				op.status, op.result, op.failure = mcpFailed, nil, err.Error()
			}
			s.mcp.mu.Unlock()
			s.recordMCP(op.user, op.client, op.tool, op.account, err)
			// Failed, it may have gone through all the same.
			s.mcpMailChanged(op.user, op.account)
		}()
		select {
		case <-done:
		case <-time.After(mcpRunWait):
		}
		s.mcp.mu.Lock()
		defer s.mcp.mu.Unlock()
		return op.response()
	}
}

// mcpMailChanged has the user's open pages read again what a client changed.
func (s *Server) mcpMailChanged(user, account string) {
	line, _ := json.Marshal(map[string]any{
		"event":  "mail.synced",
		"detail": map[string]any{"account": account, "folders": true},
	})
	s.events.publish(user, line)
}

// cancelMCP takes back what a client whose access changed waits to have
// approved: the user decided on it as it was. Called with s.mcp.mu held.
func (s *Server) cancelMCP(user, client string) {
	changed := false
	for _, op := range s.mcp.operations {
		if op.user == user && op.client.ID == client && op.status == mcpPending {
			op.settle(mcpCancelled)
			changed = true
		}
	}
	if changed {
		s.mcpChanged(user, "mcp.approvals")
	}
}

// pending is what waits for user's approval, for their pages to ask them;
// changed is told if some stopped waiting unanswered.
func (m *MCP) pending(user string, changed func(user, event string)) any {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.expire(user) {
		changed(user, "mcp.approvals")
	}
	pending := []any{}
	for _, op := range m.operations {
		if op.user == user && op.status == mcpPending {
			pending = append(pending, map[string]any{
				"id": op.id, "client": op.client.Name, "account": op.account, "tool": op.tool,
				"status": op.status, "expires_at": op.expires().UTC(), "preview": op.preview,
			})
		}
	}
	return pending
}

// resolveMCP is the user's answer to an operation of a client of theirs.
func (s *Server) resolveMCP(user, id string, approve bool) (any, error) {
	m := s.mcp
	m.mu.Lock()
	changed := m.expire(user)
	op := m.operations[id]
	if op == nil || op.user != user {
		m.mu.Unlock()
		return nil, userErrorf("this request no longer waits")
	}
	run := func() map[string]any {
		m.mu.Lock()
		defer m.mu.Unlock()
		return op.response()
	}
	if op.status == mcpPending {
		changed = true
		if _, allowed := m.allowed(op); !approve {
			op.settle(mcpDenied)
		} else if !allowed {
			op.settle(mcpCancelled)
		} else {
			run = s.beginMCP(op)
		}
	}
	m.mu.Unlock()
	if changed {
		// Every other page of theirs drops the question.
		s.mcpChanged(user, "mcp.approvals")
	}
	return run(), nil
}
