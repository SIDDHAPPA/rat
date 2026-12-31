"use strict";
const vscode = require("vscode");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { execFile } = require("child_process");
const { Client } = require("./client");

const FILES = [
  { language: "rat", scheme: "file" },
  { language: "rat", scheme: "untitled" },
];
const TYPING_PAUSE_MS = 200;
const INSTALL_PAGE = "https://ratlang.github.io/01-getting-started.html";

let client = null;
let diagnostics;
let hintsChanged;
let recentCrashes = [];
let toldMissing = false;
/** Documents whose newest text the server doesn't have yet, with their timers. */
const pending = new Map();

const isRat = (doc) => vscode.languages.match(FILES, doc) > 0;

/** The rat program: the setting, else the first one in PATH or ~/.cargo/bin. */
function ratProgram() {
  const chosen = vscode.workspace.getConfiguration("rat").get("path");
  if (chosen) return chosen.replace(/^~(?=[\\/])/, os.homedir());
  const name = process.platform === "win32" ? "rat.exe" : "rat";
  const folders = (process.env.PATH || "").split(path.delimiter).filter(path.isAbsolute);
  for (const folder of [...folders, path.join(os.homedir(), ".cargo", "bin")]) {
    const file = path.join(folder, name);
    try {
      fs.accessSync(file, fs.constants.X_OK);
      if (fs.statSync(file).isFile()) return file;
    } catch {
      // Not here.
    }
  }
  return null;
}

/** The options from the settings, which go right after the command. */
const options = () => (vscode.workspace.getConfiguration("rat").get("bigInts") === true ? ["--big-ints"] : []);

async function tellMissing() {
  if (toldMissing) return;
  toldMissing = true;
  const install = "How to install Rat";
  const settings = "Open settings";
  const text = "The `rat` program wasn't found, so there are only colours for .rat files.";
  const answer = await vscode.window.showWarningMessage(text, install, settings);
  if (answer === install) vscode.env.openExternal(vscode.Uri.parse(INSTALL_PAGE));
  if (answer === settings) vscode.commands.executeCommand("workbench.action.openSettings", "rat.path");
}

// ---------- The server and the text it knows ----------

function start() {
  const program = ratProgram();
  if (!program) return void tellMissing();
  const started = new Client(program, ["lsp", ...options()], onNotification, (error) => onExit(error));
  client = started;
  started.ready.then(
    () => {
      if (client === started) vscode.workspace.textDocuments.filter(isRat).forEach(open);
    },
    () => {}
  );
}

function stop() {
  client?.stop();
  client = null;
  pending.forEach(clearTimeout);
  pending.clear();
  diagnostics.clear();
}

function onExit(error) {
  stop();
  if (error) return void tellMissing();
  const now = Date.now();
  recentCrashes = [...recentCrashes.filter((t) => now - t < 60000), now];
  if (recentCrashes.length < 4) return start();
  vscode.window.showErrorMessage("Rat's language server stopped several times. Live errors are off.", "Restart").then((answer) => {
    if (answer) restart();
  });
}

function restart() {
  recentCrashes = [];
  toldMissing = false;
  stop();
  start();
}

function onNotification(method, params) {
  if (method !== "textDocument/publishDiagnostics") return;
  const uri = vscode.Uri.parse(params.uri);
  // The answer may come after the file was closed.
  if (!vscode.workspace.textDocuments.some((d) => isRat(d) && d.uri.toString() === uri.toString())) return;
  diagnostics.set(
    uri,
    params.diagnostics.map((d) => {
      const shown = new vscode.Diagnostic(range(d.range), d.message, vscode.DiagnosticSeverity.Error);
      shown.source = d.source;
      return shown;
    })
  );
  hintsChanged.fire();
}

const id = (doc) => ({ uri: doc.uri.toString() });

function open(doc) {
  const textDocument = { ...id(doc), languageId: "rat", version: doc.version, text: doc.getText() };
  client?.notify("textDocument/didOpen", { textDocument });
}

/** Sends the text now if the server doesn't have the newest one. */
function sync(doc) {
  const key = doc.uri.toString();
  if (!pending.has(key)) return;
  clearTimeout(pending.get(key));
  pending.delete(key);
  const textDocument = { ...id(doc), version: doc.version };
  client?.notify("textDocument/didChange", { textDocument, contentChanges: [{ text: doc.getText() }] });
}

function changed({ document, contentChanges }) {
  if (!client || !isRat(document) || contentChanges.length === 0) return;
  const key = document.uri.toString();
  clearTimeout(pending.get(key));
  pending.set(key, setTimeout(() => sync(document), TYPING_PAUSE_MS));
}

function saved(doc) {
  if (!isRat(doc)) return;
  // Other open files may import this one.
  for (const d of vscode.workspace.textDocuments.filter(isRat)) {
    sync(d);
    client?.notify("textDocument/didSave", { textDocument: id(d) });
  }
}

function closed(doc) {
  if (!isRat(doc)) return;
  const key = doc.uri.toString();
  clearTimeout(pending.get(key));
  pending.delete(key);
  client?.notify("textDocument/didClose", { textDocument: id(doc) });
  diagnostics.delete(doc.uri);
}

/** The server's answer about the newest text, or null. */
async function ask(method, doc, params = {}) {
  const asked = client;
  if (!asked) return null;
  try {
    await asked.ready;
    sync(doc);
    return await asked.request(method, { textDocument: id(doc), ...params });
  } catch {
    return null;
  }
}

// ---------- Editor features ----------

const range = (r) => new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character);
const at = (position) => ({ position: { line: position.line, character: position.character } });

async function hover(doc, position) {
  const answer = await ask("textDocument/hover", doc, at(position));
  if (!answer) return null;
  return new vscode.Hover(new vscode.MarkdownString(answer.contents.value), answer.range && range(answer.range));
}

async function definition(doc, position) {
  const answer = await ask("textDocument/definition", doc, at(position));
  return answer && new vscode.Location(vscode.Uri.parse(answer.uri), range(answer.range));
}

async function completion(doc, position) {
  const items = await ask("textDocument/completion", doc, at(position));
  // The protocol counts kinds from 1, and VS Code from 0.
  return (items || []).map((i) => {
    const item = new vscode.CompletionItem(i.label, i.kind - 1);
    item.detail = i.detail;
    return item;
  });
}

async function symbols(doc) {
  const convert = (s) => {
    const symbol = new vscode.DocumentSymbol(s.name, s.detail || "", s.kind - 1, range(s.range), range(s.selectionRange));
    symbol.children = (s.children || []).map(convert);
    return symbol;
  };
  return ((await ask("textDocument/documentSymbol", doc)) || []).map(convert);
}

async function hints(doc, wanted) {
  const found = (await ask("textDocument/inlayHint", doc, { range: wanted })) || [];
  return found
    .map((h) => new vscode.InlayHint(new vscode.Position(h.position.line, h.position.character), h.label, h.kind))
    .filter((h) => wanted.contains(h.position));
}

/** `rat fmt` works on files, so it gets a copy of the text. */
async function format(doc) {
  const program = ratProgram();
  if (!program) return void tellMissing();
  const text = doc.getText();
  const folder = await fs.promises.mkdtemp(path.join(os.tmpdir(), "rat-fmt-"));
  const file = path.join(folder, "file.rat");
  try {
    await fs.promises.writeFile(file, text);
    const error = await new Promise((done) => execFile(program, ["fmt", file], { timeout: 10000 }, done));
    // A file with a syntax error can't be formatted. The error is already shown in it.
    if (error) return [];
    const formatted = await fs.promises.readFile(file, "utf8");
    if (formatted === text) return [];
    return [vscode.TextEdit.replace(new vscode.Range(doc.positionAt(0), doc.positionAt(text.length)), formatted)];
  } finally {
    await fs.promises.unlink(file).catch(() => {});
    await fs.promises.rmdir(folder).catch(() => {});
  }
}

async function run(uri) {
  const editor = vscode.window.activeTextEditor;
  const target = uri instanceof vscode.Uri ? uri : editor?.document.uri;
  if (!target || target.scheme !== "file") return;
  const program = ratProgram();
  if (!program) {
    toldMissing = false;
    return void tellMissing();
  }
  const doc = vscode.workspace.textDocuments.find((d) => d.uri.toString() === target.toString());
  if (doc?.isDirty && !(await doc.save())) return;
  const folder = vscode.workspace.getWorkspaceFolder(target) || vscode.TaskScope.Workspace;
  const cwd = path.dirname(target.fsPath);
  const execution = new vscode.ProcessExecution(program, ["run", ...options(), target.fsPath], { cwd });
  const task = new vscode.Task({ type: "rat" }, folder, path.basename(target.fsPath), "rat", execution);
  task.presentationOptions = { clear: true, focus: true };
  return vscode.tasks.executeTask(task);
}

// ---------- The debugger ----------

const CURRENT_FILE = { type: "rat", request: "launch", name: "Rat: current file", program: "${file}" };

async function debug(uri) {
  const target = uri instanceof vscode.Uri ? uri : vscode.window.activeTextEditor?.document.uri;
  if (!target || target.scheme !== "file") return;
  const folder = vscode.workspace.getWorkspaceFolder(target);
  return vscode.debug.startDebugging(folder, { ...CURRENT_FILE, name: path.basename(target.fsPath), program: target.fsPath });
}

const configurations = {
  provideDebugConfigurations: () => [CURRENT_FILE],
  /** Without a launch.json, the settings are empty: then it is the open file. */
  resolveDebugConfiguration(_folder, config) {
    if (!config.type && !config.request && !config.name) {
      const doc = vscode.window.activeTextEditor?.document;
      if (!doc || !isRat(doc)) return undefined;
      Object.assign(config, CURRENT_FILE);
    }
    if (config.bigInts === undefined) config.bigInts = options().length > 0;
    return config;
  },
  async resolveDebugConfigurationWithSubstitutedVariables(_folder, config) {
    const doc = vscode.workspace.textDocuments.find((d) => d.uri.scheme === "file" && d.uri.fsPath === config.program);
    if (doc?.isDirty && !(await doc.save())) return undefined;
    return config;
  },
};

const adapters = {
  createDebugAdapterDescriptor() {
    const program = ratProgram();
    if (program) return new vscode.DebugAdapterExecutable(program, ["dap"]);
    toldMissing = false;
    tellMissing();
    throw new Error("The `rat` program wasn't found.");
  },
};

function activate(context) {
  diagnostics = vscode.languages.createDiagnosticCollection("rat");
  hintsChanged = new vscode.EventEmitter();
  const { languages, workspace, commands } = vscode;
  context.subscriptions.push(
    diagnostics,
    hintsChanged,
    { dispose: stop },
    workspace.onDidOpenTextDocument((doc) => isRat(doc) && client?.ready.then(() => doc.isClosed || open(doc), () => {})),
    workspace.onDidChangeTextDocument(changed),
    workspace.onDidSaveTextDocument(saved),
    workspace.onDidCloseTextDocument(closed),
    workspace.onDidChangeConfiguration((e) => (e.affectsConfiguration("rat.path") || e.affectsConfiguration("rat.bigInts")) && restart()),
    languages.registerHoverProvider(FILES, { provideHover: hover }),
    languages.registerDefinitionProvider(FILES, { provideDefinition: definition }),
    languages.registerCompletionItemProvider(FILES, { provideCompletionItems: completion }, "."),
    languages.registerDocumentSymbolProvider(FILES, { provideDocumentSymbols: symbols }),
    languages.registerInlayHintsProvider(FILES, {
      provideInlayHints: hints,
      onDidChangeInlayHints: hintsChanged.event,
    }),
    languages.registerDocumentFormattingEditProvider(FILES, { provideDocumentFormattingEdits: format }),
    commands.registerCommand("rat.run", run),
    commands.registerCommand("rat.debug", debug),
    vscode.debug.registerDebugConfigurationProvider("rat", configurations),
    vscode.debug.registerDebugConfigurationProvider("rat", configurations, vscode.DebugConfigurationProviderTriggerKind.Dynamic),
    vscode.debug.registerDebugAdapterDescriptorFactory("rat", adapters),
    commands.registerCommand("rat.restart", restart)
  );
  start();
}

module.exports = { activate, deactivate: () => client?.stop() };
