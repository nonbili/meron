//go:build !windows

package meron

import (
	"os/exec"
	"syscall"
)

// launchMeronpanDetached starts meronpan --background in its own session so it
// outlives Meron and does not inherit Meron's stdio pipes.
func launchMeronpanDetached(binPath string) error {
	cmd := exec.Command(binPath, "--background")
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := cmd.Start(); err != nil {
		return err
	}
	return cmd.Process.Release()
}
