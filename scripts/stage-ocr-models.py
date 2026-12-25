#!/usr/bin/env python3
"""Stage the bundled orono-tiny model into a GUI package directory.

Reads scripts/ocr-models-orono-tiny.json (pinned base URL + SHA-256), downloads
`<base_url>/<file_name>` to <dest>/ocr-models/<target_subdir>/<file_name>, and
verifies the digest.
Files that already exist with a matching digest are skipped, so repeated runs
are cheap and offline-friendly. Layout matches the core `Bundled` resolution
(`ocr-models` beside the executable / in `.app/Contents/Resources`).

Usage: stage-ocr-models.py <dest-dir> [--manifest PATH] [--retries N]
"""

import hashlib
import json
import os
import sys
import tempfile
import time
import urllib.request


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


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
    if len(argv) < 2 or argv[1] in ("-h", "--help"):
        print("usage: stage-ocr-models.py <dest-dir> [--manifest PATH] [--retries N]")
        return 0 if len(argv) >= 2 else 2
    dest = argv[1]
    manifest = None
    retries = 3
    args = argv[2:]
    i = 0
    while i < len(args):
        if args[i] == "--manifest":
            i += 1
            manifest = args[i]
        elif args[i] == "--retries":
            i += 1
            retries = int(args[i])
        else:
            print(f"unknown argument: {args[i]}", file=sys.stderr)
            return 2
        i += 1
    if manifest is None:
        manifest = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ocr-models-orono-tiny.json")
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
