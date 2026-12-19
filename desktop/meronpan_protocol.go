package meron

// Meronpan MCP protocol constants and types.
// Copied from github.com/nonbili/meronpan/protocol/protocol.go (ProtocolVersion "1")
// so Meron builds standalone without a published meronpan Go module.

const (
	meronpanProtocolVersion = "1"
	meronpanDefaultPort     = 43828

	meronpanToolCapabilities       = "meron.capabilities"
	meronpanToolBackends           = "meron.backends"
	meronpanToolTranslateLanguages = "meron.translate.languages"
	meronpanToolTranslateText      = "meron.translate.text"
	meronpanToolTranslateHTML      = "meron.translate.html"
	meronpanFeatureTranslateHTML   = "translate_html"
)

type meronpanProblem string

const (
	meronpanProblemAgentNotFound       meronpanProblem = "agent_not_found"
	meronpanProblemAgentAuth           meronpanProblem = "agent_auth"
	meronpanProblemUnknownLanguage     meronpanProblem = "unknown_language"
	meronpanProblemUnsupportedLanguage meronpanProblem = "unsupported_language"
	meronpanProblemOffline             meronpanProblem = "offline"
	meronpanProblemDownloadFailed      meronpanProblem = "download_failed"
	meronpanProblemBadOutput           meronpanProblem = "bad_output"
	meronpanProblemTooLong             meronpanProblem = "too_long"
	meronpanProblemTimeout             meronpanProblem = "timeout"
	meronpanProblemFailed              meronpanProblem = "failed"
)

type meronpanBackendRef struct {
	ID       string `json:"id"`
	Name     string `json:"name"`
	OnDevice bool   `json:"onDevice"`
}

type meronpanBackendInfo struct {
	ID        string `json:"id"`
	Name      string `json:"name"`
	Available bool   `json:"available"`
	OnDevice  bool   `json:"onDevice"`
}

type meronpanCapabilitiesInput struct {
	Backend string `json:"backend,omitempty"`
}

type meronpanCapabilitiesOutput struct {
	ProtocolVersion string              `json:"protocolVersion"`
	Backend         *meronpanBackendRef `json:"backend,omitempty"`
	OnDevice        bool                `json:"onDevice"`
	Features        []string            `json:"features"`
}

type meronpanBackendsInput struct{}

type meronpanBackendsOutput struct {
	Backends []meronpanBackendInfo `json:"backends"`
}

type meronpanLanguagesInput struct{}

type meronpanLanguagesOutput struct {
	Tags []string `json:"tags"`
}

type meronpanTranslateTextInput struct {
	Text           string `json:"text"`
	TargetLanguage string `json:"targetLanguage"`
	Backend        string `json:"backend,omitempty"`
}

type meronpanTranslateHTMLInput struct {
	HTML           string `json:"html"`
	TargetLanguage string `json:"targetLanguage"`
	Backend        string `json:"backend"`
}

type meronpanTranslateTextOutput struct {
	Text           string          `json:"text,omitempty"`
	SourceLanguage string          `json:"sourceLanguage,omitempty"`
	Backend        string          `json:"backend,omitempty"`
	Problem        meronpanProblem `json:"problem,omitempty"`
}
