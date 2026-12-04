//go:build !linux

package meron

func platformTrayIconNeedsRepair() bool { return false }
