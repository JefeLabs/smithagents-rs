#!/bin/sh
# Stop a running daemon for <home>, delegating to `smithagentsd stop` when supported.
# Args: $1 = sentinel nonce, $2 = daemon home (as typed, ~/... allowed)

sn="$1"
h="$2"

fail_stop() {
    printf 'BEGIN %s\n' "$sn"
    printf 'error=%s\n' "$1"
    printf 'END %s\n' "$sn"
    exit 0
}

case "$h" in
    [~]/*)
        [ -n "$HOME" ] || fail_stop "HOME is not set"
        case "$HOME" in
            /*) h="$HOME/${h#??}" ;;
            *) fail_stop "HOME is not an absolute path" ;;
        esac
        ;;
esac
case "$h" in
    /*) ;;
    *) fail_stop "the folder is not an absolute path there" ;;
esac

b="$h/bin/smithagentsd"
if [ -x "$b" ] && "$b" --help </dev/null 2>/dev/null | grep -q 'verify-copy'; then
    exec "$b" stop --home "$h" --sentinel "$sn"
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

check_pid_named() {
    p="$1"
    r=0
    if kill -0 "$p" 2>/dev/null; then
        c=
        zs=
        if [ -r "/proc/$p/comm" ]; then
            { read -r _ _ zs _ < "/proc/$p/stat"; } 2>/dev/null
            case "$zs" in
                Z*) ;;
                *) { read -r c < "/proc/$p/comm"; } 2>/dev/null ;;
            esac
        else
            zs="$(ps -p "$p" -o stat= 2>/dev/null)"
            case "$zs" in
                Z*) ;;
                *) c="$(ps -p "$p" -o comm= 2>/dev/null)" ;;
            esac
        fi
        case "$c" in
            smithagentsd|*/smithagentsd) r=1 ;;
        esac
    fi
}

lock_dir="$h/run/control.lock.d"
lock_held=

release_lock() {
    if [ -n "$lock_held" ]; then
        if [ -f "$lock_dir/pid" ]; then
            holder="$(cat "$lock_dir/pid" 2>/dev/null)"
            if [ "$holder" = "$$" ]; then
                rm -f "$lock_dir/pid" 2>/dev/null
                rmdir "$lock_dir" 2>/dev/null
            fi
        fi
        lock_held=
    fi
}

acquire_lock() {
    if [ -d "$h/run" ]; then
        :
    else
        return 0
    fi
    waited=0
    while [ "$waited" -lt 25 ]; do
        if mkdir "$lock_dir" 2>/dev/null; then
            chmod 700 "$lock_dir" 2>/dev/null
            printf '%s\n' "$$" > "$lock_dir/pid"
            lock_held=1
            trap 'release_lock' EXIT INT TERM HUP
            return 0
        fi
        if [ -f "$lock_dir/pid" ]; then
            lpid="$(cat "$lock_dir/pid" 2>/dev/null)"
            if only_digits "$lpid" && ! kill -0 "$lpid" 2>/dev/null; then
                rm -f "$lock_dir/pid" 2>/dev/null
                rmdir "$lock_dir" 2>/dev/null
                continue
            fi
        fi
        if sleep 0.2 2>/dev/null; then
            waited=$((waited + 1))
        else
            sleep 1
            waited=$((waited + 5))
        fi
    done
    return 1
}

if ! acquire_lock; then
    printf 'BEGIN %s\n' "$sn"
    printf 'operation_in_progress=1\n'
    printf 'END %s\n' "$sn"
    exit 0
fi

r=0
p=
f="$h/run/daemon.json"
if [ -f "$f" ]; then
    l="$(dd if="$f" bs=4097 count=1 2>/dev/null)"
    p="${l#*pid?:}"
    p="${p%%,*}"
    if [ "${#l}" -le 4096 ] && only_digits "$p" && [ "$p" -gt 1 ] 2>/dev/null; then
        check_pid_named "$p"
    fi
fi

if [ "$r" = 1 ]; then
    kill -s TERM "$p" 2>/dev/null
    w=0
    u=75
    while [ "$r" = 1 ]; do
        if [ "$w" -ge "$u" ]; then
            if [ "$u" = 75 ]; then
                kill -s KILL "$p" 2>/dev/null
                u=85
            else
                break
            fi
        fi
        if sleep 0.2 2>/dev/null; then
            w=$((w + 1))
        else
            sleep 1
            w=$((w + 5))
        fi
        check_pid_named "$p"
    done
fi

printf 'BEGIN %s\n' "$sn"
if [ "$r" = 1 ]; then
    printf 'stopped=0\n'
else
    printf 'stopped=1\n'
fi
printf 'END %s\n' "$sn"
