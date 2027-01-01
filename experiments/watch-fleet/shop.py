"""Drive the shop through real DOC1 events, including loss of the final Applied."""

import concurrent.futures
import json
import re
import shlex
import statistics
import subprocess as sp
import time


def patch(node, edit):
    kind, value = next(iter(edit.items()))
    if kind == "Properties":
        node.setdefault("props", {}).update(value)
    elif kind == "Children":
        for i, child in value:
            patch(node["groups"][""][i], child)
    elif kind == "Replace":
        node.clear()
        node.update(value)
    else:
        raise ValueError(kind)


def walk(node):
    yield node
    for group in node.get("groups", {}).values():
        for child in group:
            yield from walk(child)


class View:
    def __init__(self, node, run, url, level):
        name = shlex.quote(url[6:])
        self.proc = sp.Popen(
            node.argv(f"exec {run} document {name} {level} controls"),
            stdin=sp.PIPE,
            stdout=sp.PIPE,
            text=True,
        )
        self.root = None

    def __enter__(self):
        try:
            self.ready = self.receive()
            return self
        except BaseException:
            self.__exit__()
            raise

    def __exit__(self, *unused):
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=4)
        except sp.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
        self.proc.stdout.close()

    def receive(self):
        line = self.proc.stdout.readline()
        assert line, "document stream ended"
        response = json.loads(line)
        frame = response["frame"]
        root = frame["root"]
        if "edit" in root:
            assert root["base"] == self.id
            patch(self.root, root["edit"])
        else:
            self.root = root
        self.id = frame["id"]
        self.keys = {
            n["props"]["key"]: n for n in walk(self.root) if "key" in n.get("props", {})
        }
        self.text = " ".join(
            str(n.get("props", {}).get("value", "")) for n in walk(self.root)
        )
        return response["us"] / 1000

    def send(self, event=None):
        self.proc.stdin.write(json.dumps(event) + "\n")
        self.proc.stdin.flush()
        return self.receive()

    def act(self, key, value=None):
        event = "press" if value is None else "change"
        return self.send(
            {
                "id": self.keys[key]["events"][event]["id"],
                "data": {} if value is None else {"value": value},
            }
        )

    def code(self):
        prompt = self.root["props"]["kui_interaction"]
        assert prompt["kind"] == "sign-in" and re.fullmatch(
            "[0-9a-f]{12}", prompt["id"]
        )
        return prompt["id"]

    def offers(self):
        return self.root["props"]["kui_interaction"]["offers"]


def denied(action):
    try:
        action()
    except sp.CalledProcessError as error:
        # An SSH transport failure or missing binary is not a policy denial.
        if error.returncode != 1:
            raise
        return
    raise AssertionError("unexpected approval")


def trial(nodes, public, session, invite, shutdown, serve, samples, server):
    links = {actor: public(actor) for actor in nodes}

    def visit(actor, level=2):
        return View(*nodes[actor], links[actor], level)

    desired = {"Alice": "2", "Bob": "3"}
    previous = {}

    def basket(actor):
        with visit(actor, level) as v:
            if actor in previous:
                assert v.keys["qty-wake"]["props"]["value"] == previous[actor]
            elapsed = v.act("qty-wake", desired[actor])
            assert v.keys["qty-wake"]["props"]["value"] == desired[actor]
            return v.ready, elapsed

    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        for level in range(3):
            rows = []
            for _ in range(samples):
                rows.extend(pool.map(basket, nodes))
                previous = desired.copy()
                desired = {k: str(5 - int(n)) for k, n in desired.items()}
                time.sleep(0.12)
            print(
                "profile",
                level,
                "n",
                len(rows),
                "median ms (first, edit)",
                [round(statistics.median(v), 2) for v in zip(*rows)],
                flush=True,
            )

    with visit("Bob") as v:
        v.act("review")
        assert "confirm" not in v.keys
        v.act("signin")
        assert v.offers() == ["operator/1"]
        code = v.code()
        v.act("cancel")
        denied(lambda: session("approve", "shop", code, "Bob"))
        v.act("signin")
        code = v.code()
    with visit("Bob") as v:
        assert v.code() == code
        session("approve", "shop", code, "Bob")
        v.send()
        assert "SIGNED IN   /   Bob" in v.text
        confirm = v.keys["confirm"]["events"]["press"]["id"]
        v.act("confirm")
        assert v.root["props"]["reply"]["changed"]
        assert "PR-0001" in v.text
    with visit("Bob") as v:
        assert "PR-0001" in v.text
        assert not v.root["props"]["reply"]["changed"]
        v.send({"id": confirm, "data": {}})
        assert "PR-0001" in v.text
    print(
        "operator, cancellation, reconnect, lost Applied and receipt passed", flush=True
    )

    node, run = nodes["Alice"]
    path = node.role("device.kui-invite")
    node.command(f"umask 077 && cat > {path}", invite("Alice"))
    url = shlex.quote(links["Alice"])
    wrong_pin = shlex.quote(links["Alice"].split("#")[0] + "#sha256=" + "0" * 64)
    denied(lambda: node.command(f"{run} session enroll {wrong_pin} {path}"))
    with visit("Alice") as v:
        assert v.keys["qty-wake"]["props"]["value"] == previous["Alice"]
        v.act("review")
        quote = re.search(r"SERVER QUOTE\s+/\s+(\S+)", v.text)[1]
        v.act("signin")
        assert "enrolled-device/1" not in v.offers()
        node.command(f"{run} session enroll {url} {path} 2 && rm -- {path}")
        v.send()
        assert quote in v.text and "enrolled-device/1" in v.offers()
    print("new device offered on the open anonymous quote", flush=True)
    with visit("Bob") as v:
        v.act("cancel")
        assert "PR-" not in v.text and "reply" not in v.root["props"]
        v.act("signin")
        session("approve", "shop", v.code(), "Alice")
        v.send()
        assert "account that placed" in v.text and "confirm" not in v.keys
        assert "PR-" not in v.text and "reply" not in v.root["props"]
        v.act("signin")
        denied(lambda: node.command(f"{run} session approve {url} {v.code()}"))
        v.act("cancel")
    with visit("Alice") as v:
        assert quote in v.text
        code = v.code()
        started = time.monotonic()
        node.command(f"{run} session approve {url} {code} 2")
        v.send()
        assert "SIGNED IN   /   Alice" in v.text
        assert quote in v.text
        print(
            "device approval through visible grant ms",
            round((time.monotonic() - started) * 1000, 2),
            flush=True,
        )
        v.act("confirm")
        assert "PR-0002" in v.text
        v.act("again")
        assert v.keys["qty-wake"]["props"]["value"] == previous["Alice"]
        v.act("review")
        assert "confirm" not in v.keys and quote not in v.text
        quote = re.search(r"SERVER QUOTE\s+/\s+(\S+)", v.text)[1]
        v.act("signin")
        node.command(f"{run} session approve {url} {v.code()} 2")
        v.send()
        stale = v.keys["confirm"]["events"]["press"]["id"]
        session("revoke", "shop", "Alice")
        v.send()
        assert "confirm" not in v.keys
        v.send({"id": stale, "data": {}})
        assert "PR-" not in v.text
    print("enrollment, method isolation and revocation passed", flush=True)
    shutdown()
    serve()
    with visit("Bob") as v:
        assert "PR-" not in v.text and "Order saved" in v.text
        v.act("signin")
        session("approve", "shop", v.code(), "Bob")
        v.send()
        assert "PR-0001" in v.text
    with visit("Alice") as v:
        assert quote in v.text and "confirm" not in v.keys
        v.act("signin")
        assert "enrolled-device/1" not in v.offers()
    query = 'import sqlite3,sys;print(sqlite3.connect(sys.argv[1]).execute("SELECT account FROM purchases ORDER BY receipt").fetchall())'
    assert (
        server.command(
            f"python3 -c {shlex.quote(query)} {server.role('visitors.sqlite')}"
        ).strip()
        == b"[('Bob',), ('Alice',)]"
    )
    print(
        "restart dropped authority, kept both baskets and one order per account",
        flush=True,
    )
