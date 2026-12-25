---
title: Terminal Remote Protocol
abbrev: Terminal Remote Protocol
docname: draft-alex09x-terminal-remote-protocol-00
category: info
submissiontype: independent
ipr: trust200902
stand_alone: yes
pi: [toc, sortrefs, symrefs]
v: 3

author:
  - ins: A. Panasenko
    name: Alexander Panasenko
    org: Independent
    country: United States
    email: alex@prod.codes
    uri: https://prod.codes/about/

normative:
  RFC2119:
  RFC3629:
  RFC4254:
  RFC4648:
  RFC7493:
  RFC8174:
  RFC8259:
  ECMA48:
    title: Control Functions for Coded Character Sets
    author:
      - org: Ecma International
    date: 1991-06
    seriesinfo:
      ECMA: Standard ECMA-48, 5th Edition
    target: https://ecma-international.org/publications-and-standards/standards/ecma-48/
  JSONRPC:
    title: JSON-RPC 2.0 Specification
    author:
      - org: JSON-RPC Working Group
    date: 2013-01-04
    target: https://www.jsonrpc.org/specification
  XTERM:
    title: XTerm Control Sequences
    author:
      - ins: E. Moy
      - ins: S. Gildea
      - ins: T. Dickey
    date: 2026-12-01
    refcontent:
      - "XTerm Patch #413"
    target: https://invisible-island.net/xterm/ctlseqs/ctlseqs.html
  KEYBOARD:
    title: Comprehensive keyboard handling in terminals
    author:
      - ins: K. Goyal
    date: 2026
    ann: Accessed 24 December 2026.
    target: https://sw.kovidgoyal.net/kitty/keyboard-protocol/

informative:
  RFC0854:
  RFC4251:
  RFC6838:
  RFC7942:
  RFC8089:
  TAKOCORE:
    title: tako-core, version 0.4.0
    author:
      - ins: A. Panasenko
    date: 2026-12-24
    target: https://github.com/alex09x/tako-core/tree/v0.4.0

--- abstract

This document describes the Terminal Remote Protocol, which connects a
terminal emulator to programs running on terminals of another computer.
Their output reaches the emulator as they print it, and every session can
be a window or a tab of its own. Sessions outlive the connection. A client
can return to one on a new connection and continue the output at the exact
byte where it stopped, or get the whole screen again if that is not
possible. Several clients can watch a session while one writes to it.
Clients can keep small shared values with a session, and the arrangement of
the sessions in windows, tabs and splits with the server. Most of this is
optional and negotiated. The protocol runs over any reliable ordered byte
stream that authenticates both ends and protects the data on a network,
such as an SSH channel.

--- middle

# Introduction

An interactive session over Secure Shell (SSH) {{RFC4254}} or Telnet
{{RFC0854}} connects a user to a terminal for as long as the connection
lives. When it breaks, the program at the other end usually gets a hangup.
Terminal multiplexers solve this by keeping the terminal on the remote
computer, but they usually draw their own screen inside the user's
terminal. The user's terminal emulator then sees one full-screen program
and cannot treat each session as a tab or window of its own.

The Terminal Remote Protocol carries the output of a remote terminal to the
emulator without drawing over it, and gives the two sides a common view of
the state that a connection failure puts in doubt:

* which terminal a name stands for now, and whether it is still the same
  one;
* how much of the output the client has, so the rest can follow it;
* how much of the typed input the program's terminal has taken;
* which client may type, and what happens to the one that may not any more;
* why the output stopped.

What the terminal prints and what the user types travel as plain bytes in
binary frames. Requests, responses and notifications are JSON.

A small base protocol lists, starts and ends sessions, attaches to them and
carries their input and output. The points above and most of what follows
are extensions. A client asks for each of them when it connects, and an
implementation of the base alone keeps working with one that knows them
all.

This document describes a protocol that one project designed and
implemented. It is published so that others can implement it too. It is not
an IETF standard.

## Scope

The protocol does not define file transfer, port forwarding, recording,
authentication or encryption. Those belong to the transport or to other
protocols.

## Conventions

{::boilerplate bcp14-tagged}

Connection:
: One byte stream between a client and a server. A client can have several.

Session:
: A program on a pseudo-terminal, with the state the server keeps about it.
  A session continues when clients leave, and it can be kept for some time
  after its program has ended.

Server:
: The program a client talks to. It gives access to all sessions of one
  user account.

Stream:
: The frames of one attachment to a session, within a connection. Stream 0
  belongs to the connection itself.

Writer:
: The client on the one stream that can type into a session and set its
  size.

Viewer:
: A client on a stream that receives a session's output and cannot change
  anything.

Emulator:
: The terminal emulator that shows the output to the user. It can be a part
  of the client or the terminal in which the client runs.

Terminal model:
: The server's own emulation of the session's terminal, from which a
  restore is made.

Restore:
: The bytes that bring the client's emulator to the state of the session.

Base protocol:
: Everything in this document that is not one of the extensions in
  {{features}}.

`ESC`, `CSI`, `OSC` and `DCS` stand for control functions of {{ECMA48}}:
the byte 0x1B, alone or followed by `[`, `]` or `P`. The spaces between the
parts of a control sequence are only for reading, and `OSC` and `DCS`
strings have a terminator that is not shown. An example that begins with
the name of a member shows this member of an object.

# Transport

The protocol needs a full-duplex, reliable and ordered byte stream. The
transport MUST authenticate the user. If it crosses a network, it MUST also
authenticate the server and protect confidentiality and integrity. The
protocol has no login of its own: whoever can open the stream has every
right this document describes.

There is no greeting. The first bytes in each direction are a frame
({{framing}}), and the client sends the first one. When the byte stream
ends, between two frames or inside one, the connection is over. The
sessions go on.

## Over SSH {#ssh}

A client runs a command with an "exec" request on an SSH session channel
{{RFC4254}}, with no pseudo-terminal, and uses the command's standard input
and output as the byte stream. The command connects to the server of the
logged-in account and starts one if needed. Its diagnostics go to standard
error, which the client reads separately. Nothing but frames may be written
to standard output; text printed by a login script makes the stream
invalid.

The name of the command is a matter of configuration. tako-core
{{TAKOCORE}} uses `exec "$HOME/.local/bin/tako" server connect`.

A client SHOULD disable agent forwarding and port forwarding for this
channel, which needs neither.

## On the same computer

A client that runs under the same account on the server's computer can run
the same command directly. A server can also offer it a local socket.

# Framing {#framing}

Both directions carry frames: a 12-byte header, then the payload.

~~~
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+---------------+---------------+---------------+---------------+
|   'T' (0x54)  |   'R' (0x52)  |   '1' (0x31)  |     Kind      |
+---------------+---------------+---------------+---------------+
|                           Stream ID                           |
+---------------------------------------------------------------+
|                        Payload Length                         |
+---------------------------------------------------------------+
|                          Payload ...
+-----------------------------------------
~~~
{: title="Frame"}

Stream ID and Payload Length are unsigned 32-bit integers in network byte
order. Payload Length does not count the header and is at most 1,048,576.

| Kind | Name | Sent by | Payload |
| ---: | --- | --- | --- |
| 0 | JSON | both | one JSON text {{RFC8259}}, an object |
| 1 | INPUT | client | bytes for the terminal, at most 65,536 |
| 2 | OUTPUT | server | bytes from the terminal |
| 3 | RESIZE | both | client: a size; server: empty, asks for the size |
| 4 | END | both | client: empty; server: empty or one byte |
{: title="Frame kinds"}

A receiver of a frame with another first three bytes, an unknown kind or a
payload length above 1,048,576 MUST close the connection. It MUST NOT
search the following bytes for the next header, because terminal output can
contain anything.

Frame boundaries in INPUT and OUTPUT have no meaning, and neither has an
empty frame of these kinds. A character or a control sequence can be split
between frames, and a sender may join or split writes.

A size is four unsigned 16-bit integers: rows, columns, and the width and
height of the whole text area in pixels. They are in little-endian order,
unlike the numbers in the header. The last two may be zero. Rows times
columns MUST be between 1 and 4,194,304.

In JSON, on a connection with `attach.ready` ({{features}}), a size is an
object with the members `rows` and `columns`, and optionally `width` and
`height`, which are zero if left out:

~~~ json
{"rows":24,"columns":80,"width":1280,"height":768}
~~~

On other connections it is an array of the eight byte values of the binary
form, `[24,0,80,0,0,5,0,3]` for the same size. A server accepts the array
on every connection.

## Streams {#streams}

Stream 0 is the connection itself and carries JSON frames only. Every other
stream belongs to one attachment to a session. The client chooses its ID in
the request that opens it ({{attach}}). It MUST NOT open two streams with
the same ID on one connection, even if the first has ended or its request
was refused.

The server handles the frames of a connection in the order in which they
arrive. The bytes it sends on one stream arrive in order. There is no order
between its frames on different streams.

A stream is open from the request that opens it, if this request succeeds,
until the server's END. This frame ends neither the connection nor another
stream. The server ignores INPUT, RESIZE and END on a stream that is not
open, because the client can have sent them before it learned of the end.

## Flow control {#flow}

All streams share the byte stream of the connection, and none has a window
of its own for output. A client SHOULD read at all times, also while it
sends: output that it does not read holds up the other streams and every
response. A client that watches one session and writes to another over the
same connection can slow down the second one in this way. A server MAY
close a connection when it could not send for some time because the client
took nothing. In tako-core {{TAKOCORE}} this time is 15 seconds. A server
can also limit the time in which a client takes the rest of the output
after the end of a program.

# Messages

JSON frames carry a subset of JSON-RPC 2.0 {{JSONRPC}}. Each holds one
object that conforms to I-JSON {{RFC7493}}, which means among other things
that it is encoded in UTF-8 and that no object has two members with the
same name. There is one exception: a string can contain noncharacters,
because programs can print them. Where this document asks for an integer,
the number is written without a fraction or an exponent. A sender leaves
out an optional member for which it has no value. A receiver can treat a
text as invalid if it is nested more than 120 levels deep.

Every message has the member `jsonrpc` with the value `"2.0"`. A request
also has an `id`, a string `method` and an object `params`, which is empty
if the method takes no parameters. The `id` is an unsigned 64-bit integer
that no other outstanding request of the connection uses, on any stream,
even if the stream of the request has ended. Clients SHOULD keep it below
2^53, because common JSON implementations represent integers exactly only
up to there. Batches and client notifications are not used.

The server answers each request with one response, unless the connection
ends before. The response comes on the stream of the request, with the `id`
of the request and either `result` or `error`. A client can send more
requests before the response arrives and tells the responses apart by their
`id`.

Notifications are messages from the server with a `method`, an object
`params` and no `id`. One that concerns a stream comes on that stream, but
not before the response that opens it, and any other on stream 0. Otherwise
they can come at any time, also between a request and its response. A
receiver MUST ignore members it does not know, and a client MUST ignore
notifications with a method it does not know.

Requests go on stream 0. The exceptions are the methods that open a stream
({{attach}}) and `session.terminal` ({{queries}}), which are called on the
stream they concern. A server can accept more than this document allows a
client to send. A client MUST NOT depend on that.

Byte offsets ({{start}}, {{input}}), epochs ({{resume}}) and the revisions
of metadata ({{metadata}}) are unsigned 64-bit integers. They travel as
strings of decimal digits, without a sign or leading zeros, because JSON
numbers of that size are not interoperable (Section 2.2 of {{RFC7493}}).

## Opening a connection {#hello}

The first request is `hello` on stream 0.

~~~ json
{"jsonrpc":"2.0","id":1,"method":"hello",
 "params":{"version":1,"features":["attach.ready","attach.resume",
   "session.id","session.view"]}}
~~~

`version` is the protocol version, 1 in this document. The array `features`
has the names of the extensions the client would like to use
({{features}}), in any order. Names are compared exactly, and the server
ignores those it does not know. The client waits for the result before it
sends anything else, and does not send `hello` again after that. The server
refuses any other request that comes before.

A server that does not support the version answers with an error. If the
request had `features`, the `data` of the error ({{errors}}) has the code
`unsupported_version` and an array `versions` of those the server supports.
The client can then try again with one of them.

The result has these members:

`version`:
: the version in use, which is the one the client has asked for;

`streams`:
: how many streams may be open at a time on this connection, without stream
  0;

`features`:
: an array with the names of all features of the server, in any order. A
  client ignores names it does not know;

`enabled`:
: an array with the extensions of {{features}} now in effect: those the
  client offered, the server implements, and whose requirements are enabled
  too;

`limits`:
: an object with integers: the largest payload of any frame (`frame`) and
  of INPUT (`input`) as {{framing}} gives them, the writer's window
  (`inputWindow`, {{input}}), all in bytes, and the metadata limits
  `value`, `keys` and `scope` ({{metadata}}).

A server may add information about itself, such as `os` and `arch`, on
which a client MUST NOT depend.

If the client sends no `features`, the result has no `enabled` and no
`limits`, errors have no `data` ({{errors}}), and the connection follows
the base protocol. The server MUST NOT send a notification or a new result
member of an extension on such a connection, except for new members in
session records, which a client ignores as described above. Notifications
that belong to no extension can still come. An empty array enables nothing,
but the client gets the `limits` and the `data` of errors. A server that is
too old to know `features` ignores the offer. Its result has no `enabled`
either, and the client uses the base protocol.

A client MUST NOT use a method or a parameter of an extension listed in
{{features}} that is not in `enabled`. A server that knows the feature
SHOULD refuse such a request with `not_enabled`. An older server ignores
the parameter and carries out the rest: a close that names a `sessionId`
would then close any session of that name. A client checks `enabled` again
on each new connection, because the server can have been replaced by an
older one in the meantime.

A client MUST NOT assume from `enabled` that every session supports an
extension. A session may have been started by an older version of the
server. A request that needs an extension the session does not have fails
with `unsupported_by_session`. The record of a session from before the
extensions has no `sessionId`.

## Features {#features}

| Feature | Requires | Adds |
| --- | --- | --- |
| `attach.ready` | | `session.ready` ({{start}}), `session.end` ({{end}}) |
| `attach.resume` | `attach.ready`, `session.id` | `resume` ({{resume}}), `accepted` ({{input}}) |
| `attach.takeover` | `attach.ready`, `session.id` | `takeover` ({{takeover}}) |
| `attach.lease` | `attach.ready` | `lease`, `connection.ping` ({{lease}}) |
| `terminal.replies` | `attach.ready` | `replies`, `terminal`, `session.terminal` ({{queries}}) |
| `terminal.modes` | `attach.ready` | `modes` ({{modes}}) |
| `session.id` | | `sessionId` as a parameter of `session.attach` and `session.close` ({{sessions}}) |
| `session.view` | `attach.ready`, `session.id` | `session.view` ({{view}}) |
| `session.retain` | | `retain` ({{retain}}) |
| `metadata.v1` | | the methods of {{metadata}} |
{: title="Extensions"}

All extensions are optional, for the client and for the server. A client
that offers one offers what it requires as well. A server MUST implement
the base protocol, except for two parts that it lists in `features` if it
has them: `session.run` ({{run}}) and `layout.v1` ({{layout}}). A client
does not offer these two, and they do not appear in `enabled`.

A feature name stands for the behavior described here. An incompatible
change needs a new name. Names without a slash are reserved for this
document and its successors; tako-core lists a few more of them, which are
older than this rule. Whoever adds a feature of their own calls it
`domain/name`, with a DNS name that belongs to them, for example
`example.org/bell`. The methods, parameters, error codes and other names
that come with it begin with the same domain and a slash. It is offered and
enabled like the extensions above. It cannot add frame kinds, because an
unknown kind closes the connection.

## Errors {#errors}

The `error` object has the `code` -32000 and a `message` for people, whose
text can change. If the client has sent `features` in `hello`, even an
empty array, the object also has `data`:

`code`:
: a string from {{codes}}, on which a program can decide;

`retriable`:
: true if the same request may succeed later without a change, as with
  `session_busy` and `unavailable`;

`effects`:
: `"none"` if the request changed nothing, `"unknown"` if it may have taken
  effect although it failed.

| Code | Meaning |
| --- | --- |
| `invalid_request` | the request is malformed or not allowed here |
| `unsupported_version` | the server does not support the version ({{hello}}) |
| `unknown_method` | the server has no such method |
| `not_enabled` | the request needs a feature that is not enabled |
| `unsupported_by_session` | the session is too old for the request |
| `session_not_found` | no session has the name |
| `session_exists` | a session has the name already |
| `session_replaced` | the name now belongs to another session |
| `session_busy` | the session has a writer |
| `unavailable` | the session does not answer |
| `unsupported_modes` | the client's terminal lacks a mode in use ({{modes}}) |
| `conflict` | a metadata or layout revision is not current |
| `cursor_expired` | the changes since a revision are no longer known |
| `limit_exceeded` | the request or its result goes beyond a limit |
| `failed` | anything else |
{: #codes title="Error codes"}

`data` can have more members, which are described with the methods. A
client treats a code it does not know as `failed`. After `"unknown"` it has
to look at the state before it repeats a change, even if `retriable` is
true. The loss of the connection before a response has the same
consequence, and so has an error without `data`.

Some errors end the whole connection. These are a JSON frame that the
server cannot answer, because it holds no object with `jsonrpc` equal to
`"2.0"` and a valid `id`, and on an open stream an INPUT frame that is too
long, a RESIZE frame without a valid size, or an OUTPUT frame. If the
client has sent `features`, the server sends the notification
`connection.error` on stream 0 before it closes the connection, with the
members of an `error` object as `params`. An invalid frame header ends the
connection without such a notification. A client that receives what a
server must not send closes the connection too.

# Sessions {#sessions}

A session has a name, unique among the sessions of the server. A name
matches `[A-Za-z0-9][A-Za-z0-9._-]{0,47}`; `logs` is reserved. It cannot be
changed. A client SHOULD NOT use two names that differ only in case,
because some file systems take them for one.

A name can be used again when its session is gone. A client that returns to
a name can therefore meet another program, and typing into it could do
harm. With `session.id`, each session therefore also has a `sessionId`: 128
bits from a cryptographically secure random generator, written as 32
lowercase hexadecimal digits that are not all zero. The server creates it
together with the pseudo-terminal, keeps it for the life of the session,
and never uses it for another.

A client can pass the `sessionId` to the methods that have it as a
parameter. The server MUST compare it with that of the session before any
effect, and answer `session_replaced` if it differs. It MUST make sure that
the name does not come to stand for another session between the comparison
and the effect, and MUST NOT fall back to the name. A `sessionId`
identifies a session and grants no access to it.

| Method | Params | Result |
| --- | --- | --- |
| `session.list` | | an array of session records |
| `session.info` | `name` | one record |
| `session.create` | `name`, `argv`, `cwd`?, `graphemeClusters`?, `retain`? | the record |
| `session.close` | `name`, `sessionId`? | `closed`: the name |
| `session.snapshot` | `name` | `text`: screen and history as plain text |
| `session.attach` | see {{attach}} | opens a stream |
| `session.run` | see {{attach}} | creates a session and opens a stream |
| `session.view` | see {{view}} | opens a stream |
{: title="Session methods"}

A question mark stands behind a parameter that can be left out. A result
with a name and a colon is an object with this member.

## Creating a session

`argv` is the program and its arguments, an array of strings, passed
without a shell. The first string is not empty, and none contains a NUL
character. An empty array means the account's default shell, started as a
login shell. `cwd` is the absolute path of the directory in which the
program starts. Without it that is the directory in which the server was
started, as a rule the home directory. `graphemeClusters` tells how the
client's emulator places characters ({{restore}}) and is true if left out.
`retain` is described in {{retain}}.

The terminal is modeled after xterm {{XTERM}}, and its text is encoded in
UTF-8 {{RFC3629}}. The program gets an environment that is made from that
of the server, with `TERM` set to `xterm-256color`. If its name has no
slash, it is looked up in the `PATH` of that environment. The terminal has
24 rows and 80 columns until a client attaches. When a writer leaves, the
size stays as it is.

If the program has little to do, the session can be gone before the server
has answered. The request can then fail although the program has run, and
`effects` is `"unknown"`. With `retain` the session is still there, and
`session.info` tells how the program has ended. A program that cannot be
started counts as one that has ended with a status other than 0.

## The end of a session

A session ends when its terminal is closed, which is as a rule the end of
its program. The systems differ in one case. If the program leaves a
process behind that still uses the terminal, macOS closes the terminal all
the same, but on Linux it stays open until no process uses it any more.

`session.close` ends a session and everything that runs in the foreground
of its terminal. The program gets a hangup signal, as if it had lost its
terminal, and is killed if it is still there after a short time. The
response does not wait for that. The name is free again when the session is
gone.

## Session records

A record has these members:

`name`:
: the name of the session;

`pid`:
: the process ID, an integer, of what the server has started. That can be a
  helper that runs the program;

`created`:
: the time of the start, an integer of seconds since the Unix epoch;

`cwd`:
: the working directory, for display: where the program was started, or
  what a program in the session has reported since with the control
  sequence OSC 7. As a rule it is a `file` URI {{RFC8089}} with the name of
  the host. It can be empty, and a long one can be cut off;

`clients`:
: the number of attached clients, without the viewers;

`sessionId`, `writer`, `viewers`, `exit`:
: the ID, whether there is a writer (a boolean), the number of viewers, and
  how the program ended ({{retain}}). They are missing if the server or the
  session does not support the extensions they come from.

`session.list` returns the records in the byte order of the names. It
leaves out a session that does not answer in time, so a missing record does
not prove that the session has ended. The server does not announce new
sessions or the end of one to clients that have no stream open on it.

The `text` of `session.snapshot` has the lines of the history and of the
screen, the oldest first, separated by line feeds, without attributes,
without the blanks at the end of a line and without empty lines at the end.
A line that the terminal has wrapped appears as several. While a program
shows the alternate screen, the text has only that. A server can limit the
length of the text, and the error for a longer one is `limit_exceeded`. In
tako-core the limit is 174,762 bytes.

# Attaching {#attach}

A client opens a stream by sending `session.attach`, `session.run` or
`session.view` on a new stream ID ({{streams}}). The parameters of
`session.attach` are the following. Only `name` and `size` are always
needed.

`name`:
: the session;

`size`:
: the size of the client's terminal;

`sessionId`:
: the session the client means. Without it the name decides. It is required
  with `resume` and with `takeover: true`;

`resume`:
: where the client was when it lost its connection ({{resume}}). Without it
  the client comes as a new writer;

`accepted`:
: true to get reports about the input ({{input}});

`takeover`:
: true to replace a present writer ({{takeover}});

`lease`:
: how long the connection may be silent ({{lease}});

`replies`:
: who answers queries, `"client"` or `"session"` ({{queries}}). Without it
  the client does;

`terminal`:
: what the client's terminal is like ({{queries}});

`modes`:
: the modes the client's emulator has ({{modes}}). Without it nobody checks
  them.

The server makes all its checks first. A refused request MUST leave the
writer, the size of the terminal and the program as they were. It opens no
stream, and no END frame follows it. A request that fails later, for
example because the session has stopped answering, has the `effects`
`"unknown"`.

The error is `invalid_request` if the stream ID is 0 or belongs to an open
stream, and `limit_exceeded` if the connection has as many streams as
`hello` allows.

Only one writer can be attached. If there is one, the request fails with
`session_busy`, unless it resumes the same writer ({{resume}}) or takes
over ({{takeover}}). An implementation may wait briefly for a writer whose
connection has just closed.

A server MUST bound the output it queues for the writer. When the writer
does not keep up, the server stops reading the program's output, as a slow
terminal would, and the writer misses nothing as long as its connection
lasts. A writer that is gone without a trace therefore holds the program up
until its lease ends ({{lease}}), another client takes over, or the server
gives up the connection ({{flow}}).

## Running a program {#run}

`session.run` creates a session and attaches to it. It takes the parameters
of `session.create`, those with the names `size`, `accepted`, `lease`,
`replies` and `terminal` from the list above, and `pipe_input`. `name`,
`argv` and `size` are needed, and `argv` MUST name a program here. The
program starts after the client is attached, so that the first output is
not lost. Its output and its error messages arrive together, as on any
terminal.

The restore of such a stream is empty: a client whose standard output is a
file can store what it gets. The stream ends with the program, and the END
frame carries the exit status as one byte. A program that a signal has
ended has the status 128 plus the number of the signal. The status is 127
if there is no such program, and 126 if it cannot be started. If the stream
ends for another reason, such as a takeover, END is empty. A client MUST
NOT take an empty END or the loss of the connection for success. The
session is like any other, and goes on if the client leaves before the end.

With `pipe_input: true` the terminal starts without echo. This is for a
client whose own input is a file or a pipe. The protocol has no message for
the end of such input. To a program that reads line by line the client
sends the character that stands for it, as a rule 0x04, and sends it twice
if the last line is not finished. A program that has switched its terminal
to another mode gets this character like any other.

## The start of the live output {#start}

The response to the request is the first frame on the stream. Its result
has the member `attached`, the name of the session.

Without `attach.ready` the server then sends the restore and the live
output as OUTPUT frames with nothing between them, and the client can type
at once. What the program prints while the client attaches can arrive
twice, before the restore and as a part of it.

With it, the response also contains `ready: true` and the following,
whatever other extensions are enabled:

`sessionId`:
: the session;

`restore`:
: `"full"` or `"delta"`;

`rows`, `columns`:
: the size of the terminal;

`epoch`, `sameWriter`, `inputOffset`:
: see {{resume}} and {{input}}. A viewer does not get these.

The response is followed by the restore in OUTPUT frames, which can be
empty, and by the notification

~~~ json
{"jsonrpc":"2.0","method":"session.ready",
 "params":{"offset":"1742"}}
~~~

All OUTPUT after it is live, until the stream ends or, for a viewer, starts
over ({{view}}). `offset` is the position of the first live byte in the
session's output, counted from the start of the session. What the server
adds counts as well ({{added}}). The server MUST take the restore and the
offset from the same moment: what the program has printed before the offset
is reflected in the restore, and the live output begins with the byte at
the offset.

The client MUST NOT send INPUT, RESIZE or `session.terminal` on the stream
before it has the response and, if this has `ready: true`, before
`session.ready`. Otherwise keys could be interpreted against a screen the
user has not seen. A server that has answered `ready: true` and receives
them before `session.ready` ends the stream with the reason
`protocol_error`. END is allowed at any time after the request. The stream
can also end from the other side before `session.ready`. After a response
without `ready: true` there is no such notification, and the client does
not wait for one.

If a session cannot do this, because it is too old, the server attaches as
in the base protocol when the request uses no other extension. The response
then has `ready: false`, and everything that this document says about
streams without `attach.ready` applies to this one. `accepted` does not
count as a use: the server leaves out the reports. Any other request fails
with `unsupported_by_session`.

## What a restore contains {#restore}

A full restore is written for a terminal in its initial state that has the
size given in the response, or without `attach.ready` the size in the
request. A client that has shown anything else in the emulator resets it
first. After the restore, the emulator MUST react to the next output byte
and the next key as if it had received the whole output of the session, as
far as control sequences can bring it there and apart from what the server
may leave out (see below). This includes:

* the characters of the screen with their attributes and hyperlinks, and
  which of them are protected from erasing;
* the cursor's position, shape and visibility, including a pending wrap at
  the last column, and the cursor the program has saved;
* the attributes, character sets and hyperlink that apply to the next
  character;
* the margins and the tab stops;
* the modes that change how output is drawn or how keys and mouse actions
  are encoded, such as origin mode, application cursor keys, bracketed
  paste, mouse reporting and keyboard protocols;
* the primary screen behind an active alternate screen, with its saved
  cursor and its keyboard flags, so that leaving the alternate screen
  brings them back;
* colors the program has set;
* the title and the working directory the program has reported, and the
  titles it has put aside;
* the beginning of a control sequence or a character that the program has
  printed only in part. The restore ends with these bytes, and the rest of
  them arrives as live output.

A full restore MUST NOT repeat an action. It contains no bell, clipboard
write, notification or query to which the emulator would reply.

It contains as much scrollback as the server keeps. It MAY leave out
images, the marks by which a shell tells its prompts from the output of its
commands, and the alternate screen while the primary one is shown. Every
run of linked characters names the target of its hyperlink again, so a
server SHOULD limit how much of a restore the targets take, and leave out
the hyperlinks beyond that. It MUST NOT shorten a target. Of a very long
control string that is still open, such as an image, the server MAY send
only the beginning. What the string describes is then lost for this
emulator.

After a full restore for a writer the server SHOULD send the program the
signal for a changed terminal size (SIGWINCH), even if the size is the
same. A program that fills the screen then draws it again.

## What the server adds to the output {#added}

Some emulators have a mode in which they join characters to grapheme
clusters, which changes how many cells such text takes, and they differ in
its default. This is the private mode 2027, set with `CSI ? 2027 h` and
reset with `CSI ? 2027 l`. A client says in `graphemeClusters` when it
creates a session whether its emulator starts with this mode on, and the
terminal model of the session starts the same way. A full restore that is
not empty sets the mode, also if the program has not changed it or has
printed nothing yet, so that every emulator places later text as the model
does. A full reset (`ESC c`) in the output takes each emulator back to its
own default. The server therefore adds the sequence that sets the mode of
the model right behind every reset.

Some shells mark the beginning of their prompt with `OSC 133 ; A`, and some
emulators clear the prompt behind such a mark when their size changes,
because they expect the shell to draw it again. The server MAY set the
parameter `redraw=0` in the mark, which tells them to leave the prompt as
it is.

The server MUST NOT change the output in any other way. The added bytes are
part of the session's output, and offsets count them.

## Resizing

RESIZE from the writer changes the size of the session's terminal. The
server MUST apply it before it passes on the INPUT that follows it on the
stream. A size that the terminal has already changes nothing in it. An
empty RESIZE frame from the server asks the writer to send its size again.
A server sends it only on a stream without `attach.ready`. On an attach,
the server applies the given size before it makes the restore.

## Modes the client has to know {#modes}

A program that runs in a session may have switched its terminal to a mode
that the emulator of the next client does not have. The program then gets
keys it cannot read, or takes pasted text for typed commands.

With `terminal.modes`, a client can name in the array `modes` what its
emulator has:

| Name | Mode |
| --- | --- |
| `kitty-keyboard` | the keyboard protocol of {{KEYBOARD}}, with any flag set |
| `modify-other-keys` | xterm's modifyOtherKeys, `CSI > 4 ; level m` |
| `sgr-mouse` | mouse reports in the form of the private mode 1006 |
| `bracketed-paste` | private mode 2004 |
{: title="Modes"}

If the program uses one of them that is not in the array, the server
refuses the attachment with `unsupported_modes`, and `missing` in the
error's data lists the names. `sgr-mouse` counts as used only while the
program receives mouse reports. An empty array says that the emulator has
none of them. The user can still watch the session, or attach without
`modes`, which skips the check. The client's emulator is expected to have
the other modes of {{XTERM}} that a restore contains.

The check covers the moment of the attachment. A server ignores names it
does not know. The parameter has no effect on a session whose program has
ended. If the session is too old for the check, the request fails with
`unsupported_by_session`, and the client can attach without `modes`.

# Returning after a lost connection {#resume}

Each successful attach of a writer with `attach.ready` starts a new epoch,
also if the writer is the same as before. Its value is in the response: a
number other than 0, drawn from a cryptographically secure random
generator. Whoever knows the epoch can take the writer's place. The server
therefore MUST NOT show it to another client, in a session record or to a
viewer for example, and SHOULD NOT write it to a log.

A client that wants to be able to return keeps the epoch and counts the
bytes of OUTPUT it has passed to its emulator, starting from the offset in
`session.ready`. The bytes of a full restore do not count. After the
connection is lost it opens a new one and attaches with

~~~ json
"resume": {"epoch": "10925374816203548017", "outputOffset": "1995"}
~~~

If no other writer has attached in the meantime, the epoch is still the
present one, and the client is the same writer:

* it replaces its former stream, if the server still considers the old
  connection alive. The network may need minutes to report the loss, and
  the user is already back;
* the response has `sameWriter: true`, and `inputOffset` can be compared
  with the client's own count ({{input}}).

Otherwise `sameWriter` is false, and the session may be busy. A client of
the base protocol counts as somebody else. A client that has lost the
connection before the response to an attach arrived can count as somebody
else too: if the attach has succeeded, there is an epoch that it does not
know.

The server can answer with `restore: "delta"`, whatever `sameWriter` is, if

* it still has all the output from `outputOffset` on;
* the terminal has kept its rows and columns since then, without a change
  to another size and back; and
* the missed output has no query that the server has answered itself, or
  the server answers queries for this writer too ({{queries}}). The
  emulator would otherwise answer it a second time.

The OUTPUT before `session.ready` is then exactly the output the client has
missed, from `outputOffset` up to the offset in `session.ready`, and the
client passes it to the emulator without a reset. A bell or a clipboard
write in it takes effect then, later than the program printed it, if the
emulator allows it. If the emulator answers a query in it, the client holds
the answer back until `session.ready`. In any other case, and whenever the
server prefers it, the answer is `"full"`.

How much output a server keeps for this purpose is up to the server.
tako-core keeps the last 262,144 bytes.

The offset stands for the state of an emulator, including its position
inside an unfinished control sequence. A client that has reset the
emulator, printed into it or dropped output in any way MUST NOT ask for a
delta. The same applies if the emulator has changed its size since the
client asked for its last full restore, with or without a connection. A
smaller screen can lose text, even if the old size comes back. Output that
was on its way during the change was written for the old size but drawn at
the new one, and the server does not learn of that. A later message such as
`session.accepted` therefore does not make a delta safe again. If one of
these things happens while a request with `resume` is on its way and the
answer is a delta, the client does not use the delta. It keeps the epoch
and the `inputOffset` of the response, ends the stream and attaches again.

Such a client can send an offset the session cannot have reached,
`"18446744073709551615"`, to get a full restore. It is still the same
writer if its epoch is the present one.

If the connection is lost before `session.ready`, the client can count the
bytes of a delta as they arrive and resume in the middle of it. A full
restore that was cut off has to be repeated.

## Input {#input}

A session counts the input its terminal has taken from writers with
`attach.ready`. The counter starts at 0 with the session and goes on when
the writer changes. The attach response has its value at that moment as
`inputOffset`, which is the offset of the first byte that this writer sends
on the stream.

With `accepted: true`, the server reports the progress of the counter:

~~~ json
{"jsonrpc":"2.0","method":"session.accepted",
 "params":{"offset":"52"}}
~~~

The terminal has then taken all input of this writer below that offset. The
counter grows by one for each byte of INPUT that the terminal takes, and by
nothing else. It has no gaps: if the terminal fails, the counter stops. The
server can report several steps as one, but MUST NOT wait for more input
before it reports one.

The server holds input the terminal has not taken, up to `inputWindow`
bytes. If the writer sends more, the stream ends with the reason
`input_overflow`. On a stream with `ready: true` the server MUST NOT drop
input silently. A client that gets the reports knows how much can be held
at the most: what it has sent beyond the last offset. It SHOULD NOT let
that exceed the window, and holds further input back or stops reading it
from its user or its standard input. A client without the reports SHOULD
NOT send large amounts of input. On a stream without `attach.ready` there
is no such end: a server can drop what goes beyond the window, and the
client does not learn of it.

Input that the client has sent before its END or before it lost the
connection can still go to the terminal, until another writer attaches. It
can also be lost. A client that has to be sure waits for the report before
it sends END.

When a writer is replaced, for any reason, the server discards what it
still holds from that writer, and ignores what arrives later on the old
stream. After a resume with `sameWriter: true`, the terminal has therefore
taken the client's input below the new `inputOffset`, and will take none of
the rest. The client can send the rest again, from that offset on, without
a duplicate. That offset lies between the last one reported to the client
and the end of what the client has sent. If it does not, the client MUST
NOT send anything again.

The user typed it before the interruption, looking at a screen that may
have changed since. A client SHOULD NOT resend input unless the user has
asked for that behavior, and SHOULD tell the user when input was lost. If
`sameWriter` is false or missing, a client MUST NOT resend, and it drops
what it still held back.

"Taken by the terminal" says that the operating system accepted the bytes.
The program may not have read them, and may never do so.

# One writer, many viewers

## Takeover {#takeover}

With `takeover: true` and a `sessionId`, the request succeeds even if there
is a writer. All other checks apply. The former writer's stream ends, with
the reason `superseded` ({{end}}). From the moment the server accepts the
new writer, nothing more of the former one reaches the terminal, no input
and no size, even if it was sent before. The request can have `resume` as
well. Also then `sameWriter` is true only if the epoch is still the present
one ({{resume}}). A client SHOULD take over only on the user's request,
once for each request, and SHOULD NOT reattach by itself after
`superseded`, since two such clients would replace each other forever.

## Leases {#lease}

A connection can stop working without either side noticing. With `lease`,
an integer number of seconds from 5 to 3600, the server ends the stream
with the reason `lease_expired` when it has received no frame on the whole
connection for that time. A frame on any stream counts, and what the server
sends does not. Other clients can attach again. Without `lease` there is no
such limit.

A client with nothing to send calls `connection.ping`, which takes no
parameters and has an empty object as its result, well before the lease
runs out. A third of the lease is a good interval. If nothing at all
arrives for some time after a ping, the client need not wait for the end of
the lease: it can take the connection for lost and return on a new one
({{resume}}).

## Viewing {#view}

`session.view` takes a `name`, a `sessionId` and optionally a `lease`. The
response and the start of the output are the same as for an attach, always
with a full restore, except that the response says nothing about the
writer: it has no `epoch`, `sameWriter` or `inputOffset`. A viewer has no
effect on the session: the server MUST NOT change the size of the terminal
for a viewer, choose it as the writer, wait for it, or count it where the
presence of a writer matters.

The size in the response can differ from the viewer's window. The viewer
sets its emulator to that size and scales or scrolls it. An emulator that
has had another size in between no longer shows the screen of the session
({{resume}}). A viewer then sends END and opens another stream, which
starts with a full restore.

When the rows or columns of the terminal change, or when a viewer has
fallen too far behind, the server starts it over on the same stream with

~~~ json
{"jsonrpc":"2.0","method":"session.restore",
 "params":{"restore":"full","rows":30,"columns":100}}
~~~

followed by a restore and `session.ready` with a new offset, as after an
attach. The viewer resets its emulator when it receives this. Several
changes of the size can become one such start. A server MUST bound the
output it queues for a viewer, and slow viewers MUST NOT slow down the
program. A viewer that is behind when the program ends is started over once
more before `session.end`, so that it gets the last screen if its
connection still takes it in time.

A viewer may send END. INPUT, RESIZE and a valid `session.terminal` from it
end the stream with `protocol_error`.

# Terminal queries {#queries}

Programs ask the terminal questions by printing control sequences
{{ECMA48}} {{XTERM}}, for example for the cursor position, the background
color or the kind of terminal. The answer arrives as typed input. With
sessions that outlive their clients, and with several clients on one
session, such a query could get no answer, or several. Programs then wait,
or read the second answer as keys.

At any time there is one place that answers:

* while no writer is attached, the server answers from its terminal model;
* while a writer is attached with `replies: "client"`, which is the
  default, the writer's emulator answers;
* while a writer is attached with `replies: "session"`, the server answers,
  and the writer's emulator MUST NOT;
* viewers never answer.

`"client"` suits a client that passes the output to a terminal it does not
control. `"session"` avoids a round trip, and the answers do not depend on
the connection. The server decides who answers when the last byte of the
query has arrived. If an emulator answers by itself although it must not,
its client discards the answers.

A query that this place does not understand gets no answer. Neither does a
query that the writer's emulator had no time to answer before the
connection was lost, unless the client gets it again in a delta. A server
SHOULD be able to answer the queries for

* the device attributes (`CSI c`, `CSI > c`) and the name and version of
  the terminal (`CSI > q`);
* the status and the cursor position (`CSI 5 n`, `CSI 6 n`);
* the state of a mode (`CSI ? Ps $ p`), the flags of the keyboard protocol
  (`CSI ? u`) and the present settings (`DCS $ q`);
* the size in characters (`CSI 18 t`) and in pixels (`CSI 14 t`,
  `CSI 16 t`);
* colors (`OSC 4`, `OSC 10`, `OSC 11` and `OSC 12`) and whether they are
  dark (`CSI ? 996 n`).

It gives no answer for the default colors of text, background and cursor,
for dark or light, and for pixels as long as no client has told it the
values. An answer of the writer's emulator is INPUT like any other.

A writer describes its terminal in `terminal`, when attaching or later with
the request `session.terminal` on the stream:

~~~ json
{"terminal":{"name":"Example 1.0","foreground":"d0d0d0",
  "background":"102030","cursor":"ffffff","dark":true,
  "palette":{"1":"cc0000"}}}
~~~

The result of `session.terminal` has the member `updated`, which is true:
the server has passed the description on. Every member of the description
is optional. Colors are six hexadecimal digits. `dark` is a boolean.
`palette` maps color numbers from 0 to 255, written as decimal strings, to
colors. The values are defaults: a color the program has set takes
precedence, and when the program resets it the default applies again. What
is left out keeps its last value. The values stay with the session. They
are therefore of use with `replies: "client"` too, for the time after the
writer has left.

The server puts these values into the program's input, so it MUST check
them. The name has 1 to 64 characters. These are ASCII letters, digits,
spaces and `._-()/+`. The server answers a request with any other value
with `invalid_request`.

A server that answers also types what a program has asked to be told: that
the colors have become dark or light, if the program has set the private
mode 2031. If the program has set the private mode 1004, the server reports
that the terminal has lost the focus when it has no writer any more, and
that it has the focus when there is one again. None of this counts as input
of the writer.

# The end of a stream {#end}

Without `attach.ready`, a stream ends with an END frame and nothing else.
That frame is empty, unless `session.run` has opened the stream and the
program has ended ({{run}}). The client of an empty END cannot tell a
detach from the end of the program or a failure. On a stream whose response
has `ready: true`, the server first sends the notification `session.end`:

~~~ json
{"jsonrpc":"2.0","method":"session.end",
 "params":{"reason":"exited","code":3}}
~~~

| Reason | Meaning |
| --- | --- |
| `exited` | the program exited with the status in `code` |
| `signaled` | the signal in `signal`, a number, ended the program |
| `closed` | a client closed the session |
| `superseded` | another writer has replaced this one |
| `detached` | the client left, or was detached on the server's computer |
| `lease_expired` | see {{lease}} |
| `input_overflow` | see {{input}} |
| `protocol_error` | the client sent a frame the stream does not allow |
| `service_interruption` | the process that keeps the session was stopped or does not respond |
| `unknown` | none of these is certain |
{: title="End reasons"}

A client treats a reason it does not know as `unknown`. After `session.run`
the reason is `exited` also for a program that a signal has ended, and
`code` is the status in the END frame ({{run}}).

After `exited` and `signaled` the session is gone or retained ({{retain}}).
After `closed` it is gone. After the others the program may still be
running.

The client detaches by sending an empty END. It ignores what still arrives
on the stream until the server's END. After that the server sends nothing
more on the stream, except the response to a request that was still open.

When a connection ends, its streams end with it, and for the sessions it is
as if the client had detached. A connection that ends without `session.end`
says nothing about the program.

## Retained sessions {#retain}

A program can end while nobody is attached, and its result would be lost.
`session.create` and `session.run` therefore accept

~~~ json
"retain": {"seconds": 3600, "screen": true}
~~~

`seconds` is an integer from 1 to 604800, and `screen` is a boolean that
can be left out. Without `retain` nothing is kept. After the program ends,
the session stays for that time and keeps its name. The member `exit` of
its record is null while the program runs, and then an object with either
the status in `code` or the number of the signal in `signal`. With
`screen`, clients can still see the last screen when they attach, and with
`session.view` and `session.snapshot`. With `attach.ready`, a stream opened
on a retained session ends right after `session.ready`, with the reason of
the program's end. Without it, the stream stays open until the client
leaves or the session is gone. An attach applies its size to the retained
screen too. Closing the session removes it at once.

`screen` is false by default because the last screen can contain secrets
that the user expects to disappear with the program. Without it the server
forgets the screen and the stored output as soon as the program ends, and
every restore is empty.

If the terminal is closed and the server cannot learn how the program has
ended, because it still runs for example, the server ends what is left. The
reason is `unknown`, and the session is not retained.

# Metadata {#metadata}

Clients often know something about a session that is of use to the others:
a title given by the user, a color, the project it belongs to. With
`metadata.v1`, the server keeps such values. It does not interpret them.

The `scope` of a value is the string `"server"` or an object with the
`name` and `sessionId` of a session. The key is `domain/name`, divided at
the first slash. The domain is a DNS name with at least one dot that
belongs to whoever defines the key, which the server cannot check. The name
is not empty and can contain more slashes. A key consists of lowercase
ASCII letters, digits, `.`, `_`, `-` and `/`, up to 128 bytes. The value is
a sequence of bytes, written in base64 with padding (Section 4 of
{{RFC4648}}). It has a `type`, the name of a media type {{RFC6838}} such as
`text/plain`, in 1 to 127 printable ASCII characters. The server does not
interpret the type, and it uses `application/octet-stream` if the client
gives none.

The `limits` of `hello` tell how many bytes a value can have before it is
encoded (`value`), how many entries a scope can have (`keys`), and how many
bytes the keys, types and values of a scope can take together (`scope`).

| Method | Params | Result |
| --- | --- | --- |
| `metadata.get` | `scope`, `keys` | `revision`, `entries` |
| `metadata.list` | `scope`, `prefix`?, `after`?, `limit`?, `values`? | `revision`, `entries`, `next` |
| `metadata.apply` | `scope`, `changes` | `revision` |
| `metadata.watch` | `scope`, `prefix`?, `since` | `watch`, `revision`, `changes` |
| `metadata.unwatch` | `watch` | `stopped`: the watch |
{: title="Metadata methods"}

## Reading

A scope has a revision, which is `"0"` at first and grows by one with every
`metadata.apply`. The entries that a request changes get the new one. An
entry has a `key`, the `revision` that last changed it, a `type`, and the
`value` in the result of `metadata.get` and, if `values` is true, of
`metadata.list`.

`metadata.get` returns in the array `entries` those of the array `keys`
that exist. It can ask for as many as a scope can have. If their values are
too large for one response, the error is `limit_exceeded`.

`metadata.list` returns `entries` in the byte order of their keys. With
`prefix` it returns only those whose keys begin with it, with `after` only
those behind that key, and with `limit`, an integer from 1, no more than so
many. The server returns fewer if the response would become too large.
`next` is the last key of the response if more entries follow, and
otherwise null. The client repeats the request with that key as `after`.
The scope can change between two such requests. A client that wants to
follow the changes afterwards uses the `revision` of the first response as
`since`.

The server keeps the values of a session for some time after its end, in
case it was wrong about that, and then deletes them. Until then they can be
read as before: reading goes by the `sessionId`, and the `name` is not
compared.

## Changing

`changes` is an array of objects, at least one and at most as many as a
scope can have entries. No key appears twice. Each object has a `key` and a
`base`. The base is the revision of the entry it replaces, or null if there
must be none yet. An object with `delete: true` removes the entry; its base
cannot be null, and it has no `value`. Any other object sets `value` and
`type`. The server applies all changes or none. If a base does not match,
the error is `conflict`. The array `current` in its data then has the keys
concerned with their present revisions. The revision is null if there is no
such entry.

~~~ json
"data": {"code":"conflict","retriable":false,"effects":"none",
         "current":[{"key":"example.org/title","revision":"7"}]}
~~~

A revision MUST NOT be used again in the same scope, not even after the
entry was deleted, so a client that has seen an old value cannot overwrite
a new one by accident. The server MUST store the change durably before it
answers. If the scope is a session, it has to exist for a change, under the
`name` in the scope.

## Watching

`metadata.watch` returns in the array `changes` what has changed after the
revision `since`: entries without their values, and for a deleted one its
`key`, the `revision` and `deleted: true`. With `prefix` it covers only
keys that begin with it. From then on the server sends `metadata.changed`
notifications on stream 0, with the `watch`, an integer that belongs to
this connection, a `revision` and further `changes`. Several changes, also
of the same key, can be joined into one notification, which then has the
last state of each key. A client that has seen a revision, here or in the
result of `metadata.list`, can use it as `since` on another connection.

A server need not remember deletions forever. If it cannot tell what has
changed, or if the scope has not reached the revision, the error is
`cursor_expired`. The client then lists the entries again and starts a new
watch. A watch can also end that way later. The last `metadata.changed`
then has the number of the `watch` and an `error` with the members of an
error's `data`.

A watch ends with `metadata.unwatch` or with its connection. After its
response to `metadata.unwatch` the server sends nothing more for that
watch. A server can limit the number of watches on a connection. tako-core
allows 16.

# Shared layout {#layout}

A user arranges sessions into windows, tabs and splits, and groups the tabs
into workspaces. A server that lists `layout.v1` in `features` keeps this
arrangement as one document, so that the user finds it again on another
computer.

| Method | Params | Result |
| --- | --- | --- |
| `layout.get` | | `revision`, `layout` |
| `layout.set` | `base`, `layout` | `revision` |
{: title="Layout methods"}

Before the first `layout.set` the revision is 0 and the layout is null.
`layout.set` replaces the whole document if `base` is the present revision,
and increases the revision by one. Both `base` and `revision` are JSON
integers here, and a client sends the number back as it got it. If `base`
is not current, the error is `conflict`, and the client reads the layout
again before it decides what to write. The server MUST store the document
durably before it answers. The server does not announce a change: a client
reads the layout when it connects.

~~~ json
{"version":1,
 "windows":[{"frame":[0,0,1280,720],"key":true,"selectedTab":0,
   "tabs":[{"id":"t1","title":"api","focus":"p1",
     "root":{"split":{"direction":"horizontal","ratio":0.6,
       "left":{"view":{"id":"p1","session":"build"}},
       "right":{"view":{"id":"p2","session":"logs-api"}}}},
     "tiled":["p1","p2"],
     "panes":[
       {"id":"p1","rect":[0,0,768,720],"zOrder":0,
        "mode":"normal","restoreMode":"normal"},
       {"id":"p2","rect":[768,0,512,720],"zOrder":0,
        "mode":"minimized","restoreMode":"normal"}]}]}],
 "workspaces":[{"id":"w1","name":"Backend","color":"blue",
   "tabs":["t1"],"selected":"t1"}],
 "activeWorkspace":"w1"}
~~~

## Windows, tabs and panes

The document has the member `version`, which is 1, and the array `windows`.
A window has its `frame`, an array of the numbers x, y, width and height,
of which the last two are not negative, at least one entry in `tabs`, and
`selectedTab`, the index of one of them, counted from 0. It may have `key`,
which is true for the window that had the keyboard focus. A tab has an
`id`, the tree `root` and the arrays `panes` and `tiled`, and may have a
`title`, a `color` and `focus`, the id of one of its panes. The ids of tabs
are strings of 1 to 128 bytes, and each is unique among the tabs of the
document. The same holds for the ids of panes. A client SHOULD use UUIDs,
because some clients accept no other ids for panes.

A node of the tree is an object with exactly one member: a `view`, which
shows a session in a pane, or a `split` with a `left` and a `right` node.
The `direction` of a split is `horizontal` if they are side by side and
`vertical` if `left` is above `right`. The `ratio` is the share of `left`,
between 0 and 1, both excluded. A view has the `id` of its pane and the
name of the `session`. It may have a `title`, and SHOULD have the `pid` and
`created` of the session record ({{sessions}}), by which a client can
notice that the name now stands for another session. With `session.id`, it
attaches with the `sessionId` of a present record before it types there. A
session appears in a layout once at most.

Every pane of the tree has exactly one entry in `panes`, and no other pane
has one: its `id`, its rectangle `rect` within the tab, in the form of a
`frame`, its `zOrder`, a signed 64-bit integer that is higher for a pane in
front, its `mode` (`normal`, `maximized` or `minimized`) and the
`restoreMode` (`normal` or `maximized`) to which it returns from
`minimized`. `tiled` has ids of panes of this tab, each at most once. These
panes take their places from the tree, and the others float.

Coordinates are in units of the desktop of the client that wrote them. The
`rect` of a pane counts from the top left corner of the area in which the
tab shows its panes, downward and to the right. The origin of a `frame` and
the direction of its y depend on the system of that client, so another one
uses the size and takes the position as a hint. A client with a smaller
screen scales all of them, and leaves the stored values as they are.

## Workspaces

`workspaces` and `activeWorkspace`, the id of one of them, are optional. A
workspace has an `id`, a `name` and the ids of its `tabs` in order. It may
have a `color` and an `icon`, whose values the client defines, and the
`selected` tab, which is one of `tabs`. A workspace whose selected tab
belongs to another server has no `selected`.

## Appearance

A workspace, a tab and a view can have an `appearance`: an object with the
colors and the font the user chose for it. All its members are optional.

`theme`:
: the name of a theme;

`foreground`, `background`, `cursor`, `selection`:
: colors as six hexadecimal digits;

`palette`:
: an object that maps color numbers from 0 to 255, written as decimal
  strings, to colors;

`fontFamily`, `fontSize`:
: the name of a font, and its size in points as a number.

What is left out, a single color of the `palette` for example, comes from
the tab for a view, from the workspace for a tab, and in the end from the
client's own settings. The other members of an object take precedence over
its own `theme`, and both over what it gets from the tab or the workspace.
Themes and fonts are installed on the client's computer, and another one
may not have them. A client that stores a `theme` SHOULD therefore store
its colors too. A client that does not find the theme or the font uses the
other members.

## What the server checks

The server checks the windows, tabs and panes, and refuses a document whose
structure is wrong with `invalid_request`. It MUST accept a document that
keeps the rules above and has no more than 786432 bytes, counted without
optional spaces, 64 windows, 256 tabs, 1024 panes and 50 splits one inside
the other. It can refuse a larger one with `limit_exceeded`. The server
stores everything else as it is, also members it does not know, and a
client SHOULD keep those when it changes the document. A client that reads
a layout has to check the workspaces and the appearance itself, and leaves
out what does not fit.

A layout only describes sessions. Writing it starts or ends none, and a
session it names may be gone. A document with an empty array `windows`
describes no arrangement. A client that uses several servers writes to each
one only the panes whose sessions run there.

# Compatibility

The frame header has a version digit, and `hello` has a version. An
incompatible change of either needs a new version. The one in `hello` is
negotiated. A peer that does not know the digit closes the connection. All
extensions in this document were added without changing the exchange of a
connection that does not ask for them.

A session often runs longer than the server that created it, for instance
when the server is updated. An implementation with separate processes for
sessions has to negotiate with each of them. `unsupported_by_session` and
`ready: false` tell the client about the outcome.

# Security considerations {#security}

An open connection is equal to a shell of the account. It allows the client
to run programs, read the screens of all sessions and type into them.
Implementations MUST NOT accept connections from a network without a
transport that authenticates both sides and encrypts. A local socket MUST
be accessible to its own user only.

The roles of writer and viewer, the `sessionId` and the epoch prevent
accidents between clients of the same user. They are no protection against
that user's programs, which can take over a session at any time. To give
another person a view of a session, a separate service with its own
authentication is needed.

Output comes from programs that may show data from anywhere. Clients have
to treat it as untrusted, and with it everything that programs can put into
a snapshot, a title, a working directory, metadata or a layout. An emulator
SHOULD restrict sequences that write to the clipboard, open files or
produce input, as it does for local programs. This holds for the output in
a restore too, although a restore is generated by the server: it contains
text and titles that programs chose.

Whatever the server puts into the terminal as an answer to a query is read
by the program as if typed. An unchecked name or color from a client, or a
title sent back on a query, could make a shell run a command. Therefore
{{queries}} restricts the values, and servers SHOULD NOT answer queries
that return text chosen by programs, such as the window title.

Input that is sent again can execute a command twice or in the wrong place.
With the offsets of {{input}} a client does not send again what the
terminal has taken. The `sessionId` and `sameWriter` rule out typing into
another session or after another writer. Nothing in the protocol tells
which program of the session reads the input now, or whether the user still
wants it, which is the reason for the default in that section.

A client can use up the server's resources with sessions, streams, watches,
stored values and unread output. A server needs a limit for each of them.
The limits of the streams and of metadata are part of the protocol. A
program can do the same to the terminal model and to every emulator, with
long control strings, images and scrollback, so these need limits as well.

Metadata and the layout are readable by every client of the account and are
stored on disk. They are unsuitable for passwords and keys. A client MUST
NOT execute a value or use it as a path or a command without the user's
consent, since any program of the account can set it. The history and the
retained screen of a session can contain secrets, too. The latter is kept
only on request. Logs and diagnostics can contain what was typed, passwords
included.

The security considerations of SSH {{RFC4251}} apply where it is the
transport.

# IANA considerations

This document has no IANA actions.

--- back

# Examples {#example}

## Frames

The first frame of a connection of the base protocol consists of the header

~~~
54 52 31 00 00 00 00 00 00 00 00 40
~~~

and of 64 bytes of JSON:

~~~ json
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"version":1}}
~~~

This RESIZE frame on stream 1 gives the terminal 24 rows and 80 columns,
and says nothing about pixels:

~~~
54 52 31 03 00 00 00 01 00 00 00 08 18 00 50 00 00 00 00 00
~~~

## Returning to a session

This is an exchange with tako-core {{TAKOCORE}}. `C` marks what the client
sends, `S` what the server sends, followed by the stream ID and the frame
kind. Long results are shortened with `...`. In INPUT and OUTPUT, `\r` and
`\n` stand for one byte each. The session runs a shell script that prints
each line it reads in angle brackets. It has turned off the echo of its
terminal, which writes each line feed as `\r\n`.

~~~
C 0 JSON   {"jsonrpc":"2.0","id":1,"method":"hello","params":
            {"version":1,"features":["attach.ready","attach.resume",
            "session.id"]}}
S 0 JSON   {"jsonrpc":"2.0","id":1,"result":{"version":1,...,
            "enabled":["attach.ready","attach.resume","session.id"],
            "limits":{"frame":1048576,"input":65536,
            "inputWindow":262144,...}}}
C 1 JSON   {"jsonrpc":"2.0","id":2,"method":"session.attach",
            "params":{"name":"build","sessionId":
            "5d0c6b0f2e8b4c0e9a7b0f5f1f0a4c11",
            "size":{"rows":24,"columns":80},"accepted":true}}
S 1 JSON   {"jsonrpc":"2.0","id":2,"result":{"attached":"build",
            "ready":true,"restore":"full","rows":24,"columns":80,
            "epoch":"10925374816203548017","sameWriter":false,
            "inputOffset":"0",...}}
S 1 OUTPUT (the screen)
S 1 JSON   {"jsonrpc":"2.0","method":"session.ready",
            "params":{"offset":"4"}}
C 1 INPUT  one\n
S 1 JSON   {"jsonrpc":"2.0","method":"session.accepted",
            "params":{"offset":"4"}}
S 1 OUTPUT <one>\r\n
C 1 INPUT  two\n
           (the connection is lost here; the client has shown 4 + 7
           bytes of output)
~~~

On a new connection, after `hello`:

~~~
C 1 JSON   {"jsonrpc":"2.0","id":2,"method":"session.attach",
            "params":{"name":"build","sessionId":
            "5d0c6b0f2e8b4c0e9a7b0f5f1f0a4c11",
            "size":{"rows":24,"columns":80},"accepted":true,
            "resume":{"epoch":"10925374816203548017",
            "outputOffset":"11"}}}
S 1 JSON   {"jsonrpc":"2.0","id":2,"result":{"attached":"build",
            "ready":true,"restore":"delta","rows":24,"columns":80,
            "epoch":"3376015490028441961","sameWriter":true,
            "inputOffset":"8",...}}
S 1 OUTPUT <two>\r\n
S 1 JSON   {"jsonrpc":"2.0","method":"session.ready",
            "params":{"offset":"18"}}
~~~

The input offset 8 tells the client that the terminal has taken "two" as
well, so there is nothing to send again.

# Implementation status {#status}

This section records the status of known implementations at the time of
writing, following {{RFC7942}}. It is to be removed before publication as
an RFC.

tako-core {{TAKOCORE}} has a server, a command line client, a Rust library
and a client library in Swift, under the MIT license. The server has the
base protocol and all extensions. The clients use one stream at a time on
each connection. The Swift library is tested on macOS, everything else on
Linux and macOS. The repository contains test vectors for the framing
(`remote/tests`). The tests in `remote/server/tests` run the extensions
against real pseudo-terminals.

Version 0.4.0, the first with the extensions, differs from this text in a
few points. Some errors have a more general code than {{codes}} says. A
change that fails late can report the `effects` `"none"`, so a client of
that version looks at the state after every failed change. The size of a
metadata scope includes the padding of base64, and the place of a stream
can become free a moment after its END. The Rust client does not check
whether the `inputOffset` of a response is possible ({{input}}). The Swift
library needs the boolean member `runtime` in the result of `hello`.

The Tako terminal emulator runs its local and remote terminals on this
server. Since version 0.4.0 it returns to a session after a lost
connection, lets the user watch a session or take it over, and keeps the
`appearance` of workspaces, tabs and panes in the shared layout. It does
not use metadata and retained sessions yet.

The author knew of no independent implementation in December 2026.
