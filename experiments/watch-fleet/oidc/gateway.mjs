// The only backend selected here is the operator's configured visitor site.
// The client speaks pinned visitor TLS *inside* this bounded WebSocket.
// Sending KUI-PUB1 ourselves keeps private admission off this route.
import { createConnection } from "node:net";
import { createHash } from "node:crypto";
import { createWebSocketStream, WebSocketServer } from "ws";

export function forwardedHttps(req, origin) {
  return (
    req.headers.host === new URL(origin).host &&
    req.headers["x-forwarded-proto"] === "https"
  );
}

export function attachGateway(server, origin, pipe) {
  const pin = createHash("sha256").update(Buffer.from(pipe.pin)).digest("hex");
  const path = "/kui/v1/" + pin;
  const sockets = new WebSocketServer({
    noServer: true,
    perMessageDeflate: false,
    maxPayload: 65536,
  });
  sockets.on("wsClientError", (_err, socket) => socket.destroy());
  server.on("upgrade", (req, socket, head) => {
    socket.on("error", () => socket.destroy());
    if (
      !forwardedHttps(req, origin) ||
      req.url !== path ||
      req.method !== "GET" ||
      req.headers.origin !== undefined ||
      req.headers["sec-websocket-protocol"] !== undefined ||
      sockets.clients.size >= 12
    ) {
      socket.destroy();
      return;
    }
    sockets.handleUpgrade(req, socket, head, (ws) => {
      const upstream = createConnection({ host: pipe.host, port: pipe.port });
      const stream = createWebSocketStream(ws);
      const stop = () => {
        upstream.destroy();
        ws.terminate();
      };
      for (const side of [stream, upstream]) {
        side.on("error", stop);
      }
      // Leave room for browser handoffs while eight viewers are attached.
      // Allow normal backend EOF to drain the reply before the close frame.
      upstream.on("close", () => {
        if (!upstream.readableEnded) stop();
      });
      ws.once("close", () => upstream.destroy());
      ws.prependListener("message", (_data, binary) => {
        if (!binary) stop();
      });
      upstream.setNoDelay();
      upstream.setTimeout(30000, stop);
      upstream.write("KUI-PUB1");
      stream.pipe(upstream).pipe(stream);
    });
  });
}
