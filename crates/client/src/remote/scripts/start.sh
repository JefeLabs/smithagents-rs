#!/bin/sh
# Start the daemon for <home>, delegating to `smithagentsd start` when supported.
# Args: $1 = sentinel nonce, $2 = daemon home (as typed, ~/... allowed), $3 = listen addr (or empty)

sn="$1"
h="$2"
a="$3"

fail_start() {
    printf 'BEGIN %s\n' "$sn"
    printf 'error=%s\n' "$1"
    printf 'END %s\n' "$sn"
    exit 0
}

case "$h" in
    [~]/*)
        [ -n "$HOME" ] || fail_start "HOME is not set"
        case "$HOME" in
            /*) h="$HOME/${h#??}" ;;
            *) fail_start "HOME is not an absolute path" ;;
        esac
        ;;
esac
case "$h" in
    /*) ;;
    *) fail_start "the folder is not an absolute path there" ;;
esac

b="$h/bin/smithagentsd"
if [ -x "$b" ] && "$b" --help </dev/null 2>/dev/null | grep -q 'verify-copy'; then
    if [ -n "$a" ]; then
        exec "$b" start --home "$h" --listen "$a" --sentinel "$sn"
    else
        exec "$b" start --home "$h" --sentinel "$sn"
    fi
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

check_running_legacy() {
    r=0
    l=
    f="$h/run/daemon.json"
    if [ -f "$f" ]; then
        l="$(dd if="$f" bs=4097 count=1 2>/dev/null)"
        p="${l#*pid?:}"
        p="${p%%,*}"
        if [ "${#l}" -le 4096 ] && only_digits "$p" && [ "$p" -gt 1 ] 2>/dev/null && kill -0 "$p" 2>/dev/null; then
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
    fi
}

d="$h/run"
g="$d/daemon.log"
lock_dir="$d/control.lock.d"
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

if [ -d "$d" ]; then
    :
else
    e="$(mkdir -p "$d" 2>&1 && chmod 700 "$d" 2>&1)" || {
        x="$?"
        printf 'BEGIN %s\n' "$sn"
        printf 'started=0\n'
        printf 'exit=%s\n' "$x"
        printf 'log_begin=1\n'
        printf '%s\n' "${e:-the folder $d could not be made}"
        printf 'END %s\n' "$sn"
        exit 0
    }
fi

waited=0
while [ "$waited" -lt 25 ]; do
    if mkdir "$lock_dir" 2>/dev/null; then
        chmod 700 "$lock_dir" 2>/dev/null
        printf '%s\n' "$$" > "$lock_dir/pid"
        lock_held=1
        trap 'release_lock' EXIT INT TERM HUP
        break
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

if [ -z "$lock_held" ]; then
    printf 'BEGIN %s\n' "$sn"
    printf 'operation_in_progress=1\n'
    printf 'END %s\n' "$sn"
    exit 0
fi

check_running_legacy
if [ "$r" = 1 ]; then
    printf 'BEGIN %s\n' "$sn"
    printf 'started=1\n'
    printf 'lock=%s\n' "$l"
    printf 'END %s\n' "$sn"
    exit 0
fi

if [ -f "$g" ] && [ "$(wc -c < "$g")" -gt 10485760 ] 2>/dev/null; then
    mv -f "$g" "$g.1"
fi

tm="$(command -v timeout 2>/dev/null)"
tu=
if [ -n "$tm" ] && "$tm" -k 1 3 true </dev/null >/dev/null 2>&1; then
    tu=1
fi

run_login_probe() {
    if [ -n "$tu" ]; then
        "$tm" -k 1 5 "$@"
    else
        "$@"
    fi
}

p=
if [ -n "$SHELL" ]; then
    case "${SHELL##*/}" in
        csh|tcsh)
            p="$(printf 'echo ""\nprintf "smithagents_path="\nprintenv PATH\n' \
                | run_login_probe "$SHELL" -l 2>/dev/null \
                | sed -n 's/^smithagents_path=//p' | tail -n 1)"
            ;;
        fish)
            p="$(run_login_probe "$SHELL" -l -c 'echo ""; printf "smithagents_path="; printenv PATH' \
                </dev/null 2>/dev/null \
                | sed -n 's/^smithagents_path=//p' | tail -n 1)"
            ;;
        *)
            p="$(run_login_probe "$SHELL" -lc 'echo; printf smithagents_path=; printenv PATH' \
                </dev/null 2>/dev/null \
                | sed -n 's/^smithagents_path=//p' | tail -n 1)"
            ;;
    esac
fi
[ -n "$p" ] || p="$PATH"

lg=
if [ -n "$tu" ]; then
    la="$("$tm" -k 1 3 busctl --timeout=2 get-property org.freedesktop.login1 \
        "/org/freedesktop/login1/user/_$(id -u 2>/dev/null)" org.freedesktop.login1.User \
        Linger </dev/null 2>/dev/null)" && \
    case "$la" in
        "b true") lg=1 ;;
        "b false") lg=0 ;;
    esac
fi

if [ -n "$a" ]; then
    set -- --listen "$a"
else
    set --
fi

sr=
if [ "$lg" = 1 ]; then
    sr="$(command -v systemd-run 2>/dev/null)"
fi
if [ -n "$sr" ] && [ -n "$tu" ] && "$tm" -k 1 3 "$sr" --user --scope --quiet -- true </dev/null >/dev/null 2>&1; then
    PATH="$p" "$sr" --user --scope --quiet -- \
        nohup "$b" --home "$h" --no-idle-exit "$@" </dev/null >>"$g" 2>&1 &
else
    PATH="$p" nohup "$b" --home "$h" --no-idle-exit "$@" </dev/null >>"$g" 2>&1 &
fi
k="$!"
only_digits "$k" || k=

w=0
while [ "$w" -lt 50 ]; do
    check_running_legacy
    if [ "$r" = 1 ]; then
        printf 'BEGIN %s\n' "$sn"
        printf 'started=1\n'
        printf 'lock=%s\n' "$l"
        printf 'END %s\n' "$sn"
        exit 0
    fi
    if [ -n "$k" ]; then
        if ! kill -0 "$k" 2>/dev/null; then
            wait "$k"
            x="$?"
            k=
            case "$x" in
                3) ;;
                *)
                    printf 'BEGIN %s\n' "$sn"
                    printf 'started=0\n'
                    printf 'exit=%s\n' "$x"
                    printf 'log_begin=1\n'
                    tail -c 8192 "$g" 2>/dev/null | tail -n 20
                    printf 'END %s\n' "$sn"
                    exit 0
                    ;;
            esac
        fi
    fi
    if sleep 0.2 2>/dev/null; then
        w=$((w + 1))
    else
        sleep 1
        w=$((w + 5))
    fi
done

printf 'BEGIN %s\n' "$sn"
printf 'started=0\n'
printf 'exit=\n'
printf 'log_begin=1\n'
tail -c 8192 "$g" 2>/dev/null | tail -n 20
printf 'END %s\n' "$sn"
