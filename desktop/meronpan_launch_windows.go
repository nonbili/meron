//go:build windows

package meron

import (
	"os/exec"
	"syscall"

	"golang.org/x/sys/windows"
)

// launchMeronpanDetached starts meronpan --background detached from Meron's
// process group/console so it outlives Meron.
func launchMeronpanDetached(binPath string) error {
	cmd := exec.Command(binPath, "--background")
	cmd.SysProcAttr = &syscall.SysProcAttr{
		HideWindow:    true,
		CreationFlags: windows.DETACHED_PROCESS | windows.CREATE_NEW_PROCESS_GROUP,
	}
	if err := cmd.Start(); err != nil {
		return err
	}
	return cmd.Process.Release()
}
