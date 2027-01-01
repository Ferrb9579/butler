#!/usr/bin/env node
// Another device of the same user, for the checks of the phone's alerts.
//   node scripts/other-device.mjs pair CODE             prints its token
//   node scripts/other-device.mjs start PROJECT TEXT    prints the new thread
//   node scripts/other-device.mjs say THREAD TEXT
//   node scripts/other-device.mjs approve THREAD        once the agent asks
// All but `pair` read the token from BUTLER_TOKEN. Node 22 or newer.
const [action, first, text] = process.argv.slice(2);
const socket = new WebSocket("ws://127.0.0.1:4100/v1/connect");
const access = action === "pair"
  ? { type: "code", code: first, device: "Other device" }
  : { type: "token", token: process.env.BUTLER_TOKEN };
const ask = (request) => socket.send(JSON.stringify({ type: "request", id: 1, request }));
const done = (words) => { console.log(words); process.exit(0); };
const turn = () => ({
  turn: crypto.randomUUID(), text,
  options: { model: { provider: "claude", model: "claude-opus-5-5" }, runtime: "approval-required" },
});
let thread = first;
let begun = false;
setTimeout(() => { console.error("no answer"); process.exit(1); }, 30_000);
socket.onopen = () => socket.send(JSON.stringify({ type: "hello", version: 2, access }));
socket.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.type === "welcome" && action === "pair") done(message.token);
  if (message.type === "overview" && !begun) {
    begun = true;
    if (action === "approve") ask({ type: "follow", thread, after: 0 });
    if (action === "say") ask({ type: "start-turn", thread, new: turn() });
    if (action === "start") {
      thread = crypto.randomUUID();
      const project = message.projects.find(({ name }) => name === first).id;
      ask({ type: "start-turn", thread, project, new: turn() });
    }
  }
  if (message.type === "step" && message.step.what.event?.type === "approval-requested") {
    ask({ type: "decide", thread, request: message.step.what.event.value.request, decision: "approve" });
  }
  // Following is answered too, before there is anything to approve.
  if (message.type === "answered" && action !== "approve") done(thread);
  if (message.type === "step" && message.step.what.type === "settled") done(thread);
  if (message.type === "failed" || message.type === "refused") {
    console.error(data);
    if (action !== "approve") process.exit(1);
  }
};
