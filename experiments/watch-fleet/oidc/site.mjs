// Single-machine, loopback-only reference deployment. Keep the provider
// secret out of argv, shell history, the host policy and diagnostic output.
import { lstatSync, readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { isAbsolute, join, resolve } from "node:path";
import { createHash } from "node:crypto";
import { isDeepStrictEqual } from "node:util";
import WebSocket from "ws";
import { assertionPipe } from "./assert.mjs";

const [action, host] = process.argv.slice(2);
function fail(message) {
  console.error(message);
  process.exit(1);
}

function checkMode(path, directory) {
  const stat = lstatSync(path);
  if (
    !(directory ? stat.isDirectory() : stat.isFile()) ||
    stat.uid !== process.getuid() ||
    stat.mode & 0o077
  )
    fail("Use owner-only files and directories in KUI_SESSION_DIR");
}

function load(path) {
  checkMode(path, false);
  return JSON.parse(readFileSync(path, "utf8"));
}

function settings(root) {
  checkMode(root, true);
  if (
    !host ||
    host.length > 253 ||
    host.split(".").every((label) => /^(?:[0-9]+|0x[0-9a-f]*)$/.test(label)) ||
    !host.includes(".") ||
    host
      .split(".")
      .some(
        (s) =>
          !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(s) ||
          s.startsWith("xn--"),
      ) ||
    /\.(?:local|lan|localhost|[0-9]+)$/.test(host)
  )
    fail("Expected a lowercase public ASCII DNS name");
  const { issuer, client_id, client_secret, subject } = load(
    join(root, "provider.json"),
  );
  if (
    ![issuer, client_id, client_secret, subject].every(
      (v) => typeof v === "string" && v.trim(),
    ) ||
    Buffer.byteLength(issuer) > 512 ||
    Buffer.byteLength(subject) > 255
  )
    fail("Invalid provider details");
  const url = new URL(issuer);
  if (
    !issuer.startsWith("https://") ||
    /[\s\\]/.test(issuer) ||
    url.protocol !== "https:" ||
    url.username ||
    url.password ||
    /[?#]/.test(issuer)
  )
    fail("Use an HTTPS issuer without credentials, query or fragment");
  const identity = join(root, "adapter");
  checkMode(join(identity, "key.der"), false);
  const cert = (name) => [...readFileSync(join(root, name, "cert.der"))];
  const pipe = { identity, host: "127.0.0.1", port: 43982, pin: cert("shop") };
  const certificate = cert("adapter");
  if (isDeepStrictEqual(pipe.pin, certificate))
    fail("Use distinct host and adapter identities");
  assertionPipe(pipe);
  return {
    "policy.json": {
      desktop: true,
      allow_device: false,
      issuer,
      certificate,
      subjects: [{ subject, account: "Viewer" }],
    },
    "portal.json": {
      desktop: true,
      gateway: true,
      lab: false,
      port: 48296,
      site: host + ":443",
      origin: "https://" + host,
      issuer,
      client: client_id,
      secret: client_secret,
      pipe,
    },
  };
}

// A private listener check for a same-machine reverse proxy. No launch
// token, visitor credential or public health endpoint is required.
function probe(portal) {
  const cert = Buffer.from(portal.pipe.pin);
  const pin = createHash("sha256").update(cert).digest("hex");
  const ws = new WebSocket("ws://127.0.0.1:" + portal.port + "/kui/v1/" + pin, {
    headers: { Host: host, "X-Forwarded-Proto": "https" },
    perMessageDeflate: false,
    maxPayload: 65536,
  });
  const timer = setTimeout(() => fail("Gateway or host timed out"), 5000);
  ws.on("error", () => fail("Local gateway unavailable"));
  let received = Buffer.alloc(0);
  ws.on("close", () => {
    if (received.length < cert.length + 2) fail("No host preface");
  });
  ws.on("message", (data, binary) => {
    if (!binary) fail("Unexpected host response");
    received = Buffer.concat([received, data]);
    if (received.length < cert.length + 2) return;
    if (
      received.readUInt16BE() !== cert.length ||
      !received.subarray(2).equals(cert)
    )
      fail("Unexpected host certificate preface");
    clearTimeout(timer);
    ws.terminate();
    console.log("Loopback gateway returned the configured host certificate");
  });
}

try {
  if (
    !process.env.KUI_SESSION_DIR ||
    !isAbsolute(process.env.KUI_SESSION_DIR) ||
    !["setup", "check", "probe"].includes(action) ||
    process.argv.length !== 4
  )
    fail("Set KUI_SESSION_DIR and run site.mjs setup|check|probe HOST");
  const root = resolve(process.env.KUI_SESSION_DIR);
  const dir = join(root, "site");
  const files = settings(root);
  if (action === "setup") mkdirSync(dir, { mode: 0o700 });
  checkMode(dir, true);
  for (const [name, value] of Object.entries(files)) {
    const path = join(dir, name);
    if (action === "setup")
      writeFileSync(path, JSON.stringify(value) + "\n", {
        flag: "wx",
        mode: 0o600,
      });
    if (!isDeepStrictEqual(load(path), value))
      fail("Generated site differs from provider or local identities");
  }
  console.log("Site configuration matches local inputs");
  if (action === "probe") probe(files["portal.json"]);
} catch {
  fail(
    "Check provider.json, both identities and permissions. Setup requires a new site directory.",
  );
}
