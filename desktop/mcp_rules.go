package meron

import (
	"errors"
	"fmt"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

type mcpRuleCondition struct {
	Field         string `json:"field" jsonschema:"One of from, to, participant (From, To, Cc or Bcc), subject, body, subject_or_body, attachment_name, folder, tag, attachment, unread, starred, or words (Meron header search syntax)"`
	Value         string `json:"value,omitempty" jsonschema:"Match text, a pattern, a tag, or a folder ID from list_rule_targets. From, to, participant, subject and attachment_name accept comma-separated alternatives unless regex is set. Omit for attachment, unread and starred."`
	Negate        bool   `json:"negate,omitempty" jsonschema:"Invert the condition. Defaults to false."`
	Regex         bool   `json:"regex,omitempty" jsonschema:"Treat value as one case-insensitive regular expression (Rust regex syntax, no lookaround or backreferences). For from, to, participant, subject, body, subject_or_body and attachment_name. From is tried against the name, the address and 'Name <address>'; to against each To and Cc addressee the same way; participant against all of them and Bcc."`
	IgnoreAccents bool   `json:"ignore_accents,omitempty" jsonschema:"Compare without accents and diacritics, so lodz matches Łódź. For the same fields as regex."`
	SkipQuoted    bool   `json:"skip_quoted,omitempty" jsonschema:"For body and subject_or_body: ignore text quoted from earlier mail in a reply. Forwards keep their quoted content."`
}

type mcpRule struct {
	Name          *string             `json:"name,omitempty" jsonschema:"A short name to show for the rule. Has no effect on what it does. An empty string removes it."`
	Conditions    *[]mcpRuleCondition `json:"conditions,omitempty" jsonschema:"Conditions to match. An empty list matches all mail in scope."`
	MatchAny      *bool               `json:"match_any,omitempty" jsonschema:"Match when any condition holds. Defaults to requiring all conditions."`
	Trigger       *string             `json:"trigger,omitempty" jsonschema:"arrival (default), read (after the message becomes read), or age (can apply to existing Inbox mail and must be enabled in Meron)"`
	DelaySeconds  *int64              `json:"delay_seconds,omitempty" jsonschema:"Seconds after the trigger. Defaults to zero."`
	Tags          *[]string           `json:"tags,omitempty" jsonschema:"Tags to add to matching mail"`
	MarkRead      *bool               `json:"mark_read,omitempty" jsonschema:"Mark matching mail read"`
	Star          *bool               `json:"star,omitempty" jsonschema:"Star matching mail"`
	MoveTo        *string             `json:"move_to,omitempty" jsonschema:"archive, trash, or folder. An empty string leaves mail in place."`
	Folder        *string             `json:"folder,omitempty" jsonschema:"Destination folder ID when move_to is folder"`
	FolderAccount *string             `json:"folder_account,omitempty" jsonschema:"Account ID of the move destination. Defaults to the message's account."`
	Accounts      *[]string           `json:"accounts,omitempty" jsonschema:"Source mail account IDs. An empty list applies to all current and future mail accounts."`
	CopyFolder    *string             `json:"copy_folder,omitempty" jsonschema:"Destination folder ID for a copy. Requires copy_account."`
	CopyAccount   *string             `json:"copy_account,omitempty" jsonschema:"Destination account ID for a copy. Requires copy_folder."`
	ForwardTo     *string             `json:"forward_to,omitempty" jsonschema:"Comma-separated addresses to automatically forward matching mail to"`
	Disabled      *bool               `json:"disabled,omitempty" jsonschema:"Whether the rule is turned off. New MCP rules default to disabled."`
	Sent          *bool               `json:"sent,omitempty" jsonschema:"Apply to sent mail instead of received mail. Sent rules run immediately, cannot check the body, and can only tag, star, copy, or move to a folder on another account or in Local Folders: the copy there is verified before the original goes to Trash. A sent rule that moves to another mail account must list its source accounts, without that account."`
}

type mcpCreateRuleArgs struct {
	Rule mcpRule `json:"rule" jsonschema:"Rule definition with at least one action"`
}

type mcpRuleIDArgs struct {
	RuleID string `json:"rule_id" jsonschema:"Exact id returned by list_rules or create_rule"`
}

// A rule as list_rules returns it, which import_rules takes back: its id is
// replaced by a new one.
type mcpImportRule struct {
	ID string `json:"id,omitempty" jsonschema:"Ignored: each imported rule gets a new id."`
	mcpRule
}

type mcpImportRulesArgs struct {
	Rules []mcpImportRule `json:"rules" jsonschema:"Rule definitions to append in order, at most 100, such as those list_rules returns. Each needs at least one action."`
}

type mcpTestRuleArgs struct {
	RuleID string   `json:"rule_id,omitempty" jsonschema:"A saved rule to test. Omit to test rule instead."`
	Rule   *mcpRule `json:"rule,omitempty" jsonschema:"An unsaved rule definition to test. Actions are not required."`
	Limit  *int     `json:"limit,omitempty" jsonschema:"How many matching messages to list, newest first. Defaults to 20, at most 100."`
}

type mcpRunRuleArgs struct {
	mcpRuleIDArgs
	RequestID string `json:"request_id" jsonschema:"Unique ID for this operation. Reuse it unchanged for retries; retained for one hour while Meron stays running."`
}

type mcpUpdateRuleArgs struct {
	mcpRuleIDArgs
	Rule mcpRule `json:"rule" jsonschema:"Fields to change. Omitted fields keep their saved values."`
}

func (s *mcpService) registerRuleTools(server *mcp.Server, c mcpClient) {
	if !c.ManageRules {
		return
	}
	mcpRegister(s, server, c, "list_rules", "List this device's saved mail rules in evaluation order. Returns each rule's id and full definition, which import_rules accepts back.", mcpReadRules, func(struct{}) string { return "" }, func(_ struct{}, _ mcpClient) (any, error) {
		return s.coreCall("rules.list", struct{}{})
	})
	mcpRegister(s, server, c, "list_rule_targets", "List mail accounts and their cached folder IDs for rule sources and destinations. The optional local entry lists on-device folders that can be used as destinations.", mcpReadRules, func(struct{}) string { return "" }, func(_ struct{}, _ mcpClient) (any, error) {
		return s.coreCall("rules.targets", struct{}{})
	})
	mcpRegister(s, server, c, "create_rule", "Append a mail rule and return it with its new id. Rules are disabled by default. Set disabled to false to enable a new arrival or read rule. Age rules can act on existing Inbox mail and must be enabled in Meron. Omitted conditions match all mail and omitted accounts cover all mail accounts. Retrying creates another rule.", mcpManageRules, func(mcpCreateRuleArgs) string { return "" }, func(args mcpCreateRuleArgs, _ mcpClient) (any, error) {
		if args.Rule.Disabled == nil {
			disabled := true
			args.Rule.Disabled = &disabled
		}
		return s.coreCall("rules.create", args)
	})
	mcpRegister(s, server, c, "import_rules", "Append several mail rules at once, all or none: if one is invalid, nothing is saved and the error names it. Returns the new rules with their ids. Rules are disabled unless disabled is false, and age rules must stay disabled. Retrying creates the rules again.", mcpManageRules, func(mcpImportRulesArgs) string { return "" }, func(args mcpImportRulesArgs, _ mcpClient) (any, error) {
		if len(args.Rules) == 0 {
			return nil, errors.New("rules is empty")
		}
		if len(args.Rules) > 100 {
			return nil, errors.New("at most 100 rules at once")
		}
		rules := make([]mcpRule, len(args.Rules))
		for i, imported := range args.Rules {
			rule := imported.mcpRule
			if rule.Disabled == nil {
				disabled := true
				rule.Disabled = &disabled
			}
			if rule.Trigger != nil && *rule.Trigger == "age" && !*rule.Disabled {
				return nil, fmt.Errorf("rule %d: age rules can act on existing Inbox mail. Save the rule disabled and enable it in Meron.", i+1)
			}
			rules[i] = rule
		}
		return s.coreCall("rules.create_many", map[string]any{"rules": rules})
	})
	mcpRegister(s, server, c, "test_rule", "Dry run: show which mail already on this device a saved or unsaved rule matches, without changing anything. Only accounts this client can read are looked at. Returns the total count, the count per account and folder, how many messages were skipped because their body is not downloaded, and the newest matching messages. Looks in the Inbox, in Sent for rules on sent mail, and in folders named by folder conditions. Disabled rules and rules without actions can be tested.", mcpReadRules, func(mcpTestRuleArgs) string { return "" }, func(args mcpTestRuleArgs, grant mcpClient) (any, error) {
		if (args.RuleID == "") == (args.Rule == nil) {
			return nil, errors.New("pass either rule_id or rule")
		}
		limit := 20
		if args.Limit != nil {
			limit = min(max(*args.Limit, 0), 100)
		}
		visible, err := s.readableAccounts(grant)
		if err != nil {
			return nil, err
		}
		params := map[string]any{"limit": limit, "visible_accounts": visible}
		if args.Rule != nil {
			params["rule"] = args.Rule
		} else {
			params["id"] = args.RuleID
		}
		return s.coreCall("rules.test", params)
	})
	mcpRegister(s, server, c, "run_rule", "Apply one saved, enabled rule to matching mail already on this device, as Run on existing mail does in Meron. Usually returns pending_approval: the user reviews the matches in every account the rule covers inside Meron, and only those messages are acted on. Poll operation_status for the outcome, which gives how many messages were queued. Test with test_rule first. Reuse request_id unchanged for retries.", mcpManageRules, func(mcpRunRuleArgs) string { return "" }, func(args mcpRunRuleArgs, grant mcpClient) (any, error) {
		return s.prepareRunRule(grant, args)
	})
	mcpRegister(s, server, c, "update_rule", "Edit one saved mail rule in place. Pass its rule_id and the fields to change in rule. Omitted fields keep their saved values, including accounts and disabled. Edits apply to future arrival and read events. Include disabled: true when changing an active age rule. Enable age rules in Meron after review.", mcpManageRules, func(mcpUpdateRuleArgs) string { return "" }, func(args mcpUpdateRuleArgs, _ mcpClient) (any, error) {
		return s.coreCall("rules.update", args)
	})
	mcpRegister(s, server, c, "delete_rule", "Remove one saved mail rule by its exact rule_id. Work already queued by that rule may still finish.", mcpManageRules, func(mcpRuleIDArgs) string { return "" }, func(args mcpRuleIDArgs, _ mcpClient) (any, error) {
		return s.coreCall("rules.delete", args)
	})
}

// The IDs of the mail accounts this client may read.
func (s *mcpService) readableAccounts(grant mcpClient) ([]string, error) {
	res, err := s.app.accountList()
	if err != nil {
		return nil, err
	}
	ids := []string{}
	for _, a := range res.(map[string]any)["accounts"].([]Account) {
		if mcpAllows(grant, a.ID) {
			ids = append(ids, a.ID)
		}
	}
	return ids, nil
}

// Running a rule over existing mail can move, forward or copy much of it at
// once, so it waits for the user, who sees what it would take. It runs the
// rule as reviewed: one changed since then is refused.
func (s *mcpService) prepareRunRule(grant mcpClient, args mcpRunRuleArgs) (any, error) {
	if args.RuleID == "" {
		return nil, errors.New("rule_id is required")
	}
	previous, fingerprint, err := s.previousOperation(grant, "run_rule", args.RequestID, args)
	if err != nil {
		return nil, err
	}
	if previous != nil {
		return previous.response(), nil
	}
	listed, err := s.coreCall("rules.list", struct{}{})
	if err != nil {
		return nil, err
	}
	var rule map[string]any
	if rules, ok := listed.(map[string]any)["rules"].([]any); ok {
		for _, item := range rules {
			if r, ok := item.(map[string]any); ok && r["id"] == args.RuleID {
				rule = r
				break
			}
		}
	}
	if rule == nil {
		return nil, fmt.Errorf("no such rule: %s", args.RuleID)
	}
	if disabled, _ := rule["disabled"].(bool); disabled {
		return nil, errors.New("the rule is turned off. Enable it first")
	}
	// The user decides on every account's mail, so the preview shows all of it,
	// and the run takes only what it showed.
	// The rule as shown, not one edited since: the run refuses that anyway.
	tested, err := s.coreCall("rules.test", map[string]any{"rule": rule, "limit": 20, "with_uids": true})
	if err != nil {
		return nil, err
	}
	test, _ := tested.(map[string]any)
	hidden, err := s.coversUnreadableAccounts(grant, rule)
	if err != nil {
		return nil, err
	}
	// Answering at once only when nothing matches would tell whether mail the
	// client can't read does: then the user decides either way.
	if count, _ := test["count"].(float64); count == 0 && !hidden {
		// Kept like any other outcome, so a retry answers the same.
		return s.newOperation(grant, "run_rule", "", args.RequestID, fingerprint, mcpManageRules, false, nil, func() (any, error) {
			return map[string]any{"count": 0}, nil
		}), nil
	}
	only := test["folders"]
	folders := []map[string]any{}
	if list, ok := only.([]any); ok {
		for _, item := range list {
			if folder, ok := item.(map[string]any); ok {
				folders = append(folders, map[string]any{"account": folder["account"], "folder": folder["folder"], "count": folder["count"]})
			}
		}
	}
	preview := map[string]any{"kind": "run_rule", "rule": rule, "count": test["count"], "without_body": test["without_body"], "folders": folders, "messages": test["messages"]}
	return s.newOperation(grant, "run_rule", "", args.RequestID, fingerprint, mcpManageRules, true, preview, func() (any, error) {
		result, err := s.app.runRule(map[string]any{"id": args.RuleID, "expected_rule": rule, "only": only})
		// Approving the run says nothing to the client about mail it can't read.
		if err == nil && hidden {
			return map[string]any{"started": true}, nil
		}
		return result, err
	}), nil
}

// Whether a rule runs on any mail account this client can't read.
func (s *mcpService) coversUnreadableAccounts(grant mcpClient, rule map[string]any) (bool, error) {
	if grant.AllAccounts {
		return false, nil
	}
	covered := []string{}
	if list, ok := rule["accounts"].([]any); ok {
		for _, id := range list {
			if id, ok := id.(string); ok {
				covered = append(covered, id)
			}
		}
	}
	if len(covered) == 0 {
		res, err := s.app.accountList()
		if err != nil {
			return false, err
		}
		for _, a := range res.(map[string]any)["accounts"].([]Account) {
			if !isRSSAccountID(a.ID) {
				covered = append(covered, a.ID)
			}
		}
	}
	for _, id := range covered {
		if !mcpAllows(grant, id) {
			return true, nil
		}
	}
	return false, nil
}
