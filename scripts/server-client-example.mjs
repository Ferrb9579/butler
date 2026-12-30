// A whole Butler app in a few lines, without Rust: pair, start a thread, approve
// what the agent asks, and print the steps. Node 22 or newer.
//   node scripts/server-client-example.mjs CODE "What should be done?" [ws://127.0.0.1:4100] [project name]
const [code, text, address = "ws://127.0.0.1:4100", wanted] = process.argv.slice(2);
const socket = new WebSocket(`${address}/v1/connect`);
const thread = crypto.randomUUID();
let id = 0;
const ask = (request) => socket.send(JSON.stringify({ type: "request", id: ++id, request }));
socket.onopen = () => socket.send(JSON.stringify({ type: "hello", version: 1, access: { type: "code", code, device: "Example client" } }));
let started = false;
socket.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.type === "overview" && !started) {
    started = true;
    const project = (message.projects.find(({ name }) => name === wanted) ?? message.projects[0]).id;
    ask({ type: "follow", thread, after: 0 });
    ask({ type: "start-turn", thread, project, new: { turn: crypto.randomUUID(), text,
      options: { model: { provider: "claude", model: "claude-opus-5-5" }, runtime: "approval-required" } } });
  } else if (message.type === "step") {
    const { sequence, what } = message.step;
    console.log(sequence, what.type, what.event?.type ?? "");
    if (what.event?.type === "approval-requested")
      ask({ type: "decide", thread, request: what.event.value.request, decision: "approve" });
    if (what.event?.type === "turn-finished") socket.close();
  } else if (message.type !== "answered" && message.type !== "overview") console.log(message.type, message.problem ?? "");
};
socket.onclose = () => process.exit(0);
