//go:build (!linux && !darwin && !windows) || (linux && (bindings || server))

package main

func startNativeAttachmentDrag(path string) (bool, error) {
	return false, nil
}
