package meron

import "errors"

// Wails' Windows file dialog returns its internal cfd.ErrorCancelled when the
// user closes or cancels the picker. The sentinel is not publicly exported.
// Recognize that exact error at the Wails picker boundary, not arbitrary
// failures containing the word "cancelled".
func normalizeWailsPickerResult(paths []string, err error) ([]string, error) {
	for cause := err; cause != nil; cause = errors.Unwrap(cause) {
		if cause.Error() == "cancelled by user" {
			return nil, nil
		}
	}
	return paths, err
}
