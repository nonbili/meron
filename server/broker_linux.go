package main

import "syscall"

// brokered: workers connect through the gateway (broker.go), as their
// sandbox, Linux's, has them do.
const brokered = true

// brokerSockets makes the pair: ours doesn't block, as Go's network code
// wants it.
func brokerSockets() (ours, theirs int, err error) {
	pair, err := syscall.Socketpair(syscall.AF_UNIX, syscall.SOCK_SEQPACKET|syscall.SOCK_CLOEXEC, 0)
	if err != nil {
		return 0, 0, err
	}
	if err := syscall.SetNonblock(pair[0], true); err != nil {
		_ = syscall.Close(pair[0])
		_ = syscall.Close(pair[1])
		return 0, 0, err
	}
	return pair[0], pair[1], nil
}
