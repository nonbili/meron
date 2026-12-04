package meron

import (
	"encoding/json"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"runtime"
	"strings"
)

// meronpanAppInfo is the discovery file Meronpan writes to
// <os.UserConfigDir()>/meronpan/app.json.
type meronpanAppInfo struct {
	Executable      string `json:"executable"`
	Port            int    `json:"port"`
	Version         string `json:"version"`
	ProtocolVersion string `json:"protocolVersion"`
}

func meronpanAppJSONPath() string {
	dir, err := os.UserConfigDir()
	if err != nil || dir == "" {
		return ""
	}
	return filepath.Join(dir, "meronpan", "app.json")
}

func readMeronpanAppInfoFrom(p string) (meronpanAppInfo, bool) {
	if strings.TrimSpace(p) == "" {
		return meronpanAppInfo{}, false
	}
	raw, err := os.ReadFile(p)
	if err != nil {
		return meronpanAppInfo{}, false
	}
	var info meronpanAppInfo
	if err := json.Unmarshal(raw, &info); err != nil {
		return meronpanAppInfo{}, false
	}
	info.Executable = strings.TrimSpace(info.Executable)
	info.Version = strings.TrimSpace(info.Version)
	info.ProtocolVersion = strings.TrimSpace(info.ProtocolVersion)
	if info.Port < 1024 || info.Port > 65535 {
		info.Port = 0
	}
	if info.Executable == "" && info.Port == 0 {
		return meronpanAppInfo{}, false
	}
	return info, true
}

func readMeronpanAppInfo() (meronpanAppInfo, bool) {
	return readMeronpanAppInfoFrom(meronpanAppJSONPath())
}

type meronpanDiscoverEnv struct {
	goos            string
	customPath      string
	appInfo         *meronpanAppInfo
	homeDir         string
	localAppData    string
	programFiles    string
	programFilesX86 string
	lookPath        func(string) (string, error)
	fileExists      func(string) bool
}

func joinOSPath(goos string, elems ...string) string {
	if goos == "windows" {
		cleaned := make([]string, 0, len(elems))
		for _, e := range elems {
			e = strings.Trim(e, `\/`)
			if e != "" {
				cleaned = append(cleaned, e)
			}
		}
		return strings.Join(cleaned, `\`)
	}
	return path.Join(elems...)
}

// meronpanCandidatePaths returns the ordered candidate executable paths to probe
// for a given OS and environment. Pure so discovery can be table-tested per OS.
func meronpanCandidatePaths(env meronpanDiscoverEnv) []string {
	var out []string
	add := func(p string) {
		p = strings.TrimSpace(p)
		if p != "" {
			out = append(out, p)
		}
	}

	if custom := strings.TrimSpace(env.customPath); custom != "" {
		if env.goos == "darwin" && strings.HasSuffix(strings.ToLower(custom), ".app") {
			add(joinOSPath(env.goos, custom, "Contents", "MacOS", "Meronpan"))
			add(joinOSPath(env.goos, custom, "Contents", "MacOS", "meronpan"))
		} else {
			add(custom)
		}
	}

	switch env.goos {
	case "darwin":
		add("/Applications/Meronpan.app/Contents/MacOS/Meronpan")
		add("/Applications/Meronpan.app/Contents/MacOS/meronpan")
		if env.homeDir != "" {
			add(joinOSPath(env.goos, env.homeDir, "Applications", "Meronpan.app", "Contents", "MacOS", "Meronpan"))
			add(joinOSPath(env.goos, env.homeDir, "Applications", "Meronpan.app", "Contents", "MacOS", "meronpan"))
		}
	case "windows":
		if env.localAppData != "" {
			add(joinOSPath(env.goos, env.localAppData, "Programs", "Meronpan", "meronpan.exe"))
		}
		if env.programFiles != "" {
			add(joinOSPath(env.goos, env.programFiles, "Meronpan", "meronpan.exe"))
		}
		if env.programFilesX86 != "" {
			add(joinOSPath(env.goos, env.programFilesX86, "Meronpan", "meronpan.exe"))
		}
	default: // linux and other unix
		if env.homeDir != "" {
			add(joinOSPath(env.goos, env.homeDir, ".local", "bin", "meronpan"))
		}
		add("/usr/bin/meronpan")
		add("/usr/local/bin/meronpan")
		add("/opt/meronpan/meronpan")
	}

	return out
}

func resolveMeronpanBinary(env meronpanDiscoverEnv) (string, bool) {
	exists := env.fileExists
	if exists == nil {
		exists = isExecutableFile
	}
	lookPath := env.lookPath
	if lookPath == nil {
		lookPath = exec.LookPath
	}

	// Custom path always wins if provided and present.
	if strings.TrimSpace(env.customPath) != "" {
		customOnly := meronpanDiscoverEnv{goos: env.goos, customPath: env.customPath}
		for _, p := range meronpanCandidatePaths(customOnly) {
			if exists(p) {
				return p, true
			}
		}
	}

	// app.json executable takes priority over known-path heuristics when present
	// on disk; if missing or stale, fall back to known paths below.
	if env.appInfo != nil && strings.TrimSpace(env.appInfo.Executable) != "" {
		if exists(env.appInfo.Executable) {
			return env.appInfo.Executable, true
		}
	}

	// On Linux, check PATH first so user-installed binaries take priority.
	if env.goos == "linux" {
		if p, err := lookPath("meronpan"); err == nil && p != "" && exists(p) {
			return p, true
		}
	}

	for _, p := range meronpanCandidatePaths(meronpanDiscoverEnv{
		goos:            env.goos,
		homeDir:         env.homeDir,
		localAppData:    env.localAppData,
		programFiles:    env.programFiles,
		programFilesX86: env.programFilesX86,
	}) {
		if exists(p) {
			return p, true
		}
	}

	// Fallback PATH lookup on macOS/Windows.
	if env.goos != "linux" {
		bin := "meronpan"
		if env.goos == "windows" {
			bin = "meronpan.exe"
		}
		if p, err := lookPath(bin); err == nil && p != "" && exists(p) {
			return p, true
		}
	}
	return "", false
}

func findMeronpanBinary(customPath string) (string, bool) {
	var appInfoPtr *meronpanAppInfo
	if info, ok := readMeronpanAppInfo(); ok {
		appInfoPtr = &info
	}
	return findMeronpanBinaryWithInfo(customPath, appInfoPtr)
}

func findMeronpanBinaryWithInfo(customPath string, appInfo *meronpanAppInfo) (string, bool) {
	home, _ := os.UserHomeDir()
	return resolveMeronpanBinary(meronpanDiscoverEnv{
		goos:            runtime.GOOS,
		customPath:      customPath,
		appInfo:         appInfo,
		homeDir:         home,
		localAppData:    os.Getenv("LOCALAPPDATA"),
		programFiles:    os.Getenv("ProgramFiles"),
		programFilesX86: os.Getenv("ProgramFiles(x86)"),
		lookPath:        exec.LookPath,
		fileExists:      isExecutableFile,
	})
}

func isExecutableFile(p string) bool {
	info, err := os.Stat(filepath.Clean(p))
	if err != nil || info.IsDir() {
		return false
	}
	if runtime.GOOS == "windows" {
		return true
	}
	return info.Mode()&0o111 != 0
}
