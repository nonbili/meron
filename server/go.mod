module meron-server

go 1.26.0

// What releases are built with: raise it for Go's security fixes, which the
// weekly audit workflow reports.
toolchain go1.26.12

require (
	github.com/coreos/go-oidc/v3 v3.22.0
	golang.org/x/oauth2 v0.38.0
)

require github.com/go-jose/go-jose/v4 v4.1.8 // indirect
