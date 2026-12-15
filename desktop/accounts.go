package meron

import (
	"encoding/json"
	"errors"
	"strings"
)

func (a *App) accountAddPassword(payload map[string]any) (any, error) {
	var req AddPasswordAccountRequest
	if err := decode(payload, &req); err != nil {
		return nil, err
	}
	if !strings.Contains(req.Email, "@") {
		return nil, errors.New("invalid email")
	}
	if req.IMAPHost == "" || req.SMTPHost == "" {
		return nil, errors.New("server required")
	}
	_, passwordProvided := payload["password"]
	if req.Username == "" || (passwordProvided && req.Password == "") || (!passwordProvided && req.ID == "") {
		return nil, errors.New("credentials required")
	}
	if req.IMAPPort == 0 {
		req.IMAPPort = 993
	}
	if req.SMTPPort == 0 {
		req.SMTPPort = 465
	}
	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}
	id, _, err := a.accountSaveID(req.ID, req.Email)
	if err != nil {
		return nil, err
	}
	if !passwordProvided && id != strings.TrimSpace(req.ID) {
		return nil, errors.New("credentials required")
	}
	a.logf("account.addPassword: connecting account=%s imap=%s:%d smtp=%s:%d", id, req.IMAPHost, req.IMAPPort, req.SMTPHost, req.SMTPPort)
	legacyTLS := true
	if req.TLS != nil {
		legacyTLS = *req.TLS
	}
	var imapExplicitTLS *bool
	if req.StartTLS != nil {
		imapExplicitTLS = req.TLS
	}
	imapTLS, imapStartTLS := selectedTLSMode(legacyTLS, imapExplicitTLS, req.StartTLS, req.IMAPPort)
	smtpTLS, smtpStartTLS := selectedTLSMode(legacyTLS, req.SMTPTLS, req.SMTPStartTLS, req.SMTPPort)
	connect := map[string]any{
		"id":            id,
		"host":          req.IMAPHost,
		"port":          req.IMAPPort,
		"user":          req.Username,
		"tls":           imapTLS,
		"starttls":      imapStartTLS,
		"smtp_host":     req.SMTPHost,
		"smtp_port":     req.SMTPPort,
		"smtp_tls":      smtpTLS,
		"smtp_starttls": smtpStartTLS,
		"email":         req.Email,
		"display_name":  req.DisplayName,
		"sender_name":   req.SenderName,
		"provider":      "custom",
	}
	// Omission lets account.connect hydrate the existing keychain password.
	if passwordProvided {
		connect["password"] = req.Password
	}
	if pin := strings.TrimSpace(req.CertPin); pin != "" {
		connect["cert_pin"] = pin
	}
	if pin := strings.TrimSpace(req.SMTPCertPin); pin != "" {
		connect["smtp_cert_pin"] = pin
	}
	if _, err := a.sidecar.Call("account.connect", connect); err != nil {
		return nil, err
	}
	_, _ = a.sidecar.Call("watch.start", map[string]any{"account": id})

	account := Account{
		ID:                id,
		Email:             req.Email,
		DisplayName:       req.DisplayName,
		SenderName:        req.SenderName,
		Provider:          "custom",
		AuthType:          "password",
		IncludedInUnified: true,
		IMAPHost:          req.IMAPHost,
		IMAPPort:          req.IMAPPort,
		SMTPHost:          req.SMTPHost,
		SMTPPort:          req.SMTPPort,
		TLS:               imapTLS,
		StartTLS:          &imapStartTLS,
		SMTPTLS:           &smtpTLS,
		SMTPStartTLS:      &smtpStartTLS,
	}
	return map[string]any{"account": account}, nil
}

// Reuse an existing ID only for the same mailbox. A different sign-in or an
// edited email creates a separate account, without inheriting cached state.
// A reconnect also returns the account it replaces (nil for a new one).
func (a *App) accountSaveID(existingID, email string) (string, *Account, error) {
	existingID = strings.TrimSpace(existingID)
	result, err := a.accountList()
	if err != nil {
		return "", nil, err
	}
	accounts := result.(map[string]any)["accounts"].([]Account)
	if existingID != "" {
		found := false
		for i, account := range accounts {
			if account.ID == existingID {
				found = true
				if accountID(account.Email) == accountID(email) {
					return existingID, &accounts[i], nil
				}
				break
			}
		}
		if !found {
			return "", nil, errors.New("account to reconnect not found")
		}
	}
	id := accountID(email)
	for _, account := range accounts {
		if accountID(account.Email) == id || account.ID == id {
			return "", nil, errors.New("email belongs to an existing account; edit or reconnect that account instead")
		}
	}
	return id, nil, nil
}

func selectedTLSMode(legacyTLS bool, explicitTLS, explicitStartTLS *bool, port uint16) (bool, bool) {
	// A lone false STARTTLS flag does not identify the intended alternative;
	// retain legacy port inference unless its paired TLS flag is also present.
	if explicitTLS == nil && (explicitStartTLS == nil || !*explicitStartTLS) {
		return tlsMode(legacyTLS, port)
	}
	tls := legacyTLS
	if explicitTLS != nil {
		tls = *explicitTLS
	}
	starttls := explicitStartTLS != nil && *explicitStartTLS
	if starttls {
		tls = false
	}
	return tls, starttls
}

func (a *App) accountRemove(payload map[string]any) (any, error) {
	id, _ := payload["id"].(string)
	if a.mcp != nil {
		if err := a.mcp.removeAccount(id); err != nil {
			return nil, err
		}
	}
	// The unified DB is the single source of truth: the sidecar deletes the
	// account row and cascades its cached state (mail folders/messages or rss
	// subscriptions/items), plus the keychain secret.
	if a.sidecar != nil && a.sidecar.Started() {
		if _, err := a.sidecar.Call("account.remove", map[string]any{"id": id}); err != nil {
			// Removing local folders deletes the only copy of their mail; a
			// failure there (busy, file not deletable) must not read as done.
			if isLocalAccountID(id) {
				return nil, err
			}
			a.logf("account.remove: sidecar cleanup failed for %s: %v", id, err)
		}
	}
	return map[string]any{"ok": true}, nil
}

func (a *App) accountSetAvatar(payload map[string]any) (any, error) {
	id, _ := payload["id"].(string)
	if id == "" {
		id, _ = payload["account_id"].(string)
	}
	if id == "" {
		return nil, errors.New("account id required")
	}
	avatarURL, _ := payload["avatar_url"].(string)
	avatarURL = a.downloadAndSaveAvatar(id, avatarURL)
	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}
	if _, err := a.sidecar.Call("account.setAvatar", map[string]any{"account": id, "avatar_url": strings.TrimSpace(avatarURL)}); err != nil {
		return nil, err
	}
	a.logf("account.setAvatar: account=%s", id)
	return map[string]any{"ok": true}, nil
}

// accountList returns every account (mail + rss) from the sidecar's unified DB,
// the single source of truth.
func (a *App) accountList() (any, error) {
	if a.sidecar == nil || !a.sidecar.Started() {
		return map[string]any{"accounts": []Account{}}, nil
	}
	res, err := a.sidecar.Call("account.list", map[string]any{})
	if err != nil {
		return nil, err
	}
	return map[string]any{"accounts": decodeAccounts(res)}, nil
}

func decodeAccount(raw any) Account {
	obj, _ := raw.(map[string]any)
	return accountFromMap(obj["account"])
}

func decodeAccounts(raw any) []Account {
	obj, _ := raw.(map[string]any)
	list, _ := obj["accounts"].([]any)
	out := make([]Account, 0, len(list))
	for _, item := range list {
		out = append(out, accountFromMap(item))
	}
	return out
}

func accountFromMap(item any) Account {
	var acc Account
	data, _ := json.Marshal(item)
	_ = json.Unmarshal(data, &acc)
	return acc
}
