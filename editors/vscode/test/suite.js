"use strict";
const assert = require("assert");
const fs = require("fs");
const path = require("path");
const vscode = require("vscode");
const run = (command, ...args) => vscode.commands.executeCommand(command, ...args);
const file = (name) => vscode.Uri.file(path.join(vscode.workspace.workspaceFolders[0].uri.fsPath, name));
const errors = (uri) => vscode.languages.getDiagnostics(uri).map((d) => `${d.range.start.line + 1}: ${d.message}`);

async function until(what, check) {
  for (let i = 0; i < 100; i++) {
    if (await check()) return;
    await new Promise((r) => setTimeout(r, 50));
  }
  throw new Error("waited too long: " + what);
}
async function edit(doc, start, end, text) {
  const change = new vscode.WorkspaceEdit();
  change.replace(doc.uri, new vscode.Range(doc.positionAt(start), doc.positionAt(end)), text);
  assert(await vscode.workspace.applyEdit(change));
}
const place = (doc, text, more = 0) => doc.positionAt(doc.getText().indexOf(text) + more);

const tests = {
  async "a correct file has no errors, and has type hints"() {
    const doc = await vscode.workspace.openTextDocument(file("main.rat"));
    await vscode.window.showTextDocument(doc);
    assert.strictEqual(doc.languageId, "rat");
    let hints;
    await until("hints", async () => {
      hints = await run("vscode.executeInlayHintProvider", doc.uri, new vscode.Range(0, 0, 99, 0));
      return hints?.length;
    });
    assert(hints.some((h) => h.label === ": int" && h.position.line === 11), JSON.stringify(hints));
    assert.deepStrictEqual(errors(doc.uri), []);
  },
  async "hover, definition in another file, outline and completion"() {
    const doc = await vscode.workspace.openTextDocument(file("main.rat"));
    const hover = await run("vscode.executeHoverProvider", doc.uri, place(doc, "price(i)", 1));
    assert(hover[0].contents[0].value.includes("def shop.price(name: str) -> int"), hover[0].contents[0].value);
    const found = await run("vscode.executeDefinitionProvider", doc.uri, place(doc, "price(i)", 1));
    assert(found[0].uri.path.endsWith("/shop.rat") && found[0].range.start.line === 0, JSON.stringify(found));
    const outline = await run("vscode.executeDocumentSymbolProvider", doc.uri);
    const cart = outline.find((s) => s.name === "Cart");
    assert.strictEqual(cart.kind, vscode.SymbolKind.Class);
    assert.deepStrictEqual(cart.children.map((c) => [c.name, c.kind]), [
      ["items", vscode.SymbolKind.Field],
      ["total", vscode.SymbolKind.Method],
    ]);
    const list = await run("vscode.executeCompletionItemProvider", doc.uri, place(doc, "cart.total()", 5), ".");
    const total = list.items.find((i) => i.label === "total");
    assert(total && total.kind === vscode.CompletionItemKind.Method, JSON.stringify(list.items.slice(0, 5)));
  },
  async "errors come and go while typing"() {
    const doc = await vscode.workspace.openTextDocument(file("main.rat"));
    const at = doc.getText().length;
    await edit(doc, at, at, 'word = "é" + 1\n');
    await until("an error", () => errors(doc.uri).length);
    assert(errors(doc.uri)[0].startsWith("14: can't add `str` and `int`"), errors(doc.uri)[0]);
    assert.strictEqual(vscode.languages.getDiagnostics(doc.uri)[0].range.end.character, 14);
    await edit(doc, at, at + 15, "");
    await until("no errors", () => !errors(doc.uri).length);
  },
  async "saving a file checks the open files that import it"() {
    const main = await vscode.workspace.openTextDocument(file("main.rat"));
    const shop = await vscode.workspace.openTextDocument(file("shop.rat"));
    const text = shop.getText();
    await edit(shop, 0, text.length, text.replace("name: str", "name: int").replace("len(name)", "name"));
    await shop.save();
    await until("an error in main.rat", () => errors(main.uri).length);
    await edit(shop, 0, shop.getText().length, text);
    await shop.save();
    await until("no errors in main.rat", () => !errors(main.uri).length);
  },
  async "completion on a half-typed line"() {
    const doc = await vscode.workspace.openTextDocument(file("main.rat"));
    const at = doc.getText().length;
    for (const [typed, wanted] of [["pri", "price"], ["if cou", "count"], ["cart.to", "total"]]) {
      await edit(doc, at, doc.getText().length, typed);
      const list = await run("vscode.executeCompletionItemProvider", doc.uri, doc.positionAt(at + typed.length));
      assert(list.items.some((i) => i.label === wanted), typed);
      assert(!list.items.some((i) => String(i.label).includes("shop__")), typed);
    }
    await edit(doc, at, doc.getText().length, "");
  },
  async "formatting"() {
    const doc = await vscode.workspace.openTextDocument({ language: "rat", content: "x=1\nif x==1:\n    print( x )\n" });
    const edits = await run("vscode.executeFormatDocumentProvider", doc.uri, { tabSize: 4, insertSpaces: true });
    const change = new vscode.WorkspaceEdit();
    change.set(doc.uri, edits);
    await vscode.workspace.applyEdit(change);
    assert.strictEqual(doc.getText(), "x = 1\nif x == 1:\n    print(x)\n");
    const bad = await vscode.workspace.openTextDocument({ language: "rat", content: "x = = 1\n" });
    const none = await run("vscode.executeFormatDocumentProvider", bad.uri, { tabSize: 4, insertSpaces: true });
    assert(!none?.length);
  },
  async "the run command"() {
    const ended = new Promise((r) => {
      const listener = vscode.tasks.onDidEndTaskProcess((e) => (listener.dispose(), r(e)));
    });
    await run("rat.run", file("main.rat"));
    const { execution, exitCode } = await ended;
    assert.deepStrictEqual([execution.task.name, exitCode], ["main.rat", 0]);
  },
  async "the setting for whole numbers of any size"() {
    const doc = await vscode.workspace.openTextDocument(file("large.rat"));
    const settings = vscode.workspace.getConfiguration("rat");
    const exitCode = async () => {
      const ended = new Promise((r) => {
        const listener = vscode.tasks.onDidEndTaskProcess((e) => (listener.dispose(), r(e.exitCode)));
      });
      await run("rat.run", doc.uri);
      return ended;
    };
    await until("an error", () => errors(doc.uri).length);
    assert(errors(doc.uri)[0].startsWith("1: "), errors(doc.uri)[0]);
    assert.strictEqual(await exitCode(), 1);
    await settings.update("bigInts", true, vscode.ConfigurationTarget.Global);
    await until("no errors", () => !errors(doc.uri).length);
    await until("hints", async () => (await run("vscode.executeInlayHintProvider", doc.uri, new vscode.Range(0, 0, 9, 0)))?.length);
    assert.deepStrictEqual(errors(doc.uri), []);
    assert.strictEqual(await exitCode(), 0);
    await settings.update("bigInts", undefined, vscode.ConfigurationTarget.Global);
    await until("the error again", () => errors(doc.uri).length);
  },
  async "the debugger"() {
    const uri = file("debug.rat");
    await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri));
    const { debug } = vscode;
    const stops = [];
    const track = debug.registerDebugAdapterTrackerFactory("rat", {
      createDebugAdapterTracker: () => ({ onDidSendMessage: (m) => m.event === "stopped" && stops.push(m.body.reason) }),
    });
    let ended = false;
    const end = debug.onDidTerminateDebugSession(() => (ended = true));
    debug.addBreakpoints([new vscode.SourceBreakpoint(new vscode.Location(uri, new vscode.Position(3, 0)))]);
    assert(await run("rat.debug", uri));
    await until("the breakpoint", () => stops.length);
    const session = debug.activeDebugSession;
    const where = async () => (await session.customRequest("stackTrace", { threadId: 1 })).stackFrames;
    const calls = await where();
    assert.deepStrictEqual(calls.map((c) => [c.name, c.line]), [["total", 4], ["main", 9], ["<module>", 12]]);
    const values = await session.customRequest("variables", { variablesReference: calls[0].id });
    assert.deepStrictEqual(values.variables.map((v) => `${v.name}=${v.value}`), ["xs=[3, 4]", "t=0", "x=3"]);
    await session.customRequest("stepOut", { threadId: 1 });
    await until("the second time", () => stops.length === 2);
    debug.removeBreakpoints(debug.breakpoints);
    await session.customRequest("next", { threadId: 1 });
    await until("the next line", () => stops.length === 3);
    assert.strictEqual((await where())[0].line, 3 + 2);
    await session.customRequest("continue", { threadId: 1 });
    await until("the end", () => ended);
    track.dispose();
    end.dispose();
  },
  async "restarting the language server"() {
    const doc = await vscode.workspace.openTextDocument(file("main.rat"));
    await run("rat.restart");
    await until("hover", async () => (await run("vscode.executeHoverProvider", doc.uri, place(doc, "price(i)", 1))).length);
  },
  async "colours"() {
    const tokens = await run("_workbench.captureSyntaxTokens", file("colors.rat"));
    const has = (text, scope) => {
      const found = tokens.filter((t) => t.c.trim() === text);
      assert(found.some((t) => t.t.split(" ").some((s) => s.startsWith(scope))), `${text}: ${found.map((t) => t.t).join(" / ") || "no such token"}`);
    };
    has("use", "keyword.control.import");
    has("extern", "storage.modifier");
    has("rust_max", "entity.name.function");
    has("Row", "entity.name.type");
    has("cache", "entity.name.function.decorator");
    has("add", "entity.name.function");
    has("float", "support.type");
    has("1.5", "constant.numeric");
    has("# not a comment", "string.quoted.triple");
    has("# note", "comment.line");
    has(":>4", "storage.type.format");
    has("!r", "storage.type.format");
    has("{{", "constant.character.escape");
    has("a", "meta.embedded");
    has("0x1F", "constant.numeric");
    has("case", "keyword.control.flow");
    has("None", "constant.language");
    has("\\'", "constant.character.escape");
    has("LIMIT", "constant.other.caps");
    has("rb", "storage.type.string");
    has("b", "storage.type.string");
    has("bytes", "support.type");
    has("\\x00", "constant.character.escape");
    const uses = tokens.filter((t) => t.c.includes("match"));
    assert.deepStrictEqual(uses.map((t) => t.t.includes("keyword")), [false, true], JSON.stringify(uses));
    // The text in line 15 never ends, but line 16 isn't part of it.
    assert(!tokens.find((t) => t.c === "LIMIT").t.includes("string"));
  },
};

exports.run = async () => {
  const lines = [];
  let failed = 0;
  for (const [name, test] of Object.entries(tests)) {
    try {
      await test();
      lines.push(`ok      ${name}`);
    } catch (e) {
      failed++;
      lines.push(`FAILED  ${name}\n${e.stack}`);
    }
  }
  fs.writeFileSync(process.env.RAT_TEST_RESULT, `${lines.join("\n")}\n${lines.length} tests, ${failed} failed\n`);
};
