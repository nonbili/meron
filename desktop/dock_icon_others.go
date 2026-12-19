//go:build (!darwin && !linux && !windows) || (darwin && server)

package meron

func appIconStyleSupported() bool { return false }

func platformSetAppIcon(string, []byte) {}
