#!/usr/bin/env python3
"""Render Homebrew Tap and Scoop Bucket manifests from release SHA256SUMS.txt."""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

REPO_OWNER = "armaniacs"
REPO_NAME = "pdfukei"
GITHUB_URL = f"https://github.com/{REPO_OWNER}/{REPO_NAME}"
HOMEPAGE_URL = f"https://{REPO_OWNER}.github.io/{REPO_NAME}/"
LICENSE_ID = "Apache-2.0"

SEMVER_RE = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$"
)
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")

ASSET_MACOS_CLI = "pdfukei-cli-macos-arm64.tar.gz"
ASSET_MACOS_CLI_INTEL = "pdfukei-cli-macos-x86_64.tar.gz"
ASSET_LINUX_CLI_X86_64 = "pdfukei-cli-linux-x86_64.tar.gz"
ASSET_LINUX_CLI_AARCH64 = "pdfukei-cli-linux-aarch64.tar.gz"
ASSET_MACOS_GUI = "pdfukei-gui-macos-arm64.app.zip"
ASSET_WINDOWS_CLI = "pdfukei-cli-windows-x86_64.zip"
ASSET_WINDOWS_GUI = "pdfukei-gui-windows-x86_64.zip"


def normalize_version(raw_version: str) -> str:
    """Strip a leading 'v' and validate strict SemVer formatting."""
    version = raw_version.strip().removeprefix("v")
    if not SEMVER_RE.fullmatch(version):
        raise ValueError(f"invalid SemVer version: {raw_version!r}")
    return version


def parse_checksums(path: Path) -> dict[str, str]:
    """Parse sha256sum output and verify 64-char lowercase hex digests."""
    if not path.is_file():
        raise FileNotFoundError(f"checksums file not found: {path}")

    checksums: dict[str, str] = {}
    for lineno, raw_line in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        line = raw_line.strip()
        if not line:
            continue
        parts = line.split(maxsplit=1)
        if len(parts) != 2:
            raise ValueError(f"{path}:{lineno}: expected '<sha256> <filename>', got {raw_line!r}")
        digest, raw_name = parts[0], parts[1].strip()
        if not SHA256_RE.fullmatch(digest):
            raise ValueError(f"{path}:{lineno}: invalid SHA-256 digest: {digest!r}")
        filename = Path(raw_name).name
        if filename in checksums and checksums[filename] != digest:
            raise ValueError(f"{path}:{lineno}: conflicting SHA-256 for {filename}")
        checksums[filename] = digest
    return checksums


def require_digest(checksums: dict[str, str], asset: str) -> str:
    """Return a validated SHA-256 digest for the given asset or raise ValueError."""
    digest = checksums.get(asset)
    if digest is None:
        raise ValueError(f"missing checksum for required asset: {asset}")
    return digest


def build_scoop_manifest(
    version: str,
    asset: str,
    sha256: str,
    description: str,
    extra: dict[str, object],
) -> dict[str, object]:
    """Build a Scoop manifest payload shared by CLI and GUI packages."""
    base_url = f"{GITHUB_URL}/releases/download"
    manifest: dict[str, object] = {
        "version": version,
        "description": description,
        "homepage": GITHUB_URL,
        "license": LICENSE_ID,
        "architecture": {
            "64bit": {
                "url": f"{base_url}/v{version}/{asset}",
                "hash": sha256,
            }
        },
        **extra,
        "checkver": {
            "github": GITHUB_URL,
        },
        "autoupdate": {
            "architecture": {
                "64bit": {
                    "url": f"{base_url}/v$version/{asset}",
                }
            },
            "hash": {
                "url": "$baseurl/SHA256SUMS.txt",
            },
        },
    }
    return manifest


def write_scoop_manifests(scoop_dir: Path, version: str, checksums: dict[str, str]) -> None:
    """Render Scoop CLI and GUI manifests into scoop_dir."""
    cli_sha = require_digest(checksums, ASSET_WINDOWS_CLI)
    gui_sha = require_digest(checksums, ASSET_WINDOWS_GUI)

    cli_manifest = build_scoop_manifest(
        version=version,
        asset=ASSET_WINDOWS_CLI,
        sha256=cli_sha,
        description="Losslessly split scanned 2-page spread PDFs into single pages (CLI)",
        extra={
            "bin": "pdfukei.exe",
        },
    )
    gui_manifest = build_scoop_manifest(
        version=version,
        asset=ASSET_WINDOWS_GUI,
        sha256=gui_sha,
        description="Losslessly split scanned 2-page spread PDFs into single pages (Desktop GUI)",
        extra={
            "bin": [["pdfukei.exe", "pdfukei-gui"]],
            "shortcuts": [["pdfukei.exe", "pdfukei"]],
            "notes": [
                "Requires Microsoft Edge WebView2 Runtime (built into Windows 11).",
                "The GUI binary is aliased on PATH as 'pdfukei-gui' so it can coexist with the CLI package.",
                "Because the release binary is currently unsigned, Windows SmartScreen may ask for confirmation on first launch ('More info' -> 'Run anyway').",
            ],
        },
    )

    scoop_dir.mkdir(parents=True, exist_ok=True)
    for name, payload in (("pdfukei.json", cli_manifest), ("pdfukei-gui.json", gui_manifest)):
        out_path = scoop_dir / name
        out_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")


def write_homebrew_manifests(homebrew_dir: Path, version: str, checksums: dict[str, str]) -> None:
    """Render Homebrew Formula and Cask files into homebrew_dir."""
    macos_arm_sha = require_digest(checksums, ASSET_MACOS_CLI)
    macos_intel_sha = require_digest(checksums, ASSET_MACOS_CLI_INTEL)
    linux_intel_sha = require_digest(checksums, ASSET_LINUX_CLI_X86_64)
    linux_arm_sha = require_digest(checksums, ASSET_LINUX_CLI_AARCH64)
    gui_sha = require_digest(checksums, ASSET_MACOS_GUI)

    base_url = f"{GITHUB_URL}/releases/download/v{version}"
    formula_text = f"""# Generated by scripts/render-package-manifests.py. Do not edit by hand.
class Pdfukei < Formula
  desc "Losslessly split scanned 2-page spread PDFs into single pages"
  homepage "{GITHUB_URL}"
  version "{version}"
  license "{LICENSE_ID}"

  on_macos do
    on_arm do
      url "{base_url}/{ASSET_MACOS_CLI}"
      sha256 "{macos_arm_sha}"
    end
    on_intel do
      url "{base_url}/{ASSET_MACOS_CLI_INTEL}"
      sha256 "{macos_intel_sha}"
    end
  end

  on_linux do
    on_arm do
      url "{base_url}/{ASSET_LINUX_CLI_AARCH64}"
      sha256 "{linux_arm_sha}"
    end
    on_intel do
      url "{base_url}/{ASSET_LINUX_CLI_X86_64}"
      sha256 "{linux_intel_sha}"
    end
  end

  def install
    bin.install "pdfukei"
  end

  test do
    assert_match version.to_s, shell_output("#{{bin}}/pdfukei --version")
  end
end
"""

    cask_text = f"""# Generated by scripts/render-package-manifests.py. Do not edit by hand.
cask "pdfukei" do
  version "{version}"
  sha256 "{gui_sha}"

  url "{GITHUB_URL}/releases/download/v#{{version}}/{ASSET_MACOS_GUI}"
  name "pdfukei"
  desc "Desktop GUI for losslessly splitting scanned 2-page spread PDFs"
  homepage "{HOMEPAGE_URL}"

  depends_on macos: :big_sur
  depends_on arch: :arm64

  app "pdfukei.app"

  zap trash: [
    "~/Library/Application Support/dev.pdfukei.app",
    "~/Library/Caches/dev.pdfukei.app",
    "~/Library/Preferences/dev.pdfukei.app.plist",
    "~/Library/Saved Application State/dev.pdfukei.app.savedState",
  ]

  caveats <<~EOS
    pdfukei.app is currently an unsigned open-source release.
    If macOS Gatekeeper blocks the first launch, allow it in:
      System Settings -> Privacy & Security -> Open Anyway
    or run:
      xattr -dr com.apple.quarantine /Applications/pdfukei.app
  EOS
end
"""

    formula_dir = homebrew_dir / "Formula"
    cask_dir = homebrew_dir / "Casks"
    formula_dir.mkdir(parents=True, exist_ok=True)
    cask_dir.mkdir(parents=True, exist_ok=True)
    (formula_dir / "pdfukei.rb").write_text(formula_text, encoding="utf-8")
    (cask_dir / "pdfukei.rb").write_text(cask_text, encoding="utf-8")


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Render Scoop Bucket and Homebrew Tap manifests from SHA256SUMS.txt."
    )
    parser.add_argument("--version", required=True, help="Release SemVer (e.g. 0.9.1 or v0.9.1)")
    parser.add_argument("--checksums", required=True, type=Path, help="Path to SHA256SUMS.txt")
    parser.add_argument("--scoop-dir", type=Path, help="Output directory for Scoop manifests")
    parser.add_argument("--homebrew-dir", type=Path, help="Output directory for Homebrew Tap")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.scoop_dir is None and args.homebrew_dir is None:
        print("ERROR: specify at least one of --scoop-dir or --homebrew-dir", file=sys.stderr)
        return 2

    try:
        version = normalize_version(args.version)
        checksums = parse_checksums(args.checksums)
        if args.scoop_dir is not None:
            write_scoop_manifests(args.scoop_dir, version, checksums)
        if args.homebrew_dir is not None:
            write_homebrew_manifests(args.homebrew_dir, version, checksums)
    except (FileNotFoundError, ValueError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
