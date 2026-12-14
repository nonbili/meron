{ pkgs ? import <nixpkgs> {} }:

let
  # On macOS the Apple toolchain has to stay in charge: Go/cgo, Wails, codesign
  # and altool all break in confusing ways once nix's stdenv C toolchain takes
  # over, because it hijacks cc, DEVELOPER_DIR/SDKROOT and xcrun. mkShellNoCC
  # keeps nix out of the compiler's way — this shell is only here for the tools
  # below, above all rustup, which the universal Mac App Store build needs for
  # the second Rust target. Linux does want a compiler, for cgo and webkit.
  mkShell = if pkgs.stdenv.hostPlatform.isDarwin then pkgs.mkShellNoCC else pkgs.mkShell;
in
mkShell {
  packages = with pkgs; [
    bun
    coreutils
    go
    protobuf
    rustup
    sqlite
  ] ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
    dbus
    gcc
    gtk4
    pkg-config
    webkitgtk_6_0
  ];

  shellHook = ''
    ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
      export GIO_MODULE_DIR="${pkgs.glib-networking}/lib/gio/modules"
      export XDG_DATA_DIRS="${pkgs.gtk4}/share:${pkgs.gsettings-desktop-schemas}/share:''${XDG_DATA_DIRS:-}"
    ''}
    # Where `go install` puts the Wails CLI, so `bun run dev` finds it.
    export PATH="$(go env GOPATH)/bin:$PATH"
    echo "Meron dev shell: bun, Go, Rust, protoc, and sqlite are available."
    echo "Install the Wails CLI with: go install github.com/wailsapp/wails/v3/cmd/wails3@v3.1.0"
  '';
}
