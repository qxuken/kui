"""Drive the shop through real DOC1 events, including loss of the final Applied."""

import concurrent.futures
import copy
import json
import re
import shlex
import statistics
import subprocess as sp
import threading
import time


def patch(node, edit):
    kind, value = next(iter(edit.items()))
    if kind == "Properties":
        node.setdefault("props", {}).update(value)
    elif kind == "Children":
        for i, child in value:
            patch(node["groups"][""][i], child)
    elif kind == "Slots":
        for slot, i, child in value:
            patch(node["groups"][slot][i], child)
    elif kind == "Prepend":
        rows = node["groups"][""]
        if value["trim"]:
            rows.pop()
        rows.insert(0, value["row"])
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
    def __init__(self, node, run, url, level, origin=False):
        mode = "origin" if origin else "controls"
        name = shlex.quote(url[6:])
        self.proc = sp.Popen(
            node.argv(f"exec {run} document {name} {level} {mode}"),
            stdin=sp.PIPE,
            stdout=sp.PIPE,
            text=True,
        )
        self.root = None
        self.cursor = None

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
        self.generation = response["generation"]
        self.group = response["group"]
        self.progress = response["start_bytes"], response["end_bytes"]
        self.both = response["both"] / 1000
        self.tls = (response["edge"], response["document"])
        frame = response["frame"]
        self.rejected = frame.get("last_rejected")
        root = frame["root"]
        self.size = response["bytes"]
        self.delivery = "full"
        if "from" in root:
            assert frame["id"] == 1 and frame["ack"] == 0
            assert self.cursor == [frame["session"], root["from"]]
            if root["change"] is None:
                assert frame["revision"] == root["from"]
                self.delivery = "same"
            else:
                assert frame["revision"] > root["from"]
                self.delivery = "changed"
                patch(self.root, root["change"])
        elif "edit" in root:
            assert root["base"] == self.id
            patch(self.root, root["edit"])
        else:
            self.root = root
        if "revision" in frame:
            self.cursor = [frame["session"], frame["revision"]]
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

    def reconnect(self):
        assert self.cursor
        return self.send({"reconnect": "resume", "cursor": self.cursor})

    def side(self, target, action="open", cursor=None):
        self.proc.stdin.write(
            json.dumps({"side": target, "action": action, "cursor": cursor}) + "\n"
        )
        self.proc.stdin.flush()
        reply = json.loads(self.proc.stdout.readline())
        assert reply["generation"] == self.generation
        return reply["side"]

    def launch(self, code, separate=False):
        self.proc.stdin.write(
            json.dumps({"browser": code, "separate": separate}) + "\n"
        )
        self.proc.stdin.flush()
        result = json.loads(self.proc.stdout.readline())
        return result["url"], round(result["us"] / 1000, 2)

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


def resume_trial(nodes, routes, samples):
    output = threading.Lock()

    def compare(actor):
        for profile in (0, 2):
            for route, links in routes.items():
                with View(*nodes[actor], links[actor], profile) as v:
                    oldest = v.cursor
                    assert oldest and v.delivery == "full"
                    for cycle in range(samples):
                        # Hold both the last applied root and the live reference.
                        # Model a cut after a committed edit but before UI apply.
                        prior = copy.deepcopy(v.root), v.cursor
                        quantity = str(
                            1 + int(v.keys["qty-wake"]["props"]["value"]) % 4
                        )
                        v.act("qty-wake", quantity)
                        assert v.keys["qty-wake"]["props"]["value"] == quantity
                        latest = copy.deepcopy(v.root), v.cursor
                        assert latest[1][1] > prior[1][1]
                        modes = ["changed", "same", "full"]
                        offset = cycle % len(modes)
                        for mode in modes[offset:] + modes[:offset]:
                            v.root, v.cursor = copy.deepcopy(
                                prior if mode == "changed" else latest
                            )
                            extra = 0
                            if mode == "full":
                                elapsed = v.send({"reconnect": "resume"})
                            else:
                                extra = len(',"cursor":') + len(
                                    json.dumps(v.cursor, separators=(",", ":"))
                                )
                                elapsed = v.reconnect()
                            assert v.root == latest[0] and v.cursor == latest[1]
                            assert v.tls[1], "expected guest TLS resumption"
                            with output:
                                print(
                                    f"DOC {actor} {route} {profile} {cycle + 1} {mode} "
                                    f"{v.delivery} {v.size} {extra} {elapsed:.3f} {int(v.tls[0])}",
                                    flush=True,
                                )
                            assert mode == v.delivery, (mode, v.delivery)
                    if samples >= 2:
                        v.root, v.cursor = None, oldest
                        v.reconnect()
                        assert v.delivery == "full" and v.root == latest[0]

    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        list(pool.map(compare, nodes))
    print("PASS document resumption", flush=True)


def point(frame):
    return [frame["session"], frame["revision"]]


def origin_trial(nodes, routes, samples):
    output = threading.Lock()

    def compare(actor):
        for profile in (0, 2):
            for route, links in routes.items():
                with View(*nodes[actor], links[actor], profile, origin=True) as v:
                    # One slow consumer deliberately withholds Applied while
                    # the main document and two independent siblings progress.
                    v.side("watch/unknown", "deny")
                    v.side("doc/unknown", "deny")
                    side = v.side("doc/basket")
                    # Drive the other direction once before timing. Identical
                    # control keys in the two roots use independent registries.
                    qty = next(
                        n
                        for n in walk(side["root"])
                        if n.get("props", {}).get("key") == "qty-wake"
                    )
                    value = "2" if qty["props"]["value"] == "0" else "0"
                    v.send(
                        {
                            "pair": True,
                            "from_basket": True,
                            "id": qty["events"]["change"]["id"],
                            "data": {"value": value},
                        }
                    )
                    changed = v.group["doc/basket"]
                    assert changed["ack"] == 1 and changed["root"]["base"] == side["id"]
                    assert v.keys["qty-wake"]["props"]["value"] == value
                    patch(side["root"], changed["root"]["edit"])
                    side = {**changed, "root": side["root"]}
                    slow = v.side("watch/count")
                    total = v.side("watch/total")
                    initial = int(v.keys["qty-wake"]["props"]["value"])
                    # The shop discounts the third bag, so 2 -> 3 would
                    # correctly produce no new total.
                    for n in (1, 2) if initial == 0 else (4, 1):
                        v.act("qty-wake", str(n))
                        total = v.side("watch/total", "next")
                        assert total["value"] == 22 * (n - int(n >= 3))
                    count = v.side("watch/count", "next")
                    assert count["value"] == n and count["id"] == slow["id"] + 1
                    summary = v.side("doc/basket", "next")
                    assert summary["root"]["base"] == side["id"]
                    updated = copy.deepcopy(side["root"])
                    patch(updated, summary["root"]["edit"])
                    assert ("1 bag" if n == 1 else f"{n} bags") in json.dumps(updated)
                    assert point(summary) != point(side)
                    # Drop just one stream. An unrelated cursor must not
                    # acknowledge its state, even if revision numbers coincide.
                    v.side("watch/count", "close")
                    assert v.side("watch/count", cursor=point(total))["value"] == n
                    assert v.side("watch/count", cursor=point(count))["same"]
                    assert v.generation == 1
                    group = {
                        "doc/basket": point(summary),
                        "watch/count": point(count),
                        "watch/total": point(total),
                    }
                    original = copy.deepcopy(v.root)
                    # Physical loss with mixed baselines. Recover one document
                    # by edit and one subscription by replacement. The other
                    # two streams must acknowledge their current cursors.
                    v.send(
                        {
                            "reconnect": "resume",
                            "cursor": v.cursor,
                            "group": {
                                **group,
                                "doc/basket": point(side),
                                "watch/count": point(slow),
                            },
                        }
                    )
                    assert (
                        v.generation == 2
                        and v.delivery == "same"
                        and v.root == original
                    )
                    assert v.group["watch/total"]["same"]
                    assert v.group["watch/count"]["value"] == n
                    change = v.group["doc/basket"]["root"]
                    assert change["from"] == point(side)[1] and change["change"]
                    patch(side["root"], change["change"])
                    assert side["root"] == updated
                    assert all(point(v.group[k]) == c for k, c in group.items())
                    for cycle in range(1, samples + 1):
                        modes = ["single", "redial", "reuse", "one"]
                        if cycle % 2 == 0:
                            modes = ["redial", "one", "reuse", "single"]
                        for mode in modes:
                            gen = v.generation
                            request = {
                                "reconnect": {
                                    "single": "single",
                                    "redial": "resume",
                                }.get(mode, "keep"),
                                "cursor": v.cursor,
                            }
                            if mode in ("redial", "reuse"):
                                request["group"] = group
                            ms = v.send(request)
                            assert v.generation == gen + int(
                                mode in ("redial", "single")
                            )
                            assert (
                                v.tls[1] and v.delivery == "same" and v.root == original
                            )
                            if "group" in request:
                                assert set(v.group) == set(group)
                                for target, value in v.group.items():
                                    assert (
                                        point(value) == group[target]
                                        and value["id"] == 1
                                    )
                                    if target.startswith("doc/"):
                                        assert value["root"] == {
                                            "from": group[target][1],
                                            "change": None,
                                        }
                                    else:
                                        assert value["same"]
                            with output:
                                print(
                                    f"MUX {actor} {route} {profile} {cycle} {mode} {ms:.3f} {v.generation} {int(v.tls[0])}",
                                    flush=True,
                                )

    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        list(pool.map(compare, nodes))
    print(
        "PASS independent documents, slow subscription, resumption and physical cut",
        flush=True,
    )


def workspace_trial(
    nodes, routes, samples, adaptive=False, retained=False, split=False
):
    lock = threading.Lock()

    # Burst at each switch and well inside the slow segment. 10 samples
    # gives two back-to-back edits per milestone. Pace outside the timer.
    milestones = (0, 128, 320, 512, 640)

    def transfer(view, action, profile=None):
        view.proc.stdin.write(
            json.dumps(
                {
                    "transfer": action,
                    "changing": profile == "step",
                    "prime": retained,
                    "drop": retained and profile == 2,
                }
            )
            + "\n"
        )
        view.proc.stdin.flush()
        line = view.proc.stdout.readline()
        if not line:
            raise RuntimeError(f"transfer {action} lost the native probe")
        return json.loads(line)

    def compare(actor):
        for route, links in reversed(routes.items()):
            profiles = (2, "step", 0) if adaptive else (2, 0)
            # Rotate each of the three policies through every position
            # on the fast path. Both clients run the reverse of each other.
            if retained:
                profiles = (2, "step", "fast1", "fast2", "fast3")
            for profile in profiles:
                if retained:
                    order = ["split" if split else "cold", "adaptive"]
                    if split and profile == "step":
                        order.extend(["fifo", "scheduled"])
                    if profile in ("fast1", "fast2", "fast3"):
                        order.append("scheduled")
                        offset = int(profile[-1]) - 1
                        order = order[offset:] + order[:offset]
                else:
                    order = (
                        ["scheduled", "adaptive"] if adaptive else ["wide", "scheduled"]
                    )
                if actor == "Bob":
                    order.reverse()
                for mode in (
                    order if retained or profile == "step" else ("idle", *order)
                ):
                    label = f"{actor} {route} {profile} {mode}"
                    with lock:
                        print(f"START {label} {time.monotonic():.2f}", flush=True)
                    with View(
                        *nodes[actor],
                        links[actor],
                        0 if retained or profile == "step" else profile,
                        origin=True,
                    ) as v:
                        basket = v.side("doc/basket")
                        root = basket["root"]
                        if mode != "idle":
                            first = transfer(v, mode, profile)
                            if retained:
                                assert first["primer_us"] > 0
                                with lock:
                                    print(
                                        f"PRIME {label} {first['primer_us']} {first['received']}",
                                        flush=True,
                                    )
                            assert 0 < first["received"] < 1 << 20
                        for i in range(samples):
                            if i and v.progress[1] == 1 << 20:
                                break
                            qty = v.keys["qty-wake"]
                            n = 1 if int(qty["props"]["value"]) != 1 else 2
                            event = {
                                "pair": True,
                                "id": qty["events"]["change"]["id"],
                                "data": {"value": str(n)},
                            }
                            if adaptive and mode != "idle":
                                milestone = milestones[i * len(milestones) // samples]
                                event["after_bytes"] = milestone << 10
                            ms = v.send(event)
                            side = v.group["doc/basket"]
                            assert side["root"]["base"] == basket["id"]
                            patch(root, side["root"]["edit"])
                            basket = side
                            assert ("1 bag" if n == 1 else f"{n} bags") in json.dumps(
                                root
                            )
                            assert int(v.keys["qty-wake"]["props"]["value"]) == n
                            assert v.generation == 1 and v.rejected is None
                            start, end = v.progress
                            with lock:
                                print(
                                    f"EDIT {label} {i + 1} {ms:.3f} {v.both:.3f} {start} {end}",
                                    flush=True,
                                )
                        result = transfer(v, "finish")
                        assert result["renewals"] >= 2
                        assert result["bulk_dials"] == int(mode in ("split", "fifo"))
                        assert result["bytes"] == (0 if mode == "idle" else 1 << 20)
                        with lock:
                            if adaptive and mode != "idle":
                                blocks = result["blocks"]
                                assert blocks[-1][0] == result["bytes"]
                                print(
                                    f"BLOCKS {label} {json.dumps(blocks, separators=(',', ':'))}",
                                    flush=True,
                                )
                            print(
                                f"DONE {label} {result['bytes']} {result['us']} {result['renewals']}",
                                flush=True,
                            )
                    time.sleep(0.35)

    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        list(pool.map(compare, nodes))
    print(
        "PASS paired edits, digest-checked downloads and in-place renewals", flush=True
    )
