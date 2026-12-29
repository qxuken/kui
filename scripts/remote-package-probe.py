"""Probe missing components on loopback with real signatures and toy data.

Run with Python 3 and OpenSSH ssh-keygen -Y. The fixture creates two test
publishers, an independent local policy and a disposable package mirror.
No installed keys, registry, viewer cache or executable extensions are used.
"""
import hashlib
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread

DOMAIN = "kui-component-demo-v1"
LIMIT = 8192


def keygen(*args, data=b""):
    return subprocess.run(["ssh-keygen", *args], input=data, capture_output=True)


def publish(directory, identity, caption):
    key = directory / identity
    keygen("-q", "-t", "ed25519", "-N", "", "-C", "demo", "-f", key).check_returncode()
    # The signed envelope includes the entire declarative payload.
    data = json.dumps({"publisher": identity, "package": "shop", "component": "quantity",
                       "major": 1, "kind": "label", "text": caption}).encode()
    signed = keygen("-Y", "sign", "-f", key, "-n", DOMAIN, data=data)
    signed.check_returncode()
    return data, signed.stdout


def fetch(server, path):
    conn = HTTPConnection(*server.server_address, timeout=3)
    try:
        conn.request("GET", path)
        response = conn.getresponse()
        data = response.read(LIMIT + 1)
        if response.status != 200 or len(data) > LIMIT:
            raise ValueError("unavailable or oversized")
        return data
    finally:
        conn.close()


def resolve(server, route, publisher, locked_digest, policy, cache):
    identity = (publisher, "shop", "quantity", 1)
    key = (*identity, locked_digest)
    if key in cache:
        return cache[key]
    data = fetch(server, route)
    sig = policy.parent / "download.sig"
    sig.write_bytes(fetch(server, route + ".sig"))
    verified = keygen("-Y", "verify", "-f", policy, "-I", publisher,
                      "-n", DOMAIN, "-s", sig, data=data)
    if verified.returncode:
        return "fallback: unapproved signer or bytes"
    if hashlib.sha256(data).hexdigest() != locked_digest:
        return "fallback: unexpected release"
    doc = json.loads(data)
    contract = (doc["publisher"], doc["package"], doc["component"], doc["major"])
    if contract != identity or doc["kind"] != "label" or not isinstance(doc["text"], str):
        return "fallback: incompatible declaration"
    cache[key] = doc["text"]
    return cache[key]


def main(directory):
    first, second = "publisher-01", "publisher-02"
    payloads = {}
    pins = {}
    policy = directory / "allowed_signers"
    for name, label in [(first, "Bags"), (second, "Cases")]:
        data, signature = publish(directory, name, label)
        with policy.open("a") as out:
            out.write(name + " " + (directory / (name + ".pub")).read_text())
        pins[name] = hashlib.sha256(data).hexdigest()
        payloads["/" + name] = data
        payloads["/" + name + ".sig"] = signature

    class Mirror(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path not in payloads:
                return self.send_error(404)
            self.send_response(200)
            self.end_headers()
            self.wfile.write(payloads[self.path])

        def log_message(self, *args):
            pass

    cache = {}
    with HTTPServer(("127.0.0.1", 0), Mirror) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()

        def check(case, who, route, digest, expected):
            result = resolve(server, route, who, digest, policy, cache)
            print(case, "→", result)
            if result != expected:
                raise RuntimeError(case)

        try:
            check("valid second publisher under first name", first, "/" + second,
                  pins[first], "fallback: unapproved signer or bytes")
            check("different release", first, "/" + first, pins[second],
                  "fallback: unexpected release")
            check("qxuken/shop/quantity@1 (demo alias)", first, "/" + first, pins[first], "Bags")
            check("other/shop/quantity@1", second, "/" + second, pins[second], "Cases")
        finally:
            server.shutdown()
            thread.join()
    check("offline pinned reuse", first, "/unavailable", pins[first], "Bags")


if __name__ == "__main__":
    with TemporaryDirectory(prefix="kui-package-") as scratch:
        main(Path(scratch))
