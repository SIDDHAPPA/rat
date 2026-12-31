// Talks to `rat lsp` over its standard input and output.
"use strict";
const { spawn } = require("child_process");

class Client {
  /** `onNotification(method, params)`, `onExit(error)`: called unless `stop` was called first. */
  constructor(program, args, onNotification, onExit) {
    this.onNotification = onNotification;
    this.buffer = Buffer.alloc(0);
    this.waiting = new Map();
    this.nextId = 1;
    this.stopped = false;
    this.process = spawn(program, args, { stdio: ["pipe", "pipe", "ignore"] });
    const ended = (error) => {
      if (this.ended) return;
      this.ended = true;
      for (const { reject } of this.waiting.values()) reject(new Error("rat lsp has stopped"));
      this.waiting.clear();
      if (!this.stopped) onExit(error);
    };
    this.process.on("error", ended);
    this.process.on("exit", () => ended(null));
    // Writing to a server that has just ended is reported by "exit".
    this.process.stdin.on("error", () => {});
    this.process.stdout.on("data", (data) => this.receive(data));
    this.ready = this.request("initialize", { processId: process.pid, rootUri: null, capabilities: {} }).then(() =>
      this.notify("initialized", {})
    );
    this.ready.catch(() => {});
  }

  send(message) {
    if (this.ended) return;
    const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", ...message }));
    this.process.stdin.write(`Content-Length: ${body.length}\r\n\r\n`);
    this.process.stdin.write(body);
  }

  notify(method, params) {
    this.send({ method, params });
  }

  request(method, params) {
    if (this.ended) return Promise.reject(new Error("rat lsp has stopped"));
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.waiting.set(id, { resolve, reject });
      this.send({ id, method, params });
    });
  }

  receive(data) {
    this.buffer = Buffer.concat([this.buffer, data]);
    for (;;) {
      const end = this.buffer.indexOf("\r\n\r\n");
      if (end < 0) return;
      const length = Number(/Content-Length: *(\d+)/i.exec(this.buffer.toString("latin1", 0, end))?.[1]);
      const start = end + 4;
      if (this.buffer.length < start + length) return;
      const message = JSON.parse(this.buffer.toString("utf8", start, start + length));
      this.buffer = this.buffer.subarray(start + length);
      if (message.method) {
        this.onNotification(message.method, message.params);
        continue;
      }
      const waiting = this.waiting.get(message.id);
      this.waiting.delete(message.id);
      if (message.error) waiting?.reject(new Error(message.error.message));
      else waiting?.resolve(message.result);
    }
  }

  stop() {
    if (this.stopped) return;
    this.stopped = true;
    this.request("shutdown", null).then(
      () => this.notify("exit", null),
      () => {}
    );
    setTimeout(() => this.process.kill(), 1000).unref();
  }
}

module.exports = { Client };
