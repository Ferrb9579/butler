# Butler server protocol, version 1

For an app that is not written in Rust, such as the Android one. The Rust types
in [`src/lib.rs`](src/lib.rs) are the reference, and
[`scripts/server-client-example.mjs`](../../scripts/server-client-example.mjs)
is a small working client.

Everything is JSON text over one WebSocket at `/v1/connect`. Ids are UUIDs.

## Connecting

1. Send `hello` within 10 seconds, with the protocol version and one of:
   - a code from `butler-server pair`, to pair:
     `{"type":"hello","version":1,"access":{"type":"code","code":"ABCD-2345","device":"Sam's phone"}}`
   - the token kept from pairing:
     `{"type":"hello","version":1,"access":{"type":"token","token":"…"}}`
2. The server answers `welcome`, or `refused` with the reason `version`,
   `access` or `code` and closes. After pairing, `welcome` holds this device's
   `token`. It is given once. Keep it where only the app can read it.
3. An `overview` follows, and comes again whenever it changes: the projects, the
   threads and the installed agents.

Send a WebSocket ping at least every 50 seconds, or the server hangs up after 60.

## Steps

A thread is a list of steps, numbered from 1, that never change.
`{"type":"follow","thread":"…","after":0}` gets every step after that number, now
and as they come. Keep the last number together with what was built from the
steps. After a lost connection, follow again from there. Skip a step whose
number was seen before.

| `step.what.type` | Means |
| --- | --- |
| `turn-started` | A message was sent, by this device or another. `turn` is the id its sender chose |
| `steered` | A message was given to the working agent |
| `agent` | `event` is what the agent did: text, tools, a plan, an approval it waits for, or `turn-finished` |
| `settled` | An approval or question was answered, on any device |

`assistant-delta` and `tool-output` add to what is there; `assistant-text` and a
tool's final `output` replace it. `Turn::apply` in
[`timeline.rs`](../agent/src/timeline.rs) does the folding.

## Requests

`{"type":"request","id":7,"request":{…}}` is answered by
`{"type":"answered","id":7,…}` or `{"type":"failed","id":7,"problem":"…"}`.

| `request.type` | Does |
| --- | --- |
| `follow` | See above |
| `start-turn` | Sends a message. The app picks the ids of the thread and the turn. `project` is needed for a thread's first one |
| `steer` | Gives the working agent another message. Codex only |
| `interrupt` | Stops that turn, if it is still running |
| `decide`, `answer` | Settle an approval or a question |
| `devices`, `revoke` | List the devices with access, and take it away |

Sending a request again is harmless, so send again what was not answered when
the connection comes back, with the same `turn`. A `turn-started` step with that
id means that the server has the message.
