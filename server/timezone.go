package main

import (
	"encoding/json"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"time"

	// The zones, for a machine without them.
	_ "time/tzdata"
)

// A user's days and hours are those of where they are, not of the server: a
// task due on a day, an event's nine o'clock, today. Their apps say which time
// zone that is as they open (user.setTimeZone), the last to say so having it,
// and their workers run in it (TZ). Until one has, it is the server's.

// userCommands are the commands about the user that the gateway answers
// itself.
var userCommands = map[string]bool{
	"user.setTimeZone": true,
}

// renamedZones are the zones browsers and phones still name as before (ICU's
// names), which a machine's own zones, where the user's worker looks, may leave
// out: Debian has them in tzdata-legacy.
var renamedZones = map[string]string{
	"Africa/Asmera":         "Africa/Asmara",
	"America/Buenos_Aires":  "America/Argentina/Buenos_Aires",
	"America/Catamarca":     "America/Argentina/Catamarca",
	"America/Coral_Harbour": "America/Atikokan",
	"America/Cordoba":       "America/Argentina/Cordoba",
	"America/Godthab":       "America/Nuuk",
	"America/Indianapolis":  "America/Indiana/Indianapolis",
	"America/Jujuy":         "America/Argentina/Jujuy",
	"America/Louisville":    "America/Kentucky/Louisville",
	"America/Mendoza":       "America/Argentina/Mendoza",
	"Asia/Calcutta":         "Asia/Kolkata",
	"Asia/Katmandu":         "Asia/Kathmandu",
	"Asia/Rangoon":          "Asia/Yangon",
	"Asia/Saigon":           "Asia/Ho_Chi_Minh",
	"Atlantic/Faeroe":       "Atlantic/Faroe",
	"Europe/Kiev":           "Europe/Kyiv",
	"Pacific/Enderbury":     "Pacific/Kanton",
	"Pacific/Ponape":        "Pacific/Pohnpei",
	"Pacific/Truk":          "Pacific/Chuuk",
}

// knownZone is the name to run a worker in zone by, where the machine has
// those has says: today's, if it lacks the one given.
func knownZone(zone string, has func(name string) bool) string {
	if now, renamed := renamedZones[zone]; renamed && !has(zone) {
		return now
	}
	return zone
}

// machineHasZone reports whether the machine has a valid zone's file, where a
// worker looks for it.
func machineHasZone(name string) bool {
	for _, dir := range []string{"/usr/share/zoneinfo", "/usr/share/lib/zoneinfo", "/etc/zoneinfo"} {
		if _, err := os.Stat(filepath.Join(dir, name)); err == nil {
			return true
		}
	}
	return false
}

// validTimeZone reports whether zone is the name of a time zone, as in
// Asia/Tokyo.
func validTimeZone(zone string) bool {
	if zone == "" || zone == "Local" || len(zone) > 64 {
		return false
	}
	_, err := time.LoadLocation(zone)
	return err == nil
}

func (s *Server) userCommand(w http.ResponseWriter, session *Session, params json.RawMessage) {
	var request struct {
		TimeZone string `json:"time_zone"`
	}
	if json.Unmarshal(params, &request) != nil || !validTimeZone(request.TimeZone) {
		apiError(w, http.StatusUnprocessableEntity, "time_zone must be a time zone's name, as in Asia/Tokyo")
		return
	}
	changed, err := s.users.setTimeZone(session.User, knownZone(request.TimeZone, machineHasZone))
	if err != nil {
		log.Printf("time zone of %s: %v", shortUser(session.User), err)
		apiError(w, http.StatusInternalServerError, "something went wrong")
		return
	}
	if changed {
		// The next worker starts in it, once this one has finished what it
		// was asked.
		s.pool.Stop(session.User)
		s.chats.Restart(session.User)
		s.remindersChanged(session.User)
	}
	writeJSON(w, http.StatusOK, map[string]any{"result": map[string]bool{"ok": true}})
}

// timeZone is user's, as their apps last said; empty if none has.
func (u *Users) timeZone(user string) string {
	u.mu.Lock()
	defer u.mu.Unlock()
	record, err := u.load(user)
	if err != nil {
		return ""
	}
	return record.TimeZone
}

// setTimeZone keeps zone as user's, and reports whether it is another than
// before.
func (u *Users) setTimeZone(user, zone string) (changed bool, err error) {
	u.mu.Lock()
	defer u.mu.Unlock()
	record, err := u.load(user)
	if err != nil || record.TimeZone == zone {
		return false, err
	}
	record.TimeZone = zone
	return true, u.save(record)
}
