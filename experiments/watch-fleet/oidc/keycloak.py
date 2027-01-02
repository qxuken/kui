"""Start disposable Keycloak on a local Docker engine for the Kui sign-in trial.

Use a new private --config path outside the checkout. The helper leaves the
loopback-only container running after successful discovery. Test users
alice-demo, bob-demo and unknown-demo all use fictional-demo. Only the first
two are mapped. Never enter real credentials in this realm.

Stop with 'docker stop kui-demo-PORT' using the chosen issuer port. Docker
removes the container and its data. Remove the private config after stopping
the adapter. For a fresh run execute this command again with a new config
and restart the adapter, since the client secret and signing keys change.
"""

import argparse
import json
import os
import re
import secrets
import ssl
import subprocess
import tempfile
import time
import urllib.request
from pathlib import Path

IMAGE = "quay.io/keycloak/keycloak:26.8.4"
REALM = "kui-demo"
PASSWORD = "fictional-demo"


def user(number, name):
    return {
        "id": f"723999c4-253f-4ee9-86d9-4c5e1487685{number}",
        "username": name + "-demo",
        "firstName": name.capitalize(),
        "lastName": "Demo",
        "email": name + "@example.invalid",
        "emailVerified": True,
        "enabled": True,
        "credentials": [{"type": "password", "value": PASSWORD, "temporary": False}],
    }


def private_tls(directory):
    """One private CA for the disposable issuer. Never edit system trust."""

    def run(*args):
        subprocess.run(
            ["openssl", *args], cwd=directory, check=True, stderr=subprocess.PIPE
        )

    run(
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-days",
        "2",
        "-subj",
        "/CN=Kui trial CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign,cRLSign",
        "-addext",
        "subjectKeyIdentifier=hash",
        "-keyout",
        "ca.key",
        "-out",
        "ca.pem",
    )
    run(
        "req",
        "-new",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-subj",
        "/CN=localhost",
        "-keyout",
        "tls.key",
        "-out",
        "tls.csr",
    )
    (directory / "ext").write_text(
        "subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid:always\n"
    )
    run(
        "x509",
        "-req",
        "-in",
        "tls.csr",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-out",
        "tls.pem",
        "-days",
        "1",
        "-extfile",
        "ext",
    )
    return (directory / "ca.pem").read_text()


def provision(port, callback_port, output, gateway=None):
    users = [user(i, name) for i, name in enumerate(("alice", "bob", "unknown"), 1)]
    origin = f"https://localhost:{port}" if gateway else f"http://localhost:{port}"
    callback = (
        f"https://{gateway}/callback"
        if gateway
        else f"http://127.0.0.1:{callback_port}/callback"
    )
    config = {
        "issuer": origin + "/realms/" + REALM,
        "client_id": "kui-browser",
        "client_secret": secrets.token_hex(32),
        "port": callback_port,
        "subject": users[0]["id"],
        "bob_subject": users[1]["id"],
    }
    realm = {
        "realm": REALM,
        "enabled": True,
        "users": users,
        "clients": [
            {
                "clientId": config["client_id"],
                "secret": config["client_secret"],
                "enabled": True,
                "protocol": "openid-connect",
                "publicClient": False,
                "standardFlowEnabled": True,
                "implicitFlowEnabled": False,
                "directAccessGrantsEnabled": False,
                "serviceAccountsEnabled": False,
                "redirectUris": [callback],
                "attributes": {"pkce.code.challenge.method": "S256"},
            }
        ],
    }
    name = f"kui-demo-{port}"
    options = ["start-dev"]
    if gateway:
        config["gateway"] = gateway
        options = [
            "start",
            "--db=dev-file",
            "--http-enabled=false",
            f"--https-port={port}",
            "--https-certificate-file=/opt/keycloak/data/import/server.pem",
            "--https-certificate-key-file=/opt/keycloak/data/import/server.key",
        ]
    ident = subprocess.check_output(
        [
            "docker",
            "create",
            "--rm",
            "--name",
            name,
            "--publish",
            f"127.0.0.1:{port}:{port if gateway else 8080}",
            IMAGE,
            *options,
            "--hostname",
            origin,
            "--import-realm",
        ],
        text=True,
    ).strip()
    try:
        # Docker copies as root. The unprivileged Keycloak process must read
        # the import. Its local parent stays private and is removed immediately.
        with tempfile.TemporaryDirectory() as private:
            directory = Path(private) / "import"
            directory.mkdir()
            directory.chmod(0o755)
            if gateway:
                config["ca_pem"] = private_tls(Path(private))
                for ext in ("pem", "key"):
                    dest = directory / ("server." + ext)
                    (Path(private) / ("tls." + ext)).rename(dest)
                    dest.chmod(0o444)
            path = directory / (REALM + "-realm.json")
            path.write_text(json.dumps(realm))
            path.chmod(0o444)
            subprocess.run(
                ["docker", "cp", directory, f"{ident}:/opt/keycloak/data/"],
                check=True,
            )
        subprocess.run(
            ["docker", "start", ident], check=True, stdout=subprocess.DEVNULL
        )
        wait_ready(config["issuer"], config.get("ca_pem"))
        json.dump(config, output)
        output.flush()
    except BaseException:
        subprocess.run(
            ["docker", "rm", "-f", ident], check=False, stdout=subprocess.DEVNULL
        )
        raise
    print(f"Ready {config['issuer']}")
    print(f"Stop with docker stop {name}")


def wait_ready(issuer, ca=None):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    if ca:
        opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            urllib.request.HTTPSHandler(context=ssl.create_default_context(cadata=ca)),
        )
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        try:
            with opener.open(
                issuer + "/.well-known/openid-configuration", timeout=2
            ) as res:
                if json.load(res)["issuer"] != issuer:
                    raise RuntimeError("Unexpected Keycloak issuer")
                return
        except OSError as e:
            if isinstance(getattr(e, "reason", None), ssl.SSLCertVerificationError):
                raise
            time.sleep(1)
    raise RuntimeError("Keycloak did not start in two minutes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--port", required=True, type=int, help="Keycloak HTTP port")
    parser.add_argument(
        "--callback-port", required=True, type=int, help="adapter HTTP port"
    )
    parser.add_argument(
        "--config", required=True, type=Path, help="new adapter settings file"
    )
    parser.add_argument(
        "--gateway-host",
        help="dedicated public DNS name for HTTPS callback, keep this provider private",
    )
    args = parser.parse_args()
    if args.gateway_host and not re.fullmatch(
        r"[a-z0-9-]+(?:\.[a-z0-9-]+)+", args.gateway_host
    ):
        parser.error("expected DNS name")
    ports = {args.port, args.callback_port}
    if len(ports) != 2 or min(ports) < 1024 or max(ports) > 65535:
        parser.error("Choose two distinct ports in 1024-65535")
    fd = os.open(args.config, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        with os.fdopen(fd, "w") as output:
            provision(args.port, args.callback_port, output, args.gateway_host)
    except BaseException:
        args.config.unlink(missing_ok=True)
        raise
