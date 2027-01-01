package meron

import "testing"

func TestLocaleTag(t *testing.T) {
	for name, want := range map[string]string{
		"en_GB.UTF-8":                     "en-GB",
		"de_DE@euro":                      "de-DE",
		"en-US":                           "en-US",
		"zh-Hans_CN":                      "zh-Hans-CN",
		"en_US@rg=dezzzz":                 "en-DE",
		"en_US@calendar=japanese":         "en-US",
		"zh-Hans_CN@calendar=x;rg=sgzzzz": "zh-Hans-SG",
		"th_TH@calendar=gregorian":        "th-TH-u-ca-gregory",
		"C.UTF-8":                         "",
		"POSIX":                           "",
		"":                                "",
	} {
		if got := localeTag(name); got != want {
			t.Errorf("%q: %q, want %q", name, got, want)
		}
	}
}

func TestPosixTimeLocale(t *testing.T) {
	t.Setenv("LC_ALL", "")
	t.Setenv("LC_TIME", "")
	t.Setenv("LANG", "en_US.UTF-8")
	if got := posixTimeLocale(); got != "en_US.UTF-8" {
		t.Errorf("LANG: %q", got)
	}
	t.Setenv("LC_TIME", "en_GB.UTF-8")
	if got := posixTimeLocale(); got != "en_GB.UTF-8" {
		t.Errorf("LC_TIME: %q", got)
	}
	t.Setenv("LC_ALL", "de_DE.UTF-8")
	if got := posixTimeLocale(); got != "de_DE.UTF-8" {
		t.Errorf("LC_ALL: %q", got)
	}
}

func TestSystemDatesPayload(t *testing.T) {
	known := systemDatesInfo{locale: "en-GB", firstDay: 1}.payload()
	if known["locale"] != "en-GB" || known["first_day"] != 1 {
		t.Errorf("known: %v", known)
	}
	unknown := systemDatesInfo{firstDay: -1}.payload()
	if unknown["locale"] != nil || unknown["first_day"] != nil {
		t.Errorf("unknown: %v", unknown)
	}
}
