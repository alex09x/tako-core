# Tako Remote

This directory in tako-core has a server and client libraries for the
[Terminal Remote Protocol](https://datatracker.ietf.org/doc/draft-alex09x-terminal-remote-protocol/),
TRP 1 for short. Write a client or a server of your own from that specification
and check its framing with the [test vectors](tests/trp-v1-vectors.json). This
page is about ours. There are [service templates](services/) for a host. The
existing [tako-session](../tako-session/) process owns each PTY. Its private
protocol is separate from TRP.

## Install the host tools

The [0.4.0 release](https://github.com/alex09x/tako-core/releases/tag/v0.4.0)
includes a pair of executables for each platform. Choose macOS arm64, Linux x86_64
or Linux arm64. The Linux programs of 0.4.0 need glibc 2.34 or later, those of
later versions need none. Check the archive against `SHA256SUMS` before extracting
it. Keep both files in the same directory. The SSH bridge expects
`~/.local/bin/tako` and `~/.local/bin/tako-session` on the host. Check for
existing commands before installing. `tako --version` tells the version of the one
that is there; before 0.4 it prints nothing. Start with `tako server status` to
check for a running broker or `tako server start` to start one.

The remote crates use a small Cargo workspace with a separate lockfile. A host
build does not compile the GUI or the terminal engine when using a released
session runtime. From this directory build the server with
`mitts build --locked --release -p tako-server`. Install the resulting
`target/release/tako-server` as `~/.local/bin/tako` on an SSH host or as
`tako-server` next to a local client. Put the matching `tako-session`
executable beside it. The app bundle keeps both helpers in Contents/Helpers.

On Linux build both programs with `../scripts/linux-tools.sh DIR`. They have the C
library in them, so they do not depend on the one of the distribution and start
where glibc is old or missing, as on CentOS 7 and Alpine.
`python3 ../scripts/linux-matrix.py DIR` tries them on the images of 30
distributions (29 on arm64).

## On the host

SSH runs `exec "$HOME/.local/bin/tako" server connect` without a PTY. The command
passes frames between its standard input and output and a Unix socket, and starts
the server if none is running. Diagnostics go to standard error. A login banner on
standard output breaks the framing.

The socket is `broker.sock` in `/tmp/tako-remote-UID`, a directory that only the
account can open. The sockets of the sessions are in its directory `s`.
`TAKO_SERVER_DIR` names another directory, with an absolute path of at most 52
bytes. The layout and the metadata are kept in `~/.tako-layout`, or in
`TAKO_SERVER_DIR` if it is set.

Whoever can open the socket can run commands as the account, read its terminals
and close its sessions. Do not offer it on a network.

## Watching, taking over and returning

```sh
tako remote view HOST NAME                          # watch without typing
tako remote attach HOST NAME --takeover             # end the present client's stream
tako remote attach HOST NAME --reconnect            # come back after a lost connection
tako remote create HOST NAME --retain 3600,screen -- make test
```

`--reconnect` pauses 1, 2, 4, 8 and 16 seconds before its five tries. `view`
always does this and does not take the flag. `run` never does. After a short break
the screen continues where it stopped, or it is drawn again. After three seconds a
line below the picture says that the connection is lost. A connection that only
goes silent, as after a change of the network, counts as lost after about 15
seconds. ssh cannot ask for a password in these tries, so a login that needs one
ends them. Keys that the session's terminal has not taken are reported at the end.
With `--reconnect --resend` they are typed again, together with what you type or
begin to paste until that line appears, unless another client could type in the
meantime. A session or host with an older version comes back too, but its whole
screen is drawn again, lost keys are not reported, and it can take a minute until
a silent connection counts as lost.

If the input of `attach` comes from a file or a pipe, the client leaves when the
session's terminal has taken all of it. It ends with an error as soon as a part of
it can be missing. `run` sends the character for the end of the input instead and
waits for the program to end.

Ctrl+\ leaves at any time, also while a connection is stuck. As long as there is
no connection, Ctrl+C gives up, too, and other keys are dropped. With `--resend`
this begins with the line. After the break all other keys are for the program,
except the rest of a pasted text whose beginning was dropped. What you type
before the session is ready is sent when it is.

A terminal can have its own way to leave, such as closing a tab. With
`--no-detach-key`, `attach` and `run` give Ctrl+\ to the program as well, and
`view` ignores it. While the client tries to get a lost connection back, Ctrl+\
and Ctrl+C still stop it. It then ends with an error.

While a session is shown, messages of ssh do not get into the picture. If the
connection fails for good, the last one is part of the error.

A name can go to a later session. `attach` and `view` with `--only PID@CREATED`
join only the session that has this pid and start time, as the JSON list tells
them. In the same way `tako server stop --pid PID` stops a server only if it is
still the one you have looked at.

`--retain` keeps the exit status for that many seconds after the program
ends, and with `,screen` also the last screen. `tako session info-live NAME`
on the host shows it.

Output wraps and scrolls at the edges of the session's screen, so `view`
needs a terminal of exactly that size. It asks the terminal to change, and
stops with the size it needs if that does not happen, also when the size of
the session changes later.

## Metadata

Clients can keep small named values with a session or with the server. A key
is a domain you own and a name.

```sh
tako remote metadata HOST --session NAME set example.org/title "Nightly build"
tako remote metadata HOST --session NAME get example.org/title
tako remote metadata HOST --session NAME watch example.org/
```

`set` and `delete` fail if the value changed since they read it. Pass
`--base REVISION` to check against a revision you have seen, or `--base new`
to create only. Every client of the account can read the values, so do not
store secrets.

## Shared layouts

The [specification](https://datatracker.ietf.org/doc/draft-alex09x-terminal-remote-protocol/)
describes the document in its section "Shared layout". Run
`tako --json server layout get` or `tako --json remote layout HOST get`. Pipe the
document into `tako --json server layout set BASE` using the revision from the
previous read. Rust exposes `Client::layout` and `Client::set_layout`. The Swift
client accepts a Codable document via `layout(as:)` and `setLayout(_:base:)`.

Tako stores some members of its own, and the server keeps them: `collapsed` and
`sidebar` in the document, `collapsed` in a workspace, and `collapsed`,
`fullscreen` and `zoomed` in a tab. `zoomed` has the `path` to what fills the tab,
an array of `{"left":{}}` and `{"right":{}}`. The order of `panes` is the order of
the minimized panes in the shelf. Tako restores the layout of a remote host only
if the panes have UUIDs as ids and the views have `pid` and `created`.

## Ending a confirmed set of sessions

Read `session.list` and show the host and sessions before asking for confirmation.
Use `Client::close_all` in Rust or `closeAll(confirmed:)` in Swift with the
confirmed list. The CLI accepts the saved JSON output from
`tako --json remote list HOST` on stdin for
`tako remote close-all HOST --confirmed`. Only servers advertising
`session.closeAll` support this operation.

The list has to have every live session with its process ID and start time. If one
is missing, gone or another by now, the server closes nothing. A later failure can
leave a part of them closed. Then read the list again and ask again. Do not close
by name instead.

## Rust

Depend on the client alone with
`tako-client = { path = "../tako-core/remote/client" }` (adjust the relative
path to the consumer manifest). The protocol crate provides the framing API.
The client does not link the broker. A terminal client can connect through
OpenSSH or to a local broker. Interactive attach owns the calling terminal
until detach or disconnect.

```rust
use tako_client::Client;

fn main() -> Result<(), String> {
    let mut host = Client::open(Some("build-mac"), true)?;
    println!("{}", host.list()?);
    Ok(())
}
```

Use a separate client for control requests during attachment. The high-level
client uses one interactive stream. The server also handles independent
streams from a custom multiplexer. A single SSH master can carry several TRP
connections.

`Client::open_with(host, true, &tako_client::FEATURES)` asks for the
extensions, and `enabled` tells what the server turned on. `Client::join`
runs the interactive attach with `Options`. With `view` the terminal needs the
session's grid, and `join` asks it for that with `CSI 8 ; rows ; cols t`. Any
program can print the same, so if yours draws the terminal itself, give the
client `Callbacks` whose `grid` takes the size. `join` returns `Ok` when the
user leaves, also while the connection is down, and when the session ends. With
`no_detach_key` it returns an error if the user gives up during the tries.

To drive a stream yourself, send `session.attach`, `session.run` or
`session.view` with `call` and read `event`. `call` checks nothing: use a method
or a parameter of an extension only if `enabled` has its name.

If the answer has `ready: true`, wait for `session.ready` before you send input, a
size or `session.terminal`. The server ends the stream of a client that is faster.
If `ready` is false or missing, no such notification comes, and you can type at
once. A viewer sends none of the three at any time.

For `session.attach`, name the modes your terminal has in `modes`. The `tako`
command cannot know what the terminal it runs in has, and sends none. After a
refused call, `refusal` has the error code if you have asked for extensions. To
return with `resume` after the terminal was reset, or has changed its size since
the last whole screen, pass the `outputOffset` `"18446744073709551615"`, a string,
and draw the whole screen that comes. With a lease call `ping` in between, also
while output arrives: only what the client sends keeps it.

## Swift

The root Swift package exposes `TakoRemote` from version 0.2.2.
For a standalone local build, point SwiftPM at `tako-core/remote`.
The library uses Foundation and has no AppKit dependency.
A caller can use `RemoteCLI` with the installed app CLI or run TRP directly
over connected handles. The example assumes the caller started SSH with
the [fixed bridge command](#on-the-host) and owns the
subprocess.
Use a background thread, serialize calls and close the handles on cancellation.

```swift
import Foundation
import TakoRemote

func sessions(stdout: FileHandle, stdin: FileHandle) throws -> [RemoteSession] {
    let client = try TRPClient(read: stdout, write: stdin)
    return try client.list()
}
```

Use `attach` or `run` to open one interactive stream. If its answer has
`ready == true`, do not call `send`, `resize` or `describe` before `.ready`
arrives, or the server ends the stream. `detach()` and `ping()` are allowed.
Otherwise you can type at once. Process `receive()` frames until END. On a stream
with `ready == true` the notification `.end` comes before it. It has the reason
and, if the program has ended, the exit status or the signal. An END without a
byte tells nothing about them. To detach, send `detach()` and wait for END. Create
a fresh client after a transport failure. Do not replay input or retry run.

`TRPClient(read: stdout, write: stdin, features: TRPClient.features)` asks for the
extensions.
`attach(_:size:options:)`, `view(_:sessionId:)`, `close(_:sessionId:)` and
the metadata methods use them. They throw before sending anything if the
server did not enable what they need. Then `refusal` has the code
`not_enabled`. A viewer gives its emulator the `rows` and `columns` of the
reply, and again after each `.restore`.
`try TRPNotification(frame)` decodes a notification that `receive()` returns, and
is nil for every other frame. With a lease use `receive(timeout:)`, which returns
nil when nothing has come, and call `ping()` in between, also while output arrives.

`RemoteAttachOptions.modes` says what the client's terminal can do. The
server then refuses a program that needs more with `unsupported_modes`.
A terminal built on TakoCore passes `RemoteAttachOptions.allModes`.

### In an app

`TRPClient` blocks its thread and has one stream. `TRPConnection` has `async`
requests and any number of streams, and takes its bytes from wherever you get
them. On an iPhone that is a channel of `SshConnection` from TakoCoreUI, which
runs the bridge command over a login of its own:

```swift
import Foundation
import TakoCoreUI
import TakoRemote

/// Hands the bytes of an SSH channel to the protocol client.
final class Wire: SshChannelEvents, @unchecked Sendable {
    private let lock = NSLock()
    private var channel: SshChannel?
    private(set) var server: TRPConnection!

    init(on ssh: SshConnection) {
        server = TRPConnection(send: { [weak self] in self?.open()?.send(data: $0) },
                               close: { [weak self] in self?.open()?.close() })
        let command = #"exec "$HOME/.local/bin/tako" server connect"#
        let channel = ssh.run(command: command, events: self)
        lock.withLock { self.channel = channel }
    }

    private func open() -> SshChannel? { lock.withLock { channel } }

    func onOpen() {}
    func onData(data: Data) { server.received(data) }
    func onDiagnostics(data: Data) {}
    func onClosed(end: SshChannelEnd) { server.ended() }
}
```

`onDiagnostics` tells why there is no server: the shell of the account says that
it has not found the program. After `try await wire.server.greet()` open a stream
with `attach` or `view`, up to 32 at a time, and read its `events` until the last
one. `send` returns false as long as the server does not expect input, so nothing
is typed too early. When the reader falls behind by more than 4 MiB, `received`
waits for it, and the program on the host slows down. The other streams wait as
well, so call `detach()` when you stop reading. Letting go of the `TRPStream` or
canceling the task that reads it does the same. Keep the `TRPConnection` as long as
you use its streams: they end with `.lost` when nothing refers to it any more.

## Agent signals

An agent or a script in a session can report what it is doing. The method
`session.signal` takes the `name` of the session and one of these:

- `status`: `working`, `idle`, `done`, `error`, `needs_approval` or
  `waiting_for_input`;
- `progress`: a string from `"0"` to `"100"`, or `indeterminate`, `pause`, `clear`
  or `error`;
- `notify`: true, together with a `text`;
- `event`, which sets both labels at once.

| Event | Status | Progress |
| --- | --- | --- |
| `user_prompt_submit`, `pre_invocation`, `question_answered` | working | indeterminate |
| `permission_request` | needs_approval | pause |
| `question` | waiting_for_input | pause |
| `stop` | done | clear |
| `error` | error | clear |
| `interrupt`, `session_end` | idle | clear |

A `text` has up to 512 bytes of UTF-8 and no control characters. The session keeps
the last status and progress as labels. Texts are not kept. The server tries to
pass each signal to everybody attached, viewers included, as a notification on
their stream:

```json
{"jsonrpc":"2.0","method":"session.signal","params":{"status":"needs_approval","progress":"pause","text":"Approval requested"}}
```

The result `{"queued":true}` says that the signal is on its way to at least one
client. It does not prove delivery. A signal grants nothing: the user answers an
approval or a question in the agent's own UI.

## What this server adds to the protocol

Four names in `features` are not in the specification. They are older than its
rule for names. A client does not offer them in `hello`, and they do not appear in
`enabled`. Use what a name stands for only if the server lists it.

| Name | What it stands for |
| --- | --- |
| `attach.identity` | `session.attach` takes `"identity":{"pid":123,"created":1797211381}` from a session record and refuses a session that has another process ID or start time. This is the best there is for sessions without a `sessionId`, and no exact identity. A server without the feature ignores the parameter |
| `session.signal` | the method and the notification of [agent signals](#agent-signals), and the object `signal` with the last `status` and `progress` in session records and in the result of an attach |
| `agent.event` | the parameter `event` of `session.signal` |
| `session.closeAll` | the method `session.closeAll` with `sessions`, a nonempty array of `{name,pid,created}`. The result is `{"closed":N}` once all of them are gone |

`server.stop` is not in the list. Call it without parameters on stream 0 of a
fresh connection: it needs one without open streams. The result
`{"stopping":true}` comes when another server can be started. All clients are
disconnected, and the sessions keep running.

The result of `hello` also has the `pid` of the server and the boolean `runtime`,
which tells whether the server has found a `tako-session` to start. In `clients`,
sessions that tako-core 0.3 or older has started also count connections that only
ask for something. One answer above zero does not prove that such a session is in
use.

## Limits

| What | Limit |
| --- | --- |
| open streams on a connection | 32 |
| watches on a connection | 16 |
| an OUTPUT frame that the server sends | at most 32,768 bytes, collected for about 0.5 ms |
| a write to a client that takes nothing | 15 seconds, then the connection closes. A connection without traffic stays open |
| unsent output of a stream, beyond its restore | 4 MiB, then a writer holds the program up and a viewer starts over |
| output kept for a resume | at most the last 262,144 bytes |
| input of a writer that the terminal has not taken (`inputWindow`) | 262,144 bytes |
| one read or write of a session that does not answer | 5 seconds, then the request fails with `unavailable`, and `session.list` leaves the session out |
| wait for a writer that is just leaving | up to 0.5 seconds |
| `text` of `session.snapshot` | 174,762 bytes of UTF-8 |
| `retain.seconds` | 1 to 604,800 |
| metadata value | 65,536 bytes |
| entries of a metadata scope | 256 |
| keys, types and values of a scope together | 1,048,576 bytes |
| encoded values in one response of `metadata.get` or `metadata.list` | 524,288 bytes |
| deleted keys of a scope that a watch can still be told about | 256 |
| metadata of a session that has ended | deleted by an hourly check once the session has been missing for 7 days |
| layout | 786,432 bytes, 64 windows, 256 tabs and 1024 panes. At least 50 splits fit one inside the other |

## Hosts with version 0.4.0

The released 0.4.0 differs from the specification in these points. They are
corrected on main.

- An invalid session name is `unknown_method`, except in `session.create`. More
  than 32 streams are `invalid_request`, and the next stream can be refused for a
  moment after an END. A wrong layout, a session that does not answer, a relative
  `cwd` and a JSON frame that holds no JSON are `failed`.
- `session.create`, `session.run`, `session.closeAll` and `layout.set` can report
  the `effects` `"none"` although they have changed something before they failed.
  Look at the state before you repeat them.
- The padding of base64 counts as part of a value in the size of a metadata scope.
- The Rust client does not check whether the `inputOffset` of a response is
  possible. The servers of tako-core always send a right one.
- The Swift library needs the boolean `runtime` in the result of `hello`.

## Focused checks

- Rust wire and client tests: `mitts test --locked --lib --bins`.
- Set `TAKO_TEST_SESSION` to an absolute path of a protocol 4 executable.
  Run `mitts test --locked -p tako-server --test remote_sessions -- --ignored`.
- For the Swift interoperability test set `TAKO_TEST_SERVER` to the full
  path to the Rust test server binary and keep `TAKO_TEST_SESSION` set.
  Run `swift test --filter ClientTests`. Without a server the live test skips.
- `python3 ../scripts/soak-remote.py --seconds 300` breaks and freezes real ssh
  connections at random. It looks for output and input that is lost, comes twice
  or comes in part. It needs debug builds of `tako-session` and `tako-server` and
  starts an sshd of its own on the loopback device. With `--resize` a terminal
  changes its size as well, and with `--takeover` clients take a session from each
  other. A run prints its seed.
- The opt-in scale test creates up to 500 PTYs. See the app's operator guide
  for sizing. Never run it on a host without enough spare PTYs and processes.
