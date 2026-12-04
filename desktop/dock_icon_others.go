//go:build !darwin && !linux && !windows

package meron

func appIconStyleSupported() bool { return false }

func platformSetAppIcon(string, []byte) {}
