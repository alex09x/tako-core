#!/usr/bin/env python3
# tako-core — remote terminal sessions
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT
"""Remote sessions over real ssh whose connections break and freeze at random.

    scripts/soak-remote.py [--seconds 60] [--seed N] [--resize | --takeover]

Starts an sshd of its own on the loopback device, with keys and directories that
are gone afterwards. A session prints numbers to a client and a viewer, two more
answer the lines that are typed into them. Every few seconds a process on the way
is killed or stopped for a while, or there is no network. No number may be missing
without a whole new screen. No line may arrive twice, or after a missing one of the
same text. With --resend a text may be lost only if it was begun after the client
had told of the break. --takeover passes one session from client to client instead.

Build both programs before, not as a release: `mitts build -p tako-session`, and
`mitts build -p tako-server` in remote/.
"""
import argparse
import collections
import fcntl
import os
import pty
import random
import re
import select
import signal
import struct
import sys
import termios
import threading
import time
import traceback

import soak_checks
from soak_host import NAME, Host, child, processes, send, until

COUNTER = """import os, random, sys, time
dice, n, (last, stop) = random.Random(1), 0, sys.argv[1:]
while not os.path.exists(stop):
    count = dice.choice([1, 3, 20, 200, 2000])
    data = b"".join(b"n%07d\\n" % i for i in range(n, n + count))
    n += count
    while data:
        data = data[os.write(1, data):]
    time.sleep(dice.choice([0, 0.002, 0.02, 0.2]))
open(last, "w").write(str(n - 1))
time.sleep(600)
"""
ANSWERS = 'stty -echo; while read -r line; do echo "$line" >> "$1"; echo "<$line>"; done\n'
# How often each kind comes, and how long it lasts.
FAULTS = {"kill ssh": 4, "stop ssh": 2, "stop sshd": 2, "kill sshd": 1, "kill bridge": 1, "stop server": 1,
          "stop client": 1, "cut network": 2}
TIMES = {"ssh": [0.5, 3, 9, 14, 25], "sshd": [0.5, 3, 9, 14, 40], "server": [0.2, 1, 4], "client": [0.2, 2, 7, 18],
         "network": [2, 5, 10]}


class Terminal:
    """`tako` with arguments in a terminal of its own, and everything it has shown."""

    def __init__(self, host, *arguments):
        self.host, self.arguments, self.output, self.code = host, arguments, bytearray(), None
        self.lock = threading.Lock()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
            os.execve(host.tako, [str(host.tako), *arguments], host.near)
        self.process = next(process for process in processes() if process.pid == self.pid)
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()
        host.clients.append(self)

    def read(self):
        while True:
            select.select([self.fd], [], [])
            with self.lock:
                try:
                    data = os.read(self.fd, 1 << 16)
                except OSError:
                    data = b""
                seen = max(0, len(self.output) - 20)
                self.output += data
            if not data:
                break
            # A viewer asks its terminal for the size of the session.
            for size in re.finditer(rb"\x1b\[8;(\d+);(\d+)t", self.output[seen:]) if "view" in self.arguments else ():
                self.resize(int(size[1]), int(size[2]))
        self.code = os.waitstatus_to_exitcode(os.waitpid(self.pid, 0)[1])

    def shown(self):
        """How much the client has shown by now, also what nobody has read yet."""
        while self.code is None:
            with self.lock:
                if not select.select([self.fd], [], [], 0)[0]:
                    break
            time.sleep(0.0001)
        return len(self.output)

    def close(self):
        if child(processes(), self.process):
            send(self.process, signal.SIGKILL)
        self.reader.join(10)

    def resize(self, rows, columns):
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))

    def type(self, text):
        """Waits while the client is stopped and its keyboard is full."""
        rest = text.encode()
        while rest and self.code is None:
            rest = rest[os.write(self.fd, rest):]

    def last_line(self):
        return soak_checks.plain(bytes(self.output[-4000:])).strip().split(b"\n")[-1].decode(errors="replace")[-100:]


class Typist(threading.Thread):
    """Types or pastes one text after the other. Each line has the next number."""

    def __init__(self, terminal, seed):
        super().__init__(daemon=True)
        self.terminal, self.dice, self.ended = terminal, random.Random(seed), threading.Event()
        # Each line with its text, and how much the client had shown when that began.
        self.typed, self.texts, self.begun, self.last = [], 0, terminal.shown(), 0
        self.start()

    def run(self):
        while not self.ended.is_set():
            pace = self.dice.choice([0, 0.01, 0.03])
            for _ in range(self.dice.choice([1, 5, 20, 200])):
                self.line()
                # After a longer gap nobody knows whether it is one text for the client.
                if self.ended.wait(pace) or time.time() - self.last > 0.06:
                    break
            self.rest()
            self.begun = self.terminal.shown()

    def rest(self):
        """A gap ends a text, but only for a client that runs."""
        while not self.ended.is_set():
            start = time.time()
            self.ended.wait(0.3)
            if self.terminal.host.awake(self.terminal.pid, start):
                break
        self.texts += 1

    def line(self):
        self.typed.append((self.texts, self.begun))
        self.terminal.type(f"line {len(self.typed) - 1}\n")
        self.last = time.time()


class Soak:
    def __init__(self, host, seconds, dice):
        self.host, self.seconds, self.dice = host, seconds, dice
        self.faults, self.wrong = collections.Counter(), []

    def breaks(self, clients, kinds=FAULTS):
        kind = self.dice.choices(list(kinds), kinds.values())[0]
        verb, what = kind.split()
        client = self.dice.choice(clients).process
        rows = processes()
        link = self.dice.choice(self.host.links(rows) or [[]])
        victims = {
            "network": [p for each in clients for p in self.host.carriers(rows, each.process)],
            "ssh": self.host.carriers(rows, client)[:1],
            "sshd": [p for p in link if p.command.startswith("sshd")],
            "bridge": [p for p in link if p.command.startswith(str(self.host.tako))][:1],
            "server": [self.host.server],
            "client": [client] * child(rows, client),
        }[what]
        if verb == "cut" and not self.host.cut(self.dice.choice(TIMES[what])):
            return
        self.faults[kind] += bool(victims)
        if verb == "stop":
            return self.host.stop(victims, self.dice.choice(TIMES[what]))
        for victim in victims:
            send(victim, signal.SIGKILL)

    def check(self, right, text):
        print(("ok     " if right else "WRONG  ") + text)
        if not right:
            self.wrong.append(text)

    def read(self, name):
        log = self.host.root / name
        return log.read_text().splitlines() if log.exists() else []

    def connections(self, resize):
        """Many clients, each of another kind."""
        host, dice = self.host, self.dice
        last, stop = host.root / "last", host.root / "stop"
        host.session("count", sys.executable, host.write("count.py", COUNTER), last, stop)
        script = host.write("answers", ANSWERS)
        for name in ("again", "once"):
            host.session(name, "/bin/sh", script, host.root / name)
        count = Terminal(host, "remote", "attach", NAME, "count", "--reconnect")
        watch = Terminal(host, "remote", "view", NAME, "count")
        again = Terminal(host, "remote", "attach", NAME, "again", "--reconnect", "--resend")
        once = Terminal(host, "remote", "attach", NAME, "once", "--reconnect")
        clients = [count, watch, again, once]
        time.sleep(3)
        typists = [Typist(again, dice.random()), Typist(once, dice.random())]
        end = time.time() + self.seconds
        while time.time() < end and all(client.code is None for client in clients):
            self.breaks(clients)
            for _ in range(dice.choice([1, 5, 10, 20, 40, 80])):
                time.sleep(0.1)
                if resize and dice.random() < 0.03:
                    count.resize(dice.randint(5, 60), dice.randint(20, 150))
        for timer in host.timers:
            timer.join()
        for typist in typists:
            typist.ended.set()
            # A client that is gone does not read what is typed.
            typist.join(10)
        # The client waits up to 16 seconds for its next try.
        time.sleep(35)
        shown = [client.last_line() for client in clients]
        reads = not any(typist.is_alive() for typist in typists)
        self.check(reads and all(client.code is None for client in clients), f"every client goes on: {shown}")
        if self.wrong:
            return
        for typist in typists:
            typist.line()
        stop.touch()
        until(last.exists, 10)
        time.sleep(3)
        for name, client in (("client", count), ("viewer", watch)):
            right, text = soak_checks.numbers(bytes(client.output), int(last.read_text()))
            self.check(right, f"{name}: {text}")
        for name, typist in (("again", typists[0]), ("once", typists[1])):
            output = bytes(typist.terminal.output)
            right, text = soak_checks.lines(output, typist.typed, self.read(name), name == "again")
            self.check(right, f"{'with' if name == 'again' else 'without'} --resend: {text}")

    def takeovers(self):
        """The last client has the session, and nothing of the others comes after it."""
        host, dice = self.host, self.dice
        host.session("one", "/bin/sh", host.write("answers", ANSWERS), host.root / "one")
        join = ("remote", "attach", NAME, "one", "--reconnect", *["--resend"] * dice.randint(0, 1))
        client, owner, safe, ends, count = Terminal(host, *join), [], [], collections.Counter(), 1
        until(lambda: b"\x1b[!p" in client.output, 10)
        end = time.time() + self.seconds
        while time.time() < end and not self.wrong:
            typed = range(len(owner), len(owner) + dice.randint(1, 12))
            for line in typed:
                client.type(f"line {line}\n")
                owner.append(count - 1)
                time.sleep(dice.choice([0, 0.01, 0.05]))
            if dice.random() < 0.6:
                self.breaks([client], {"kill ssh": 1, "stop ssh": 1, "stop sshd": 1})
                time.sleep(dice.choice([0, 0.3, 1.2, 4]))
            else:
                # This connection is younger than every fault so far.
                safe += typed
                answer = f"<line {typed[-1]}>".encode()
                self.check(until(lambda: answer in client.output, 10), f"client {count - 1} has its answers")
            after = Terminal(host, *join, "--takeover")
            after.type(f"mark {count}\n")
            mark = f"<mark {count}>".encode()
            if not until(lambda: mark in after.output or after.code is not None, 30) or after.code is not None:
                self.check(False, f"client {count} has not got the session: {after.last_line()!r}")
            elif not until(lambda: client.code is not None, 60):
                self.check(False, f"client {count - 1} goes on: {client.last_line()!r}")
            ends[client.last_line()] += 1
            if client.code is not None:
                os.close(client.fd)
            client, count = after, count + 1
        client.type("the end\n")
        self.check(until(lambda: b"<the end>" in client.output, 20), f"{count} clients: " + str(dict(ends)))
        session = host.does("session", "list")[0]
        self.check(session["clients"] == 1 and session["writer"], "the last client is alone")
        self.check(*soak_checks.takeovers(self.read("one"), owner, safe))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--seed", type=int, default=os.getpid())
    kinds = parser.add_mutually_exclusive_group()
    kinds.add_argument("--resize", action="store_true", help="the terminal of the client changes its size as well")
    kinds.add_argument("--takeover", action="store_true", help="clients take one session from each other")
    options = parser.parse_args()
    print("seed", options.seed, flush=True)
    with Host(20000 + options.seed % 10000) as host:
        soak = Soak(host, options.seconds, random.Random(options.seed))
        try:
            soak.takeovers() if options.takeover else soak.connections(options.resize)
        except Exception:
            traceback.print_exc()
            soak.check(False, "the test went on to its end")
        if soak.wrong:
            print("what the clients have shown and the programs have got is in", host.keep())
    print(f"{sum(soak.faults.values())} faults: " + ", ".join(f"{n} x {kind}" for kind, n in soak.faults.items()))
    sys.exit(bool(soak.wrong))


if __name__ == "__main__":
    main()
