---
title: Terminal Remote Protocol
abbrev: Terminal Remote Protocol
docname: draft-panasenko-terminal-remote-protocol-00
category: info
submissiontype: independent
ipr: trust200902
stand_alone: yes
pi: [toc, sortrefs, symrefs]
v: 3

author:
  - ins: A. Panasenko
    name: Alexander Panasenko
    email: alex@prod.codes
    uri: https://prod.codes/about/

normative:
  RFC2119:
  RFC8174:
  RFC8259:
  RFC4648:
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

informative:
  RFC0854:
  RFC4251:
  RFC4254:
  RFC7942:
  XTERM:
    title: XTerm Control Sequences
    author:
      - ins: E. Moy
      - ins: S. Gildea
      - ins: T. Dickey
    target: https://invisible-island.net/xterm/ctlseqs/ctlseqs.html
  KEYBOARD:
    title: Comprehensive keyboard handling in terminals
    author:
      - ins: K. Goyal
    target: https://sw.kovidgoyal.net/kitty/keyboard-protocol/
  TAKOCORE:
    title: tako-core
    author:
      - ins: A. Panasenko
    date: 2026
    target: https://github.com/alex09x/tako-core

--- abstract

This document describes the Terminal Remote Protocol, which connects a
terminal emulator to programs running on terminals of another computer.
The programs belong to sessions that outlive the connection. A client can
leave a session and return to it later, on a new connection, and continue
the output at the exact byte where it stopped. Several clients can watch a
session while one writes to it. Clients can keep small shared values with
a session, and the arrangement of the sessions in windows, tabs and splits
with the server. The protocol runs over any reliable ordered byte stream
that authenticates its user, such as an SSH channel.

--- middle

# Introduction

SSH {{RFC4254}} and Telnet {{RFC0854}} connect a user to a terminal for as
long as the connection lives. When it breaks, the program at the other end
usually gets a hangup. Terminal multiplexers solve this by keeping the
terminal on the remote computer, but they draw their own screen inside the
user's terminal. The user's terminal emulator then sees one full-screen
program and cannot treat each session as a tab or window of its own.

The Terminal Remote Protocol carries the output of a remote terminal to the
emulator without drawing over it, and gives the two sides a common view of
the state that a connection failure puts in doubt:

* which terminal a name stands for now, and whether it is still the same one;
* how much of the output the client has, so the rest can follow it;
* how much of the typed input the program's terminal has taken;
* which client may type, and what happens to the one that may not any more;
* why the output stopped.

What the terminal prints and what the user types travel as plain bytes in
binary frames. Requests, responses and notifications are JSON.

The base protocol is in use without these parts. A client asks for each
extension when it connects, and an implementation of the base alone keeps
working with one that knows them all.

This document describes a protocol that one project designed and
implemented. It is published so that others can implement it too. It is
not an IETF standard.

## Scope

The protocol does not define file transfer, port forwarding, recording,
authentication or encryption. Those belong to the transport or to other
protocols.

## Conventions

{::boilerplate bcp14-tagged}

Session:
: A program running on a pseudo-terminal, with the state the server keeps
  about it. A session continues when clients leave.

Server:
: The program a client talks to. It gives access to all sessions of one
  user account.

Writer:
: The one client that can type into a session and set its size.

Viewer:
: A client that receives a session's output and nothing else.

Stream:
: The frames of one attachment to a session, within a connection.

Restore:
: The bytes that bring a client's terminal emulator to the state of the
  session.

Terminal model:
: The server's own emulation of the session's terminal, from which a
  restore is made.

# Transport

The protocol needs a full-duplex, reliable and ordered byte stream. The
transport MUST authenticate the user and SHOULD protect confidentiality and
integrity. The protocol has no login of its own: whoever can open the
stream has every right this document describes.

## Over SSH {#ssh}

A client runs a command on an SSH session channel {{RFC4254}}, with no
pseudo-terminal, and uses the command's standard input and output as the
byte stream. The command connects to the server of the logged-in account
and starts one if needed. Its diagnostics go to standard error. Nothing
but frames may be written to standard output; text printed by a login
script makes the stream invalid ({{framing}}).

The name of the command is a matter of configuration. The implementation
in {{status}} uses `~/.local/bin/tako server connect`.

A client SHOULD disable agent forwarding and port forwarding for this
channel, which needs neither.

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
larger length MUST close the connection. It MUST NOT search the following
bytes for the next header, because terminal output can contain anything.

Frame boundaries in INPUT and OUTPUT have no meaning. A character or a
control sequence can be split between frames, and a sender may join or
split writes. The bytes of one stream arrive in order. There is no order
between streams.

A size is four unsigned 16-bit integers in little-endian order: rows,
columns, width in pixels and height in pixels. The last two may be zero.
Rows times columns MUST be between 1 and 4,194,304.

In JSON, on a connection with `attach.ready` ({{features}}), a size is an
object with the members `rows` and `columns`, and optionally `width` and
`height`, which are zero if left out:

~~~ json
{"rows":24,"columns":80,"width":1280,"height":768}
~~~

On other connections it is an array of the eight byte values of the binary
form, `[24,0,80,0,0,5,0,3]` for the same size. A server accepts the array
on every connection.

Stream 0 is the connection itself and carries JSON frames only. The client
chooses the other stream IDs. It MUST NOT use an ID twice on a connection.

# Messages

JSON frames carry a subset of JSON-RPC 2.0 {{JSONRPC}}.

A request is an object with `jsonrpc` equal to `"2.0"`, an `id`, a string
`method` and an object `params`. The `id` is a nonnegative integer that no
other outstanding request of the connection uses. Clients SHOULD keep it
below 2^53, which every JSON implementation can represent. Batches and
client notifications are not used.

The server answers each request with one response, on the stream the
request came on, holding either `result` or `error`. Notifications are
messages from the server with a `method` and no `id`. A receiver MUST
ignore members it does not know, and a client MUST ignore notifications
with a method it does not know.

Byte offsets, epochs and the revisions of metadata ({{metadata}}) are
unsigned 64-bit integers. They travel as strings of decimal digits, because
JSON numbers of that size are not interoperable (Section 6 of {{RFC8259}}).

## Opening a connection {#hello}

The first request is `hello` on stream 0.

~~~ json
{"jsonrpc":"2.0","id":1,"method":"hello",
 "params":{"version":1,"features":["attach.ready","attach.resume",
   "session.id","session.view"]}}
~~~

`version` is the protocol version, 1 in this document. `features` lists
the extensions the client would like to use ({{features}}). A server that
does not support the version answers with the error `unsupported_version`,
whose data has a `versions` array of those it does support.

The result has these members:

`version`:
: the selected version;

`streams`:
: how many streams may be open at a time on this connection;

`features`:
: every feature the server implements;

`enabled`:
: the extensions of {{features}} now in effect: those the client offered,
  the server implements, and whose requirements are enabled too;

`limits`:
: an object with the largest payload (`frame`), the largest INPUT frame
  (`input`), the writer's window (`inputWindow`, {{input}}) and the
  metadata limits `value`, `keys` and `scope` ({{metadata}}).

A server may add information about itself, such as `os` and `arch`.

If the client sends no `features`, the result has no `enabled` and no
`limits`, errors have no `data` ({{errors}}), and the connection follows
the base protocol. The server MUST NOT send a notification or a new result
member of an extension on such a connection, except for new members in
session records, which a client ignores as described above.

A client MUST NOT use a method or a parameter of an extension listed in
{{features}} that is not in `enabled`. A server that knows the feature
refuses such a request with `not_enabled`. An older server ignores the
parameter and carries out the rest: a close that names a `sessionId` would
then close any session of that name. A client checks `enabled` again on each
new connection, because the server can have been replaced by an older one in
the meantime.

A client MUST NOT assume from `enabled` that every session supports an
extension. A session may have been started by an older version of the
server. Requests for such a session fail with `unsupported_by_session`,
and its record has no `sessionId`.

## Features {#features}

| Feature | Requires | Section |
| --- | --- | --- |
| `attach.ready` | | {{attach}}, {{end}} |
| `attach.resume` | `attach.ready`, `session.id` | {{resume}}, {{input}} |
| `attach.takeover` | `attach.ready`, `session.id` | {{takeover}} |
| `attach.lease` | `attach.ready` | {{lease}} |
| `terminal.replies` | `attach.ready` | {{queries}} |
| `terminal.modes` | `attach.ready` | {{modes}} |
| `session.id` | | {{sessions}} |
| `session.view` | `attach.ready`, `session.id` | {{view}} |
| `session.retain` | | {{retain}} |
| `metadata.v1` | | {{metadata}} |
{: title="Extensions"}

A feature name stands for the behavior described here. An incompatible
change needs a new name.

## Errors {#errors}

The `error` object has the `code` -32000 and a `message` for people, whose
text can change. If the client has sent `features` in `hello`, even an empty
array, the object also has `data`:

`code`:
: a string from {{codes}}, on which a program can decide;

`retriable`:
: true if the same request may succeed later without a change;

`effects`:
: `"none"` if the request changed nothing, `"unknown"` if it may have
  taken effect although it failed.

| Code | Meaning |
| --- | --- |
| `invalid_request` | the request is malformed or not allowed here |
| `unsupported_version` | see {{hello}} |
| `unknown_method` | |
| `not_enabled` | the request needs a feature that is not enabled |
| `unsupported_by_session` | the session is too old for the request |
| `session_not_found` | no session has the name |
| `session_exists` | the name is taken by a live session |
| `session_replaced` | the name now belongs to another session |
| `session_busy` | the session has a writer |
| `unavailable` | the session did not answer |
| `unsupported_modes` | the client's terminal lacks a mode in use |
| `conflict` | a metadata or layout revision is not current |
| `cursor_expired` | the changes since a revision are no longer known |
| `limit_exceeded` | |
| `failed` | anything else |
{: #codes title="Error codes"}

A client treats a code it does not know as `failed`. The loss of the
connection before a response has the same consequence as `"unknown"`: the
client has to look at the state before it repeats a change.

A server that has to close a connection because of the client's error
sends the notification `connection.error` on stream 0 first, with the
members of an `error` object as `params`, if the client has sent `features`.

# Sessions {#sessions}

A session has a name, unique among the live sessions of the server. A name
matches `[A-Za-z0-9][A-Za-z0-9._-]{0,47}`; `logs` is reserved.

A name can be used again after its session has ended. A client that
returns to a name can therefore meet another program, and typing into it
could do harm. With `session.id`, each session also has a `sessionId`: 128
bits from a cryptographically secure random generator, written as 32
lowercase hexadecimal digits. The server creates it together with the
pseudo-terminal, keeps it for the life of the session, and never uses it
for another.

Where a request carries a `sessionId`, the server MUST compare it before
any effect, over the same internal connection the effect uses, and answer
`session_replaced` if it differs. The server MUST NOT fall back to the name.
A `sessionId` identifies a session and grants no access to it.

| Method | Params | Result |
| --- | --- | --- |
| `session.list` | | an array of session records |
| `session.info` | `name` | one record |
| `session.create` | `name`, `argv`, `cwd`?, `retain`?, `graphemeClusters`? | the record |
| `session.close` | `name`, `sessionId`? | `closed`: the name |
| `session.snapshot` | `name` | `text`: screen and history as plain text |
| `session.attach` | see {{attach}} | opens a stream |
| `session.run` | see {{attach}} | creates a session and opens a stream |
| `session.view` | see {{view}} | opens a stream |
{: title="Session methods"}

`argv` is the program and its arguments, passed without a shell. An empty
array means the account's default shell. `cwd` is an absolute path. The
terminal has 24 rows and 80 columns until a client attaches.
`graphemeClusters` tells how the client's emulator places characters
({{restore}}).

A record has `name`, `pid`, `created` (seconds since the Unix epoch),
`cwd`, and the number of attached `clients`, without the viewers. It also has
`sessionId`, `writer` (a boolean), `viewers` (a count) and `exit`
({{retain}}) if the session supports them.

# Attaching {#attach}

A client opens a stream by sending `session.attach`, `session.run` or
`session.view` on a stream ID of its choice. The parameters of
`session.attach` are:

`name`:
: the session;

`size`:
: the size of the client's terminal;

`sessionId`:
: the session the client means. Required with `resume` or `takeover`;

`resume`, `accepted`:
: see {{resume}} and {{input}};

`takeover`:
: see {{takeover}};

`lease`:
: see {{lease}};

`replies`, `terminal`:
: see {{queries}};

`modes`:
: see {{modes}}.

`session.run` takes the parameters of `session.create`, and `size`,
`accepted`, `lease`, `replies` and `terminal` from the list above. It
starts the program after the client is attached, so that the first
output is not lost, and ends the stream with the program. Its restore is
empty: a client whose standard output is a file can store what it gets. The
final END frame carries the exit status as one byte. If the stream ends for
another reason, such as a takeover, END is empty.

The server makes all its checks first. A refused request MUST leave the
writer, the size of the terminal and the program as they were.

Only one writer can be attached. If there is one, the request fails with
`session_busy`, unless it resumes the same writer ({{resume}}) or takes
over ({{takeover}}). An implementation may wait briefly for a writer whose
connection has just closed.

A server MUST bound the output it queues for the writer. When the writer
does not keep up, the server stops reading the program's output, as a slow
terminal would, and nothing is lost. A writer that is gone without a trace
therefore holds the program up until its lease ({{lease}}) ends or another
client takes over.

## The start of the live output

Without `attach.ready` the server sends the restore and the live output
as OUTPUT frames with nothing between them, and the client can type at
once.

With it, the response contains `ready: true` and:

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

All OUTPUT after it is live. `offset` is the position of the first live
byte in the session's output, counted from the start of the session. The
server MUST take the restore and the offset from the same moment: every
byte before the offset is reflected in the restore, and every byte from it
on follows as live output.

The client MUST NOT send INPUT, RESIZE or `session.terminal` on the stream
before `session.ready`. Otherwise keys could be interpreted against a
screen the user has not seen. A server that receives them ends the stream
with the reason `protocol_error`.

If a session cannot do this, because it is too old, the server attaches as
in the base protocol when the request uses no other extension, and the
response has `ready: false`. `accepted` does not count as a use: the
server leaves out the reports. Any other request fails with
`unsupported_by_session`.

## What a restore contains {#restore}

A full restore is written for a terminal in its initial state that has the
size given in the response. A client that has shown anything else in the
emulator resets it first. After the restore, the emulator MUST react to
the next output byte and the next key as if it had received the whole
output of the session, as far as control sequences can bring it there.
This includes:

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

Some emulators have a mode in which they join characters to grapheme
clusters, which changes how many cells such text takes, and they differ in
its default. A client says in `graphemeClusters` when it creates a session
whether its emulator starts with this mode on, and the terminal model of the
session starts the same way. A restore sets the mode even if the program has
not changed it or has printed nothing yet, so that every emulator places
later text as the model does. A full reset (`ESC c`) in the output takes each
emulator back to its own default. The server therefore adds the sequence
that sets the mode of the model right behind every reset. The added bytes
are part of the session's output, and offsets count them.

The restore contains as much scrollback as the server keeps. It MAY leave
out images, the marks by which a shell tells its prompts from the output of
its commands, and the alternate screen while the primary one is shown. Every
run of linked characters names the target of its hyperlink again, so a server
SHOULD limit how much of a restore the targets take, and leave out the
hyperlinks beyond that. It MUST NOT shorten a target.

A restore MUST NOT repeat an action. It contains no bell, clipboard write,
notification or query to which the emulator would reply.

## Resizing

RESIZE from the writer changes the size of the session's terminal. The
server MUST apply it before it passes on the INPUT that follows it on the
stream. A size that the terminal has already changes nothing in it. An
empty RESIZE frame from the server asks the writer to send its size again.
On an attach, the server applies the given size before it makes the
restore.

## Modes the client has to know {#modes}

A program that runs in a session may have switched its terminal to a mode
that the emulator of the next client does not have. The program then gets
keys it cannot read, or takes pasted text for typed commands.

With `terminal.modes`, a client can name in `modes` what its emulator has:

| Name | Mode |
| --- | --- |
| `kitty-keyboard` | the keyboard protocol of {{KEYBOARD}}, with any flag set |
| `modify-other-keys` | xterm's modifyOtherKeys, `CSI > 4 ; level m` |
| `sgr-mouse` | mouse reports in the form of the private mode 1006 |
| `bracketed-paste` | private mode 2004 |
{: title="Modes"}

If the program uses one that is not in the array, the server refuses the
attachment with `unsupported_modes`, and `missing` in the error's data lists
the names. `sgr-mouse` counts as used only while the program receives mouse
reports. The user can still watch the session, or attach without `modes`,
which skips the check. The client's emulator is expected to have the other
modes of {{XTERM}} that a restore contains.

The check covers the moment of the attachment. A server ignores names it
does not know. The parameter has no effect on a session whose program has
ended. If the session is too old for the check, the request fails with
`unsupported_by_session`, and the client can attach without `modes`.

# Returning after a lost connection {#resume}

Each successful attach of a writer starts a new epoch. Its value is in the
response: a number other than 0, drawn from a cryptographically secure
random generator. Whoever knows the epoch can take the writer's place. The
server therefore MUST NOT show it to another client, in a session record or
to a viewer for example, and SHOULD NOT write it to a log.

A client that wants to be able to return keeps the epoch and counts the
bytes of OUTPUT it has passed to its emulator, starting from the offset in
`session.ready`. After the connection is lost it opens a new one and
attaches with

~~~ json
"resume": {"epoch": "10925374816203548017", "outputOffset": "1995"}
~~~

If nobody else has been able to type since that epoch, the client is the
same writer:

* it replaces its former connection, if the server still considers that
  one alive. The network may need minutes to report the loss, and the user
  is already back;
* the response has `sameWriter: true`, and `inputOffset` can be compared
  with the client's own count ({{input}}).

Otherwise `sameWriter` is false, and the session may be busy. A client of
the base protocol counts as somebody else.

The server can answer with `restore: "delta"` if

* it still has all the output from `outputOffset` on;
* the size of the terminal has not changed since then, not even to another
  size and back; and
* the missed output has no query that the server has answered itself, or
  the server answers queries for this writer too ({{queries}}). The
  emulator would otherwise answer it a second time.

The OUTPUT before `session.ready` is then exactly the output the client has
missed, and the client passes it to the emulator without a reset. A bell or
a clipboard write in it takes effect once, later than the program printed
it. In any other case, and whenever the server prefers it, the answer is
`"full"`.

The offset is the state of an emulator, including its position inside an
unfinished control sequence. A client that has reset the emulator, printed
into it or dropped output in any way MUST NOT ask for a delta. The same
applies if the emulator has changed its size since the client asked for its
last full restore, with or without a connection. A smaller screen can lose
text, even if the old size comes back. Output that was on its way during
the change was written for the old size but drawn at the new one, and the
server does not learn of that. A later message such as `session.accepted`
therefore does not make a delta safe again.

Such a client can send an offset the session cannot have reached,
18446744073709551615, to get a full restore and remain the same writer.

If the connection is lost before `session.ready`, the client can count the
bytes of a delta as they arrive and resume in the middle of it. A full
restore that was cut off has to be repeated.

## Input {#input}

With `accepted: true`, the server reports how much of the writer's input
the session's terminal has taken:

~~~ json
{"jsonrpc":"2.0","method":"session.accepted",
 "params":{"offset":"52"}}
~~~

The offset belongs to a counter the session keeps. The attach response has
its value at that moment as `inputOffset`. From there it grows by one for
each INPUT byte of this writer that the terminal takes. These are always
the first bytes the writer has sent, without a gap: if the terminal fails,
the counter stops.

The server holds input the terminal has not taken, up to `inputWindow`
bytes. It MUST NOT drop input silently. If the writer sends more, the
stream ends with the reason `input_overflow`. A client SHOULD stop reading
from its user or its standard input when the window is full.

When a writer is replaced, for any reason, the server discards what it
still holds from that writer, and ignores what arrives later on the old
stream. Thus after a resume with `sameWriter: true` the first
`inputOffset` bytes have reached the terminal, and none of the others will.
The client can send the others again without a duplicate.

The user typed them before the interruption, looking at a screen that may
have changed since. A client SHOULD NOT resend input unless the user has
asked for that behavior, and SHOULD tell the user when input was lost. If
`sameWriter` is false, a client MUST NOT resend.

"Taken by the terminal" says that the operating system accepted the bytes.
The program may not have read them, and may never do so.

# One writer, many viewers

## Takeover {#takeover}

With `takeover: true` and a `sessionId`, the request succeeds even if there
is a writer. The former writer's stream ends with the reason `superseded`.
From the moment the server accepts the new writer, no input and no size of
the former one takes effect, even if it was sent before. A client SHOULD
take over only on the user's request, and SHOULD NOT reattach by itself
after `superseded`, since two such clients would replace each other
forever.

## Leases {#lease}

A connection can stop working without either side noticing. With `lease`,
a number of seconds from 5 to 3600, the server ends the stream with the
reason `lease_expired` when it has received no frame on the whole
connection for that time. Other clients can attach again.

A client with nothing to send calls `connection.ping` on stream 0, which
has an empty result, well before the lease runs out. A third of the lease
is a good interval. If nothing at all arrives for some time after a ping,
the client need not wait for the end of the lease: it can take the
connection for lost and return on a new one ({{resume}}).

## Viewing {#view}

`session.view` takes a `name` and a `sessionId`. The response and the start
of the output are the same as for an attach, always with a full restore,
except that the response says nothing about the writer: it has no `epoch`,
`sameWriter` or `inputOffset`. A viewer has no effect on the session: the
server MUST NOT change the size of the terminal for a viewer, choose it as
the writer, wait for it, or count it where the presence of a writer matters.

The size in the response can differ from the viewer's window. The viewer
sets its emulator to that size and scales or scrolls it. An emulator that
has had another size in between no longer shows the screen of the session
({{resume}}). A viewer then sends END and opens another stream, which starts
with a full restore.

When the size changes, or when a viewer has fallen too far behind, the
server starts it over with

~~~ json
{"jsonrpc":"2.0","method":"session.restore",
 "params":{"restore":"full","rows":30,"columns":100}}
~~~

followed by a restore and `session.ready`, as after an attach. The viewer
resets its emulator when it receives this. A server MUST bound the output
it queues for a viewer, and slow viewers MUST NOT slow down the program. A
viewer that is behind when the program ends is started over once more
before `session.end`, so that it does not miss the last screen.

A viewer may send END. INPUT, RESIZE and `session.terminal` from it end
the stream with `protocol_error`.

# Terminal queries {#queries}

Programs ask the terminal questions by printing control sequences
{{ECMA48}} {{XTERM}}, for example for the cursor position, the background
color or the kind of terminal. The answer arrives as typed input. With
sessions that outlive their clients, and with several clients on one
session, such a query could get no answer, or several. Programs then wait,
or read the second answer as keys.

Every query gets one answer, from one place:

* while no writer is attached, the server answers from its terminal model;
* while a writer is attached with `replies: "client"`, which is the default,
  the writer's emulator answers;
* while a writer is attached with `replies: "session"`, the server answers,
  and the writer's emulator MUST NOT;
* viewers never answer.

The first choice suits a client that passes the output to a terminal it
does not control. The second avoids a round trip and gives the same
answers after a reconnection.

A writer that lets the server answer describes its terminal in `terminal`,
when attaching or later with the request `session.terminal` on the stream:

~~~ json
{"terminal":{"name":"Example 1.0","foreground":"d0d0d0",
  "background":"102030","cursor":"ffffff","dark":true,
  "palette":{"1":"cc0000"}}}
~~~

Every member is optional. Colors are six hexadecimal digits. The values
are defaults: a color the program has set takes precedence, and when the
program resets it the default applies again. What is left out keeps its
last value.

The server puts these values into the program's input, so it MUST check
them. The name can have up to 64 characters, letters, digits, spaces and
`._-()/+`. The server answers a request with any other value with
`invalid_request`.

# The end of a stream {#end}

Without `attach.ready`, a stream ends with an END frame, and the client
cannot tell a detach from the end of the program or a failure. With it,
the server sends the notification `session.end` right before END:

~~~ json
{"jsonrpc":"2.0","method":"session.end",
 "params":{"reason":"exited","code":3}}
~~~

| Reason | Meaning |
| --- | --- |
| `exited` | the program exited with the status in `code` |
| `signaled` | the signal in `signal` ended the program |
| `closed` | a client closed the session |
| `superseded` | another writer has replaced this one |
| `detached` | the client left |
| `lease_expired` | see {{lease}} |
| `input_overflow` | see {{input}} |
| `protocol_error` | the client sent a frame the stream does not allow |
| `service_interruption` | the process that keeps the session was stopped or does not respond |
| `unknown` | none of these is certain |
{: title="End reasons"}

After `exited` and `signaled` the session is gone or retained
({{retain}}). After `closed` it is gone. After the others the program may
still be running. A connection that ends without `session.end` says nothing
about the program.

The client detaches by sending an empty END. It ignores what still arrives
on the stream until the server's END.

## Retained sessions {#retain}

A program can end while nobody is attached, and its result would be lost.
`session.create` therefore accepts

~~~ json
"retain": {"seconds": 3600, "screen": true}
~~~

After the program ends, the session stays for that time. Its record has
an `exit` object with `code` or `signal`, which is null while the program
runs. With `screen`, `session.view` and `session.snapshot` also show the
last screen. A stream opened on a retained session ends right after
`session.ready`, with the reason of the program's end. Closing the session
removes it at once.

`screen` is false by default because the last screen can contain secrets
that the user expects to disappear with the program. Without it the server
forgets the screen and the stored output as soon as the program ends, and
every restore is empty.

# Metadata {#metadata}

Clients often know something about a session that is of use to the others:
a title given by the user, a color, the project it belongs to. With
`metadata.v1`, the server keeps such values. It does not interpret them.

The `scope` of a value is the string `"server"` or an object with the `name`
and `sessionId` of a session. The key is `domain/name`. The domain is a DNS
name with at least one dot that belongs to whoever defines the key. A key
consists of lowercase letters, digits, `.`, `_`, `-` and `/`, up to 128
bytes. The value is a sequence of bytes, written in base64 with padding
(Section 4 of {{RFC4648}}), with a media `type`.

All these methods are called on stream 0.

| Method | Params | Result |
| --- | --- | --- |
| `metadata.get` | `scope`, `keys` | `revision`, `entries` |
| `metadata.list` | `scope`, `prefix`?, `after`?, `limit`?, `values`? | `revision`, `entries`, `next` |
| `metadata.apply` | `scope`, `changes` | `revision` |
| `metadata.watch` | `scope`, `prefix`?, `since` | `watch`, `revision`, `changes` |
| `metadata.unwatch` | `watch` | `stopped` |
{: title="Metadata methods"}

A scope has a revision, which grows with every `metadata.apply`. An entry
has a `key`, the `revision` that last changed it, a `type`, and the `value`
in the result of `metadata.get` and, if `values` is true, of
`metadata.list`. If `next` is not null, more entries follow it: the client
repeats the request with that key as `after`.

Each member of `changes` has a `key` and a `base`. The base is the revision
of the entry it replaces, or null if there must be none yet. A change with
`delete: true` removes the entry, any other sets `value` and `type`. The
server applies all changes or none. If a base does not match, the error is
`conflict`, with the present revisions in `current`:

~~~ json
"data": {"code":"conflict","retriable":false,"effects":"none",
         "current":[{"key":"example.org/title","revision":"7"}]}
~~~

A revision MUST NOT be used again, not even after the entry was deleted,
so a client that has seen an old value cannot overwrite a new one by
accident. The server MUST store the change durably before it answers.

`metadata.watch` returns what has changed after the revision `since`, and
from then on the server sends `metadata.changed` notifications on stream 0.
They have the number of the `watch`, a `revision`, and `changes`: entries
without values, or with `deleted: true`. The server may join several
changes into one notification. No change is left out: a client that has
seen a revision, here or in the result of `metadata.list`, can use it as
`since` on another connection. A server need not remember deletions
forever. If it cannot tell what has changed, the error is `cursor_expired`,
as the response or as the `error` of a last `metadata.changed`, and the
client lists the entries again. After its response to `metadata.unwatch`
the server sends nothing more for that watch.

The values of a session outlive it for a time the server chooses, so that
a failed check does not destroy them, and are then deleted.

# Shared layout {#layout}

A user arranges sessions into windows, tabs and splits, and groups the tabs
into workspaces. A server that lists `layout.v1` in `features` keeps this
arrangement as one document, so that the user finds it again on another
computer. The feature belongs to the base protocol: a client uses it
without offering it, and it does not appear in `enabled`.

The methods are called on stream 0:

| Method | Params | Result |
| --- | --- | --- |
| `layout.get` | | `revision`, `layout` |
| `layout.set` | `base`, `layout` | `revision` |
{: title="Layout methods"}

Before the first `layout.set` the revision is 0 and the layout is null.
`layout.set` replaces the whole document if `base` is the present revision,
and increases the revision by one. Both `base` and `revision` are unsigned
JSON integers here. If `base` is not current, the error is `conflict`, and the
client reads the layout again before it decides what to write. The server
MUST store the document durably before it answers. The server does not
announce a change: a client reads the layout when it connects.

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

A window has its `frame` (x, y, width and height), the index `selectedTab`,
and at least one entry in `tabs`; `key` is true for the window that had the
keyboard. A tab has an `id`, the tree `root`, `panes` and `tiled`, and may
have a `title`, a `color` and the pane in `focus`. The ids of tabs and of
panes are unique in the document.

A node of the tree is a `view`, which shows a session in a pane, or a
`split` with a `left` and a `right` node. The `direction` of a split is
`horizontal` if they are side by side and `vertical` if `left` is above
`right`. The `ratio` is the share of `left`, between 0 and 1, both
excluded. A view has the `id` of its pane and the name of the `session`. It
may have a `title`, and the `pid` and `created` of the session record
({{sessions}}), by which a client recognizes that the name now stands for
another session. A session appears in a layout once at most.

Every pane of the tree has an entry in `panes`: its rectangle `rect` within
the tab, its `zOrder`, its `mode` (`normal`, `maximized` or `minimized`) and
the `restoreMode` (`normal` or `maximized`) to which it returns from
`minimized`. The panes listed in `tiled` take their
places from the tree and the others float. Coordinates are in units of the
client's desktop. A client with a smaller screen scales them, and leaves the
stored values as they are.

`workspaces` and `activeWorkspace` are optional. A workspace has an `id`, a
`name` and the ids of its `tabs` in order. It may have a `color` and an
`icon`, whose values the client defines, and the `selected` tab, which is
one of `tabs`. A workspace whose selected tab belongs to another server has
no `selected`.

A workspace, a tab and a view can have an `appearance`: an object with the
colors and the font the user chose for it. All its members are optional.

`theme`:
: the name of a theme;

`foreground`, `background`, `cursor`, `selection`:
: colors as six hexadecimal digits;

`palette`:
: an object that maps color numbers from 0 to 255 to colors;

`fontFamily`, `fontSize`:
: the name of a font, and its size in points as a number.

What is left out comes from the tab for a view, from the workspace for a tab,
and in the end from the client's own settings. Themes and fonts are installed
on the client's computer, and another one may not have them. A client that
stores a `theme` SHOULD therefore store its colors too. A client that does
not find the theme or the font uses the other members.

The server checks the structure and refuses a document of more than 786432
bytes, 64 windows, 256 tabs, 1024 panes or 64 levels of splits. It stores
members it does not know, and a client SHOULD keep them when it changes the
document.

A layout only describes sessions. Writing it starts or ends none, and a
session it names may be gone. A client that uses several servers writes to
each one only the panes whose sessions run there.

# Compatibility

The frame header has a version digit, and `hello` has a version. An
incompatible change of either needs a new version. All extensions in this
document were added without changing the exchange of a connection that
does not ask for them.

A session often runs longer than the server that created it, for instance
when the server is updated. An implementation with separate processes for
sessions has to negotiate with each of them. `unsupported_by_session` and
`ready: false` tell the client about the outcome.

# Security considerations {#security}

An open connection is equal to a shell of the account. It allows the client
to run programs, read the screens of all sessions and type into them.
Implementations MUST NOT accept connections from a network without a
transport that authenticates and encrypts. A local socket MUST be
accessible to its own user only.

The roles of writer and viewer, the `sessionId` and the epoch prevent
accidents between clients of the same user. They are no protection against
that user's programs, which can attach as a writer at any time. To give
another person a view of a session, a separate service with its own
authentication is needed.

Output comes from programs that may show data from anywhere. Clients have
to treat it as untrusted. An emulator SHOULD restrict sequences that write
to the clipboard, open files or produce input, as it does for local
programs. This holds for the output in a restore too, although a restore is
generated by the server: it contains text and titles that programs chose.

Whatever the server puts into the terminal as an answer to a query is read
by the program as if typed. An unchecked name or color from a client, or a
title sent back on a query, could make a shell run a command. Therefore
{{queries}} restricts the values, and servers SHOULD NOT answer queries that
return text chosen by programs, such as the window title.

Input that is sent again can execute a command twice or in the wrong place.
The offsets of {{input}} rule out the first. The `sessionId` and
`sameWriter` rule out typing into another program or after another writer.
None of them can tell whether the user still wants the input, which is the
reason for the default in that section.

A client can use up the server's resources with sessions, streams, watches,
stored values and unread output. A server needs a limit for each of them.
The limits of the streams and of metadata are part of the protocol.

Metadata and the layout are readable by every client of the account and are
stored on disk. They are unsuitable for passwords and keys. A client MUST NOT
execute a value or use it as a path or a command without the user's consent,
since any program of the account can set it. The same applies to retained
screens, which is why they are kept only on request.

The security considerations of SSH {{RFC4251}} apply where it is the
transport.

# IANA considerations

This document has no IANA actions.

--- back

# Example {#example}

This is an exchange with the implementation described in {{status}}. `C`
marks what the client sends, `S` what the server sends, followed by the
stream ID and the frame kind. Long results are shortened with `...`. The
session runs a shell script that prints each line it reads in angle
brackets.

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

The input offset 8 tells the client that "two" had arrived before the
connection was lost.

# Implementation status {#status}

This section records the status of known implementations at the time of
writing, following {{RFC7942}}. It is to be removed before publication as
an RFC.

tako-core {{TAKOCORE}} has a server, a command line client and a Rust
library, and a client library in Swift, under the MIT license. They
implement everything this document describes, on Linux and macOS. The
repository contains test vectors for the framing and tests that run the
extensions against real pseudo-terminals.

The Tako terminal emulator runs its local and remote terminals on this
server. Since version 0.4.0 it returns to a session after a lost connection,
lets the user watch a session or take it over, and keeps the `appearance` of
workspaces, tabs and panes in the shared layout. It does not use metadata
and retained sessions yet.

No independent implementation is known.
