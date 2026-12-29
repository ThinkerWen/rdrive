import json
import secrets
import sys
import time
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

import yaml
from jsonschema import Draft202012Validator

spec = yaml.safe_load(Path("docs/openapi.yaml").read_text())
base = sys.argv[1] + "/api/v1"
components = spec["components"]


def request(path, body=None, token=None):
    method = "post" if body else "get"
    operation = spec["paths"][path][method]
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    req = Request(base + path, data=json.dumps(body).encode() if body else None, headers=headers)
    with urlopen(req, timeout=8) as response:
        schema = operation["responses"][str(response.status)]["content"]["application/json"]["schema"]
        value = json.load(response)
        Draft202012Validator({"components": components, **schema}).validate(value)
        return value


for attempt in range(60):
    try:
        health = request("/health")
        break
    except HTTPError:
        raise
    except URLError:
        if attempt == 59:
            raise
        time.sleep(0.5)

assert health["version"] == spec["info"]["version"]
assert request("/capabilities")["server_version"] == health["version"]
credentials = {"username": "contract-owner", "password": secrets.token_urlsafe(24)}
request("/auth/initialize", credentials)
session = request("/auth/login", credentials)
backups = "/admin/maintenance/backups"
try:
    request(backups)
except HTTPError as error:
    assert error.code == 401
else:
    raise AssertionError("Anonymous backup request succeeded")
status = request(backups, token=session["token"])
assert status["settings"]["destination"] == "local"
assert status["backups"] == []
