// The adapter can present a verified subject. The host selects the
// account, checks the visitor's pending request and consumes the ticket.
import tls from "node:tls";
import { readFileSync } from "node:fs";
import { createPrivateKey, X509Certificate } from "node:crypto";
import { join } from "node:path";

export function assertionPipe({ identity, host, port, pin }) {
  const cert = new X509Certificate(readFileSync(join(identity, "cert.der")));
  const key = createPrivateKey({
    key: readFileSync(join(identity, "key.der")),
    format: "der",
    type: "pkcs8",
  });
  if (!cert.checkPrivateKey(key))
    throw Error("Adapter key does not match certificate");
  const server = new X509Certificate(Buffer.from(pin));
  const options = {
    host,
    port,
    servername: "localhost",
    minVersion: "TLSv1.3",
    cert: cert.toString(),
    key: key.export({ type: "pkcs8", format: "pem" }),
    ca: server.toString(),
    ALPNProtocols: ["kui-assert/1"],
  };
  async function exchange(message, size) {
    const data = Buffer.from(JSON.stringify(message));
    if (data.length > 4096) throw Error("assertion too large");
    const length = Buffer.alloc(2);
    length.writeUInt16BE(data.length);
    return new Promise((resolve, reject) => {
      const socket = tls.connect(options, () => {
        if (
          socket.alpnProtocol !== "kui-assert/1" ||
          !socket.getPeerCertificate().raw.equals(server.raw)
        ) {
          socket.destroy(Error("wrong server"));
          return;
        }
        socket.write(Buffer.concat([length, data]));
      });
      const timer = setTimeout(
        () => socket.destroy(Error("approval timeout")),
        5000,
      );
      socket.on("error", reject);
      socket.on("close", () => {
        clearTimeout(timer);
        reject(Error("no approval"));
      });
      const reply = Buffer.alloc(size);
      let offset = 0;
      socket.on("data", (chunk) => {
        if (offset + chunk.length > size)
          return socket.destroy(Error("oversized reply"));
        offset += chunk.copy(reply, offset);
      });
      socket.once("end", () => {
        if (offset !== size) reject(Error("incomplete reply"));
        else resolve(reply);
      });
    });
  }
  return {
    async claim(launch) {
      const reply = (await exchange({ launch }, 76)).toString("latin1");
      if (!/^[0-9a-f]{76}$/.test(reply)) throw Error("claim refused");
      return { ticket: reply.slice(0, 64), code: reply.slice(64) };
    },
    async submit(ticket, issuer, subject) {
      const reply = await exchange({ ticket, issuer, subject }, 1);
      return reply[0] === 1;
    },
  };
}
