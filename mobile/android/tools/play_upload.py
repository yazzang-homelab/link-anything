#!/usr/bin/env python3
"""Upload a signed Link Anything AAB to a Google Play track (Android Publisher API v3).

Everything happens inside a single Play "edit", so nothing becomes visible until the final commit:

  1. authenticate with a service-account key (JWT bearer grant, RS256)
  2. open an edit, print every track, the countries of --track and the store listing, and refuse to
     continue unless --version-code is higher than every version code already uploaded
  3. (with --submit) upload the bundle and confirm Play read the same version code and SHA-256
  4. assign it to --track with --status and localized release notes
  5. validate + commit the edit

Without --submit the edit is deleted after step 2 (dry run). Any failure deletes the edit, leaving
Play unchanged.

NOTE: the Publisher API cannot create a new app or accept the very first bundle of an app. Create
the app in Play Console and upload the first AAB there once; this script handles every release after.

Usage:
  play_upload.py --key-file sa.json --package <application id> --aab app-release.aab \
      --version-code 12000 --track internal --status draft \
      --notes en-US="Bug fixes" --notes ko-KR="버그 수정" [--release-name "12000 (0.6.0)"] [--submit]

Requires: Python 3.9+, `cryptography`.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding

API_ROOT = "https://androidpublisher.googleapis.com/androidpublisher/v3/applications"
UPLOAD_ROOT = "https://androidpublisher.googleapis.com/upload/androidpublisher/v3/applications"
SCOPE = "https://www.googleapis.com/auth/androidpublisher"
TRACKS = ("internal", "alpha", "beta", "production")
NOTES_MAX_CHARS = 500


class PlayApiError(RuntimeError):
    pass


def _b64url(raw: bytes) -> str:
    return base64.urlsafe_b64encode(raw).rstrip(b"=").decode("ascii")


def fetch_access_token(service_account: dict) -> str:
    issued = int(time.time())
    header = _b64url(json.dumps({"alg": "RS256", "typ": "JWT"}).encode())
    claims = _b64url(
        json.dumps(
            {
                "iss": service_account["client_email"],
                "scope": SCOPE,
                "aud": service_account["token_uri"],
                "iat": issued,
                "exp": issued + 3600,
            }
        ).encode()
    )
    unsigned = f"{header}.{claims}".encode()
    key = serialization.load_pem_private_key(service_account["private_key"].encode(), password=None)
    signature = key.sign(unsigned, padding.PKCS1v15(), hashes.SHA256())
    form = urllib.parse.urlencode(
        {
            "grant_type": "urn:ietf:params:oauth:grant-type:jwt-bearer",
            "assertion": f"{header}.{claims}.{_b64url(signature)}",
        }
    ).encode()
    req = urllib.request.Request(
        service_account["token_uri"],
        data=form,
        method="POST",
        headers={"Content-Type": "application/x-www-form-urlencoded"},
    )
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
            return json.load(resp)["access_token"]
    except urllib.error.HTTPError as exc:  # never echo the key, only the server's answer
        raise SystemExit(f"OAuth token request failed: HTTP {exc.code} {exc.read()[:400]!r}") from None


class PlayClient:
    def __init__(self, token: str, package: str) -> None:
        self._token = token
        self._package = package

    def request(self, method: str, path: str, *, json_body: dict | None = None,
                media: bytes | None = None, timeout: int = 60) -> dict:
        root = UPLOAD_ROOT if media is not None else API_ROOT
        url = f"{root}/{self._package}{path}"
        headers = {"Authorization": f"Bearer {self._token}"}
        data = None
        if media is not None:
            data = media
            headers["Content-Type"] = "application/octet-stream"
        elif json_body is not None:
            data = json.dumps(json_body).encode()
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(url, data=data, method=method, headers=headers)
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                body = resp.read()
        except urllib.error.HTTPError as exc:
            raise PlayApiError(f"{method} {path}: HTTP {exc.code} {exc.read()[:800].decode(errors='replace')}") from None
        except OSError as exc:
            raise PlayApiError(f"{method} {path}: {exc}") from None
        return json.loads(body) if body else {}


def parse_notes(values: list[str]) -> list[dict]:
    notes = []
    for item in values:
        lang, sep, text = item.partition("=")
        if not sep or not lang or not text:
            raise SystemExit(f"--notes expects LANG=TEXT, got {item!r}")
        if len(text) > NOTES_MAX_CHARS:
            raise SystemExit(f"release notes for {lang} have {len(text)} chars (Play limit {NOTES_MAX_CHARS})")
        notes.append({"language": lang, "text": text})
    return notes


def describe_tracks(tracks: list[dict]) -> int:
    """Print the tracks and return the highest version code found on any of them."""
    highest = 0
    for track in sorted(tracks, key=lambda t: t.get("track", "")):
        releases = track.get("releases") or []
        if not releases:
            print(f"  {track.get('track')}: (no releases)")
        for rel in releases:
            codes = [int(c) for c in rel.get("versionCodes", [])]
            highest = max([highest, *codes])
            print(f"  {track.get('track')}: {rel.get('name', '?')} {codes} [{rel.get('status', '?')}]")
    return highest


def describe_store_entry(play: PlayClient, edit: str, track: str) -> None:
    """Print where the track is available and what the store shows. Only for information."""
    try:
        where = play.request("GET", f"{edit}/countryAvailability/{track}")
        countries = [c.get("countryCode", "?") for c in where.get("countries", [])]
        rest = ", and the rest of the world" if where.get("restOfWorld") else ""
        print(f"countries of {track}: {len(countries)}{rest} {' '.join(sorted(countries))}")
        for listing in play.request("GET", f"{edit}/listings").get("listings", []):
            language = listing["language"]
            print(f"listing {language}: {listing.get('title')!r}, {listing.get('shortDescription')!r}, "
                  f"description of {len(listing.get('fullDescription', ''))} characters")
            for kind in ("icon", "featureGraphic", "phoneScreenshots", "sevenInchScreenshots",
                         "tenInchScreenshots"):
                images = play.request("GET", f"{edit}/listings/{language}/{kind}").get("images", [])
                print(f"  {kind}: {len(images)}")
    except PlayApiError as exc:
        print(f"note: {exc}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--key-file", required=True, help="Google Play service-account JSON (never commit it)")
    ap.add_argument("--package", required=True, help="Android application ID")
    ap.add_argument("--aab", required=True)
    ap.add_argument("--version-code", required=True, type=int)
    ap.add_argument("--track", required=True, choices=TRACKS)
    ap.add_argument("--status", default="draft", choices=("draft", "completed"),
                    help="draft: stays in Play Console; completed: rolls out (production goes to review)")
    ap.add_argument("--release-name", default="")
    ap.add_argument("--notes", action="append", default=[], metavar="LANG=TEXT",
                    help="localized release notes, repeatable (e.g. en-US=..., ko-KR=..., zh-CN=...)")
    ap.add_argument("--submit", action="store_true", help="actually upload and commit (default: dry run)")
    args = ap.parse_args()

    notes = parse_notes(args.notes)
    with open(args.aab, "rb") as fh:
        bundle = fh.read()
    sha256 = hashlib.sha256(bundle).hexdigest()
    print(f"bundle {args.aab}: {len(bundle)} bytes, sha256 {sha256}, versionCode {args.version_code}")

    with open(args.key_file, encoding="utf-8") as fh:
        service_account = json.load(fh)
    play = PlayClient(fetch_access_token(service_account), args.package)

    edit_id = play.request("POST", "/edits", json_body={})["id"]
    committed = False
    try:
        print("current tracks:")
        highest = describe_tracks(play.request("GET", f"/edits/{edit_id}/tracks").get("tracks", []))
        bundles = play.request("GET", f"/edits/{edit_id}/bundles").get("bundles", [])
        highest = max([highest, *(int(b["versionCode"]) for b in bundles)])
        describe_store_entry(play, f"/edits/{edit_id}", args.track)
        if args.version_code <= highest:
            raise PlayApiError(f"versionCode {args.version_code} must be greater than {highest}")

        release_name = args.release_name or str(args.version_code)
        print(f"plan: {args.track} <- '{release_name}' ({args.status}), notes: "
              f"{', '.join(n['language'] for n in notes) or 'none'}")
        if not args.submit:
            print("dry run only (pass --submit to upload)")
            return

        uploaded = play.request("POST", f"/edits/{edit_id}/bundles?uploadType=media",
                                media=bundle, timeout=900)
        print(f"uploaded versionCode {uploaded.get('versionCode')} sha256 {uploaded.get('sha256')}")
        if uploaded.get("versionCode") != args.version_code:
            raise PlayApiError(f"Play read versionCode {uploaded.get('versionCode')}, expected {args.version_code}")
        if uploaded.get("sha256") != sha256:
            raise PlayApiError("SHA-256 reported by Play differs from the local bundle")

        release = {"name": release_name, "versionCodes": [str(args.version_code)], "status": args.status}
        if notes:
            release["releaseNotes"] = notes
        play.request("PUT", f"/edits/{edit_id}/tracks/{args.track}",
                     json_body={"track": args.track, "releases": [release]})
        play.request("POST", f"/edits/{edit_id}:validate")
        play.request("POST", f"/edits/{edit_id}:commit?changesInReviewBehavior=ERROR_IF_IN_REVIEW")
        committed = True
        print(f"committed: {args.track} '{release_name}' ({args.status})")
    except PlayApiError as exc:
        sys.exit(f"error: {exc}")
    finally:
        if not committed:
            try:
                play.request("DELETE", f"/edits/{edit_id}")
                print("edit discarded; Play unchanged")
            except PlayApiError as exc:
                print(f"warning: could not discard edit {edit_id}: {exc}", file=sys.stderr)


if __name__ == "__main__":
    main()
