import { readFile } from "node:fs/promises";
import { parentPort, workerData } from "node:worker_threads";
import { QuickJS } from "quickjs-wasi";

// Only JSON crosses the VM boundary. No host objects, modules or functions
// are installed in the guest. The parent enforces a deadline even if a job
// chain never drains or a native operation doesn't check interrupts.
const port = parentPort!;
const wasm = await readFile(new URL(import.meta.resolve("quickjs-wasi/quickjs.wasm")));
const vm = await QuickJS.create({ wasm, memoryLimit: 16 * 1024 * 1024 });
const bootstrap = `
  const queue = [];
  let outcome;
  function request(kind, name, args) {
    return new Promise(resolve => queue.push({kind, name, args, resolve}));
  }
  function search({query, limit = 5}) { return request('search', query, limit); }
  function call(name, args = {}) { return request('call', name, args); }
  const tools = new Proxy(Object.create(null), {get: (_, name) => args => call(name, args)});
  function next() {
    if (outcome && queue.length) throw Error('Await all tool calls before returning');
    if (outcome) return JSON.stringify(outcome);
    if (!queue.length) throw Error('Code left an unresolved promise');
    return JSON.stringify(queue[0]);
  }
`;
vm.evalCode(bootstrap).dispose();
vm.evalCode(
  `(async () => {\n${workerData.code}\n})().then(
  value => outcome = {kind: 'done', value},
  error => outcome = {kind: 'error', value: String(error)}
)`,
).dispose();

function advance() {
  vm.executePendingJobs();
  const message = vm.evalCode("next()");
  try {
    port.postMessage(message.toString());
  } finally {
    message.dispose();
  }
}
port.on("message", (json: string) => {
  vm.evalCode(`queue.shift().resolve(JSON.parse(${JSON.stringify(json)}))`).dispose();
  advance();
});
advance();
