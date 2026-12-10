package meron

// Loopback host for the OAuth redirect. Per RFC 8252 (OAuth for Native Apps)
// we bind an ephemeral port (host:0) at flow start and build the redirect URI
// from the OS-assigned port — both Google and Microsoft match loopback
// redirects on host only, so the portless URI is what's registered. This
// avoids hardcoding a port that may already be in use.
//
// The scopes, the authorization URL and Meron's own sign-in clients come from
// the core (meron_core::oauth and meron_core::app::oauth_clients).
const oauthLoopbackHost = "127.0.0.1"
