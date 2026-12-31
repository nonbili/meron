//go:build !linux

package meron

import "context"

// No other system lets an app read the logins of its accounts.
func readOnlineAccounts(context.Context) ([]onlineAccount, error) { return nil, nil }

func readOnlineAccountPassword(context.Context, string, string, map[string]any) (string, error) {
	return "", errOnlineAccountMissing
}
