package main

import (
	"errors"
	"fmt"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"syscall"
)

// prepareCache makes cfg.Cache ready as the gateway starts: a folder of its
// own, private to it, with media-cache/ emptied, and the files that lived in
// users' profiles before the cache did removed from there.
//
// The default cache is in a folder anyone can create in (/dev/shm, the
// temporary folder): one that someone else made, or a link to elsewhere, is
// never trusted with users' mail. The operator's own choice is refused then;
// the default gives way to a new folder of a name no one could guess, so no
// one can keep the gateway from starting by taking its name first. It
// returns the cache folder to use.
func prepareCache(cfg Config) (string, error) {
	cache := cfg.Cache
	if cfg.cacheDefault {
		removeFallbackCaches(cache)
	}
	if err := ownCacheFolder(cache); err != nil {
		if !cfg.cacheDefault {
			return "", err
		}
		fresh, mkErr := os.MkdirTemp(filepath.Dir(cache), filepath.Base(cache)+"-")
		if mkErr != nil {
			return "", fmt.Errorf("%v; and no other: %w", err, mkErr)
		}
		log.Printf("%v; using %s", err, fresh)
		cache = fresh
		if err := ownCacheFolder(cache); err != nil {
			return "", err
		}
	}
	if err := os.RemoveAll(filepath.Join(cache, "media-cache")); err != nil {
		return "", fmt.Errorf("emptying the cache: %w", err)
	}
	if err := os.Mkdir(filepath.Join(cache, "media-cache"), 0o700); err != nil {
		return "", fmt.Errorf("cache: %w", err)
	}
	// Left by gateways from before the cache: mail images and attachments,
	// uploads, in the clear next to the encrypted store.
	profiles, _ := os.ReadDir(filepath.Join(cfg.Data, "users"))
	for _, profile := range profiles {
		if !profile.IsDir() {
			continue
		}
		for _, name := range []string{"media", "secure-media", "outgoing", "cache"} {
			_ = os.RemoveAll(filepath.Join(cfg.Data, "users", profile.Name(), name))
		}
	}
	return cache, nil
}

// ownCacheFolder makes dir if missing, and checks it is a folder, not a
// link, of the gateway's own user, that no one else can open.
func ownCacheFolder(dir string) error {
	if err := os.Mkdir(dir, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return fmt.Errorf("cache %s: %w", dir, err)
	}
	info, err := os.Lstat(dir)
	if err != nil {
		return fmt.Errorf("cache %s: %w", dir, err)
	}
	if !info.IsDir() {
		return fmt.Errorf("cache %s: not a folder", dir)
	}
	if stat, ok := info.Sys().(*syscall.Stat_t); ok && int(stat.Uid) != os.Geteuid() {
		return fmt.Errorf("cache %s: belongs to another user", dir)
	}
	if info.Mode().Perm()&0o077 != 0 {
		return fmt.Errorf("cache %s: others can open it (mode %v); make it 0700", dir, info.Mode().Perm())
	}
	return nil
}

// removeFallbackCaches removes the fresh folders earlier runs fell back to
// beside the default cache (named <default>-<random>) and left behind, by a
// crash or a kill: the gateway's own only, never another user's.
func removeFallbackCaches(cache string) {
	matches, _ := filepath.Glob(filepath.Join(filepath.Dir(cache), filepath.Base(cache)+"-*"))
	for _, dir := range matches {
		info, err := os.Lstat(dir)
		if err != nil || !info.IsDir() {
			continue
		}
		if stat, ok := info.Sys().(*syscall.Stat_t); !ok || int(stat.Uid) != os.Geteuid() {
			continue
		}
		_ = os.RemoveAll(dir)
	}
}

// removeCache removes a fallback cache as the gateway stops: no later run
// could find it by name. The default and the operator's own are emptied by
// the next start instead.
func removeCache(cfg Config, cache string) {
	if cfg.cacheDefault && cache != cfg.Cache {
		_ = os.RemoveAll(cache)
	}
}
