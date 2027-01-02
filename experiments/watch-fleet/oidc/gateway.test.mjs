import test from "node:test";
import assert from "node:assert/strict";
import { once } from "node:events";
import { createHash } from "node:crypto";
import { createServer as http } from "node:http";
import { createServer as tcp } from "node:net";
import WebSocket from "ws";
import { attachGateway, forwardedHttps } from "./gateway.mjs";

test("public route requires the configured authenticated proxy origin", () => {
  const valid = { host: "shop.example", "x-forwarded-proto": "https" };
  for (const [fields, expected] of [
    [{}, true],
    [{ host: "other.example" }, false],
    [{ "x-forwarded-proto": "http" }, false],
    [{ "x-forwarded-proto": undefined }, false],
  ]) {
    assert.equal(
      forwardedHttps(
        { headers: { ...valid, ...fields } },
        "https://shop.example",
      ),
      expected,
    );
  }
});

test(
  "eight open viewers leave room for a handoff and its last bytes",
  { timeout: 10000 },
  async (t) => {
    const host = "127.0.0.1";
    const pin = Buffer.from("fixture");
    const reply = Buffer.alloc(2 << 20, 79);
    const clients = [];
    const peers = new Set();
    const backend = tcp((peer) => {
      peers.add(peer);
      peer.on("close", () => peers.delete(peer));
      peer.on("error", () => peer.destroy());
      let data = "";
      peer.on("data", (chunk) => {
        data += chunk.toString("ascii");
        if (data.length >= 9) {
          assert.equal(data.slice(0, 8), "KUI-PUB1");
          if (data[8] === "B") peer.end(reply);
          else peer.write("ok");
        }
      });
    });
    const server = http();
    t.after(() => {
      for (const client of clients) client.terminate();
      for (const peer of peers) peer.destroy();
      server.close();
      backend.close();
    });
    backend.listen(0, host);
    await once(backend, "listening");
    server.listen(0, host);
    await once(server, "listening");
    const address = host + ":" + server.address().port;
    attachGateway(server, "https://" + address, {
      host,
      port: backend.address().port,
      pin,
    });
    const url =
      "ws://" +
      address +
      "/kui/v1/" +
      createHash("sha256").update(pin).digest("hex");
    async function open() {
      const ws = new WebSocket(url, {
        headers: { "x-forwarded-proto": "https" },
      });
      clients.push(ws);
      await once(ws, "open");
      return ws;
    }
    for (let i = 0; i < 8; i++) {
      const ws = await open();
      ws.send(Buffer.from("V"));
      assert.equal(String((await once(ws, "message"))[0]), "ok");
    }
    const ws = await open();
    const frames = [];
    ws.on("message", (bytes) => frames.push(bytes));
    const closed = once(ws, "close");
    ws.pause();
    ws.send(Buffer.from("B"));
    setTimeout(() => ws.resume(), 80);
    const [status] = await closed;
    assert.notEqual(status, 1006);
    assert.deepEqual(Buffer.concat(frames), reply);
  },
);
