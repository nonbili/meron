//go:build (!linux && !darwin && !windows) || (linux && (bindings || server))

package meron

func startNativeAttachmentDrag(path string) (bool, error) {
	return false, nil
}
