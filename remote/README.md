# Tako Remote

This directory in tako-core has the server and the client libraries of the
[Terminal Remote Protocol](../docs/draft-panasenko-terminal-remote-protocol-00.md),
TRP 1 for short, with [wire examples](tests/trp-v1-vectors.json) and
[service templates](services/). [docs/trp-v1.md](../docs/trp-v1.md) tells what this
implementation adds to the protocol, and its limits. The existing
[tako-session](../tako-session/) process owns each PTY. Its private protocol is
separate from TRP.

## Install the host tools

The [0.4.0 release](https://github.com/alex09x/tako-core/releases/tag/v0.4.0)
includes a pair of executables for each platform. Choose macOS arm64,
Linux x86_64 or Linux arm64. The Linux programs need glibc 2.34 or later. Check
the archive against `SHA256SUMS` before extracting it. Keep both files in the
same directory. The SSH bridge expects `~/.local/bin/tako` and
`~/.local/bin/tako-session` on the host.
Check for existing commands before installing. `tako --version` tells the
version of the one that is there; before 0.4 it prints nothing. Start with
`tako server status` to check for a running broker or `tako server start` to
start one.

The remote crates use a small Cargo workspace with a separate lockfile. A host
build does not compile the GUI or the terminal engine when using a released
session runtime. From this directory build the server with
`mitts build --locked --release -p tako-server`. Install the resulting
`target/release/tako-server` as `~/.local/bin/tako` on an SSH host or as
`tako-server` next to a local client. Put the matching `tako-session`
executable beside it. The app bundle keeps both helpers in Contents/Helpers.

On Linux, Rust's standard library uses `pidfd_spawnp` and `pidfd_getpid` if glibc
has them. Because of them a server that is linked against glibc 2.39 or later
demands 2.39, although it can do without.
`python3 ../scripts/older-glibc.py target/release/tako-server` takes this demand
out and prints the version that the program still needs.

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

The [specification](../docs/draft-panasenko-terminal-remote-protocol-00.md)
describes the document in its section "Shared layout", and
[docs/trp-v1.md](../docs/trp-v1.md#shared-layout-optional-feature-layoutv1) the
members that Tako adds. Run `tako --json server layout get` or
`tako --json remote layout HOST get`.
Pipe the document into `tako --json server layout set BASE` using the revision
from the previous read. Rust exposes `Client::layout` and `Client::set_layout`.
The Swift client accepts a Codable document via `layout(as:)` and
`setLayout(_:base:)`.

## Ending a confirmed set of sessions

Read `session.list` and show the host and sessions before asking for confirmation.
Use `Client::close_all` in Rust or `closeAll(confirmed:)` in Swift with the
confirmed list. The CLI accepts the saved JSON output from
`tako --json remote list HOST` on stdin for `tako remote close-all HOST --confirmed`.
Only servers advertising `session.closeAll` support this operation. If it fails,
check the live sessions again. Some may have already ended.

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
the [fixed bridge command](../docs/trp-v1.md#getting-a-connection) and owns the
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
Otherwise you can type at once. Process `receive()` frames until END. With the
extensions the notification `.end` comes before it. It has the reason and, if the
program has ended, the exit status or the signal. An END without a byte tells
nothing about them. To detach, send `detach()` and wait for END. Create a fresh
client after a transport failure. Do not replay input or retry run.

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
