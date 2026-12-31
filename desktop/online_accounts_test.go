package meron

import "testing"

func TestOnlineMailServer(t *testing.T) {
	for _, tc := range []struct {
		address       string
		ssl, startTLS bool
		host          string
		port          uint16
		security      string
	}{
		{"mail.example.test", true, false, "mail.example.test", 993, "tls"},
		{"mail.example.test", false, true, "mail.example.test", 143, "starttls"},
		{"mail.example.test:1143", false, false, "mail.example.test", 1143, "none"},
		{"[2001:db8::1]:1993", true, false, "2001:db8::1", 1993, "tls"},
		{"[2001:db8::1]", true, false, "2001:db8::1", 993, "tls"},
	} {
		host, port, security := onlineMailServer(tc.address, tc.ssl, tc.startTLS, 993, 143, 143)
		if host != tc.host || port != tc.port || security != tc.security {
			t.Errorf("%s = %s %d %s", tc.address, host, port, security)
		}
	}
}

func TestOnlineDavServer(t *testing.T) {
	for address, want := range map[string]string{
		"https://ada%40home:pw@dav.example.test/a%20b/#x": "https://dav.example.test/a%20b/",
		"https://ada@dav.example.test/?tenant=1":          "",
		"http://192.0.2.10:5232/":                         "http://192.0.2.10:5232/",
		"davs://ada@dav.example.test/":                    "",
		"":                                                "",
	} {
		if got := onlineDavServer(address); got != want {
			t.Errorf("%q = %q, want %q", address, got, want)
		}
	}
}
