package main

import (
	"context"
	"crypto/aes"
	"crypto/cipher"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"
	"unicode"

	"github.com/coreos/go-oidc/v3/oidc"
	"golang.org/x/oauth2"
)

// With MERON_SERVER_SIGNIN=oidc, users sign in at an OpenID Connect provider
// the administrator names (the authorization code flow, with PKCE), and the
// gateway never sees a password. Whoever the provider signs in is a user,
// made on their first sign-in and known from then on by the provider's
// issuer and its subject for them: never by their address, which may change
// or pass to someone else. As with the gateway's own users, every mailbox is
// one they add.
//
// With no password to seal their vault under, each has a random vault key,
// kept in their record sealed under the master key: whoever holds the data
// and the master key can open these vaults, as they can the secrets kept for
// background work.

// OIDCConfig is the provider users sign in at.
type OIDCConfig struct {
	// Issuer is the provider's issuer URL, exactly as it names itself.
	Issuer   string
	ClientID string
	// ClientSecret is empty for a public client.
	ClientSecret string
	// PublicURL is the gateway's own address, as browsers reach it, with no
	// path: the provider sends them back to oidcCallbackPath on it.
	PublicURL string
}

const (
	oidcStartPath    = "/sign-in/oidc"
	oidcCallbackPath = "/sign-in/oidc/callback"
	// oidcFlowCookie holds a sign-in under way, for the callback to finish.
	oidcFlowCookie = "meron_oidc"
	oidcFlowLife   = 10 * time.Minute
	// oidcTimeout bounds each request to the provider.
	oidcTimeout = 15 * time.Second
	// oidcRetry is how soon a provider that didn't answer is asked again.
	oidcRetry = 5 * time.Second
)

func oidcConfigFromEnv(getenv func(string) string) (OIDCConfig, error) {
	cfg := OIDCConfig{
		Issuer:       getenv("MERON_SERVER_OIDC_ISSUER"),
		ClientID:     getenv("MERON_SERVER_OIDC_CLIENT_ID"),
		ClientSecret: getenv("MERON_SERVER_OIDC_CLIENT_SECRET"),
		PublicURL:    strings.TrimSuffix(getenv("MERON_SERVER_PUBLIC_URL"), "/"),
	}
	if cfg.ClientID == "" {
		return cfg, errors.New("MERON_SERVER_OIDC_CLIENT_ID is required with MERON_SERVER_SIGNIN=oidc")
	}
	insecure := getenv("MERON_SERVER_INSECURE_COOKIES") == "1"
	for _, setting := range []struct{ name, value string }{
		{"MERON_SERVER_OIDC_ISSUER", cfg.Issuer}, {"MERON_SERVER_PUBLIC_URL", cfg.PublicURL},
	} {
		u, err := url.Parse(setting.value)
		if err != nil || u.Host == "" || u.User != nil || u.RawQuery != "" || u.Fragment != "" ||
			(u.Scheme != "https" && (u.Scheme != "http" || !insecure)) {
			return cfg, fmt.Errorf("%s: %q, want an https: URL (http: only with MERON_SERVER_INSECURE_COOKIES=1)", setting.name, setting.value)
		}
		if setting.name == "MERON_SERVER_PUBLIC_URL" && u.Path != "" {
			return cfg, fmt.Errorf("%s: %q, want no path", setting.name, setting.value)
		}
	}
	return cfg, nil
}

// OIDCLogin is how a user who signs in at a provider is known.
type OIDCLogin struct {
	Issuer  string `json:"issuer"`
	Subject string `json:"subject"`
	// Name is their address or user name as the provider last gave it, to
	// show only.
	Name string `json:"name"`
	// VaultKey is the key of their vault, sealed under the master key
	// (Keys.wrapVaultKey).
	VaultKey []byte `json:"vault_key"`
}

func (u *Users) oidcIndex(issuer, subject string) string {
	return filepath.Join(u.data, "signins", u.keys.signInKey("oidc:"+issuer+"\x00"+subject))
}

// signInOIDC returns the user whom issuer calls subject, creating them on
// their first sign-in. name is what to show for them.
func (u *Users) signInOIDC(issuer, subject, name string) (*User, error) {
	if subject == "" {
		return nil, errors.New("the provider named no subject")
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	index := u.oidcIndex(issuer, subject)
	raw, err := os.ReadFile(index)
	if err == nil {
		user, err := u.loadOIDC(strings.TrimSpace(string(raw)))
		if err != nil {
			return nil, err
		}
		if user.OIDC.Issuer != issuer || user.OIDC.Subject != subject {
			return nil, errors.New("user record: of another sign-in")
		}
		if user.OIDC.Name != name {
			user.OIDC.Name = name
			if err := u.save(user); err != nil {
				return nil, err
			}
		}
		return user, nil
	}
	if !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	random := make([]byte, 16+32)
	if _, err := rand.Read(random); err != nil {
		return nil, err
	}
	id := hex.EncodeToString(random[:16])
	wrapped, err := u.keys.wrapVaultKey(random[16:], id)
	if err != nil {
		return nil, err
	}
	user := &User{
		ID:       id,
		Created:  u.now().UTC(),
		Accounts: []MailAccount{},
		OIDC:     &OIDCLogin{Issuer: issuer, Subject: subject, Name: name, VaultKey: wrapped},
	}
	if err := u.save(user); err != nil {
		return nil, err
	}
	if err := writeFileAtomic(index, []byte(id+"\n")); err != nil {
		return nil, err
	}
	return user, nil
}

// loadOIDC is the record of the user id, who signs in at a provider. Called
// with u.mu held.
func (u *Users) loadOIDC(id string) (*User, error) {
	if !validUserID.MatchString(id) {
		return nil, errors.New("sign-in index: bad user id")
	}
	user, err := u.load(id)
	if err != nil {
		return nil, err
	}
	if user.OIDC == nil {
		return nil, errors.New("user record: not of a user who signs in at a provider")
	}
	return user, nil
}

// findOIDC returns the user id, for a session of theirs brought back, or
// errNoUser if signing in at issuer doesn't lead to them (any more).
func (u *Users) findOIDC(issuer, id string) (*User, error) {
	if !validUserID.MatchString(id) {
		return nil, errNoUser
	}
	u.mu.Lock()
	defer u.mu.Unlock()
	user, err := u.load(id)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, errNoUser
	}
	if err != nil {
		return nil, err
	}
	if user.OIDC == nil || user.OIDC.Issuer != issuer {
		return nil, errNoUser
	}
	raw, err := os.ReadFile(u.oidcIndex(issuer, user.OIDC.Subject))
	if errors.Is(err, fs.ErrNotExist) {
		return nil, errNoUser
	}
	if err != nil {
		return nil, err
	}
	if strings.TrimSpace(string(raw)) != id {
		return nil, errNoUser
	}
	return user, nil
}

// derivedAEAD seals under a key for purpose alone, derived from the master
// key.
func (k *Keys) derivedAEAD(purpose string) (cipher.AEAD, error) {
	mac := hmac.New(sha256.New, k.master)
	mac.Write([]byte(purpose))
	block, err := aes.NewCipher(mac.Sum(nil))
	if err != nil {
		return nil, err
	}
	return cipher.NewGCM(block)
}

// wrapVaultKey seals user's vault key, for their record. It and
// unwrapVaultKey are all that says what vault keys are sealed under.
func (k *Keys) wrapVaultKey(key []byte, user string) ([]byte, error) {
	aead, err := k.derivedAEAD("meron-vault-wrap")
	if err != nil {
		return nil, err
	}
	return sealAEAD(aead, key, []byte(user))
}

func (k *Keys) unwrapVaultKey(wrapped []byte, user string) ([]byte, error) {
	aead, err := k.derivedAEAD("meron-vault-wrap")
	if err != nil {
		return nil, err
	}
	key, err := openAEAD(aead, wrapped, []byte(user))
	if err != nil {
		return nil, fmt.Errorf("vault key: %w", err)
	}
	return key, nil
}

// keptVaultKey is the vault key kept in user's record, or nil for a user
// whose password theirs is derived from.
func (u *Users) keptVaultKey(user string) ([]byte, error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	record, err := u.load(user)
	if err != nil {
		return nil, err
	}
	if record.OIDC == nil {
		return nil, nil
	}
	return u.keys.unwrapVaultKey(record.OIDC.VaultKey, user)
}

// oidcProvider is the provider, asked for its endpoints and keys on the
// first sign-in rather than as the gateway starts, which may be before it.
type oidcProvider struct {
	cfg    OIDCConfig
	client *http.Client

	mu       sync.Mutex
	provider *oidc.Provider
	failed   error
	failedAt time.Time
}

func newOIDCProvider(cfg OIDCConfig) *oidcProvider {
	return &oidcProvider{cfg: cfg, client: &http.Client{Timeout: oidcTimeout}}
}

// discover returns the provider and the gateway's client at it.
func (p *oidcProvider) discover() (*oidc.Provider, *oauth2.Config, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.provider == nil {
		if p.failed != nil && time.Since(p.failedAt) < oidcRetry {
			return nil, nil, p.failed
		}
		// Not a request's context: the provider keeps it to fetch new keys.
		provider, err := oidc.NewProvider(oidc.ClientContext(context.Background(), p.client), p.cfg.Issuer)
		if err != nil {
			p.failed, p.failedAt = err, time.Now()
			return nil, nil, err
		}
		p.provider, p.failed = provider, nil
	}
	endpoint := p.provider.Endpoint()
	// Said rather than tried out: a try that fails may use up the code.
	endpoint.AuthStyle = oauth2.AuthStyleInHeader
	var methods struct {
		Supported []string `json:"token_endpoint_auth_methods_supported"`
	}
	if err := p.provider.Claims(&methods); err != nil {
		return nil, nil, err
	}
	if p.cfg.ClientSecret == "" ||
		(len(methods.Supported) > 0 && !slices.Contains(methods.Supported, "client_secret_basic")) {
		endpoint.AuthStyle = oauth2.AuthStyleInParams
	}
	return p.provider, &oauth2.Config{
		ClientID:     p.cfg.ClientID,
		ClientSecret: p.cfg.ClientSecret,
		Endpoint:     endpoint,
		RedirectURL:  p.cfg.PublicURL + oidcCallbackPath,
		Scopes:       []string{oidc.ScopeOpenID, "email", "profile"},
	}, nil
}

// identity is who a provider signed in.
type identity struct {
	subject, name string
}

// finish swaps the code the provider sent for who signed in.
func (p *oidcProvider) finish(ctx context.Context, code string, flow oidcFlow) (identity, error) {
	provider, client, err := p.discover()
	if err != nil {
		return identity{}, err
	}
	ctx = oidc.ClientContext(ctx, p.client)
	token, err := client.Exchange(ctx, code, oauth2.VerifierOption(flow.Verifier))
	if err != nil {
		return identity{}, err
	}
	raw, ok := token.Extra("id_token").(string)
	if !ok {
		return identity{}, errors.New("the provider gave no ID token")
	}
	// Checks its signature, issuer, audience and expiry.
	idToken, err := provider.Verifier(&oidc.Config{ClientID: p.cfg.ClientID}).Verify(ctx, raw)
	if err != nil {
		return identity{}, err
	}
	if idToken.Nonce == "" || !hmac.Equal([]byte(idToken.Nonce), []byte(flow.Nonce)) {
		return identity{}, errors.New("the ID token is of another sign-in")
	}
	var claims struct {
		Email    string `json:"email"`
		Username string `json:"preferred_username"`
	}
	if err := idToken.Claims(&claims); err != nil {
		return identity{}, err
	}
	who := identity{subject: idToken.Subject, name: "user"}
	for _, name := range []string{claims.Email, claims.Username, idToken.Subject} {
		// It is shown on the administrator's terminal too.
		if name != "" && len(name) <= 320 && !strings.ContainsFunc(name, unicode.IsControl) {
			who.name = name
			break
		}
	}
	return who, nil
}

// oidcFlow is a sign-in under way: kept by the browser that started it, in a
// sealed cookie, so only that browser can finish it.
type oidcFlow struct {
	State    string `json:"state"`
	Nonce    string `json:"nonce"`
	Verifier string `json:"verifier"`
	Expires  int64  `json:"expires"`
	// App is set where an app signs in, not the browser (oidcapp.go).
	App *appSignIn `json:"app,omitempty"`
}

func (k *Keys) sealFlow(flow oidcFlow) (string, error) {
	plain, err := json.Marshal(flow)
	if err != nil {
		return "", err
	}
	aead, err := k.derivedAEAD("meron-oidc-flow")
	if err != nil {
		return "", err
	}
	sealed, err := sealAEAD(aead, plain, nil)
	if err != nil {
		return "", err
	}
	return base64.RawURLEncoding.EncodeToString(sealed), nil
}

// openFlow is the sign-in value holds, if it is one still good at now.
func (k *Keys) openFlow(value string, now time.Time) (oidcFlow, bool) {
	var flow oidcFlow
	sealed, err := base64.RawURLEncoding.DecodeString(value)
	if err != nil {
		return flow, false
	}
	aead, err := k.derivedAEAD("meron-oidc-flow")
	if err != nil {
		return flow, false
	}
	plain, err := openAEAD(aead, sealed, nil)
	if err != nil || json.Unmarshal(plain, &flow) != nil {
		return flow, false
	}
	return flow, now.Unix() < flow.Expires
}

func (s *Server) setFlowCookie(w http.ResponseWriter, value string, maxAge int) {
	http.SetCookie(w, &http.Cookie{
		Name:     oidcFlowCookie,
		Value:    value,
		Path:     "/sign-in",
		MaxAge:   maxAge,
		HttpOnly: true,
		Secure:   !s.cfg.InsecureCookies,
		// Lax, not Strict: the provider's page sends the browser back.
		SameSite: http.SameSiteLaxMode,
	})
}

const oidcUnavailable = "The sign-in service can't be reached. Try again later."

// oidcStart sends a browser to the provider to sign in.
func (s *Server) oidcStart(w http.ResponseWriter, r *http.Request) { s.startFlow(w, r, nil) }

// startFlow sends a browser to the provider, to sign it in, or app.
func (s *Server) startFlow(w http.ResponseWriter, r *http.Request, app *appSignIn) {
	w.Header().Set("Cache-Control", "no-store")
	_, client, err := s.oidc.discover()
	if err != nil {
		log.Printf("sign-in: provider: %v", err)
		s.renderSignIn(w, http.StatusBadGateway, "", oidcUnavailable)
		return
	}
	flow := oidcFlow{
		State:    randomURLToken(),
		Nonce:    randomURLToken(),
		Verifier: oauth2.GenerateVerifier(),
		Expires:  time.Now().Add(oidcFlowLife).Unix(),
		App:      app,
	}
	sealed, err := s.users.keys.sealFlow(flow)
	if err != nil {
		log.Printf("sign-in: %v", err)
		s.renderSignIn(w, http.StatusInternalServerError, "", "Something went wrong. Try again later.")
		return
	}
	s.setFlowCookie(w, sealed, int(oidcFlowLife.Seconds()))
	http.Redirect(w, r, client.AuthCodeURL(flow.State, oidc.Nonce(flow.Nonce), oauth2.S256ChallengeOption(flow.Verifier)), http.StatusSeeOther)
}

// oidcCallback is where the provider sends the browser back, with a code for
// who signed in.
func (s *Server) oidcCallback(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	query := r.URL.Query()
	var flow oidcFlow
	started := false
	if cookie, err := r.Cookie(oidcFlowCookie); err == nil {
		flow, started = s.users.keys.openFlow(cookie.Value, time.Now())
	}
	if !started || !hmac.Equal([]byte(query.Get("state")), []byte(flow.State)) {
		// Another site's page may have sent the browser here: the sign-in
		// under way, if any, is left alone.
		s.renderSignIn(w, http.StatusBadRequest, "", "This sign-in expired or was started elsewhere. Try again.")
		return
	}
	s.setFlowCookie(w, "", -1)
	// RFC 9207: a provider that names itself must be the one asked.
	if issuer := query.Get("iss"); issuer != "" && issuer != s.cfg.OIDC.Issuer {
		log.Printf("sign-in: answered by another provider")
		s.renderSignIn(w, http.StatusBadRequest, "", "Signing in failed. Try again.")
		return
	}
	if refused := query.Get("error"); refused != "" {
		if len(refused) > maxRefusal {
			refused = refused[:maxRefusal]
		}
		log.Printf("sign-in: the provider refused: %q", refused)
		s.renderSignIn(w, http.StatusUnauthorized, "", "Signing in was cancelled or refused.")
		return
	}
	code := query.Get("code")
	if code == "" {
		s.renderSignIn(w, http.StatusBadRequest, "", "Signing in failed. Try again.")
		return
	}
	// Each try has the gateway ask the provider.
	client, site := clientNetworks(s.clientIP(r))
	if !s.byClient.allow(client) || (site != "" && !s.bySite.allow(site)) {
		s.renderSignIn(w, http.StatusTooManyRequests, "", "Too many attempts. Try again later.")
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 2*oidcTimeout)
	defer cancel()
	who, err := s.oidc.finish(ctx, code, flow)
	if err != nil {
		log.Printf("sign-in from %s: provider: %v", client, err)
		s.renderSignIn(w, http.StatusBadGateway, "", "Signing in failed. Try again.")
		return
	}
	user, err := s.users.signInOIDC(s.cfg.OIDC.Issuer, who.subject, who.name)
	if err != nil {
		log.Printf("sign-in: %v", err)
		s.renderSignIn(w, http.StatusInternalServerError, "", "Something went wrong. Try again later.")
		return
	}
	if flow.App != nil {
		s.confirmApp(w, flow.App, user, who.name)
		return
	}
	id := s.sessions.createFor(user, who.name, "", "")
	s.signedIn(s.sessions, id)
	s.setSessionCookie(w, id, time.Time{})
	http.Redirect(w, r, "/", http.StatusSeeOther)
}
