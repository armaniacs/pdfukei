#!/usr/bin/env bash
# Shared helper: print the [package].version value from a Cargo.toml manifest.

cargo_package_version() {
  local manifest="${1:?manifest path required}"
  awk '
    /^\[package\]$/ { in_pkg = 1; next }
    /^\[/ { in_pkg = 0 }
    in_pkg && /^version[[:space:]]*=[[:space:]]*"/ {
      sub(/^[^"]*"/, "")
      sub(/".*$/, "")
      print
      exit
    }
  ' "$manifest"
}
