package meron

// notePasswordStore keeps what the core says at its start about where the
// passwords are: in a file of its own, with the key beside it, for want of a
// system keyring (meron-core/src/secrets_portal.rs). Only Linux falls back to
// one unasked, and the web version always has one, so neither is told.
func (a *App) notePasswordStore(ready any) {
	detail, _ := ready.(map[string]any)
	local, _ := detail["localKeyring"].(bool)
	a.passwordsInKeyFile.Store(local && !serverMode)
}
