package main

import (
	"crypto/rand"
	"errors"
	"io"
	"io/fs"
	"os"
	"strconv"
)

// removeTree removes dir, which a worker may have filled, and all in it. As
// os.RemoveAll, but it stops at no folder the worker made unreadable (as it may
// without its sandbox, or by making it so), nor at folders in
// folders so deep that each step down would cost an open file: every folder
// is moved up into dir before it is emptied. Links are removed, not followed.
// Nothing else may be adding to dir.
func removeTree(dir string) error {
	info, err := os.Lstat(dir)
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	if !info.IsDir() {
		return os.Remove(dir)
	}
	if err := os.Chmod(dir, 0o700); err != nil {
		return err
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		return err
	}
	defer func() { _ = root.Close() }()
	// Names no worker could have taken.
	prefix := rand.Text() + "-"
	moved := 0
	folders := []string{"."}
	for len(folders) > 0 {
		folder := folders[len(folders)-1]
		folders = folders[:len(folders)-1]
		names, err := folderNames(root, folder)
		if err != nil {
			return err
		}
		for _, name := range names {
			path := folder + "/" + name
			info, err := root.Lstat(path)
			if err != nil {
				return err
			}
			if !info.IsDir() {
				if err := root.Remove(path); err != nil {
					return err
				}
				continue
			}
			// Moving a folder writes to it (its "..").
			if err := root.Chmod(path, 0o700); err != nil {
				return err
			}
			to := prefix + strconv.Itoa(moved)
			moved++
			if err := root.Rename(path, to); err != nil {
				return err
			}
			folders = append(folders, to)
		}
		if folder != "." {
			if err := root.Remove(folder); err != nil {
				return err
			}
		}
	}
	return os.Remove(dir)
}

func folderNames(root *os.Root, folder string) ([]string, error) {
	dir, err := root.Open(folder)
	if err != nil {
		return nil, err
	}
	defer func() { _ = dir.Close() }()
	names, err := dir.Readdirnames(-1)
	if errors.Is(err, io.EOF) {
		err = nil
	}
	return names, err
}
