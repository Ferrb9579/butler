#!/usr/bin/env node
// A stand-in for the Claude Code program, for paired screenshots in CI. It
// speaks enough of the stream-json protocol for T3 Code and Butler to run the
// same scripted conversation. It has no account and contacts nothing.
import { createInterface } from "node:readline";
import { randomUUID } from "node:crypto";
import { existsSync } from "node:fs";

const args = process.argv.slice(2);
if (args.includes("--version")) {
  console.log("2.1.358 (Claude Code)");
  process.exit(0);
}
if (args[0] === "auth") {
  console.log(JSON.stringify({ loggedIn: true, authMethod: "claude.ai", apiProvider: "firstParty" }));
  process.exit(0);
}
// Both "--name value" and "--name=value" are in use.
const flag = (name) => {
  const joined = args.find((arg) => arg.startsWith(`${name}=`));
  if (joined) return joined.slice(name.length + 1);
  return args.includes(name) ? args[args.indexOf(name) + 1] : undefined;
};
const session = flag("--resume") ?? flag("--session-id") ?? randomUUID();
const model = flag("--model") ?? "claude-opus-5-5";
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const emit = (value) => process.stdout.write(
  `${JSON.stringify({ ...value, session_id: session, uuid: randomUUID() })}\n`,
);
const assistant = (id, ...content) => emit({
  type: "assistant", parent_tool_use_id: null,
  message: {
    id, type: "message", role: "assistant", model, content, stop_reason: null, stop_sequence: null,
    usage: { input_tokens: 24_000, output_tokens: 300 },
  },
});
const result = (id, content) => emit({
  type: "user", parent_tool_use_id: null,
  message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content }] },
});
const tool = (id, name, input) => ({ type: "tool_use", id, name, input });

const commands = [
  ["compact", "Summarize the conversation to free up context"],
  ["init", "Create a CLAUDE.md file for this project"],
  ["review", "Review a pull request"],
].map(([name, description]) => ({ name, description, argumentHint: "" }));
const answers = new Map();

function control({ request_id, request }) {
  if (request.subtype === "interrupt") {
    stopped = true;
    for (const done of answers.values()) done();
    answers.clear();
  }
  const response = request.subtype === "initialize"
    ? {
        commands, agents: [], models: [], output_style: "default", available_output_styles: ["default"],
        account: { email: "fixture@example.com", tokenSource: "claude.ai", subscriptionType: "max", apiProvider: "firstParty" },
      }
    : request.subtype === "mcp_set_servers"
      ? { added: Object.keys(request.servers ?? {}), removed: [], errors: {} }
      : {};
  process.stdout.write(`${JSON.stringify({
    type: "control_response", response: { subtype: "success", request_id, response },
  })}\n`);
}

function approve(id, name, input) {
  const request_id = randomUUID();
  process.stdout.write(`${JSON.stringify({
    type: "control_request", request_id,
    request: { subtype: "can_use_tool", tool_name: name, tool_use_id: id, input },
  })}\n`);
  return new Promise((done) => answers.set(request_id, done));
}

const reply = [
  "## What changed", "", "The loop in `src/main.rs` now ends when the queue is empty:", "",
  "- it checks the queue **before** waiting", "- a new test covers the empty case", "",
  "```rust", "fn main() {", '    println!("hello {}", 42); // greet', "}", "```", "",
  "| File | Change |", "| --- | --- |", "| `src/main.rs` | Loop ends |", "| `tests/queue.rs` | New test |", "",
  "See [the guide](https://example.com/guide) for the rest.",
].join("\n");

const finish = (started, text, subtype = "success") => emit({
  type: "result", subtype, is_error: subtype !== "success", result: text, num_turns: 1,
  duration_ms: Date.now() - started, duration_api_ms: 10, total_cost_usd: 0,
  usage: { input_tokens: 24_000, output_tokens: 300 }, permission_denials: [],
  modelUsage: { [model]: { inputTokens: 24_000, outputTokens: 300, cacheReadInputTokens: 0,
    cacheCreationInputTokens: 0, webSearchRequests: 0, costUSD: 0, contextWindow: 200_000 } },
});

// "Ask me first" in the message: two questions, then an answer that uses them.
async function questions(n, started) {
  const input = { questions: [
    { question: "Where should the queue keep its jobs?", header: "Storage", multiSelect: false, options: [
      { label: "SQLite file", description: "Survives a restart and needs no other program" },
      { label: "Memory", description: "Fastest, but a restart loses the jobs" },
    ] },
    { question: "Which checks should run before a job starts?", header: "Checks", multiSelect: true, options: [
      { label: "Disk space", description: "Stop when less than 1 GB is free" },
      { label: "Network", description: "Wait until the host answers" },
      { label: "Duplicates", description: "Skip a job that is already queued" },
    ] },
  ] };
  assistant(`m${n}-1`, tool(`t${n}-1`, "AskUserQuestion", input));
  const answer = await approve(`t${n}-1`, "AskUserQuestion", input);
  if (stopped) return finish(started, "", "error_during_execution");
  const chosen = Object.values(answer?.updatedInput?.answers ?? {}).flat().join(", ") || "no preference";
  result(`t${n}-1`, chosen);
  const text = `Understood: **${chosen}**. I'll set the queue up that way.`;
  assistant(`m${n}-2`, { type: "text", text });
  finish(started, text);
}

// "Take 20 seconds" in the message: works that long and says nothing. What else
// the message says comes after it.
async function quietWork(seconds) {
  for (let tick = 0; tick < seconds * 10 && !stopped; tick++) await wait(100);
}

// "Keep going" in the message: a long answer that only an interrupt or its end stops.
async function longAnswer(n, started) {
  const event = (value) => emit({ type: "stream_event", parent_tool_use_id: null, event: value });
  let text = "";
  event({ type: "message_start", message: { id: `m${n}-1` } });
  event({ type: "content_block_start", index: 0, content_block: { type: "text", text: "" } });
  for (let step = 1; step <= 400 && !stopped; step++) {
    const more = `${step}. Checked job ${step} of the queue and it still runs in order.\n`;
    text += more;
    event({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: more } });
    await wait(250);
  }
  event({ type: "content_block_stop", index: 0 });
  assistant(`m${n}-1`, { type: "text", text });
  finish(started, text, stopped ? "error_during_execution" : "success");
}

let turns = 0;
let stopped = false;
async function turn(prompt) {
  const n = ++turns;
  const started = Date.now();
  stopped = false;
  emit({
    type: "system", subtype: "init", model, cwd: process.cwd(), tools: ["Bash", "Read", "TodoWrite"],
    mcp_servers: [], permissionMode: "default", slash_commands: commands.map(({ name }) => name),
    apiKeySource: "none", claude_code_version: "2.1.358", output_style: "default", skills: [], plugins: [],
  });
  const quiet = /take (\d+) seconds/i.exec(prompt);
  if (quiet) await quietWork(Number(quiet[1]));
  if (stopped) return finish(started, "", "error_during_execution");
  if (/just finish/i.test(prompt)) {
    assistant(`m${n}-1`, { type: "text", text: "All of it is in place." });
    return finish(started, "All of it is in place.");
  }
  if (/break down/i.test(prompt)) return finish(started, "The model is overloaded.", "error_during_execution");
  if (/ask me first/i.test(prompt)) return questions(n, started);
  if (/keep going/i.test(prompt)) return longAnswer(n, started);
  await wait(300);
  assistant(`m${n}-1`, { type: "text", text: "I'll look at the queue first." },
    tool(`t${n}-1`, "Bash", { command: "cargo test --lib", description: "Run the library tests" }));
  await wait(300);
  result(`t${n}-1`, "running 12 tests\ntest result: ok. 12 passed");
  assistant(`m${n}-2`, tool(`t${n}-2`, "Read", { file_path: `${process.cwd()}/src/main.rs` }),
    tool(`t${n}-3`, "TodoWrite", { todos: [
      { content: "Read the queue code", status: "completed", activeForm: "Reading the queue code" },
      { content: "Fix the loop", status: "in_progress", activeForm: "Fixing the loop" },
      { content: "Run the tests", status: "pending", activeForm: "Running the tests" },
    ] }));
  result(`t${n}-2`, "fn main() {}");
  result(`t${n}-3`, "Todos have been modified successfully.");
  await wait(300);
  const input = { command: "rm notes.txt", description: "Remove the notes file" };
  assistant(`m${n}-3`, tool(`t${n}-4`, "Bash", input));
  await approve(`t${n}-4`, "Bash", input);
  if (stopped) return finish(started, "", "error_during_execution");
  result(`t${n}-4`, "");
  // Hold the answer until the harness has its picture of the running turn.
  const gate = process.env.STAND_IN_GATE;
  for (let tick = 0; gate && !existsSync(gate) && tick < 300; tick++) await wait(100);
  assistant(`m${n}-4`, { type: "text", text: reply });
  finish(started, reply);
}

let queue = Promise.resolve();
for await (const line of createInterface({ input: process.stdin })) {
  if (!line.trim()) continue;
  const message = JSON.parse(line);
  if (message.type === "control_request") control(message);
  else if (message.type === "control_response") {
    answers.get(message.response.request_id)?.(message.response.response);
    answers.delete(message.response.request_id);
  } else if (message.type === "user") {
    const content = message.message?.content ?? "";
    const prompt = typeof content === "string" ? content : content.map((part) => part.text ?? "").join("\n");
    queue = queue.then(() => turn(prompt));
  }
}
