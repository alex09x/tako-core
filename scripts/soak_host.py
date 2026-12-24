# tako-core — remote terminal sessions
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT
"""This computer as a host for `soak-remote.py`: an sshd of its own on the loopback
device, a server of its own behind it, and the processes on the way there."""
import collections
import contextlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parent.parent
# The name is an address, so that ssh cannot find another computer behind it.
NAME = "127.0.0.1"
SSH = """Host {name}
HostName {name}
IdentityFile {root}/user
IdentitiesOnly yes
IdentityAgent none
UserKnownHostsFile {root}/known
"""
SSHD = """ListenAddress {name}
Port {port}
HostKey {root}/host
PidFile none
AuthorizedKeysFile {root}/user.pub
ForceCommand {root}/command
MaxStartups 100
StrictModes no
UsePAM no
PasswordAuthentication no
KbdInteractiveAuthentication no
"""

# There is no network until the time in that file.
WRAPPER = """#!/bin/sh
: > {root}/used
if [ $(date +%s) -lt $(cat {root}/down) ]; then echo "ssh: Network is unreachable" >&2; exit 255; fi
exec /usr/bin/ssh -F {root}/ssh.conf "$@"
"""

Process = collections.namedtuple("Process", "pid parent start command")


def run(*command, **more):
    return subprocess.run([str(part) for part in command], capture_output=True, text=True, timeout=60, **more)


def until(what, limit):
    end = time.time() + limit
    while not what():
        if time.time() > end:
            return False
        time.sleep(0.02)
    return True


def processes():
    rows = run("ps", "-axo", "pid=,ppid=,lstart=,args=", env={**os.environ, "LC_ALL": "C"}).stdout.splitlines()
    fields = [row.split(None, 7) for row in rows]
    return [Process(int(row[0]), int(row[1]), " ".join(row[2:7]), row[7]) for row in fields if len(row) == 8]


def below(rows, top):
    own = [process for process in rows if process.parent == top]
    return own + [other for process in own for other in below(rows, process.pid)]


def child(rows, process):
    """Whether this child of the test is there, and not another one with its number."""
    return any((row.pid, row.start, row.parent) == (process.pid, process.start, os.getpid()) for row in rows)


def there(process):
    """Whether it is still this one. Its number can have gone to another, but numbers
    are given out in turn: none comes back between this look and a signal."""
    return any((row.pid, row.start) == (process.pid, process.start) for row in processes())


def send(process, sig):
    if there(process):
        with contextlib.suppress(ProcessLookupError):
            os.kill(process.pid, sig)


class Host:
    def __init__(self, port):
        self.root = Path(tempfile.mkdtemp(prefix="tako-soak.", dir="/tmp"))
        self.port, self.sshd, self.server = port, None, None
        self.lock, self.stops, self.timers = threading.Lock(), collections.Counter(), []
        self.clients, self.sessions, self.asleep = [], [], {}

    def __enter__(self):
        try:
            self.start()
        except BaseException:
            self.close()
            raise
        return self

    def __exit__(self, *_):
        self.close()

    def start(self):
        for name in ("far/.local/bin", "far/run", "near/run"):
            (self.root / name).mkdir(mode=0o700, parents=True)
        self.tako = self.root / "far/.local/bin/tako"
        shutil.copy(ROOT / "remote/target/debug/tako-server", self.tako)
        shutil.copy(ROOT / "target/debug/tako-session", self.tako.with_name("tako-session"))
        for key in ("host", "user"):
            run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", self.root / key, check=True)
        env = {name: os.environ[name] for name in ("PATH", "USER", "LOGNAME", "LANG", "SHELL") if name in os.environ}
        far = {"HOME": f"{self.root}/far", "TAKO_SERVER_DIR": f"{self.root}/far/run", "HISTFILE": "/dev/null"}
        near = {"HOME": f"{self.root}/near", "TAKO_SERVER_DIR": f"{self.root}/near/run", "TERM": "xterm-256color",
                "TAKO_TEST_SSH": f"{self.root}/ssh", "TAKO_REMOTE_BATCH": "1", "TAKO_REMOTE_PORT": str(self.port)}
        self.far, self.near = {**env, **far}, {**env, **near}
        inside = " ".join(f"{name}='{value}'" for name, value in far.items())
        self.write("command", f'#!/bin/sh\nexec env {inside} sh -c "$SSH_ORIGINAL_COMMAND"\n')
        self.write("down", "0")
        self.write("ssh", WRAPPER.format(root=self.root))
        key = " ".join((self.root / "host.pub").read_text().split()[:2])
        self.write("known", f"[{NAME}]:{self.port} {key}\n")
        self.write("ssh.conf", SSH.format(root=self.root, name=NAME))
        self.write("sshd.conf", SSHD.format(root=self.root, name=NAME, port=self.port))
        self.write("sshd.log", "")
        log = ["-E", str(self.root / "sshd.log")]
        self.sshd = subprocess.Popen(["/usr/sbin/sshd", "-D", "-f", str(self.root / "sshd.conf"), *log])
        until(lambda: self.listens() or self.sshd.poll() is not None, 10)
        assert self.listens(), (self.root / "sshd.log").read_text()
        self.serve()
        # A release starts the real ssh with the user's own settings.
        run(self.tako, "--json", "remote", "list", NAME, env=self.near)
        assert (self.root / "used").exists(), "tako-server is no debug build: it does not take TAKO_TEST_SSH"

    def serve(self):
        """Starts the server if it does not run."""
        pid = self.does("server", "start")["pid"]
        self.server = next(process for process in processes() if process.pid == pid)
        assert self.server.command.startswith(str(self.tako)), self.server

    def listens(self):
        """The port can belong to somebody else, who would answer as well."""
        return f"Server listening on {NAME} port {self.port}." in (self.root / "sshd.log").read_text()

    def write(self, name, text):
        """The file is there as a whole or not at all: others read it meanwhile."""
        new = self.root / f"{name}.new"
        new.write_text(text)
        new.chmod(0o700)
        return new.replace(self.root / name)

    def does(self, *arguments):
        """Runs `tako` on the other side."""
        done = run(self.tako, "--json", *arguments, env=self.far)
        answer = json.loads(done.stdout or done.stderr)
        assert answer["ok"], answer
        return answer["result"]

    def session(self, name, *program):
        self.does("session", "create", name, "--", *program)
        pids = [session["pid"] for session in self.does("session", "list") if session["name"] == name]
        self.sessions += [process for process in processes() if process.pid in pids]

    def links(self, rows=None):
        """Each connection of the sshd, with everything below it. The number of the sshd
        is its own even if it has ended, because nobody has waited for it yet."""
        rows = rows or processes()
        return [[top, *below(rows, top.pid)] for top in rows if self.sshd and top.parent == self.sshd.pid]

    def carriers(self, rows, client):
        """The ssh of a client that is still there."""
        wrapped = f"-F {self.root}/ssh.conf"
        ours = [row for row in rows if row.parent == client.pid and wrapped in row.command]
        return ours if child(rows, client) else []

    def cut(self, seconds):
        """No new connection for some time. A client that has seen the last cut may
        still need its fifth and last try, and is spared."""
        now = int(time.time())
        if now < int((self.root / "down").read_text()) + 35:
            return False
        self.write("down", str(now + seconds))
        return True

    def keep(self):
        """Saves what the clients have shown and the programs have got."""
        there = Path(tempfile.mkdtemp(prefix="tako-soak-wrong.", dir="/tmp"))
        for n, client in enumerate(self.clients):
            (there / f"{n}-{'-'.join(client.arguments[1:4:2])}").write_bytes(client.output)
        for name in ("again", "once", "one", "last", "sshd.log"):
            if (self.root / name).exists():
                shutil.copy(self.root / name, there)
        return there

    def stop(self, victims, seconds):
        """One that is stopped again in this time goes on after the last stop."""
        with self.lock:
            for victim in victims:
                self.stops[victim] += 1
                self.asleep[victim.pid] = max(self.asleep.get(victim.pid, 0), time.time() + seconds + 0.5)
                send(victim, signal.SIGSTOP)
        self.timers.append(threading.Timer(seconds, self.go_on, [victims]))
        self.timers[-1].start()

    def awake(self, pid, since):
        """Whether no stop has touched that time."""
        return self.asleep.get(pid, 0) < since

    def go_on(self, victims):
        with self.lock:
            for victim in victims:
                self.stops[victim] -= 1
                if not self.stops[victim]:
                    send(victim, signal.SIGCONT)

    def close(self):
        for timer in self.timers:
            timer.cancel()
        try:
            for victim in self.stops:
                send(victim, signal.SIGCONT)
            for client in self.clients:
                client.close()
            if self.server:
                # It can have crashed, and its sessions go on without it.
                self.serve()
                for session in self.does("session", "list"):
                    self.does("session", "close", session["name"])
                self.does("server", "stop")
                until(lambda: not any(there(process) for process in self.sessions), 10)
        finally:
            links = [process for link in self.links() for process in link]
            for process in [*links, *self.sessions, *[self.server] * bool(self.server)]:
                send(process, signal.SIGKILL)
            if self.sshd:
                self.sshd.kill()
                self.sshd.wait()
            shutil.rmtree(self.root, ignore_errors=True)
