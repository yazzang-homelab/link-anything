#!/usr/bin/env python3
"""App Store Connect helper for Link Anything iOS/iPadOS releases.

Requires only Python 3.10+ and `cryptography` (for ES256 JWT signing).
Never hardcode API keys, Issuer IDs, or Team IDs; pass credentials via flags or env vars.

Examples:
  # Check Bundle ID, App Record, and recent TestFlight builds (read-only)
  python3 asc_release.py --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" \
    --key-path /path/to/AuthKey.p8 --bundle-id com.sayahlee.linkanything check

  # Register a new Bundle ID in Apple Developer Portal via ASC API
  python3 asc_release.py --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" \
    --key-path /path/to/AuthKey.p8 --bundle-id com.sayahlee.linkanything \
    register-bundle-id --name "Link Anything"
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature

ASC_BASE = "https://api.appstoreconnect.apple.com"


def b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode("ascii")


def mint_jwt(key_id: str, issuer_id: str, key_path: Path) -> str:
    private_key = serialization.load_pem_private_key(key_path.read_bytes(), password=None)
    if not isinstance(private_key, ec.EllipticCurvePrivateKey):
        sys.exit("Expected an ES256 EC private key (.p8)")

    now = int(time.time())
    header = {"alg": "ES256", "kid": key_id, "typ": "JWT"}
    payload = {"iss": issuer_id, "iat": now, "exp": now + 1100, "aud": "appstoreconnect-v1"}
    signing_input = f"{b64url(json.dumps(header, separators=(',', ':')).encode())}.{b64url(json.dumps(payload, separators=(',', ':')).encode())}"
    der_sig = private_key.sign(signing_input.encode("ascii"), ec.ECDSA(hashes.SHA256()))
    r, s = decode_dss_signature(der_sig)
    raw_sig = r.to_bytes(32, "big") + s.to_bytes(32, "big")
    return f"{signing_input}.{b64url(raw_sig)}"


class AscClient:
    def __init__(self, jwt_token: str) -> None:
        self.jwt_token = jwt_token

    def request(self, method: str, path: str, body: dict | None = None) -> dict:
        url = f"{ASC_BASE}{path}"
        headers = {
            "Authorization": f"Bearer {self.jwt_token}",
            "Accept": "application/json",
        }
        data = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(body).encode("utf-8")

        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                raw = resp.read()
                return json.loads(raw.decode("utf-8")) if raw else {}
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            sys.exit(f"ASC API {method} {path} failed (HTTP {exc.code}): {detail}")


def q(params: dict[str, str]) -> str:
    return urllib.parse.urlencode(params, safe="[],")


def cmd_check(asc: AscClient, bundle_id: str) -> None:
    bids = asc.request("GET", "/v1/bundleIds?" + q({"filter[identifier]": bundle_id}))["data"]
    exact_bid = next((b for b in bids if b["attributes"]["identifier"] == bundle_id), None)
    print(f"Bundle ID ({bundle_id}): {'REGISTERED (' + exact_bid['id'] + ')' if exact_bid else 'NOT_REGISTERED'}")

    apps = asc.request("GET", "/v1/apps?" + q({"filter[bundleId]": bundle_id}))["data"]
    if not apps:
        print(f"App Record ({bundle_id}): NOT_FOUND (create once in App Store Connect web UI)")
        return

    app = apps[0]
    app_id = app["id"]
    print(f"App Record: {app['attributes'].get('name')} (id={app_id}, sku={app['attributes'].get('sku')})")

    builds = asc.request("GET", "/v1/builds?" + q({"filter[app]": app_id, "sort": "-uploadedDate", "limit": "5"}))["data"]
    if not builds:
        print("TestFlight Builds: none")
    else:
        print("Recent TestFlight Builds:")
        for b in builds:
            a = b["attributes"]
            print(f"  - build={a.get('version')} state={a.get('processingState')} uploaded={a.get('uploadedDate')}")

    versions = asc.request("GET", f"/v1/apps/{app_id}/appStoreVersions?" + q({"filter[platform]": "IOS", "limit": "5"}))["data"]
    if versions:
        print("App Store Versions:")
        for v in versions:
            a = v["attributes"]
            st = a.get("appStoreState") or a.get("appVersionState")
            print(f"  - version={a.get('versionString')} state={st}")


def cmd_register_bundle_id(asc: AscClient, bundle_id: str, name: str) -> None:
    bids = asc.request("GET", "/v1/bundleIds?" + q({"filter[identifier]": bundle_id}))["data"]
    existing = next((b for b in bids if b["attributes"]["identifier"] == bundle_id), None)
    if existing:
        print(f"Bundle ID already registered: {bundle_id} (id={existing['id']})")
        return

    res = asc.request("POST", "/v1/bundleIds", {
        "data": {
            "type": "bundleIds",
            "attributes": {
                "identifier": bundle_id,
                "name": name,
                "platform": "IOS",
            },
        }
    })
    print(f"Registered Bundle ID: {bundle_id} (id={res['data']['id']})")


def cmd_wait_build(asc: AscClient, bundle_id: str, build_number: str, timeout_min: int) -> None:
    apps = asc.request("GET", "/v1/apps?" + q({"filter[bundleId]": bundle_id}))["data"]
    if not apps:
        sys.exit(f"App Record not found for {bundle_id}")
    app_id = apps[0]["id"]
    deadline = time.time() + timeout_min * 60
    while True:
        builds = asc.request("GET", "/v1/builds?" + q({"filter[app]": app_id, "filter[version]": build_number, "limit": "1"}))["data"]
        state = builds[0]["attributes"]["processingState"] if builds else "NOT_FOUND"
        print(f"Build {build_number}: {state}")
        if state == "VALID":
            return
        if state in ("FAILED", "INVALID"):
            sys.exit(f"Build {build_number} ended in state {state}")
        if time.time() > deadline:
            sys.exit(f"Timed out waiting for build {build_number} (last state: {state})")
        time.sleep(30)


def main() -> None:
    parser = argparse.ArgumentParser(description="App Store Connect helper for Link Anything")
    parser.add_argument("--key-id", default=os.environ.get("ASC_KEY_ID"), required=False)
    parser.add_argument("--issuer", default=os.environ.get("ASC_ISSUER_ID"), required=False)
    parser.add_argument("--key-path", default=os.environ.get("ASC_KEY_PATH"), required=False)
    parser.add_argument("--bundle-id", default=os.environ.get("IOS_BUNDLE_ID", "com.sayahlee.linkanything"))

    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("check", help="Inspect Bundle ID, App Record, and recent builds (read-only)")

    reg = sub.add_parser("register-bundle-id", help="Register Bundle ID in Apple Developer Portal")
    reg.add_argument("--name", default="Link Anything")

    wait_p = sub.add_parser("wait-build", help="Wait for an uploaded TestFlight build to become VALID")
    wait_p.add_argument("--build", required=True)
    wait_p.add_argument("--wait-minutes", type=int, default=30)

    args = parser.parse_args()
    if not args.key_id or not args.issuer or not args.key_path:
        sys.exit("Provide --key-id, --issuer, and --key-path (or set ASC_KEY_ID, ASC_ISSUER_ID, ASC_KEY_PATH)")

    asc = AscClient(mint_jwt(args.key_id, args.issuer, Path(args.key_path)))
    if args.command == "check":
        cmd_check(asc, args.bundle_id)
    elif args.command == "register-bundle-id":
        cmd_register_bundle_id(asc, args.bundle_id, args.name)
    elif args.command == "wait-build":
        cmd_wait_build(asc, args.bundle_id, args.build, args.wait_minutes)


if __name__ == "__main__":
    main()
