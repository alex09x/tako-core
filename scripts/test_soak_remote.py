# tako-core — remote terminal sessions
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT
"""The checks of `soak-remote.py`, and whom its host sends a signal."""
import os
import signal
from types import SimpleNamespace
import unittest
from unittest import mock

from soak_checks import TOLD, lines, numbers, takeovers
import soak_host
from soak_host import Process

FIRST, NEXT = b"\x1b[!p\x1b[2J", b"\x1bc"


def count(*all):
    return b"".join(b"n%07d\r\n" % n for n in all)


class Numbers(unittest.TestCase):
    def test_every_screen_goes_on_without_a_gap(self):
        for right, output, last in [
            (True, FIRST + count(0, 1, 2), 2),
            # A new screen goes back, or cannot go back far enough.
            (True, FIRST + count(0, 1, 2) + NEXT + count(1, 2, 3), 3),
            (True, FIRST + count(0, 1) + NEXT + count(7, 8), 8),
            (True, FIRST + count(9_999_999, 10_000_000), 10_000_000),
            (False, FIRST + count(0, 1, 3), 3),
            (False, FIRST + count(0, 1, 1, 2), 2),
            (False, FIRST + count(0, 1) + NEXT + count(1, 3), 3),
            # The last row is missing, or the whole last picture.
            (False, FIRST + count(0, 1), 2),
            (False, FIRST + count(0, 1, 2) + NEXT, 2),
            (False, b"", 0),
        ]:
            with self.subTest(output=output):
                self.assertEqual(numbers(output, last)[0], right)

    def test_a_screen_can_end_in_the_middle_of_a_line(self):
        half = b"\x1b[0mn00429\x1b[0m\x1b[24;6H\x1b[0m9\x1b[0m\x1b[?2027h91\r\n"
        self.assertTrue(numbers(FIRST + count(42989, 42990) + half + count(42992), 42992)[0])
        # The carriage return was on the screen, and the line feed follows.
        whole = b"\x1b[0mn0042991\x1b[0m\x1b[24;1H\x1b[0m\x1b[?2027h\n"
        self.assertTrue(numbers(FIRST + count(42989, 42990) + whole + count(42992), 42992)[0])
        self.assertFalse(numbers(FIRST + count(42989) + whole + count(42992), 42992)[0])


class Lines(unittest.TestCase):
    def check(self, output, typed, got, resend=True):
        return lines(output, typed, [f"line {n}" if isinstance(n, int) else n for n in got], resend)[0]

    def test_a_text_is_lost_only_after_the_word(self):
        before, after = FIRST + b"<line 0>", FIRST + b"<line 0>" + TOLD
        some = [(n, len(before)) for n in range(5)]
        self.assertTrue(self.check(before, some, range(5)))
        self.assertFalse(self.check(before, some, [0, 1, 3, 4]))
        self.assertTrue(self.check(before, some, [0, 1, 3, 4], resend=False))
        told = list(enumerate([0, len(after), len(after), len(after + NEXT)]))
        self.assertTrue(self.check(after + NEXT, told, [0, 3]))
        # A word that comes later says nothing about it, and nor does one before the last screen.
        late = list(enumerate([len(before)] * 9 + [len(after)]))
        self.assertFalse(self.check(after, late, [*range(3), *range(4, 10)]))
        self.assertFalse(self.check(after + NEXT, [(n, len(after + NEXT)) for n in range(6)], [0, 1, 3, 4, 5]))

    def test_the_lost_lines_are_counted(self):
        before = FIRST + b"<line 0>"
        typed = [(0, 0), (1, len(before)), *[(2, len(before + TOLD))] * 3, (3, len(before + TOLD))]
        right, text = lines(before + TOLD, typed, ["line 0", "line 5"], False)
        self.assertTrue(right)
        self.assertIn("lost 3 after the word on a break, 1 without it [1]", text)

    def test_a_text_has_one_fate(self):
        # The second one has begun when the user had read of a break, and ends after it.
        output = FIRST + TOLD + NEXT
        typed = [(0, 0), (1, len(FIRST + TOLD)), (1, len(output)), (1, len(output)), (2, len(output))]
        for got, again, once in [
            (range(5), True, True),
            ([0, 4], True, True),
            # Its beginning came through before the break.
            ([0, 1, 4], False, True),
            ([0, 2, 3, 4], False, False),
            ([0, 1, 3, 4], False, False),
        ]:
            with self.subTest(got=got):
                self.assertEqual(self.check(output, typed, got), again)
                self.assertEqual(self.check(output, typed, got, resend=False), once)

    def test_nothing_comes_twice_torn_or_not_at_all(self):
        typed = [(n, 0) for n in range(3)]
        for got in ([0, 1, 1, 2], [0, 2, 1, 2], [0, 1], []):
            for resend in (True, False):
                self.assertFalse(self.check(FIRST, typed, got, resend), got)
        for rows in ([0, "ine 1", 1, 2], [0, "liline 1", 2], [0, "xline 2"], [0, "line 0line 2"], [0, 1, "line 2 "],
                     ["0", 1, 2], [0, "line 01", 2], [0, 1, "2"], [0, "", 1, 2]):
            for resend in (True, False):
                self.assertFalse(self.check(FIRST, typed, rows, resend), rows)

    def test_a_number_that_was_never_typed_is_broken(self):
        typed = [(n, 0) for n in range(3)]
        for row in ("line 3", "line 12", "line 1line 9999999"):
            right, text = lines(FIRST, typed, ["line 0", row, "line 2"], False)
            self.assertFalse(right)
            self.assertIn(f"broken [{row!r}]", text)

    def test_a_break_can_cut_a_line(self):
        typed = [(0, 0), (0, 0), (0, 0), (1, 0), (1, 0)]
        for rows in ([0, "liline 3", 4], [0, "line 1line 3", 4], ["line 0line 3", 4]):
            self.assertTrue(self.check(FIRST, typed, rows, resend=False), rows)
            self.assertFalse(self.check(FIRST, typed, rows), rows)
        # It comes behind a missing one of its text.
        for rows in (["line 1line 3", 4], [0, "line 2line 3", 4]):
            self.assertFalse(self.check(FIRST, typed, rows, resend=False), rows)
        # The second text is lost as well, but for a part of its first line.
        typed = [(0, 0), (0, 0), (1, 0), (1, 0), (2, 0)]
        self.assertTrue(self.check(FIRST, typed, [0, "line 2line 4"], resend=False))
        self.assertFalse(self.check(FIRST, typed, [0, "line 3line 4"], resend=False))
        # Nothing should have come of a text that was begun after the word.
        output = FIRST + TOLD + NEXT
        typed = [(0, 0), (1, len(FIRST + TOLD)), (2, len(output))]
        self.assertTrue(self.check(output, typed, [0, 2]))
        self.assertFalse(self.check(output, typed, [0, "liline 2"]))


class Takeovers(unittest.TestCase):
    def test_every_line_belongs_to_the_client_that_has_the_session(self):
        owner = [0, 0, 1, 1]
        for right, log in [
            (True, ["line 0", "line 1", "mark 1", "line 2", "line 3", "the end"]),
            (True, ["line 0", "line 1", "mark 1", "line 3", "the end"]),
            (False, ["line 0", "mark 1", "line 2", "line 3"]),
            (False, ["line 0", "mark 1", "line 1", "line 2", "line 3"]),
            (False, ["line 0", "line 1", "mark 1", "line 3", "line 2"]),
            (False, ["line 0", "line 1", "mark 1", "line 3", "line 3"]),
            (False, ["line 0", "line 1", "lin", "mark 1", "line 3"]),
            (False, ["mark 1", "the end"]),
        ]:
            with self.subTest(log=log):
                self.assertEqual(takeovers(log, owner, [0, 1])[0], right)


class Signals(unittest.TestCase):
    def setUp(self):
        with mock.patch.object(soak_host.tempfile, "mkdtemp", return_value="/tmp/tako-soak.test"):
            self.host = soak_host.Host(1)

    def test_only_its_own_processes_get_one(self):
        self.host.sshd = SimpleNamespace(pid=10)
        link = Process(11, 10, "a", "sshd: me")
        bridge = Process(12, 11, "a", "/tmp/tako-soak.test/far/tako server connect")
        others = [Process(20, 1, "a", "tail -f /tmp/tako-soak.test/sshd.log"), Process(21, 20, "a", "sshd: else")]
        with mock.patch.object(soak_host, "processes", return_value=[link, *others, bridge]):
            self.assertEqual(self.host.links(), [[link, bridge]])

    def test_only_the_ssh_of_its_own_client_gets_one(self):
        client = Process(11, os.getpid(), "a", "tako remote attach")
        ssh = Process(12, 11, "b", "ssh -F /tmp/tako-soak.test/ssh.conf 127.0.0.1")
        other = Process(13, 11, "b", "ssh -F /tmp/tako-soak.else/ssh.conf 127.0.0.1")
        for row, right in [(client, [ssh]), (client._replace(start="later"), []), (client._replace(parent=1), [])]:
            self.assertEqual(self.host.carriers([row, ssh, other], client), right)
        self.assertEqual(self.host.carriers([ssh], client), [])

    def test_a_number_that_belongs_to_another_process_gets_none(self):
        mine = Process(11, 10, "Thu Dec 24 01:00:00 2026", "ssh")
        # Its parent can have ended. Another one with the number has started later.
        for row, sent in [(mine, 1), (mine._replace(parent=1), 1), (mine._replace(start="later"), 0)]:
            with mock.patch.object(soak_host, "processes", return_value=[row]):
                with mock.patch.object(soak_host.os, "kill") as kill:
                    soak_host.send(mine, signal.SIGCONT)
            self.assertEqual(kill.call_count, sent)

    def test_there_is_a_network_between_two_cuts(self):
        down = ["0"]
        self.host.root = mock.MagicMock()
        self.host.root.__truediv__.return_value.read_text = lambda: down[-1]
        with mock.patch.object(self.host, "write", lambda _, text: down.append(text)):
            for now, right in [(100, True), (105, False), (144, False), (145, True)]:
                with mock.patch.object(soak_host.time, "time", return_value=now):
                    self.assertEqual(self.host.cut(10), right)
        self.assertEqual(down, ["0", "110", "155"])

    def test_a_stop_ends_later_than_it_should(self):
        with mock.patch.object(soak_host, "send"), mock.patch.object(soak_host.threading, "Timer"):
            with mock.patch.object(soak_host.time, "time", return_value=100):
                self.host.stop([Process(11, 10, "a", "tako")], 5)
                self.host.stop([Process(11, 10, "a", "tako")], 1)
        for pid, since, awake in [(11, 0, False), (11, 105, False), (11, 106, True), (12, 99, True)]:
            self.assertEqual(self.host.awake(pid, since), awake)

    def test_the_last_of_two_stops_counts(self):
        one, other = Process(11, 10, "a", "ssh"), Process(12, 10, "a", "sshd")
        with mock.patch.object(soak_host, "send") as send, mock.patch.object(soak_host.threading, "Timer") as timer:
            for victims in ([one, other], [one]):
                self.host.stop(victims, 5)
            for (_, go_on, victims), _ in timer.call_args_list:
                go_on(*victims)
            again = [call.args[0] for call in send.call_args_list if call.args[1] == signal.SIGCONT]
        self.assertEqual(again, [other, one])


if __name__ == "__main__":
    unittest.main()
