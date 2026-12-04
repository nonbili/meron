//go:build !darwin

package meron

func (a *App) startTray() {
	a.startTrayPhysical()
}
