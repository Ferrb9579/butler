# Butler server protocol, version 2

For an app that is not written in Rust, such as one for another phone. The Rust types
in [`src/lib.rs`](src/lib.rs) are the reference, and
[`scripts/server-client-example.mjs`](../../scripts/server-client-example.mjs)
is a small working client.

Everything is JSON text over one WebSocket at `/v1/connect`. Ids are UUIDs.

## Connecting

1. Send `hello` within 10 seconds, with the protocol version and one of:
   - a code from `butler-server pair`, to pair:
     `{"type":"hello","version":2,"access":{"type":"code","code":"ABCD-2345","device":"Sam's phone"}}`
   - the token kept from pairing:
     `{"type":"hello","version":2,"access":{"type":"token","token":"…"}}`
2. The server answers `welcome`, or `refused` with the reason `version`,
   `access` or `code` and closes. After pairing, `welcome` holds this device's
   `token`. It is given once. Keep it where only the app can read it.
3. An `overview` follows, and comes again whenever it changes: the projects, the
   threads, the installed agents and the open terminals. A thread's `asking`
   says that it waits for the user, and `changed_at_millis` when its last step
   came.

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

## Alerts

For a device that is put away there is a second address, `/v1/alerts`. It takes
the same `hello` with a token and answers with the same `welcome` or `refused`.
After that only the server speaks:

```json
{"type":"alerts","alerts":[{"thread":"…","project":"…","project_name":"web-shop",
 "title":"Fix the queue","concern":"approval","since_millis":1798800000000}]}
```

It comes at once and whenever it changes, and always is the whole list. A thread
that is not in it has nothing for the user, so take its alert down. `concern` is
`approval`, `question`, `finished`, `failed`, or `stopped` when the server
restarted under the agent. In the same thread, a later `since_millis` is something
new. What ended more than a week ago is left out.

The server sends a ping after 4 quiet minutes and hangs up if nothing comes back
within 90 seconds. Any message or ping of the app counts too. A server from before
this answers the address with 404.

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
| `work` | Something in a project: files, Git. See below |
| `open-terminal` and others | See below |
| `devices`, `revoke` | List the devices with access, and take it away |

Except for `work` and `type-in-terminal`, sending a request again is harmless, so send again what was not answered when
the connection comes back, with the same `turn`. A `turn-started` step with that
id means that the server has the message.

## Work in a project

`{"type":"work","project":"…","call":{"type":"read-text","path":"src/main.rs"}}`
is answered by `{"type":"answered","id":7,"answer":{"type":"work","answer":…}}`.
What the inner `answer` is depends on the call. Each one stands with its answer
in [`calls.rs`](../workspace/src/calls.rs): the files (`index-files`,
`list-folder`, `read-text`, `search-text`, `open-file`, `save-file`), the changes
(`changes`, `changed-file`, `commits`, `commit`, `commit-file`), and Git
(`run-git`, `branches`, `switch-branch`, `create-branch`).

- Paths start in the project and have `/` between their parts.
- File contents, patches and the paths that Git gives are base64, since they can
  hold any bytes.
- `{"type":"progress","id":7,"line":"Pushing..."}` can come before the answer.
- A failure also has a `kind`. `changed` means that a file is no longer the one
  that was opened.
- Do not send work again after a lost connection. It may have been done.

## Terminals

The app picks the terminal's id.

| `request.type` | Does |
| --- | --- |
| `open-terminal` | Starts the server user's shell in the project's folder |
| `follow-terminal` | Gets its output after so many bytes, now and as it comes |
| `drew-terminal` | Says how many bytes were shown. The server stays at most 256 KiB ahead, so without this the output stops |
| `type-in-terminal` | `input` is base64. Not sent again after a lost connection |
| `resize-terminal` | For everyone who looks at it |
| `leave-terminal` | Stops the output. The shell goes on |
| `close-terminal` | Ends the shell and what runs in it |

News comes as `{"type":"terminal","terminal":"…","news":{…}}`: `output` with the
number of bytes `from` which it starts, `resized`, and `ended`. If `from` is more
than was seen, the server no longer has what is in between: clear the screen.
