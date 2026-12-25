# Session protocol

`tako-session` keeps a shell alive outside the app: one daemon per session
owns the PTY, and short-lived clients talk to it over a Unix stream socket.
This document is the wire contract. It is frozen: daemons started by an older
runtime keep running across an app upgrade, and the new client must still
reach them, while an old client must still reach a new daemon. New behavior
gets new tags.

The protocol is the one of the session runtime Tako bundled before, version
0.8.1 with Tako's guarded extensions (protocol 3), so both can serve the
same sessions. The golden fixtures in `tako-session/tests/fixtures/p3/` were
recorded from that runtime and pin the bytes of the tags up to 24. The tags 25 to
31 are ours (protocol 4) and have tests of their own.

## Where the socket lives

| Directory | Chosen when |
|-----------|-------------|
| `$ZMX_DIR` | set |
| `$XDG_RUNTIME_DIR/zmx` | `ZMX_DIR` unset, `XDG_RUNTIME_DIR` set |
| `${TMPDIR:-/tmp}/zmx-<uid>` | otherwise (trailing `/` of `TMPDIR` trimmed) |

A session named `NAME` listens on `<dir>/NAME`. The whole path must fit in
`sockaddr_un.sun_path` with its terminating NUL. Logs go to `$ZMX_DIR/logs`,
else `$XDG_STATE_HOME/zmx/logs`, else `$HOME/.local/state/zmx/logs`, else the
socket directory. `ZMX_DIR_MODE` and `ZMX_LOG_MODE` set the octal modes the
directories and log files are created with; Tako uses `0700` and `0600`.

With `TAKO_GRAPHEME_WIDTH=legacy` a new session starts with mode 2027 off, as
the terminal around it does: characters do not join to grapheme clusters until
a program sets the mode. Later clients get the mode with the screen, also
before the program has printed anything. The first client that attaches to type is
the one that the session was started for: it gets no output before the program's.

A full reset (`ESC c`) takes every terminal back to its own default. The daemon
adds the session's mode behind each one, `CSI ? 2027 h` or `CSI ? 2027 l`, to
the output that it sends, keeps and counts.

## Frames

Every message is one frame: an 8-byte header and a payload.

| Bytes | Content |
|-------|---------|
| 0 | tag (u8) |
| 1-4 | payload length (u32, little-endian) |
| 5-7 | zero; readers ignore them |
| 8.. | payload |

A reader buffers bytes until a whole frame has arrived. The length is read
into a wide integer before it is added to the header size, so no length can
wrap. Frames are never interleaved; a peer may pipeline several requests
without waiting. A daemon drops a client that announces a frame of more than
256 MiB. It sends output in frames of at most 1 MiB, and the broker refuses frames
of more than 32 MiB.

## Tags

Tags not listed are unknown. A daemon ignores a request with an unknown tag
and sends nothing back, which is how a newer client detects an older daemon
(see *Guarded requests*). Integers never change meaning: a retired tag is
reserved, not reused.

| Tag | Name | Direction | Payload |
|----:|------|-----------|---------|
| 0 | Input | client → daemon | bytes for the PTY, from an attached client |
| 1 | Output | daemon → client | bytes the PTY produced, with `redraw=0` in the prompt marks and mode 2027 behind a full reset |
| 2 | Resize | both | client: a size (below); daemon: empty, after `Init` |
| 3 | Detach | client → daemon | empty: detach this client |
| 4 | DetachAll | client → daemon | empty: detach every client |
| 5 | Kill | client → daemon | empty: end the session |
| 6 | Info | both | request empty; reply the 552-byte record (below) |
| 7 | Init | client → daemon | a size; the client is attaching |
| 8 | History | both | request: optional format byte (0 plain, 1 vt, 2 html); reply: the screen and scrollback in that format |
| 9 | Run | client → daemon | a command line to type into the shell; reply `Ack` |
| 10 | Ack | daemon → client | empty |
| 11 | Switch | both | client: a session name; daemon (to the leading client): the name, or `name\ncwd` |
| 12 | Write | client → daemon | u32 path length (LE), path, file content; reply `Ack` |
| 13 | TaskComplete | daemon → client | one byte: the exit code of a `Run` command |
| 14 | LabelGet | client → daemon | empty; reply `LabelData` |
| 15 | LabelSet | client → daemon | labels to add or replace; reply `Ack` |
| 16 | LabelClear | client → daemon | empty; reply `Ack` |
| 17 | LabelData | daemon → client | the session's labels, sorted by key |
| 18 | Send | client → daemon | bytes for the PTY, from a detached client |
| 19 | EnvGet | client → daemon | empty; reply `EnvData` |
| 20 | EnvSet | client → daemon | the client's environment; reply `Ack` |
| 21 | EnvData | daemon → client | the leading client's environment |
| 22 | KillIfLabel | client → daemon | required labels; reply `GuardStatus` |
| 23 | AttachIfLabel | client → daemon | `required\nset` labels; reply `GuardStatus` |
| 24 | GuardStatus | daemon → client | one byte: 0 matched, 1 mismatch, 2 invalid |
| 25 | Status | both | request empty; reply the session's state (below) |
| 26 | Attach | client → daemon | an attach with an identity, an epoch and offsets (below) |
| 27 | Attached | daemon → client | the verdict on `Attach`; again for a viewer that starts over |
| 28 | Ready | daemon → client | u64: the output offset at which the live output starts |
| 29 | Persona | client → daemon | the writer's terminal description changed |
| 30 | InputAck | daemon → client | u64: input bytes the PTY has accepted |
| 31 | End | daemon → client | why the stream ends; nothing follows |

### Sizes

`Init` and `Resize` carry rows, cols, xpixel and ypixel, each a u16 LE
(8 bytes). Daemons before 0.7.0 expect only rows and cols (4 bytes) and
drop the 8-byte form, so the command line client sends every size twice, 8-byte
form first, then its 4-byte prefix. Each daemon processes the length it knows and
drops the other. `Attach` has its size once.

### Info

A C struct, 552 bytes, zero-filled before it is set:

| Offset | Field |
|-------:|-------|
| 0 | clients_len, u64: attached clients without viewers and without the one that asks. Daemons of protocol 3 also count connections that only ask for something |
| 8 | pid, i32: the program that the daemon has started |
| 12 | cmd_len, u16 |
| 14 | cwd_len, u16 |
| 16 | cmd, 256 bytes |
| 272 | cwd, 256 bytes |
| 528 | created_at, u64 |
| 536 | task_ended_at, u64 |
| 544 | task_exit_code, u8 |
| 545 | zero padding |

The size never changes; new data goes into new tags. A reader refuses a
record of any other length.

### Labels

A label list is `key=value` pairs separated by single spaces. Keys and
values use `A-Z a-z 0-9 . _ -`; keys `name`, `start_dir` and `cmd` are
reserved. `LabelData` lists the pairs sorted by key. Guarded requests
validate strictly: no leading, trailing or doubled spaces, no token without
`=`, no duplicate keys, and the required labels must be non-empty with
non-empty values.

## Guarded requests (protocol 3)

`KillIfLabel` ends the session only if every required label matches; the
daemon flushes `GuardStatus` (matched) before it exits. `AttachIfLabel`
attaches only if the required labels match, and then applies the second
half of its payload as new labels before it replies.

A client attaching with `--attach-only --if-label` pipelines `AttachIfLabel`
and `LabelGet`, then `Init` and `Resize`:

- a protocol-3 daemon answers `GuardStatus` first, then `LabelData`. Only
  `matched` continues; `mismatch` or `invalid` ends the attach at once;
- an older daemon ignores `AttachIfLabel` and answers only `LabelData`. The
  client checks the labels itself, asks again with a second `LabelGet` on the
  same socket right before attaching, and sends `LabelSet` (awaiting `Ack`)
  for the labels to set.

`Output` frames that arrive during the handshake are kept, up to 4 MiB, and
written once the attach completes; past that the attach fails. A guarded
kill without fallback treats a missing `GuardStatus` within its deadline as
a failure, so an old daemon is never killed on an unverified match.

## Exact attach (protocol 4)

Tags 25 to 31 give a client the identity of the session, the exact start of
the live output, and the reason of its end. The tags before them behave as
in protocol 3. All integers are little-endian. A payload may grow at its
end; a reader ignores what it does not know and refuses a shorter one. `Attach`
cannot grow that way: all bytes behind its fixed part are the terminal description.

A client finds out about an older daemon by sending `Status` and `Info`
together: an older daemon answers only `Info`.

`Status` reply, 56 bytes:

| Offset | Field |
|-------:|-------|
| 0 | protocol, u32: 4 |
| 4 | viewers, u32 |
| 8 | session ID, 16 random bytes made when the daemon starts |
| 24 | zero |
| 32 | output offset, u64 |
| 40 | input offset, u64 |
| 48 | 1 if a writer is attached, in either protocol |
| 49 | exit: 0 running, 1 exit code, 2 signal |
| 52 | the exit code or signal, i32 |

`Attach`, 48 bytes and the terminal description:

| Offset | Field |
|-------:|-------|
| 0 | a size, 8 bytes; ignored for a viewer |
| 8 | flags: 1 view, 2 the daemon answers queries, 4 take over, 8 resume, 16 report accepted input |
| 9 | 1 if the client says which modes its terminal has |
| 10 | these modes, u16: 1 kitty keyboard, 2 modifyOtherKeys, 4 SGR mouse reports, 8 bracketed paste |
| 12 | zero |
| 16 | session ID, or zeros for any |
| 32 | resume: the epoch of the client's last attach, u64 |
| 40 | resume: the next output byte the client needs, u64 |
| 48 | terminal description |

`Attached`, 24 bytes:

| Offset | Field |
|-------:|-------|
| 0 | 0 accepted, 1 another session, 2 busy, 3 invalid, 4 missing modes |
| 1 | 1 if the output up to `Ready` is only what the client missed |
| 2 | 1 if nobody else could type since the epoch in the request |
| 4 | rows and cols, u16 each |
| 8 | epoch, u64; zero for a viewer |
| 16 | input offset, u64; zero for a viewer. With verdict 4 the missing modes |

An accepted client gets `Attached`, `Output` frames that restore its screen,
and `Ready`. A refused one gets only `Attached` and may try again on the same
connection; the refusal has changed nothing in the session. The daemon shows
the live output to every connection, so `Output` frames can come before
`Attached`. The client drops them: the restore has what they say.

The daemon refuses a client that says which modes its terminal has if the
program uses another one of the four. SGR mouse reports count only while mouse
tracking is on, and nothing counts after the program has ended.

The epoch is a random number made for each writer. It lets that writer come
back while its old connection still looks alive, so nobody else gets it and
it is not logged. When a client that attached with `Init` takes the lead,
the last epoch stops being valid.

The daemon keeps the last 256 KiB of output for a client that resumes. A
change of the rows or columns empties this buffer. Output with a query that the daemon
has answered goes only to a client that sets flag 2. In all other cases the
client gets a full restore. A client whose terminal was reset, or has changed
its size since the last full restore, asks for a new one with the offset
2^64-1, which no session reaches. If the program has printed only a part of a
control sequence or of a UTF-8 character, the restore ends with that part.

The writer may have 256 KiB of input that the PTY has not accepted. The
daemon ends the stream of a writer that sends more. A viewer with more than
4 MiB of unsent output skips ahead: it gets `Attached`, a full restore and
`Ready` again, as it does after a change of the size, and before `End` if it
is behind at that time.

A writer with more than 4 MiB of unsent output holds the program up: the
daemon stops reading the PTY until the writer reads, leaves or is taken over.

The terminal description is a list of lines `key=value`, at most 4096 bytes:
`fg`, `bg`, `cursor` and `p0` to `p255` as `rrggbb`, `dark` as 0 or 1, and
`name`, 1 to 64 characters out of ASCII letters, digits, space and `._-()/+`. The
daemon ignores unknown keys. For a bad value it refuses the `Attach`, and it
ignores a later `Persona` as a whole, without an answer. It
answers queries with these values while no writer is attached, or when the
writer has set flag 2. It answers a query for the window title with an empty
one.

`End`, 8 bytes: the reason at offset 0, an i32 at offset 4.

| Reason | Meaning |
|-------:|---------|
| 0 | unknown |
| 1 | the program exited with the code |
| 2 | the signal ended the program |
| 3 | a client asked for the end of the session |
| 4 | another writer took over |
| 5 | detached |
| 6 | the daemon was told to stop |
| 7 | too much input that the PTY has not accepted |

`attach --create-only --retain SECONDS[,screen]` keeps the session reachable
for that time after its program ends, if the daemon learns how it has ended.
`Status` then has the exit code or the signal.
Without `screen` the daemon forgets the screen and the stored output at once.

## Recording fixtures

`tako-session/scripts/record-fixtures.py <runtime> <out>` starts a session in
a private directory, puts a relay on the session socket, runs each client
command through it and stores both directions of every connection
(`<scenario>.c2s`, `<scenario>.s2c`) with a frame index. The sessions run in
`/tmp/tako-session-fixture`, and the recording machine's host name in an
`Info` cwd URI is replaced with `fixture-host` (with `cwd_len` adjusted);
the recorder refuses to write anything that still names the machine, the
user or a private path, and a golden test checks the same.
