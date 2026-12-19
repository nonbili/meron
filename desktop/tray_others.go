//go:build !darwin || server

package meron

func (a *App) startTray() {
	a.startTrayPhysical()
}
