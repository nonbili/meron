//go:build server

package meron

import (
	"context"
	"encoding/json"
	"errors"
	"testing"
)

// The web version's visitors don't get the accounts of the computer it runs on.
func TestOnlineAccountsNotOffered(t *testing.T) {
	res, err := NewApp().InvokeContext(context.Background(), "onlineAccounts.list", nil)
	if err != nil {
		t.Fatal(err)
	}
	if got, _ := json.Marshal(res); string(got) != `{"accounts":[]}` {
		t.Fatalf("accounts = %s", got)
	}
	for _, command := range []string{"account.addPassword", "caldav.add", "carddav.add"} {
		_, err := NewApp().InvokeContext(context.Background(), command, map[string]any{"online_account_id": "mail"})
		if !errors.Is(err, errOnlineAccountMissing) {
			t.Errorf("%s: %v", command, err)
		}
	}
}
