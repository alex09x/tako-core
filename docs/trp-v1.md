# Tako Remote Protocol 1

**Draft 3 · 2026-12-22 · tako-core 0.4.0 · wire version 1**

TRP connects a terminal to a user account that can run programs on another
machine. It carries an interactive PTY and control messages over one ordered
byte stream. This draft describes what an independent client needs to implement.
It makes no stability promise across preview releases.

## Getting a connection

Run `exec "$HOME/.local/bin/tako" server connect` through SSH with no SSH
PTY. Send frames on stdin, read frames on stdout and keep diagnostics on
stderr. Login banners on stdout break framing. Use the host's normal SSH
authentication and host-key checks. Tako disables agent and port forwarding.

The bridge connects to a private per-user Unix socket and starts the broker
if needed. Anyone with access to this endpoint can execute commands as the
account, read terminal output and close sessions. TRP has no separate login,
permission grants or encryption. Do not expose the socket as a network service.
Treat terminal output as untrusted, including escape sequences.

## Shared layout (optional feature `layout.v1`)

A server advertising `layout.v1` stores one document per broker namespace.
Use JSON-RPC on stream zero after hello. Older servers may omit this feature.
A second client can read the tree without attaching to a PTY or taking input
ownership. Use `session.list` to distinguish live, busy and missing leaves.

* `layout.get` takes `{}` and returns `{"revision":0,"layout":null}` until
  the first save, then the revision and the complete layout object.
* `layout.set` takes `{"base":N,"layout":DOCUMENT}` and returns
  `{"revision":N+1}` after an atomic durable replacement. A stale base or
  invalid document returns an error and leaves the previous revision intact.
  Read again before reconciling a conflict. Do not blindly overwrite it.
  To clear the layout, save a document with an empty windows array.
* Revisions are unsigned integers. The document limit is 768 KiB of compact
  JSON, 64 windows, 256 tabs, 1024 panes and 64 split levels.

The document has `version: 1` and an ordered `windows` array. Each window
has a `frame` of [x,y,width,height] in desktop points, a Boolean `key`,
a zero-based `selectedTab` and a nonempty `tabs` array. Each tab has a
unique string `id`, optional `title`, `color`, `fullscreen`, `collapsed`,
`zoomed` path and `focus` pane ID, plus `root`, `panes` and `tiled`.

A root is a single `{"view":{"id":"a","session":"build"}}` or a recursive
`{"split":{"direction":"horizontal","ratio":0.5,"left":NODE,"right":NODE}}`.
Horizontal means left/right, vertical means top/bottom. The ratio is the
first child's share, strictly between zero and one. Use unique pane IDs
and session names. Optional view fields are `title`, `pid` and `created`.
Check the latter pair against session.info before restoring a live process.

Every leaf has one entry in `panes` with `id`, `rect` in canvas points,
integer `zOrder`, `mode` (normal, maximized or minimized), and `restoreMode`
(normal or maximized). Preserve array order for the minimized shelf.
`tiled` lists tiled pane IDs. Other panes float. Scale to the client viewport
without modifying the stored geometry. Preserve unknown presentation fields.

Optional document fields include `activeWorkspace`, ordered `workspaces`
(id, name, tabs, selected, color, icon, collapsed), `collapsed` for the host
section and `sidebar` (style, width, grouping, icon). Each host receives its
own subtree. Never copy another host's sessions or local launch commands
into a server layout. A layout is data only. Saving it never starts or stops
a session. The broker stores it in ~/.tako-layout/layout.json or inside
TAKO_SERVER_DIR when set.

## Framing

Read exactly 12 header bytes followed by exactly the declared payload length.
Reads may split a header or contain several frames. An invalid header, truncated
frame or payload over 1,048,576 bytes ends the connection. Never scan for the
next magic string inside arbitrary terminal data.

| Offset | Size | Field |
| --- | ---: | --- |
| 0 | 3 | ASCII `TR1` (hex `54 52 31`) |
| 3 | 1 | Kind, unsigned |
| 4 | 4 | Stream ID, unsigned big-endian |
| 8 | 4 | Payload length in bytes, unsigned big-endian, excludes header |

| Kind | Direction | Payload |
| --- | --- | --- |
| 0 JSON | Both | One UTF-8 JSON object, no newline required |
| 1 INPUT | Client to server | At most 65,536 raw PTY input bytes |
| 2 OUTPUT | Server to client | Raw PTY bytes. The reference sender caps each frame at 32,768 bytes |
| 3 RESIZE | Both | Client sends size. Empty server payload asks for size again |
| 4 END | Both | Empty for detach or ordinary stream end. A completed run can carry one unsigned exit byte |

A size is four unsigned **little-endian** 16-bit integers in the order rows,
columns, pixel width, pixel height. Zero pixel dimensions are allowed. Rows
times columns must be between 1 and 4,194,304 inclusive. The JSON form of a
size is an array of eight bytes. For 24 rows and 80 columns use
`[24,0,80,0,0,0,0,0]`. The binary resize frame for stream 1 is

```text
54 52 31 03 00 00 00 01 00 00 00 08 18 00 50 00 00 00 00 00
```

## Sender buffering and ordering

A frame boundary has no terminal meaning. A sender may split a write across
frames or combine adjacent writes from the same stream. Receivers must
process arbitrary binary fragments in order, including partial UTF-8 and
escape sequences. They must not wait for a newline or decode a frame as
an independent string. JSON-RPC control messages always occupy one JSON
frame each. INPUT and OUTPUT never require JSON or base64 encoding.

The broker may buffer OUTPUT on the sending side, before encoding the TRP
header. Keep buffers independent across streams. Deliver the exact bytes in
order, without padding or duplication. Flush pending output before the PTY
resize request or normal END on that stream. An independent notification
can arrive while output is pending. There is no global order across streams.
On a transport failure a final flush cannot be guaranteed.

The 0.2.2 implementation sends the first output immediately, then groups
bursts up to 32 KiB or a target of 500 microseconds from the first buffered
byte. Further writes do not extend that deadline. After 2 ms of inactivity,
or when the client sends input or resizes, the next output bypasses batching.
The broker does not delay input to fill an output batch. These thresholds
are local policy. Scheduling and backpressure can extend delivery times.
No timer, flag, negotiation or new frame kind is required on the peer.

For N payload bytes in F OUTPUT frames the TRP cost is N + 12F bytes,
excluding SSH, TCP and control messages. A single byte in its own frame
costs 13 bytes. There is no guaranteed compression ratio.

## Opening and matching requests

Use stream 0 for control. Send the following 64-byte payload after header
`54 52 31 00 00 00 00 00 00 00 00 40`. Exclude the Markdown newline.

```json
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"version":1}}
```

Wait for a successful reply with the requested version. Example response
values vary by host.

```json
{"jsonrpc":"2.0","id":1,"result":{"version":1,"os":"macos","arch":"aarch64","pid":42,"streams":32,"runtime":true,"features":["session.run","session.signal","agent.event","attach.identity"]}}
```

The PID here identifies the broker. The runtime flag reports whether it found
a session executable. The stream limit applies to simultaneous attachments
on this connection, including runs. It does not limit detached sessions.

TRP uses a subset of JSON-RPC 2.0. Send an object with `jsonrpc` equal to
`"2.0"`, an unsigned 64-bit integer `id`, a string `method` and an object
`params`. Use distinct IDs for outstanding calls and match replies by
stream and ID. JavaScript clients should stay within the safe integer range.
Client notifications, batch requests and string IDs are unsupported.
A response contains exactly one of `result` and `error`. Example failure

```json
{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"expected TRP v1 hello"}}
```

An unsupported version, unknown method or refused operation can return
`-32000`. Message text is diagnostic and can change. Malformed JSON, invalid
envelopes, invalid terminal packets on a live stream or queue exhaustion
can close the transport without a reply. A lost reply leaves the result of a
mutation unknown. Check state before attempting another change.

## Method reference

Names match `[A-Za-z0-9][A-Za-z0-9._-]{0,47}` in full. The name `logs` is
reserved. Use an absolute host path for optional `cwd`. Pass arguments as
strings in `argv`, with the executable first. No shell quoting is applied.

| Method | Params | Result |
| --- | --- | --- |
| `hello` | `version` equal to 1 | Host information above |
| `session.list` | `{}` | Array of readable managed sessions, sorted by name. Unreachable entries may be omitted |
| `session.info` | `name` | One session record |
| `session.create` | `name`, `argv`, optional `cwd`, optional boolean `graphemeClusters` | Detached session record. Empty argv selects the default shell. The terminal has 24 rows and 80 columns until a client attaches |
| `session.attach` | `name`, `size`, optional `identity` | `attached` name and `signal` object |
| `session.run` | `name`, `size`, nonempty `argv`, optional `cwd`, optional booleans `graphemeClusters` and `pipe_input` | Same as attach, then output and exit |
| `session.snapshot` | `name` | `{"text":"…"}` with plain screen and scrollback, up to 174,762 UTF-8 bytes. Larger histories fail |
| `session.signal` | `name` and signal fields below | `{"queued":true}` or `{"queued":false}` |
| `session.close` | `name` | `{"closed":"NAME"}`. Ends the managed session by name |
| `session.closeAll` | `sessions`, a nonempty array of confirmed `{name,pid,created}` records on stream 0 | `{"closed":N}` once all confirmed identities are gone |
| `server.stop` | `{}` on a separate idle control connection | `{"stopping":true}`, when another broker can be started. Disconnects broker clients. PTYs live separately |

`graphemeClusters:false` says that the terminal of the client does not join
characters to grapheme clusters until a program sets mode 2027. The session
starts the same way, so both give a text the same width. Without it the mode
is on. A client that attaches later gets the mode with the screen, and behind
every full reset (`ESC c`) in the output.

A session record has string `name`, integer `pid`, integer `created` (Unix
seconds), integer `clients`, string `cwd` and an object `signal`. `clients` is
the number of attached clients, without the viewers. The session runtimes of
tako-core 0.3 and older also count connections that only ask for something at
that moment, so one answer above zero does not prove that a session is in use.
Treat cwd as display text. It can be a file URI. Use the session PID and
creation time as a pair for reconnect. A run may report the wrapper PID.

### Ending sessions on one server

Check for `session.closeAll` in `hello.features`. Show the user a fresh
`session.list` count including detached sessions and other clients. Send
only the identities from that confirmed snapshot. The broker checks the
entire name set and every PID and creation time before closing any session.
Each close uses the same runtime connection as its identity check.
Sessions created after validation are outside the request.

Close is irreversible. Transport failure or a runtime exit can leave a
partial result. Read the list again and require fresh confirmation before
retrying. Never fall back to closing by name. The broker remains running.
Forgetting an address locally sends no close request.

## Terminal lifecycle

1. Choose a fresh nonzero stream ID for each attach or run. Send the JSON
   request on that stream. Only one interactive client may own a session.
2. Wait for its success response before sending input. A run starts the
   command after the broker has attached. The PTY combines stdout and stderr.
   `pipe_input:true` suppresses terminal echo. Terminal line discipline still
   applies. The CLI sends VEOF at pipe EOF.
3. Feed OUTPUT bytes in order to a terminal emulator. Neither UTF-8 sequences
   nor control sequences have to end at frame boundaries. Route each stream
   separately. A server can interleave notifications with replies and output.
4. To detach, send an empty END. To finish normally, wait for the server's
   END. Only the original run client can expect an exit byte. A missing byte
   is an unknown exit status. Do not infer success from EOF or detach.
5. To reconnect without `attach.resume`, open a new transport, repeat hello and attach with
   `"identity":{"pid":123,"created":1797211381}` from the original record.
   A mismatch fails the attach. Never resend unacknowledged keystrokes.
   PID and time are a best-effort identity. `session.id` provides an exact one.

The per-session process maintains a terminal model even without an attached
client. It serializes the current screen as terminal bytes on reattachment.
Then live output continues. A client does not receive an audit log or a
sequence number for deduplication. A snapshot is a separate read operation.
The extensions below add both a sequence number and an exact start.

## Extensions

A client offers extensions in hello and uses those the server returns in
`enabled`. The [Terminal Remote Protocol draft](draft-panasenko-terminal-remote-protocol-00.md)
specifies them in full, with their security considerations. Without an
offer the connection carries exactly what the sections above describe.

```json
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"version":1,"features":["attach.ready","attach.resume","session.id"]}}
```

| Feature | What it adds |
| --- | --- |
| `attach.ready` | `session.ready` with the output offset where live output starts, `session.end` with a reason before END |
| `attach.resume` | `resume:{epoch,outputOffset}` continues the output without a gap or a repeat. `accepted:true` reports how much input the PTY took |
| `attach.takeover` | `takeover:true` with a `sessionId` replaces the present writer |
| `attach.lease` | `lease:SECONDS` ends the stream after that much silence on the connection. `connection.ping` on stream 0 breaks the silence |
| `terminal.replies` | `replies:"session"` and `terminal:{…}` let the session answer terminal queries. `session.terminal` on the stream updates the description |
| `terminal.modes` | `modes:["bracketed-paste",…]` names what the client's terminal has. A program that uses another mode is not attached to it |
| `session.id` | `sessionId` in records, attach and close. A name that now belongs to another session is refused |
| `session.view` | `session.view` with `name` and `sessionId` opens a read-only stream |
| `session.retain` | `retain:{seconds,screen}` in create keeps the exit status, and the screen if asked |
| `metadata.v1` | `metadata.get`, `list`, `apply`, `watch` and `unwatch` on stream 0 |

`attach.lease`, `terminal.replies` and `terminal.modes` need `attach.ready`.
With `attach.ready` a size in JSON is `{"rows":24,"columns":80}`. `attach.resume`,
`attach.takeover` and `session.view` need `attach.ready` and `session.id`.
Offsets, epochs and revisions are strings of decimal digits.

A client whose terminal was reset, or has changed its size since the last whole
screen, resumes with the `outputOffset` 18446744073709551615. It is still the
same writer and gets the whole screen.

Send nothing from this table that `enabled` does not list. An older broker
ignores a parameter it does not know and carries out the rest of the
request.

For a client that sent `features` in hello, an error also has `data` with a
stable `code`, `retriable` and `effects`.

Limits of this implementation: 32 streams and 16 watches per connection,
256 KiB of output for a resume, 256 KiB of input the PTY has not taken,
values of 64 KiB, and 256 keys or 1 MiB per metadata scope. The values of a
session that has ended are deleted after seven days.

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
notifications are transient. A true `queued` means the broker enqueued the
event. It does not prove delivery. Read `session.info` to reconcile. For an
approval or question, open the session and respond in the agent's own UI.
There is no TRP permission grant, prompt forwarding or file transfer method.

## Compatibility and tests

| Preview | Behavior |
| --- | --- |
| 919 | Base control, attach with identity, status and progress |
| 922 | Adds run, agent events and first-attach replay for detached sessions |
| 923 | Adds the optional hello result field `features` |
| 924 | Same wire behavior. The macOS launcher forwards `--share-ssh` |
| 925–926 | Separate broker and SDKs, then per-stream output buffering. Same wire format |
| tako-core 0.2.0 | First tagged draft. Detaching a run returns an empty END without waiting for the program to exit |
| tako-core 0.2.2 | Adds revisioned layouts and confirmed session shutdown. The frame format is unchanged. |
| tako-core 0.4.0 | Adds the extensions, which a client has to offer in hello, and `data` in errors |

When present, consult the feature strings before using extensions.
`attach.identity` means the server checks the supplied pair. `agent.event`
means the event selector is supported. Ignore unknown result fields and
feature names. With no feature list support is unknown. Restrict operations
to known host versions or the base profile. A rejected run must never be
retried as create. New incompatible framing or semantics require a new
version. No other wire version is defined here.

[Reference vectors](../remote/tests/trp-v1-vectors.json) give the complete
header in hex and either UTF-8 text or an array of payload bytes. The tests
`trp_v1_published_vectors_round_trip` and `trp_published_hello_and_failure_contract`
exercise the codec and a disposable broker. See the [SDK guide](../remote/README.md)
for installation, limits and the test environment.
