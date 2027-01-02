//go:build production

package meron

// contentSecurityPolicy locks the production webview down to same-origin assets,
// allowing only what the bundle actually needs: inline styles (Tailwind v4 injects
// a <style> and components use inline style attributes).
// Workers come from blobs too: WebKitGTK starts none from `wails://`. Only the app's
// own scripts can make one, and it is held to this policy as well.
// All app data flows through Wails IPC, not the network, so connect-src stays 'self'.
const contentSecurityPolicy = "default-src 'self'; " +
	"script-src 'self'; " +
	"worker-src 'self' blob:; " +
	"style-src 'self' 'unsafe-inline'; " +
	"font-src 'self'; " +
	"img-src 'self' data: blob: http: https:; " +
	"media-src 'self' data: blob: http: https:; " +
	"connect-src 'self'; " +
	"object-src 'none'; base-uri 'self'; frame-ancestors 'none'"
