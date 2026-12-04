//go:build linux

package meron

import (
	"encoding/json"
	"fmt"
	"os"
	"strconv"
	"strings"
	"sync"

	"github.com/gen2brain/beeep"
	"github.com/godbus/dbus/v5"
	"github.com/google/uuid"
)

const (
	portalNotificationInterface  = "org.freedesktop.portal.Notification"
	portalNotificationAdd        = portalNotificationInterface + ".AddNotification"
	portalNotificationRemove     = portalNotificationInterface + ".RemoveNotification"
	portalNotificationAction     = portalNotificationInterface + ".ActionInvoked"
	portalNotificationOpenAction = "open-thread"
)

// The pre-portal notification service every unsandboxed Linux app talks to.
const (
	fdoNotificationName      = "org.freedesktop.Notifications"
	fdoNotificationPath      = dbus.ObjectPath("/org/freedesktop/Notifications")
	fdoNotificationInterface = "org.freedesktop.Notifications"
	fdoNotificationNotify    = fdoNotificationInterface + ".Notify"
	fdoNotificationClose     = fdoNotificationInterface + ".CloseNotification"
	fdoNotificationAction    = fdoNotificationInterface + ".ActionInvoked"
	fdoNotificationClosed    = fdoNotificationInterface + ".NotificationClosed"
	// Sent just before ActionInvoked with a token that lets the clicked app
	// activate its window (spec 1.2; GNOME Shell sends it).
	fdoNotificationActivationToken = fdoNotificationInterface + ".ActivationToken"
	// The action key a notification server invokes when the body itself is
	// clicked, as opposed to one of the buttons.
	fdoNotificationDefaultAction = "default"
)

var (
	notificationConn    *dbus.Conn
	notificationSignals chan *dbus.Signal
	notificationDone    chan struct{}
	notificationMu      sync.Mutex
	// Live notification ids this process posted to the freedesktop service,
	// with the thread each opens — unlike the portal, its ActionInvoked signal
	// carries only the id, so the payload stays here until the notification is
	// clicked or closed. Also what makes withdrawing safe: the server reuses
	// ids, so only one still listed here is ours to close.
	fdoNotificationTargets = map[uint32]fdoNotificationTarget{}
)

type notificationTarget struct {
	Account  string `json:"account"`
	ThreadID string `json:"threadId"`
}

type fdoNotificationTarget struct {
	target notificationTarget
	// The one-time code its "copy code" button puts on the clipboard.
	code string
	// The activation token from the ActivationToken signal preceding a click.
	activationToken string
	// Signals received before the Notify reply belong to an older use of the
	// same server-generated id, even if their handlers run after this entry is
	// installed.
	responseSequence dbus.Sequence
}

// setupNotificationListener opens a session-bus connection and watches for the
// notification portal's ActionInvoked signal so a clicked notification can open
// its thread.
func (a *App) setupNotificationListener() {
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		a.logf("failed to connect to notification portal: %v", err)
		return
	}

	matchOptions := []dbus.MatchOption{
		dbus.WithMatchInterface(portalNotificationInterface),
		dbus.WithMatchMember("ActionInvoked"),
		dbus.WithMatchObjectPath(portalDesktopPath),
	}
	if err := conn.AddMatchSignal(matchOptions...); err != nil {
		_ = conn.Close()
		a.logf("failed to listen for notification portal actions: %v", err)
		return
	}
	// Clicks and dismissals on the freedesktop service used outside Flatpak.
	// These are broadcast to every listener, so the handlers below act only on
	// ids this process registered.
	for _, member := range []string{"ActionInvoked", "ActivationToken", "NotificationClosed"} {
		if err := conn.AddMatchSignal(
			dbus.WithMatchInterface(fdoNotificationInterface),
			dbus.WithMatchMember(member),
		); err != nil {
			a.logf("failed to listen for notification %s: %v", member, err)
		}
	}

	signals := make(chan *dbus.Signal, 10)
	done := make(chan struct{})
	conn.Signal(signals)

	notificationMu.Lock()
	notificationConn = conn
	notificationSignals = signals
	notificationDone = done
	notificationMu.Unlock()

	// Portal notification actions include the account/thread payload as their
	// target, so no process-local notification-id map is needed.
	go func() {
		for {
			select {
			case <-done:
				return
			case signal, ok := <-signals:
				if !ok {
					return
				}
				switch signal.Name {
				case portalNotificationAction:
					if code, ok := portalNotificationCode(signal.Body); ok {
						a.copyNotificationCode(code)
					} else if target, ok := portalNotificationTarget(signal.Body); ok {
						a.openThreadWithActivationToken(target, portalActivationToken(signal.Body))
					}
				case fdoNotificationActivationToken:
					storeFdoActivationToken(signal.Body, signal.Sequence)
				case fdoNotificationAction:
					if code, ok := fdoNotificationCode(signal.Body, signal.Sequence); ok {
						a.copyNotificationCode(code)
					} else if target, token, ok := takeFdoNotificationTarget(signal.Body, signal.Sequence); ok && target.ThreadID != "" {
						a.openThreadWithActivationToken(target, token)
					}
				case fdoNotificationClosed:
					// Dismissed or expired: drop the payload so the map only
					// ever holds notifications still on screen.
					closeFdoNotificationTarget(signal.Body, signal.Sequence)
				}
			}
		}
	}()
}

// openThreadWithActivationToken opens a clicked notification's thread, raising
// the window with the token the click came with. The token is single-use and
// tied to this click, so it never outlives it, even if opening bailed early.
func (a *App) openThreadWithActivationToken(target notificationTarget, token string) {
	setPendingActivationToken(token)
	defer setPendingActivationToken("")
	a.openThreadFromNotification(target.Account, target.ThreadID)
}

func (a *App) closeNotificationListener() {
	notificationMu.Lock()
	conn := notificationConn
	signals := notificationSignals
	done := notificationDone
	notificationConn = nil
	notificationSignals = nil
	notificationDone = nil
	notificationMu.Unlock()

	if conn == nil {
		return
	}
	close(done)
	conn.RemoveSignal(signals)
	_ = conn.RemoveMatchSignal(
		dbus.WithMatchInterface(portalNotificationInterface),
		dbus.WithMatchMember("ActionInvoked"),
		dbus.WithMatchObjectPath(portalDesktopPath),
	)
	_ = conn.Close()
}

// deliverNotification raises the notification through the freedesktop
// notification service, falling back to the portal only inside Flatpak.
//
// Outside Flatpak the portal is no option: it hands the notification to the
// desktop's own service keyed by an app id it guesses from the process — GNOME
// Shell then rejects ids it cannot resolve to an installed .desktop ("The app
// by ID \"meron\" could not be found") and drops it. The portal call still
// returns success, so that failure is invisible to us and no fallback can key
// off it.
//
// Inside Flatpak the portal works, but its click events carry no activation
// token before Notification portal version 2 (GNOME's backend is still at 1),
// and without one the window can only be raised by remapping it, which drags
// it to the current workspace. The freedesktop service sends the token itself,
// so the sandbox talks to it too when the manifest allows
// (--talk-name=org.freedesktop.Notifications); a denied call falls through to
// the portal.
//
// It returns the handle withdrawNotification takes, or "" when the
// notification cannot be withdrawn (the beeep fallback).
func (a *App) deliverNotification(n notification) string {
	notificationMu.Lock()
	conn := notificationConn
	notificationMu.Unlock()

	if conn != nil {
		if ok, id := a.notifyFreedesktop(conn, n); ok {
			if id == 0 {
				return ""
			}
			return fdoHandle(id)
		}
	}

	if os.Getenv("FLATPAK_ID") != "" {
		if conn == nil {
			return ""
		}
		id := "meron-" + uuid.NewString()
		call := conn.Object(portalDesktopName, portalDesktopPath).Call(
			portalNotificationAdd,
			0,
			id,
			portalNotificationOptions(n),
		)
		if call.Err != nil {
			a.logf("notification portal failed: %v", call.Err)
			return ""
		}
		return portalHandlePrefix + id
	}

	if err := beeep.Notify(n.title, n.body, notifyIcon()); err != nil {
		a.logf("notify new mail failed: %v", err)
	}
	return ""
}

const (
	portalHandlePrefix = "portal:"
	fdoHandlePrefix    = "fdo:"
)

func fdoHandle(id uint32) string { return fmt.Sprintf("%s%d", fdoHandlePrefix, id) }

// withdrawNotification takes a notification off screen by the handle
// deliverNotification returned. An fdo notification is closed only while its
// id is still ours: once dismissed, the server may have handed the id on.
func (a *App) withdrawNotification(handle string) {
	notificationMu.Lock()
	conn := notificationConn
	notificationMu.Unlock()
	if conn == nil {
		return
	}
	if id, ok := strings.CutPrefix(handle, portalHandlePrefix); ok {
		if call := conn.Object(portalDesktopName, portalDesktopPath).Call(portalNotificationRemove, 0, id); call.Err != nil {
			a.logf("notification portal remove failed: %v", call.Err)
		}
		return
	}
	raw, ok := strings.CutPrefix(handle, fdoHandlePrefix)
	if !ok {
		return
	}
	parsed, err := strconv.ParseUint(raw, 10, 32)
	if err != nil {
		return
	}
	id := uint32(parsed)
	notificationMu.Lock()
	_, live := fdoNotificationTargets[id]
	delete(fdoNotificationTargets, id)
	notificationMu.Unlock()
	if !live {
		return
	}
	if call := conn.Object(fdoNotificationName, fdoNotificationPath).Call(fdoNotificationClose, 0, id); call.Err != nil {
		a.logf("notification close failed: %v", call.Err)
	}
}

// notifyFreedesktop posts through org.freedesktop.Notifications, registering a
// default action so clicking the notification body opens its thread (beeep, the
// last-resort fallback, cannot carry one). Reports whether it was accepted, and
// the id the server gave it (0 when it could not be read).
func (a *App) notifyFreedesktop(conn *dbus.Conn, n notification) (bool, uint32) {
	// Only offer the click action when there is something to open; a server
	// that renders actions as buttons would otherwise show a dead one.
	var actions []string
	if n.account != "" && n.threadID != "" {
		actions = []string{fdoNotificationDefaultAction, "Open"}
	}
	if n.code != "" {
		actions = append(actions, fdoNotificationCopyAction, n.copyLabel)
	}
	hints := map[string]dbus.Variant{
		// Attributes the notification to the installed desktop entry, which is
		// what the shell keys its per-app icon and notification settings off.
		"desktop-entry": dbus.MakeVariant(linuxDesktopEntry()),
	}

	call := conn.Object(fdoNotificationName, fdoNotificationPath).Call(
		fdoNotificationNotify,
		0,
		"Meron",
		uint32(0), // 0 replaces nothing; each arrival gets its own notification.
		fdoNotificationIcon(),
		n.title,
		n.body,
		actions,
		hints,
		int32(-1), // Let the server pick the timeout.
	)
	if call.Err != nil {
		a.logf("notify new mail failed: %v", call.Err)
		return false, 0
	}

	var id uint32
	if err := call.Store(&id); err != nil {
		// Delivered, but without an id there is nothing to match a later click
		// against; the notification simply won't be clickable or withdrawable.
		return true, 0
	}
	// Registered even without a click action, so it can be withdrawn later.
	notificationMu.Lock()
	fdoNotificationTargets[id] = fdoNotificationTarget{
		target:           notificationTarget{Account: n.account, ThreadID: n.threadID},
		code:             n.code,
		responseSequence: call.ResponseSequence,
	}
	notificationMu.Unlock()
	return true, id
}

// fdoNotificationIcon is the app_icon to send. The sandbox's temp file is not
// visible to the host's notification server, but the icon Flatpak exports
// under the app id is.
func fdoNotificationIcon() string {
	if id := os.Getenv("FLATPAK_ID"); id != "" {
		return id
	}
	return notifyIcon()
}

// fdoNotificationCopyAction is the action key of the "copy code" button.
const fdoNotificationCopyAction = "copy-code"

// fdoNotificationCode resolves an ActionInvoked signal for the "copy code"
// button to the code. The entry stays: the server closes the notification
// after an action, and NotificationClosed drops it then.
func fdoNotificationCode(body []any, sequence dbus.Sequence) (string, bool) {
	if len(body) < 2 {
		return "", false
	}
	id, ok := body[0].(uint32)
	if !ok {
		return "", false
	}
	if action, ok := body[1].(string); !ok || action != fdoNotificationCopyAction {
		return "", false
	}
	notificationMu.Lock()
	defer notificationMu.Unlock()
	entry, known := fdoNotificationTargets[id]
	if !known || sequence <= entry.responseSequence || entry.code == "" {
		return "", false
	}
	return entry.code, true
}

// linuxDesktopEntry is the basename of this build's installed .desktop file.
// Snap installs its own under <snap>_<app>; everything else ships meron.desktop.
func linuxDesktopEntry() string {
	if id := os.Getenv("FLATPAK_ID"); id != "" {
		return id
	}
	if name := os.Getenv("SNAP_NAME"); name != "" {
		return name + "_meron"
	}
	return "meron"
}

// takeFdoNotificationTarget resolves an ActionInvoked signal to the thread it
// should open, consuming the entry: the click is the notification's last event
// (the server closes it right after), and ids are reused over time.
func takeFdoNotificationTarget(body []any, sequence dbus.Sequence) (notificationTarget, string, bool) {
	if len(body) < 2 {
		return notificationTarget{}, "", false
	}
	id, ok := body[0].(uint32)
	if !ok {
		return notificationTarget{}, "", false
	}
	action, ok := body[1].(string)
	if !ok || action != fdoNotificationDefaultAction {
		return notificationTarget{}, "", false
	}
	notificationMu.Lock()
	entry, known := fdoNotificationTargets[id]
	if known && sequence > entry.responseSequence {
		delete(fdoNotificationTargets, id)
	} else {
		known = false
	}
	notificationMu.Unlock()
	if known {
		forgetNotification(fdoHandle(id))
	}
	return entry.target, entry.activationToken, known
}

// storeFdoActivationToken keeps the token an ActivationToken signal carries on
// the notification it names, for the ActionInvoked that follows it.
func storeFdoActivationToken(body []any, sequence dbus.Sequence) {
	if len(body) < 2 {
		return
	}
	id, ok := body[0].(uint32)
	if !ok {
		return
	}
	token, ok := body[1].(string)
	if !ok || token == "" {
		return
	}
	notificationMu.Lock()
	defer notificationMu.Unlock()
	entry, known := fdoNotificationTargets[id]
	if !known || sequence <= entry.responseSequence {
		return
	}
	entry.activationToken = token
	fdoNotificationTargets[id] = entry
}

func closeFdoNotificationTarget(body []any, sequence dbus.Sequence) {
	if len(body) == 0 {
		return
	}
	id, ok := body[0].(uint32)
	if !ok {
		return
	}
	notificationMu.Lock()
	entry, known := fdoNotificationTargets[id]
	closed := known && sequence > entry.responseSequence
	if closed {
		delete(fdoNotificationTargets, id)
	}
	notificationMu.Unlock()
	if closed {
		forgetNotification(fdoHandle(id))
	}
}

type portalSerializedIcon struct {
	Type  string
	Value dbus.Variant
}

func portalNotificationOptions(n notification) map[string]dbus.Variant {
	options := map[string]dbus.Variant{
		"title":    dbus.MakeVariant(n.title),
		"body":     dbus.MakeVariant(n.body),
		"priority": dbus.MakeVariant("normal"),
		"icon": dbus.MakeVariant(portalSerializedIcon{
			Type:  "themed",
			Value: dbus.MakeVariant([]string{"jp.nonbili.meron"}),
		}),
	}

	// Unlike the freedesktop service, the portal hands a button's target back
	// with the signal, so the code travels with the notification.
	if n.code != "" {
		options["buttons"] = dbus.MakeVariant([]map[string]dbus.Variant{{
			"label":  dbus.MakeVariant(n.copyLabel),
			"action": dbus.MakeVariant(portalNotificationCopyAction),
			"target": dbus.MakeVariant(n.code),
		}})
	}

	if n.account == "" || n.threadID == "" {
		return options
	}
	target, err := json.Marshal(notificationTarget{
		Account:  n.account,
		ThreadID: n.threadID,
	})
	if err != nil {
		return options
	}
	options["default-action"] = dbus.MakeVariant(portalNotificationOpenAction)
	options["default-action-target"] = dbus.MakeVariant(string(target))
	return options
}

// portalNotificationCopyAction is the action name of the "copy code" button.
const portalNotificationCopyAction = "copy-code"

// portalNotificationCode reads the code off a "copy code" button's signal.
func portalNotificationCode(body []any) (string, bool) {
	if len(body) < 3 {
		return "", false
	}
	if action, ok := body[1].(string); !ok || action != portalNotificationCopyAction {
		return "", false
	}
	parameters, ok := body[2].([]dbus.Variant)
	if !ok || len(parameters) == 0 {
		return "", false
	}
	code, ok := parameters[0].Value().(string)
	return code, ok && code != ""
}

// portalActivationToken is the activation token a portal ActionInvoked signal
// carries (version 2 appends a platform-data vardict to its parameters), or ""
// when it has none.
func portalActivationToken(body []any) string {
	if len(body) < 3 {
		return ""
	}
	parameters, ok := body[2].([]dbus.Variant)
	if !ok {
		return ""
	}
	for _, parameter := range parameters {
		data, ok := parameter.Value().(map[string]dbus.Variant)
		if !ok {
			continue
		}
		if token, ok := data["activation-token"].Value().(string); ok && token != "" {
			return token
		}
	}
	return ""
}

func portalNotificationTarget(body []any) (notificationTarget, bool) {
	if len(body) < 3 {
		return notificationTarget{}, false
	}
	action, ok := body[1].(string)
	if !ok || action != portalNotificationOpenAction {
		return notificationTarget{}, false
	}
	parameters, ok := body[2].([]dbus.Variant)
	if !ok || len(parameters) == 0 {
		return notificationTarget{}, false
	}
	raw, ok := parameters[0].Value().(string)
	if !ok {
		return notificationTarget{}, false
	}
	var target notificationTarget
	if err := json.Unmarshal([]byte(raw), &target); err != nil {
		return notificationTarget{}, false
	}
	if target.Account == "" || target.ThreadID == "" {
		return notificationTarget{}, false
	}
	return target, true
}
