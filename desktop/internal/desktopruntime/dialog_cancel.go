package desktopruntime

import "errors"

// cancelledMessage is the text of cfd.ErrorCancelled, which Wails' Windows file
// dialogs return when the user closes them. Wails keeps the error in an
// internal package, so it can only be matched by text: check it still reads the
// same when upgrading Wails (last checked with v3.1.0).
const cancelledMessage = "cancelled by user"

// ignoreCancel makes a cancelled dialog an empty result without an error, as it
// already is on macOS and Linux. Only that exact error counts, so a failure
// that merely mentions a cancellation is still reported.
func ignoreCancel[T any](result T, err error) (T, error) {
	for cause := err; cause != nil; cause = errors.Unwrap(cause) {
		if cause.Error() == cancelledMessage {
			var empty T
			return empty, nil
		}
	}
	return result, err
}
