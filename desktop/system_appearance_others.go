//go:build (!linux && !darwin && !windows) || (darwin && server)

package meron

// No system appearance source on this platform; the frontend falls back to
// prefers-color-scheme.
func (a *App) setupAppearanceListener() { systemAppearanceSettled() }

func (a *App) closeAppearanceListener() {}
