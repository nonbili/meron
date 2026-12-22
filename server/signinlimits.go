package main

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"net/http"
	"net/netip"
	"strconv"
	"strings"
	"time"
)

// The limits on trying passwords, at sign-in and as mailboxes are added. Each
// client has its own, and each name one for failures from anywhere, so that
// many clients can't guess at one name together. That last one could be used
// to lock its user out, so it comes in two steps: past the first, each client
// gets fewer tries at the name but the right password still signs in; past
// the second, only browsers that signed in with the name before may try. Those
// never count against the name's limit, only against their own client's.
const (
	signInWindow = 15 * time.Minute
	// maxClientSignIns are a client's tries, at any names.
	maxClientSignIns = 30
	// maxSiteSignIns are the tries of all clients of one IPv6 /48, which one
	// customer may hold whole.
	maxSiteSignIns = 300
	// maxClientNameSignIns are a client's tries at one name.
	maxClientNameSignIns = 10
	// manyFailures are the failures at one name, from anywhere, past which
	// each client has only maxWaryNameSignIns more tries at it.
	manyFailures       = 50
	maxWaryNameSignIns = 3
	// maxNameFailures are the failures at one name, from anywhere, past which
	// only a browser that knows it (knownCookie) may try it.
	maxNameFailures = 500
)

// clientNetworks are what the client at ip is told from others by: its
// address, or for IPv6 its /64, all of which any one machine may use, and the
// /48 around it, empty for IPv4.
func clientNetworks(ip string) (client, site string) {
	addr, err := netip.ParseAddr(ip)
	if err != nil {
		return ip, ""
	}
	addr = addr.Unmap().WithZone("")
	if addr.Is4() {
		return addr.String(), ""
	}
	return netip.PrefixFrom(addr, 64).Masked().String(), netip.PrefixFrom(addr, 48).Masked().String()
}

// admitAttempt counts an attempt at name's password from r's client, and
// reports whether it may go ahead. known says the browser signed in with the
// name before. The attempt counts as a failure, so that those under way count
// too, until notFailed is called.
func (s *Server) admitAttempt(r *http.Request, name string, known bool) (notFailed func(), ok bool) {
	client, site := clientNetworks(s.clientIP(r))
	if !s.byClient.allow(client) || !s.byClientEmail.allow(client+"\x00"+name) {
		return nil, false
	}
	// Last, so that a client past its own limits uses up none of its site's.
	if site != "" && !s.bySite.allow(site) {
		return nil, false
	}
	if known {
		return func() {}, true
	}
	notFailed, failures, ok := s.failedByEmail.takeCounted(name)
	if !ok {
		return nil, false
	}
	if failures >= manyFailures && !s.wary.allow(client+"\x00"+name) {
		// Not tried, so not a failure.
		notFailed()
		return nil, false
	}
	return notFailed, true
}

const (
	// knownCookie marks a browser that signed in, for the name it did as: it
	// signs no one in, and only keeps others' failures at the name from
	// keeping this browser out. Only for the last name it signed in as.
	knownCookie = "meron_known"
	knownLife   = 180 * 24 * time.Hour
)

// signInIdentity is who name signs in as, as the sign-in index tells users
// apart (Users.resolve, localUser): unlike the limits' names, which fold more,
// two mailboxes that differ only in case are two here.
func (s *Server) signInIdentity(name string) string {
	if s.cfg.SignIn == signInLocal {
		return "local:" + normalizeUserName(name)
	}
	return "imap:" + mailboxIdentity(name)
}

// knownMark is knownCookie's value for name until expires: it gives the name
// away to no one, and only the gateway can make it.
func (k *Keys) knownMark(name string, expires int64) string {
	until := strconv.FormatInt(expires, 10)
	mac := hmac.New(sha256.New, k.master)
	mac.Write([]byte("meron-known-browser:" + until + ":" + name))
	return until + "." + base64.RawURLEncoding.EncodeToString(mac.Sum(nil))
}

// knownBrowser reports whether r's browser signed in as name before.
func (s *Server) knownBrowser(r *http.Request, name string) bool {
	name = s.signInIdentity(name)
	cookie, err := r.Cookie(knownCookie)
	if err != nil {
		return false
	}
	until, _, _ := strings.Cut(cookie.Value, ".")
	expires, err := strconv.ParseInt(until, 10, 64)
	if err != nil || time.Now().Unix() >= expires {
		return false
	}
	return hmac.Equal([]byte(cookie.Value), []byte(s.users.keys.knownMark(name, expires)))
}

// markKnown has the browser remembered as one that signed in as name.
func (s *Server) markKnown(w http.ResponseWriter, name string) {
	expires := time.Now().Add(knownLife)
	http.SetCookie(w, &http.Cookie{
		Name:     knownCookie,
		Value:    s.users.keys.knownMark(s.signInIdentity(name), expires.Unix()),
		Path:     "/sign-in",
		Expires:  expires,
		HttpOnly: true,
		Secure:   !s.cfg.InsecureCookies,
		SameSite: http.SameSiteLaxMode,
	})
}
