//go:build server

// Command meron-web serves Meron to web browsers. It builds only with the server
// tag, which makes Wails run a web server instead of opening a window; without
// it the result would be the desktop app.
package main

import "meron"

func main() { meron.Run() }
