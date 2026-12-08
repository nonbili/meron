package meron

// appConstants returns the project's links and color presets, which the core
// keeps for every app (meron-core/src/app/constants.json).
func (a *App) appConstants() (any, error) {
	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}
	return a.sidecar.Call("app.constants", map[string]any{})
}
