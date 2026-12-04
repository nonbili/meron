//go:build !linux || (linux && (!gtk3 || bindings))

package meron

func setupNativeSpellChecking() {}
