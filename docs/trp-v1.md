# The Terminal Remote Protocol in tako-core

**TRP 1 · tako-core 0.4.0 · wire version 1**

TRP 1 is the first version of the Terminal Remote Protocol. The
[Internet-Draft](draft-panasenko-terminal-remote-protocol-00.md) specifies it:
frames, requests, sessions, extensions, metadata, the shared layout and security.
Write a client or a server from that text. This page has what belongs to the
implementation in tako-core: how to reach it, what it offers beyond the
specification, its limits and its versions.

## Getting a connection

Run `exec "$HOME/.local/bin/tako" server connect` through SSH with no SSH
PTY. Send frames on stdin, read frames on stdout and keep diagnostics on
stderr. A login banner on stdout breaks the framing. Tako uses the normal SSH
authentication and host-key checks, and disables agent and port forwarding.

The command passes frames on to a Unix socket and starts the server if none is
running. The socket is `broker.sock` in `/tmp/tako-remote-UID`, a directory that
only the account can open. `TAKO_SERVER_DIR` names another directory, with an
absolute path of at most 52 bytes. The layout and the metadata are kept in
`~/.tako-layout`, or in `TAKO_SERVER_DIR` if it is set.

Anyone with access to this endpoint can execute commands as the account, read
terminal output and close sessions. Do not expose the socket as a network service.

## Beyond the specification

The result of `hello` has some members of its own:

```json
{"jsonrpc":"2.0","id":1,"result":{"version":1,"os":"macos","arch":"aarch64","pid":42,"streams":32,"runtime":true,"features":["session.run","session.signal","agent.event","attach.identity","layout.v1","session.closeAll","attach.ready"]}}
```

`pid` identifies the server. `runtime` tells whether it has found a session
executable. The list of features is shortened here. Four of its names are not in
the specification, and a client that does not know them ignores them:

| Feature | What it adds |
| --- | --- |
| `attach.identity` | `identity` in `session.attach` |
| `session.signal` | the method and the notification `session.signal`, and `signal` in session records and in the result of an attach |
| `agent.event` | `event` in `session.signal` |
| `session.closeAll` | the method `session.closeAll` |

A session record also has the object `signal` with the last `status` and
`progress`. `clients` is the number of attached clients. The session runtimes of
tako-core 0.3 and older also count connections that only ask for something at
that moment, so one answer above zero does not prove that a session is in use.

### Method reference

| Method | Params | Result |
| --- | --- | --- |
| `session.signal` | `name` and the fields under [Agent signals](#agent-signals) | `{"queued":true}` or `{"queued":false}` |
| `session.closeAll` | `sessions`, a nonempty array of confirmed `{name,pid,created}` records, on stream 0 | `{"closed":N}` once all confirmed sessions are gone |
| `server.stop` | `{}` on a separate idle control connection | `{"stopping":true}` when another server can be started. Disconnects all clients. Sessions keep running |

All other methods are those of the specification.

### Returning by process ID

A client without `session.id` can pass the `pid` and `created` of the session
record to `session.attach`:

```json
{"name":"build","size":[24,0,80,0,0,0,0,0],"identity":{"pid":123,"created":1797211381}}
```

A mismatch refuses the attach. Process ID and time are a best-effort identity.
`session.id` provides an exact one.

### Ending sessions on one server

Check for `session.closeAll` in `features`. Show the user a fresh
`session.list` count including detached sessions and other clients. Send
only the identities from that confirmed list. The server checks the
entire set of names and every process ID and creation time before it closes any
session, and closes each one over the connection it has checked. Sessions
created after the check are outside the request.

Closing cannot be undone. A transport failure or the end of a runtime can leave a
partial result. Read the list again and require a fresh confirmation before
retrying. Never fall back to closing by name.

## Shared layout (optional feature `layout.v1`)

The specification describes the document. The server stores it in `layout.json`
and keeps members it does not know. Tako adds these:

| Object | Members |
| --- | --- |
| the document | `collapsed` for the section of the host in the sidebar, and `sidebar` with `style`, `width`, `grouping` and `icon` |
| a workspace | `collapsed` |
| a tab | `fullscreen`, `collapsed`, and `zoomed` with the `path` to the pane that fills the tab |

The order of `panes` is the order of minimized panes in the shelf. Tako restores
a layout only if the panes have UUIDs as ids and the views have `pid` and
`created`. Use `session.list` to tell live, busy and missing sessions apart. Each
host receives only its own part of the tree. Never write the sessions or the local
launch commands of another host into a server layout.

## Sender buffering and ordering

The server may buffer OUTPUT before it writes the frame header, with separate
buffers for each stream. It delivers the exact bytes in order, without padding
or duplication, and flushes them before a resize request or the END of that
stream. An independent notification can arrive while output is pending.

It sends the first output immediately, then groups
bursts up to 32 KiB or a target of 500 microseconds from the first buffered
byte. Further writes do not extend that deadline. After 2 ms of inactivity,
or when the client sends input or resizes, the next output bypasses batching.
The server does not delay input to fill an output batch. These thresholds
are local policy, and scheduling and backpressure can extend delivery times.
The peer needs no timer, flag or negotiation for them.

For N payload bytes in F OUTPUT frames the cost of the protocol is N + 12F bytes,
excluding SSH, TCP and control messages. A single byte in its own frame
costs 13 bytes.

## Limits

| What | Limit |
| --- | --- |
| open streams on a connection | 32 |
| watches on a connection | 16 |
| payload of an OUTPUT frame | 32,768 bytes |
| a client that reads nothing | loses its connection after 15 seconds |
| unsent output of a stream in the session | 4 MiB, then a writer holds the program up and a viewer starts over |
| output kept for a resume | 262,144 bytes |
| input the program has not taken (`inputWindow`) | 262,144 bytes |
| a session that does not answer | `unavailable` after 5 seconds |
| wait for a writer that is just leaving | 500 ms |
| `text` of `session.snapshot` | 174,762 bytes of UTF-8 |
| `retain.seconds` | 604,800 |
| metadata value, entries and bytes of a scope | 65,536 bytes, 256, and 1,048,576 bytes |
| deletions a watch can still be told about | the last 256 of a scope |
| metadata of a session that has ended | deleted after 7 days |
| layout | 786,432 bytes, 64 windows, 256 tabs and 1024 panes; 50 splits one inside the other always fit |

## Agent signals

Send one selector per request alongside `name`. Use `status` with
`working`, `idle`, `done`, `error`, `needs_approval` or `waiting_for_input`.
Use `progress` with a decimal **string** from `"0"` to `"100"`, or
`indeterminate`, `pause`, `clear`, `error`. A notification uses `notify:true`
and nonempty `text`. Optional detail text may contain up to 512 UTF-8 bytes
and no control characters.

An `event` selects a pair of labels in one operation.

| Event | Status | Progress |
| --- | --- | --- |
| `user_prompt_submit`, `pre_invocation`, `question_answered` | working | indeterminate |
| `permission_request` | needs_approval | pause |
| `question` | waiting_for_input | pause |
| `stop` | done | clear |
| `error` | error | clear |
| `interrupt`, `session_end` | idle | clear |

The server can send a JSON notification without an ID on the affected
terminal stream. The local client chooses the destination pane.

```json
{"jsonrpc":"2.0","method":"session.signal","params":{"status":"needs_approval","progress":"pause","text":"Approval requested"}}
```

The latest status and progress survive detach as session labels. Text and
notifications are transient. A true `queued` means the server enqueued the
event. It does not prove delivery. Read `session.info` to reconcile. For an
approval or question, open the session and respond in the agent's own UI.
There is no permission grant, prompt forwarding or file transfer method.

## Compatibility and tests

| Version | Behavior |
| --- | --- |
| Preview 919 | Base control, attach with identity, status and progress |
| Preview 922 | Adds run, agent events and first-attach replay for detached sessions |
| Preview 923 | Adds the optional hello result field `features` |
| Preview 924 | Same wire behavior. The macOS launcher forwards `--share-ssh` |
| Previews 925 and 926 | Separate broker and SDKs, then per-stream output buffering. Same wire format |
| tako-core 0.2.0 | First tagged version. Detaching a run returns an empty END without waiting for the program to exit |
| tako-core 0.2.2 | Adds revisioned layouts and confirmed session shutdown. The frame format is unchanged |
| tako-core 0.4.0 | Adds the extensions, which a client has to offer in hello, and `data` in errors |
| after 0.4.0 | Some errors get the code that the specification gives them. In 0.4.0 an invalid session name is `unknown_method` (except in `session.create`), too many streams are `invalid_request`, and a wrong layout, a session that does not answer, a relative `cwd` and a frame that is not JSON are `failed`. A creation that fails late says `effects: "none"` |

With no feature list support is unknown. Restrict operations to known host
versions or the base protocol. A rejected run must never be retried as create.

[Reference vectors](../remote/tests/trp-v1-vectors.json) give the complete
header in hex and either UTF-8 text or an array of payload bytes. The tests
`trp_v1_published_vectors_round_trip` and `trp_published_hello_and_failure_contract`
exercise the codec and a disposable server. See the [SDK guide](../remote/README.md)
for installation, limits and the test environment.
