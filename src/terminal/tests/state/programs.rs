/*
 * tako — Terminal emulator core library
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

/// Programs that each leave something behind in a terminal of 30 columns and
/// 5 rows, by name.
pub(super) const PROGRAMS: &[(&str, &str)] = &[
    ("text", "one\r\n\x1b[1;31mtwo\x1b[m"),
    ("tab stops", "\x1b[3g\x1b[5G\x1bH\x1b[12G\x1bH\rtext"),
    ("no tab stops", "\x1b[3g"),
    ("one more tab stop", "\x1b[5G\x1bH"),
    (
        "titles",
        "\x1b]2;a\x07\x1b[22;2t\x1b]2;b\x07\x1b[22;2t\x1b]2;c\x07",
    ),
    ("a title put aside", "\x1b]2;a\x07\x1b[22;2t\x1b]2;\x07"),
    ("keyboard", "\x1b[>1u\x1b[>5u\x1b[>0u"),
    ("keyboard behind a program", "\x1b[>5u\x1b[?1049h\x1b[>1u"),
    ("shift with the mouse", "\x1b[>1s"),
    ("shift without the mouse", "\x1b[>0s"),
    ("mouse clicks", "\x1b[?1000h"),
    ("mouse drags", "\x1b[?1002h"),
    ("checksums", "\x1b[3#y"),
    // Protection from erasing.
    ("protected cells", "\x1b[1\"qab\x1b[0\"qcd"),
    ("protected blanks", "\x1b[1\"qab \r\n\x1b[0\"q"),
    ("a protected pen", "\x1b[1\"qab "),
    ("protected cells, ISO", "\x1bVab \x1bWcd\x1bV"),
    ("a protected saved cursor", "\x1bV\x1b7\x1bWab"),
    (
        "protected cells on both screens",
        "\x1b[1\"qab\x1b[?1049h\x1b[Hcd",
    ),
    (
        "a protected character that became narrow",
        "\x1b[1\"q\x1b[44m\u{231a}\u{fe0e}\x1b[0\"q\x1b[m\x1b[K",
    ),
    // Character sets.
    ("character sets", "\x1b(0\x1b)A\x1b*0\x1b+A\x0e\x1b}"),
    ("the right half in G1", "\x1b~"),
    ("the right half in G3", "\x1b|"),
    ("a character set for one character", "\x1b*0\x1bN"),
    ("another one", "\x1b*0\x1b+A\x1bO"),
    ("one that is replaced after that", "\x1b*0\x1bN\x1b*B"),
    // Links.
    (
        "links",
        "\x1b]8;;http://a\x07one\x1b]8;;\x07 \x1b]8;;http://a\x07two ",
    ),
    ("a link in a blank", "\x1b]8;;http://b\x07one \r\n"),
    (
        "links with an id",
        "\x1b]8;id=x;http://a\x07one\x1b]8;id=x;http://b\x07two\x1b]8;id=x;http://a\x07three",
    ),
    (
        "a link up to the edge",
        "\x1b]8;;http://c\x07123456789012345678901234567890",
    ),
    (
        "a link with a cell left empty",
        "\x1b[29G\x1b]8;;http://d\x07\x1b[1\"qa\u{754c}\x1b]8;;\x07\x1b[0\"qb",
    ),
    (
        "a link behind a program",
        "\x1b]8;;http://a\x07one\x1b[?1049h\x1b[Htwo",
    ),
    (
        "a program's name that a restore could make up",
        "\x1b]8;;http://a\x07b\x1b]8;id=tako-1;http://a\x07a",
    ),
    (
        "modes",
        "\x1b[?1;45;1003;1004;1005;1006;1045;2004;2031h\x1b[?7;25;1007;2027l\x1b[4;20h\x1b[>4;2m\x1b[4 q",
    ),
    (
        "colors and a directory",
        "\x1b]4;1;rgb:01/02/03\x07\x1b]10;rgb:04/05/06\x07\x1b]7;file:///tmp\x07",
    ),
    (
        "margins",
        "\x1b[?69h\x1b[2;4r\x1b[3;9s\x1b[?6h\x1b[2;2Hab\x1b7",
    ),
    (
        "a history that was erased",
        "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\x1b[3J\r\n8",
    ),
    // The cursor, and the character that REP repeats.
    ("inserted text up to the edge", "\x1b[29Gab\x1b[4h"),
    ("a wide character to repeat", "\x1b[1ma\u{754c}"),
    (
        "a wide character across the right margin",
        "\x1b[8G\u{754c}\x1b[?69h\x1b[3;8s\x1b[10G",
    ),
    // Below it is another one, which a restore draws last.
    (
        "a joined character to repeat",
        "\nend\x1b[Hax\u{301}\u{302}",
    ),
    ("an accent to repeat", "\nend\x1b[Hae\u{301}"),
    (
        "a character that became narrow, to repeat",
        "\nend\x1b[H\x1b[1\"q\x1b[4;44ma\u{231a}\u{fe0e}",
    ),
    (
        "one to repeat in a line that does not wrap",
        "\nend\x1b[H\x1b[?7l\x1b[29Gabc",
    ),
    (
        "a wide one in such a line",
        "\nend\x1b[H\x1b[?7l\x1b[29G\u{754c}",
    ),
    (
        "one that became narrow in such a line",
        "\nend\x1b[H\x1b[?7l\x1b[29G\u{231a}\u{fe0e}",
    ),
    (
        "one to repeat at the margin of such a line",
        "\nend\x1b[H\x1b[?7;6l\x1b[?69h\x1b[3;9s\x1b[?6h\x1b[6Gabc",
    ),
    (
        "a back tab in such a line",
        "\nend\x1b[H\x1b[?7l\x1b[25Gaaaaaa\x1b[Z",
    ),
    ("inside a wide character", "\u{754c}\x08"),
    ("behind text out of reach", "ab\x1b[?69h\x1b[3;9s\x1b[?6h"),
    ("behind the right margin", "abc\x1b[?69h\x1b[1;3s\x1b[1;4H"),
];

/// What can come next. It takes up what the programs above have left.
pub(super) const NEXT: [&str; 4] = [
    "\x1b[bx\x1b]8;id=x;http://a\x07x\x1b]8;;\x07\tx",
    "\x1b]8;id=tako-1;http://a\x07x\x1b]8;;\x07",
    "\x1b[23;2t\x1b[<u\x1b8x\x1b[K\x1b[?2K",
    "\x1b[?1049l\x1b[<ux",
];
