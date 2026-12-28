#!/usr/bin/env python3
"""Stage the bundled orono-tiny model into a GUI package directory.

Reads scripts/ocr-models-orono-tiny.json (pinned base URL + SHA-256), downloads
`<base_url>/<file_name>` to <dest>/ocr-models/<target_subdir>/<file_name>, and
verifies the digest.
Files that already exist with a matching digest are skipped, so repeated runs
are cheap and offline-friendly. Layout matches the core `Bundled` resolution
(`ocr-models` beside the executable / in `.app/Contents/Resources`).
"""

import argparse
import json
import os
import sys
import tempfile
import time
import urllib.request

_SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
if _SCRIPT_DIR not in sys.path:
    sys.path.insert(0, _SCRIPT_DIR)

from _hash import sha256_file  # noqa: E402

USAGE = "stage-ocr-models.py <dest-dir> [--manifest PATH] [--retries N]"
DEFAULT_MANIFEST_NAME = "ocr-models-orono-tiny.json"


def build_parser():
    parser = argparse.ArgumentParser(
        prog="stage-ocr-models.py",
        usage=USAGE,
        description=__doc__,
        add_help=False,
        allow_abbrev=False,
    )
    parser.add_argument(
        "dest",
        metavar="dest-dir",
        help="destination directory to stage the model files into",
    )
    parser.add_argument(
        "--manifest",
        metavar="PATH",
        help="model manifest JSON (default: scripts/ocr-models-orono-tiny.json)",
    )
    parser.add_argument(
        "--retries",
        metavar="N",
        type=int,
        default=3,
        help="download attempts per file (default: 3)",
    )
    return parser


def download(url, tmp_path, retries):
    last_error = None
    for attempt in range(1, retries + 1):
        try:
            request = urllib.request.Request(url, headers={"User-Agent": "pdfukei-model-staging"})
            with urllib.request.urlopen(request, timeout=120) as response:
                if response.status != 200:
                    raise RuntimeError(f"HTTP {response.status} for {url}")
                with open(tmp_path, "wb") as handle:
                    while True:
                        chunk = response.read(1024 * 1024)
                        if not chunk:
                            break
                        handle.write(chunk)
            return
        except Exception as error:  # noqa: BLE001 - retry then fail loudly
            last_error = error
            print(f"attempt {attempt}/{retries} failed for {url}: {error}", file=sys.stderr)
            time.sleep(2 * attempt)
    raise RuntimeError(f"download failed after {retries} attempts: {url}: {last_error}")


def main(argv):
    parser = build_parser()
    if len(argv) < 2:
        print(parser.format_usage(), end="")
        return 2
    if argv[1] in ("-h", "--help"):
        print(parser.format_usage(), end="")
        return 0
    args, extras = parser.parse_known_args(argv[1:])
    if extras:
        print(f"unknown argument: {extras[0]}", file=sys.stderr)
        return 2
    dest = args.dest
    manifest = args.manifest
    retries = args.retries
    if manifest is None:
        manifest = os.path.join(_SCRIPT_DIR, DEFAULT_MANIFEST_NAME)
    with open(manifest, "r", encoding="utf-8") as handle:
        spec = json.load(handle)
    base_url = spec["base_url"].rstrip("/")
    root_subdir = spec.get("root_subdir", "ocr-models")
    staged = 0
    for asset in spec["assets"]:
        url = f"{base_url}/{asset['file_name']}"
        target_dir = os.path.join(dest, root_subdir, spec["target_subdir"])
        target_path = os.path.join(target_dir, asset["file_name"])
        os.makedirs(target_dir, exist_ok=True)
        if os.path.isfile(target_path):
            try:
                if sha256_file(target_path).lower() == asset["sha256_hex"].lower():
                    print(f"skip (verified): {target_path}")
                    continue
                print(f"replacing (digest mismatch): {target_path}")
            except OSError as error:
                print(f"replacing (unreadable): {target_path}: {error}")
        fd, tmp_path = tempfile.mkstemp(dir=target_dir, prefix=".stage-")
        os.close(fd)
        try:
            download(url, tmp_path, retries)
            actual = sha256_file(tmp_path)
            if actual.lower() != asset["sha256_hex"].lower():
                raise RuntimeError(
                    f"SHA-256 mismatch for {url}: expected {asset['sha256_hex']}, got {actual}"
                )
            os.replace(tmp_path, target_path)
        finally:
            try:
                os.remove(tmp_path)
            except OSError:
                pass
        print(f"staged: {target_path}")
        staged += 1
    print(f"done: {staged} downloaded, manifest {manifest}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
