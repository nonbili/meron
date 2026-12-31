package meron

import "testing"

func TestClockFormatHour24(t *testing.T) {
	for format, want := range map[string][2]bool{
		"HH:mm":         {true, true},
		"H:mm":          {true, true},
		"HH 'h' mm":     {true, true},
		"'h' HH":        {true, true},
		"h:mm tt":       {false, true},
		"tt h:mm":       {false, true},
		"h\u202fa":      {false, true},
		"ah时":           {false, true},
		"K:mm a":        {false, true},
		"mm:ss":         {false, false},
		"'unterminated": {false, false},
		"":              {false, false},
	} {
		if hour24, ok := clockFormatHour24(format); hour24 != want[0] || ok != want[1] {
			t.Errorf("%q: %v %v", format, hour24, ok)
		}
	}
}
