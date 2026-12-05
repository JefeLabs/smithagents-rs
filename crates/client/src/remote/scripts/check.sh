#!/bin/sh
# Probe remote OS, architecture, daemon version, and running status.
# Args: $1 = sentinel nonce, $2 = daemon home (as typed, ~/... allowed)

sn="$1"
h="$2"

fail_check() {
    printf 'BEGIN %s\n' "$sn"
    printf 'error=%s\n' "$1"
    printf 'END %s\n' "$sn"
    exit 0
}

case "$h" in
    [~]/*)
        [ -n "$HOME" ] || fail_check "HOME is not set"
        case "$HOME" in
            /*) h="$HOME/${h#??}" ;;
            *) fail_check "HOME is not an absolute path" ;;
        esac
        ;;
esac
case "$h" in
    /*) ;;
    *) fail_check "the folder is not an absolute path there" ;;
esac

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

nl="$(printf 'x\nx')"
nl="${nl#x}"
nl="${nl%x}"

printf 'BEGIN %s\n' "$sn"
printf 'smithagents_check=1\n'
printf 'os=%s\n' "$(uname -s)"
printf 'arch=%s\n' "$(uname -m)"
printf 'user_home=%s\n' "$HOME"
printf 'home=%s\n' "$h"

b="$h/bin/smithagentsd"
v=
if [ -e "$b" ]; then
    v="$({ "$b" --version </dev/null 2>/dev/null || echo unusable; } | dd ibs=1 count=4096 2>/dev/null)"
    case "$v" in
        ""|*"$nl"*) v=unusable ;;
    esac
fi
printf 'daemon=%s\n' "$v"

status_emitted=
if [ -x "$b" ] && [ -f "$h/run/daemon.json" ]; then
    case "$v" in
        *" protocol 9"|*" protocol 9 "*|*" protocol "[1-9][0-9]*)
            sj="$("$b" status --home "$h" </dev/null 2>/dev/null)"
            if [ -n "$sj" ]; then
                printf 'status_json=%s\n' "$sj"
                status_emitted=1
            fi
            ;;
    esac
fi

if [ -z "$status_emitted" ]; then
    check_running_legacy
    printf 'running=%s\n' "$r"
    if [ "$r" = 1 ]; then
        printf 'lock=%s\n' "$l"
    fi
fi
printf 'END %s\n' "$sn"
