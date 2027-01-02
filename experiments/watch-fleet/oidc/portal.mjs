// The desktop RP reads its private configuration once, then works directly
// with the pinned host. Only the older supervised lab uses ongoing stdio.
// The browser cannot choose a command, document address, issuer or return URL.
import { createServer as httpServer } from "node:http";
import { createServer as httpsServer } from "node:https";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { X509Certificate } from "node:crypto";
import { createInterface } from "node:readline";
import { once } from "node:events";
import { randomBytes } from "node:crypto";
import * as oidc from "openid-client";
import { attachGateway, forwardedHttps } from "./gateway.mjs";
import { assertionPipe } from "./assert.mjs";

const input = createInterface({ input: process.stdin });
const [line] = await once(input, "line");
let settings;
try {
  settings = JSON.parse(line);
} catch {
  throw Error("Invalid portal configuration");
}
const { issuer, client, secret, port, site, lab } = settings;
const desktop = settings.desktop === true;
if (desktop) input.close();
else input.on("close", () => process.exit());
const secure = settings.origin !== undefined;
const origin = secure ? settings.origin : "http://127.0.0.1:" + port;
if (
  secure &&
  (!desktop ||
    lab === true ||
    !origin.startsWith("https://") ||
    new URL(origin).origin !== origin)
)
  throw Error("expected a canonical HTTPS origin for a desktop RP");
const gateway = settings.gateway === true;
if (
  gateway &&
  (!secure ||
    new URL(origin).port ||
    site !== new URL(origin).hostname + ":443")
)
  throw Error("expected one public origin");
const cookie = (secure ? "__Host-" : "") + "kui" + port;
const callback = origin + "/callback";
const testIssuer =
  lab === true &&
  /^http:\/\/localhost:\d+(?:\/realms\/kui-demo)?$/.test(issuer);
if (!testIssuer && !issuer.startsWith("https://"))
  throw Error("HTTPS issuer required");
async function discover() {
  const result = await oidc.discovery(
    new URL(issuer),
    client,
    secret,
    oidc.ClientSecretBasic(secret),
    {
      execute: testIssuer ? [oidc.allowInsecureRequests] : [],
      timeout: 6,
    },
  );
  oidc.enableNonRepudiationChecks(result);
  if (result.serverMetadata().issuer !== issuer) throw Error("wrong issuer");
  return result;
}
// An unavailable provider must not prevent native guests from browsing.
// Only claim a one-time launch after discovery succeeds.
let config;
let discovery;
let retryAt = 0;
async function providerReady() {
  if (config) return true;
  if (performance.now() < retryAt) return false;
  discovery ??= discover()
    .then((result) => {
      config = result;
      return true;
    })
    .catch(() => {
      console.error("Provider discovery unavailable");
      retryAt = performance.now() + 10000;
      discovery = undefined;
      return false;
    });
  return discovery;
}
if (!gateway) config = await discover();
else void providerReady();
const { submit, claim } = assertionPipe(settings.pipe);
const random = () => randomBytes(32).toString("hex");
const flows = new Map();
const waiting = new Map();
const launches = new Map();
function purge() {
  for (const map of [flows, launches])
    for (const [key, value] of map)
      if (value.expires <= performance.now()) map.delete(key);
}
setInterval(purge, 10000).unref();
if (!desktop)
  input.on("line", (line) => {
    const { id, ticket, launch, code } = JSON.parse(line);
    if (launch) {
      purge();
      for (const [old, entry] of launches)
        if (entry.code === code) launches.delete(old);
      if (
        /^[a-f0-9]{64}$/.test(launch) &&
        /^[a-f0-9]{12}$/.test(code) &&
        launches.size < 8
      ) {
        launches.set(launch, { code, expires: performance.now() + 30000 });
        console.log(JSON.stringify({ ready: launch, accepted: true }));
      } else console.log(JSON.stringify({ ready: launch, accepted: false }));
      return;
    }
    waiting.get(id)?.(ticket);
  });
async function handoff(code) {
  const id = random();
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      waiting.delete(id);
      reject(Error("timeout"));
    }, 8000);
    waiting.set(id, (ticket) => {
      clearTimeout(timeout);
      waiting.delete(id);
      if (typeof ticket === "string" && /^[a-f0-9]{64}$/.test(ticket))
        resolve(ticket);
      else reject(Error("request unavailable"));
    });
    console.log(JSON.stringify({ id, code }));
  });
}
const esc = (s) =>
  String(s)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
function page(res, title, body, status = 200) {
  res.writeHead(status, { "Content-Type": "text/html; charset=utf-8" });
  res.end(`<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><title>${esc(title)}</title>
  <style>body{margin:10vh auto;padding:24px;max-width:430px;background:#f6f4ea;color:#142d26;font:17px/1.5 system-ui}header{font:600 14px monospace;overflow-wrap:anywhere}code{font:600 20px monospace}bdi{overflow-wrap:anywhere}h1{font:700 36px Georgia}input,button{display:block;box-sizing:border-box;font:inherit;padding:12px;margin:16px 0;width:100%;border:1px solid;border-radius:6px}input{font:20px monospace}button{background:#173e31;color:white;cursor:pointer}a{color:inherit}small{overflow-wrap:anywhere}strong{overflow-wrap:anywhere}</style>
  <header>Kui &nbsp; / &nbsp; ${esc(site)}</header><h1>${esc(title)}</h1>${body}`);
}
function redirect(res, url) {
  res.writeHead(303, { Location: String(url) });
  res.end();
}
function requestSummary(flow) {
  if (desktop)
    return `<p>Only approve a request you started in Kui. Check the site above and match this reference with the one in your viewer.</p>
      <p>Request <code>${esc(flow.code)}</code></p>`;
  if (flow.automatic) return "<p>Sign in to the active request in Kui.</p>";
  return `<p>Check the request code in Kui <strong>${esc(flow.code)}</strong></p>`;
}
function failure(res) {
  page(
    res,
    "Sign-in incomplete",
    desktop
      ? "Return to Kui and check the request. Choose Reopen browser to retry."
      : "Return to Kui to check the request. Choose Reopen browser to retry, or refresh the original portal if you entered a code.",
    400,
  );
}
async function form(req) {
  if (
    req.headers.origin !== origin ||
    req.headers["content-type"] !== "application/x-www-form-urlencoded"
  )
    throw Error();
  let data = "";
  for await (const chunk of req) {
    data += chunk;
    if (data.length > 512) throw Error();
  }
  return new URLSearchParams(data);
}
async function start(res, key, flow, code, claimedTicket) {
  flow.stage = "handoff";

  if (!/^[a-f0-9]{12}$/.test(code)) throw Error();
  const ticket = desktop ? claimedTicket : await handoff(code);
  if (!ticket) throw Error();
  if (flows.get(key) !== flow || flow.expires <= performance.now())
    throw Error();
  const verifier = oidc.randomPKCECodeVerifier(),
    nonce = oidc.randomNonce(),
    state = oidc.randomState();
  const code_challenge = await oidc.calculatePKCECodeChallenge(verifier);
  Object.assign(flow, {
    ticket,
    code,
    verifier,
    nonce,
    state,
    stage: "login",
  });
  return redirect(
    res,
    oidc.buildAuthorizationUrl(config, {
      redirect_uri: callback,
      scope: "openid",
      response_type: "code",
      prompt: "login",
      state,
      nonce,
      code_challenge,
      code_challenge_method: "S256",
    }),
  );
}
async function handle(req, res) {
  res.setHeader("Cache-Control", "no-store");
  res.setHeader("Referrer-Policy", "same-origin");
  res.setHeader(
    "Content-Security-Policy",
    "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'",
  );
  if (gateway && !forwardedHttps(req, origin)) return failure(res);
  if (
    req.headers.host !== new URL(origin).host ||
    !req.url.startsWith("/") ||
    req.url.length > 8192
  )
    return failure(res);
  const url = new URL(req.url, origin);
  if (url.origin !== origin) return failure(res);
  purge();
  const key = req.headers.cookie
    ?.split("; ")
    .find((c) => c.startsWith(cookie + "="))
    ?.split("=")[1];
  const flow = flows.get(key);
  const launch = /^\/open\/([0-9a-f]{64})$/.exec(req.url)?.[1];
  if (req.method === "GET" && ((!desktop && req.url === "/") || launch)) {
    if (launch) res.setHeader("Referrer-Policy", "no-referrer");
    if (!(await providerReady())) {
      res.setHeader("Retry-After", "10");
      return page(res, "Sign-in unavailable", "Try again shortly in Kui.", 503);
    }
    // Replayed or failed claims must not replace an existing consent flow.
    if (!flow && flows.size >= 32) return failure(res);
    const entry = desktop ? await claim(launch) : launches.get(launch);
    if (launch && !entry) return failure(res);
    launches.delete(launch);
    if (flow) flows.delete(key);
    if (flows.size >= 32) return failure(res);
    const id = random(),
      csrf = random();
    flows.set(id, {
      csrf,
      stage: "start",
      expires: performance.now() + 300000,
    });
    res.setHeader(
      "Set-Cookie",
      `${cookie}=${id}; Path=/; Max-Age=300; HttpOnly; SameSite=Lax${secure ? "; Secure" : ""}`,
    );
    if (entry) {
      const current = flows.get(id);
      current.automatic = true;
      return start(res, id, current, entry.code, entry.ticket);
    }
    return page(
      res,
      "Sign in for this request",
      `Choose <b>Sign in</b> in your viewer. Enter the code from your own request. Refresh this page if it has been open for five minutes.
    <form method="post" action="/start"><input type="hidden" name="csrf" value="${csrf}"><label>Request code<input required autocomplete="off" name="code" pattern="[0-9a-fA-F]{12}" maxlength="12"></label><button>Continue to sign-in</button></form>
    <small>${esc(issuer)}</small>${testIssuer ? "<p>Disposable test provider. Use <b>alice-demo</b> and any made-up password. Never enter real credentials.</p>" : ""}`,
    );
  }
  if (!flow) return failure(res);
  if (
    req.method === "GET" &&
    url.pathname === "/callback" &&
    flow.stage === "login"
  ) {
    if (url.searchParams.get("state") !== flow.state) return failure(res);
    flow.stage = "verifying";
    const tokens = await oidc.authorizationCodeGrant(config, url, {
      expectedNonce: flow.nonce,
      expectedState: flow.state,
      pkceCodeVerifier: flow.verifier,
      idTokenExpected: true,
    });
    const claims = tokens.claims();
    if (
      claims.iss !== issuer ||
      typeof claims.sub !== "string" ||
      !claims.sub ||
      claims.exp * 1000 <= Date.now() ||
      flows.get(key) !== flow ||
      flow.expires <= performance.now()
    )
      throw Error();
    // The signed subject is the only identity sent to the host. A display
    // name helps the person reviewing a provider-specific opaque ID.
    flow.subject = claims.sub;
    if (
      typeof claims.preferred_username === "string" &&
      claims.preferred_username.length <= 255
    )
      flow.username = claims.preferred_username;
    flow.expiry = claims.exp * 1000;
    flow.stage = "consent";
    flow.csrf = random();
    return redirect(res, "/consent");
  }
  if (
    req.method === "GET" &&
    req.url === "/consent" &&
    flow.stage === "consent"
  ) {
    return page(
      res,
      "Approve sign-in?",
      `${requestSummary(flow)}
    <p>Identity ${flow.username ? `<bdi>${esc(flow.username)}</bdi><br>` : ""}<strong>${esc(flow.subject)}</strong><br><small>${esc(issuer)}</small></p>
    Approval applies only to this request. It does not confirm any other action.
    <form method="post" action="/approve"><input type="hidden" name="csrf" value="${flow.csrf}"><button>Approve sign-in</button></form><p><small>Your request stays open. To cancel it, choose Cancel sign-in in the viewer.</small></p>`,
    );
  }
  if (req.method !== "POST") return failure(res);
  const fields = await form(req);
  if (
    fields.get("csrf") !== flow.csrf ||
    flows.get(key) !== flow ||
    flow.expires <= performance.now()
  )
    throw Error();
  if (!desktop && req.url === "/start" && flow.stage === "start") {
    return start(res, key, flow, fields.get("code")?.toLowerCase());
  }
  if (
    req.url === "/approve" &&
    flow.stage === "consent" &&
    flow.expiry > Date.now()
  ) {
    flows.delete(key);
    if (await submit(flow.ticket, issuer, flow.subject)) {
      return page(
        res,
        "Sign-in approved",
        "Return to Kui if it did not come forward. Check the account before confirming any action.",
      );
    }
  }
  return failure(res);
}
const options = {
  requestTimeout: 10000,
  maxHeaderSize: 12288,
  headersTimeout: 8000,
};
const certDir = gateway && process.env.KUI_ORIGIN_DIR;
const bind = certDir ? process.env.KUI_ORIGIN_BIND : "127.0.0.1";
if (!bind) throw Error("specify the interface for the tunnel connector");
if (certDir) {
  options.cert = readFileSync(join(certDir, "origin.pem"));
  options.key = readFileSync(join(certDir, "origin.key"));
  const leaf = new X509Certificate(options.cert);
  if (
    Date.now() < leaf.validFromDate.getTime() ||
    Date.now() >= leaf.validToDate.getTime() ||
    !leaf.checkHost(new URL(origin).hostname)
  )
    throw Error("wrong origin certificate");
}
const server = (certDir ? httpsServer : httpServer)(options, (req, res) => {
  handle(req, res).catch(() => {
    console.error("Sign-in failed");
    if (!res.headersSent) failure(res);
  });
});
if (gateway) attachGateway(server, origin, settings.pipe);
server.maxConnections = 32;
server.listen(port, bind, () => console.log("ready"));
