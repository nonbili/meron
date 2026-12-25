package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"log"
	"sync"
	"time"
)

// Chat messages reach the user's devices as new mail does (push.go), to those
// that say they show them: what arrived, and what of it was since read or
// deleted, for its notification to go. The user's chat process says which
// messages are worth a notification; those of quiet hours aren't pushed.

const (
	chatArrivedEvent = "chat.arrived"
	chatSettledEvent = "chat.settled"
	// maxSettledLeft bounds the unread messages a chat.settled push names,
	// the newest: a notification shows the newest of its chat.
	maxSettledLeft = 50
	// maxQueuedPushes bounds what waits for one device, whose push service
	// may be down: past it, the oldest is dropped.
	maxQueuedPushes = 100
)

// chatEvent sees each event of a user's chat process, in order.
func (s *Server) chatEvent(user, event string, detail json.RawMessage) {
	if s.pusher == nil || (event != chatArrivedEvent && event != chatSettledEvent) {
		return
	}
	devices := s.pushes.devices(user)
	for device, reg := range devices {
		if !reg.Chats {
			delete(devices, device)
		}
	}
	if len(devices) == 0 {
		return
	}
	payload, err := chatPushPayload(user, event, detail)
	if err != nil {
		log.Printf("push of %s: %v", shortUser(user), err)
		return
	}
	if payload == nil {
		return
	}
	for device := range devices {
		// One after the other, or a message read at once could be shown for good.
		s.chatPushes.add(user+"\x00"+device, func() {
			reg, ok := s.pushes.devices(user)[device]
			if ok && reg.Chats {
				s.pushTo(user, device, reg, payload)
			}
		})
	}
}

// chatPushPayload is the push message of a chat event, cut to fit; nil for one
// no device would show.
func chatPushPayload(user, event string, detail json.RawMessage) ([]byte, error) {
	var fields map[string]any
	decoder := json.NewDecoder(bytes.NewReader(detail))
	// Ids are 64-bit.
	decoder.UseNumber()
	if err := decoder.Decode(&fields); err != nil {
		return nil, err
	}
	if quiet, _ := fields["quiet"].(bool); quiet {
		return nil, nil
	}
	if left, ok := fields["left"].([]any); ok && len(left) > maxSettledLeft {
		fields["left"] = left[len(left)-maxSettledLeft:]
	}
	message := pushMessage{V: 1, Event: event, User: user, Detail: fields}
	for _, limit := range []int{1000, 400, 150, 40} {
		for _, key := range []string{"title", "sender", "text"} {
			if value, ok := fields[key].(string); ok {
				fields[key] = truncateRunes(value, limit)
			}
		}
		raw, err := json.Marshal(message)
		if err != nil {
			return nil, err
		}
		if len(raw) <= maxPushPlaintext {
			return raw, nil
		}
	}
	return nil, errors.New("push message too long")
}

// queues runs jobs of the same key one after the other, in order.
type queues struct {
	mu      sync.Mutex
	waiting map[string][]func()
}

func (q *queues) add(key string, job func()) {
	q.mu.Lock()
	defer q.mu.Unlock()
	if q.waiting == nil {
		q.waiting = map[string][]func(){}
	}
	jobs, running := q.waiting[key]
	if len(jobs) >= maxQueuedPushes {
		jobs = jobs[1:]
	}
	q.waiting[key] = append(jobs, job)
	if running {
		return
	}
	go func() {
		for {
			q.mu.Lock()
			jobs := q.waiting[key]
			if len(jobs) == 0 {
				delete(q.waiting, key)
				q.mu.Unlock()
				return
			}
			q.waiting[key] = jobs[1:]
			q.mu.Unlock()
			jobs[0]()
		}
	}()
}

// pushExpired reports whether a registration is past its device's life.
func (r pushRegistration) pushExpired(now time.Time) bool {
	return !r.Expires.IsZero() && now.After(r.Expires)
}
