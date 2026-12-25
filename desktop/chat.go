package meron

import "errors"

// chatSend sends a chat message. Its files come from the page by key, as a
// mail's do, and the core copies them, so the composer's can go after that.
func (a *App) chatSend(payload map[string]any) (any, error) {
	if a.sidecar == nil || !a.sidecar.Started() {
		return nil, a.engineUnavailable()
	}
	call, keys, err := withChatFiles(payload)
	if err != nil {
		return nil, err
	}
	res, err := a.sidecar.Call("chat.send", call)
	if err != nil {
		return nil, err
	}
	composerFiles.release(keys)
	return res, nil
}

// withChatFiles is payload with the path of each file for its key; and the
// keys.
func withChatFiles(payload map[string]any) (map[string]any, []string, error) {
	files, _ := payload["files"].([]any)
	if len(files) == 0 {
		return payload, nil, nil
	}
	attachments := make([]AttachmentInput, 0, len(files))
	about := make([]map[string]any, 0, len(files))
	for _, file := range files {
		fields, _ := file.(map[string]any)
		key, _ := fields["key"].(string)
		name, _ := fields["name"].(string)
		mime, _ := fields["mime"].(string)
		if !isComposerFileKey(key) {
			return nil, nil, errors.New("invalid attachment key")
		}
		width, _ := fields["width"].(float64)
		height, _ := fields["height"].(float64)
		voice, _ := fields["voice"].(bool)
		duration, _ := fields["duration_ms"].(float64)
		about = append(about, map[string]any{
			"width": int(width), "height": int(height), "voice": voice, "duration_ms": int64(duration),
		})
		attachments = append(attachments, AttachmentInput{Key: key, Filename: name, Mime: mime})
	}
	resolved, err := sidecarAttachments(attachments)
	if err != nil {
		return nil, nil, err
	}
	call := make(map[string]any, len(payload))
	for key, value := range payload {
		call[key] = value
	}
	paths := make([]any, 0, len(resolved))
	for i, file := range resolved {
		sent := about[i]
		sent["path"], sent["name"], sent["mime"] = file["path"], file["filename"], file["mime"]
		paths = append(paths, sent)
	}
	call["files"] = paths
	return call, composerKeys(attachments), nil
}
