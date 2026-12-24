# tako-core — remote terminal sessions
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT
"""What `soak-remote.py` makes of the terminals and logs in the end. Each check
returns whether everything is right, and a line about it."""
import itertools
import re

TOLD = b"tako: the connection is lost, trying again"
# Before a whole screen the client resets the terminal, softly the first time.
SCREEN = rb"\x1bc|\x1b\[!p"


def over(line):
    """What follows a move of the cursor back into a line takes the place of its end.
    A move to its beginning alone is a carriage return."""
    at = int(line[2]) - 1
    return line[1][:at] + line[3] + line[1][at + len(line[3]):] + b"\r" * (at == 0 and not line[3])


def plain(output):
    """The lines without control sequences. A new screen can end in the middle of a
    line, or between its last character and the line feed."""
    text = re.sub(rb"\x1b\][^\x07\x1b]*(\x07|\x1b\\)", b"", output)
    text = re.sub(rb"\x1b(\[[0-?]*[ -/]*[@-GI-~]|[ -/]*[0-Z\\-~])", b"", text)
    text = re.sub(rb"([^\r\n\x1b]*)\x1b\[\d+;(\d+)H([^\r\n\x1b]*)", over, text)
    return re.sub(rb"\x1b\[[\d;]*H", b"", text)


def numbers(output, last):
    """A new screen goes back, or leaves out what is too old for it. After its first
    line no number is missing, and the last screen has the `last` one."""
    screens = [[int(n) for n in re.findall(rb"^n(\d{7,})\r$", plain(part), re.M)]
               for part in re.split(SCREEN, output)[1:]]
    jumps = [(a, b) for screen in screens for a, b in zip(screen, screen[1:]) if b != a + 1]
    end = screens[-1][-1:] if screens else []
    return not jumps and end == [last], (f"{sum(map(len, screens))} numbers on {len(screens)} screens, "
                                         f"the last ends with {end} of {last}, jumps {jumps[:4]}")


def told(output, begun):
    """Whether the user had read of a break on the last screen of the `output` by then."""
    start = max([0, *(screen.start() for screen in re.finditer(SCREEN, output[:begun]))])
    return TOLD in output[start:begun]


def entries(log, texts):
    """The numbers of the lines that the program got. A break can cut one, and the next
    text goes on in its row. That one is the first missing line of a text: the next
    after the last that is there, or the first of a later text. Other rows are broken."""
    got, torn, broken = [], [], []
    firsts, count = {text[0] for text in texts}, sum(map(len, texts))
    for row in log:
        part, line, number = re.fullmatch(r"(.*?)(line (0|[1-9][0-9]*))?", row, re.S).groups()
        after = got[-1] + 1 if got else 0
        whole = line and int(number) < count
        if whole and part:
            between = [n for n in range(after, int(number)) if n == after or n in firsts]
            whole = any(f"line {n}".startswith(part) for n in between)
        if not whole:
            broken.append(row)
            continue
        got.append(int(number))
        torn += [row] * bool(part)
    return got, torn, broken


def lines(output, typed, log, resend):
    """The `log` has the lines that the program got, and `typed` the text of each with
    the length of the `output` when that text began. If a line is lost, so is the rest
    of its text. With --resend a text is lost only if the user had read of a break."""
    texts = [[line for line, _ in of] for _, of in itertools.groupby(enumerate(typed), lambda line: line[1][0])]
    got, torn, broken = entries(log, texts)
    there = set(got)
    kept = [[line in there for line in text] for text in texts]
    cut = [text[0] for text, all in zip(texts, kept)
           if all != sorted(all, reverse=True) or (resend and any(all) != all[-1])]
    missing = [text for text, all in zip(texts, kept) if not any(all)]
    silent = [text for text in missing if not told(output, typed[text[0]][1])]
    right = got == sorted(there) and got[-1:] == [len(typed) - 1] and not cut and not broken
    right &= not (resend and (silent or torn))
    lost, without = sum(map(len, missing)), sum(map(len, silent))
    return right, (f"{len(got)} of {len(typed)} lines in {len(texts)} texts, lost {lost - without} after the word on a "
                   f"break, {without} without it {[text[0] for text in silent[:4]]}, cut {cut[:4]}, torn {torn[:4]}, "
                   f"broken {broken[:4]}")


def takeovers(log, owner, safe):
    """No line comes twice, out of order or after its client was replaced. The
    `safe` ones were typed over a connection that worked, and none is missing."""
    holder, got, wrong = 0, [], []
    for line in log:
        kind, _, n = line.partition(" ")
        if kind == "mark" and n.isdigit():
            holder = int(n)
        elif kind == "line" and n.isdigit() and int(n) < len(owner):
            got.append(int(n))
            if owner[int(n)] != holder:
                wrong.append(f"line {n} of client {owner[int(n)]} when client {holder} had the session")
        elif line != "the end":
            wrong.append(f"{line!r}")
    lost = sorted(set(safe) - set(got))
    right = got == sorted(set(got)) and not wrong and not lost
    return right, (f"{len(got)} of {len(owner)} lines, {len(safe)} of them safe, missing of these {lost[:4]}, "
                   f"wrong {wrong[:4]}")
