//go:build !darwin

package meron

import _ "embed"

//go:embed build/appicon.png
var appIconPNG []byte
