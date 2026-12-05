#!/bin/sh
# Read the tail of <home>/run/daemon.log, delegating to `smithagentsd log` when supported.
# Args: $1 = sentinel nonce, $2 = daemon home (as typed, ~/... allowed)

sn="$1"
h="$2"

fail_log() {
    printf 'BEGIN %s\n' "$sn"
    printf 'error=%s\n' "$1"
    printf 'END %s\n' "$sn"
    exit 0
}

case "$h" in
    [~]/*)
        [ -n "$HOME" ] || fail_log "HOME is not set"
        case "$HOME" in
            /*) h="$HOME/${h#??}" ;;
            *) fail_log "HOME is not an absolute path" ;;
        esac
        ;;
esac
case "$h" in
    /*) ;;
    *) fail_log "the folder is not an absolute path there" ;;
esac

b="$h/bin/smithagentsd"
if [ -x "$b" ] && "$b" --help </dev/null 2>/dev/null | grep -q 'verify-copy'; then
    exec "$b" log --home "$h" --sentinel "$sn"
fi

only_digits() {
    q="$1"
    t=
    while [ -n "$q" ]; do
        case "$q" in
            [0123456789]*) q="${q#?}"; t=1 ;;
            *) q=; t=; break ;;
        esac
    done
    [ -n "$t" ]
}

g="$h/run/daemon.log"
s=0
if [ -f "$g" ]; then
    s="$(wc -c < "$g" | tr -d ' ')"
fi

printf 'BEGIN %s\n' "$sn"
printf 'log_bytes=%s\n' "$s"
printf 'log_begin=1\n'
if [ -f "$g" ]; then
    tail -c 262144 "$g" | {
        IFS= read -r first_line
        z="$(wc -c < "$g" 2>/dev/null | tr -d ' ')"
        drop=
        for y in "$s" "$z"; do
            if only_digits "$y" && [ "$y" -gt 262144 ] 2>/dev/null; then
                drop=1
            fi
        done
        if [ -z "$drop" ]; then
            printf '%s\n' "$first_line"
        fi
        cat
    } | tail -n 200
fi
printf 'END %s\n' "$sn"
