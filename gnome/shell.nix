{ pkgs ? import <nixpkgs> {} }:

# The GNOME front-end: Rust plus the GTK 4, libadwaita and WebKitGTK
# development files. The core it talks to is built from ../meron-core, which
# also needs D-Bus for the keyring.
pkgs.mkShell {
  packages = with pkgs; [
    cargo
    rustc
    rustfmt
    clippy
    pkg-config
    gtk4
    libadwaita
    webkitgtk_6_0
    dbus
  ];
}
