// Disposable external issuer. Its built-in development login accepts any
// synthetic username and password. Never register this issuer outside the lab.
import { Provider } from "oidc-provider";
import { generateKeyPairSync, randomBytes } from "node:crypto";
import { once } from "node:events";
import { createInterface } from "node:readline";

const input = createInterface({ input: process.stdin });
const [line] = await once(input, "line");
const { issuer, clients } = JSON.parse(line);
const key = generateKeyPairSync("rsa", {
  modulusLength: 2048,
}).privateKey.export({ format: "jwk" });
const provider = new Provider(issuer, {
  clients,
  jwks: { keys: [key] },
  cookies: { keys: [randomBytes(32).toString("hex")] },
  pkce: { required: () => true, methods: ["S256"] },
  features: { devInteractions: { enabled: true } },
  findAccount: async (_, id) => ({
    accountId: id,
    claims: async () => ({ sub: id }),
  }),
});
provider.listen(Number(new URL(issuer).port), "127.0.0.1", () =>
  console.log("ready"),
);
input.on("close", () => process.exit());
