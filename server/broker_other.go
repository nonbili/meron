//go:build !linux

package main

import "errors"

// brokered: elsewhere than Linux workers have no sandbox and connect by
// themselves, checking addresses as they do (the bootstrap's guard).
const brokered = false

func brokerSockets() (ours, theirs int, err error) {
	return 0, 0, errors.ErrUnsupported
}
