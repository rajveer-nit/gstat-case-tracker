"""Sign the exact rules bytes using an external Ed25519 PEM key."""
import base64
import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
key = Path(sys.argv[1]).resolve()
if key.is_relative_to(root):
    raise SystemExit("Keep the private key outside the repository")
rules = root / "src-tauri/rules.json"
public = subprocess.check_output(["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"])
if public[-32:] != base64.b64decode((root / "src-tauri/trusted-key.txt").read_text()):
    raise SystemExit("Key does not match the installed client")
signature = subprocess.check_output(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", rules])
payload = {k: base64.b64encode(v).decode() for k, v in
           [("rules", rules.read_bytes()), ("signature", signature)]}
(root / "publication/rules.json").write_text(json.dumps(payload) + "\n")
