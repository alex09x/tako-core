# tako-core — a check of the host programs on one Linux system
# Copyright (c) 2026 Alexander Panasenko
# Contact: alex@prod.codes
# Author: https://prod.codes/about/
# Project: https://github.com/alex09x/tako-core
# SPDX-License-Identifier: MIT

# linux-matrix.py runs this in a container. It is for any POSIX shell and needs
# nothing but the programs in /tools. The last line is the result.
set -u
export HOME=/tmp/home TAKO_SERVER_DIR=/tmp/tako LC_ALL=C
mkdir -p "$HOME/.local/bin" && cd "$HOME" || exit 1
cp /tools/tako /tools/tako-session "$HOME/.local/bin/" || exit 1
tako="$HOME/.local/bin/tako"

fail() {
  echo "FAIL $1: $(tr '\n' ' ' < "$HOME/said" | cut -c1-200)"
  exit 1
}
# Runs a command that has to end with this `status`, and looks for a text in what
# it prints.
status=0
prints() {
  what=$1 text=$2
  shift 2
  "$@" > "$HOME/said" 2>&1
  code=$?
  test $code = $status || fail "$what, exit status $code"
  grep -qF -- "$text" "$HOME/said" || fail "$what"
}
# The same until the text is there.
shows() {
  what=$1 text=$2 n=0
  shift 2
  until "$@" > "$HOME/said" 2>&1 && grep -qF -- "$text" "$HOME/said"; do
    n=$((n + 1))
    test $n -lt 60 || fail "$what"
    sleep 0.2
  done
}

prints "start of the server" '"runtime":true' "$tako" --json server start
status=3
prints "output of a program" "sum 42" "$tako" session run one -- /bin/sh -c 'echo "sum $((6 * 7))"; exit 3'
status=0
prints "size of the terminal" "24 80" "$tako" session run two -- /bin/sh -c 'stty size'
prints "letters" "é€漢" "$tako" session run three -- /bin/sh -c 'printf "\303\251\342\202\254\346\274\242\n"'

# The shell of the account. What is typed reaches it, and the screen stays when
# the server goes.
prints "start of a shell" four "$tako" session create four
# Some shells throw away what is typed before their prompt.
n=0
until "$tako" session snapshot four > "$HOME/said" 2>&1 && grep -q '[#$%>]' "$HOME/said"; do
  n=$((n + 1))
  test $n -lt 60 || fail "prompt"
  sleep 0.2
done
printf 'echo typed-$((6 * 7))\n' | "$tako" session attach four > "$HOME/said" 2>&1 || fail "typing"
shows "typed text" typed-42 "$tako" session snapshot four
prints "end of the server" stopping "$tako" --json server stop
shows "screen after a restart of the server" typed-42 "$tako" session snapshot four

prints "a session that is kept" five "$tako" session create five --retain 60,screen -- /bin/sh -c 'echo last-words; exit 5'
shows "kept exit status" '"code":5' "$tako" --json session info-live five
shows "kept screen" last-words "$tako" session snapshot five
prints "layout" '"revision":0' "$tako" --json server layout get
prints "closing" four "$tako" --json session close four
prints "closing a kept session" five "$tako" --json session close five
# Their names can be used again when they are gone, and are in the list no more.
for name in four five; do
  shows "the name $name again" "again $name" "$tako" session run $name -- /bin/sh -c "echo again $name"
done
n=0
until prints "list of sessions" '"ok":true' "$tako" --json session list &&
  ! grep -q -e '"name":"four"' -e '"name":"five"' "$HOME/said"; do
  n=$((n + 1))
  test $n -lt 60 || fail "end of the sessions"
  sleep 0.2
done
prints "last end of the server" stopping "$tako" --json server stop
echo "OK"
