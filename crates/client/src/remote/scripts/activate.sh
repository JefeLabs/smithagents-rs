#!/bin/sh
# Activate a staged copy (<home>/bin.new -> <home>/bin) and start the daemon,
# delegating to `<home>/bin.new/smithagentsd activate` when supported.
# Args: $1 = sentinel nonce, $2 = daemon home, $3 = listen addr (or empty), $4 = mount table

sn="$1"
h="$2"
a="$3"
ot="$4"

fail_activate() {
    printf 'BEGIN %s\n' "$sn"
    printf 'error=%s\n' "$1"
    printf 'END %s\n' "$sn"
    exit 0
}

case "$h" in
    [~]/*)
        [ -n "$HOME" ] || fail_activate "HOME is not set"
        case "$HOME" in
            /*) h="$HOME/${h#??}" ;;
            *) fail_activate "HOME is not an absolute path" ;;
        esac
        ;;
esac
case "$h" in
    /*) ;;
    *) fail_activate "the folder is not an absolute path there" ;;
esac

new_bin="$h/bin.new/smithagentsd"
if [ -x "$new_bin" ] && "$new_bin" --help </dev/null 2>/dev/null | grep -q 'verify-copy'; then
    if [ -n "$a" ]; then
        exec "$new_bin" activate --home "$h" --listen "$a" --mount-table "$ot" --sentinel "$sn"
    else
        exec "$new_bin" activate --home "$h" --mount-table "$ot" --sentinel "$sn"
    fi
fi

# Legacy fallback when bin.new is missing or holds a pre-subcommand daemon.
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

nl="$(printf 'x\nx')"
nl="${nl#x}"
nl="${nl%x}"

check_mounts() {
    od="$1"
    os=
    ov=1
    if [ -n "$ot" ] && [ -e "$ot" ]; then
        if [ -r "$ot" ]; then
            op="$(CDPATH="" cd -P "$od" 2>/dev/null >/dev/null && pwd -P)"
            if [ -n "$op" ]; then
                # Escape spaces, tabs, newlines, backslashes as /proc/self/mountinfo does
                oj="$(printf '\t')"
                oz=
                o2=
                or="$op"
                while [ -n "$or" ]; do
                    ou="${or%"${or#?}"}"
                    o3="${or#?}"
                    if [ "$o3" = "$or" ]; then
                        op=
                        break
                    fi
                    or="$o3"
                    if [ "$ou" = " " ]; then
                        ou='\040'
                    elif [ "$ou" = "$oj" ]; then
                        ou='\011'
                    elif [ "$ou" = "$nl" ]; then
                        ou='\012'
                    elif [ "$ou" = "\\" ]; then
                        ou='\134'
                    fi
                    oz="$oz$ou"
                    if [ "$ou" = "#" ]; then
                        ou='\043'
                    fi
                    o2="$o2$ou"
                done
                if [ -n "$op" ]; then
                    while read -r _ _ _ _ oy _; do
                        [ -n "$oy" ] || continue
                        case "$oy" in
                            "$oz"|"$oz"/*|"$o2"|"$o2"/*) os=1; ov=; break ;;
                            /) ov= ;;
                        esac
                        case "$oz" in "$oy"/*) ov= ;; esac
                        case "$o2" in "$oy"/*) ov= ;; esac
                    done < "$ot"
                fi
            fi
        fi
    else
        of="$({ df -P "$od" 2>/dev/null && echo smithagents_df=0; } | { read -r _; read -r x _ _ _ z y; read -r w; [ "$w" = smithagents_df=0 ] && [ "${z%?}"% = "$z" ] && printf '%s %s' "$x" "$y"; })"
        og="$({ df -P "$od/.." 2>/dev/null && echo smithagents_df=0; } | { read -r _; read -r x _ _ _ z y; read -r w; [ "$w" = smithagents_df=0 ] && [ "${z%?}"% = "$z" ] && printf '%s %s' "$x" "$y"; })"
        if [ -n "$of" ] && [ -n "$og" ]; then
            ov=
            [ "$og" = "$of" ] || os=1
            for oe in "$od"/* "$od"/.*; do
                case "${oe##*/}" in
                    .|..) ;;
                    *)
                        if [ ! -h "$oe" ] && [ -d "$oe" ]; then
                            og="$({ df -P "$oe" 2>/dev/null && echo smithagents_df=0; } | { read -r _; read -r x _ _ _ z y; read -r w; [ "$w" = smithagents_df=0 ] && [ "${z%?}"% = "$z" ] && printf '%s %s' "$x" "$y"; })"
                            if [ -z "$og" ]; then
                                ov=1
                            elif [ "$og" != "$of" ]; then
                                os=1
                            fi
                        fi
                        ;;
                esac
            done
        fi
        if [ -z "$os" ] && [ -n "$ov" ]; then
            of="$(stat -c %d "$od" 2>/dev/null || stat -f %d "$od" 2>/dev/null)"
            og="$(stat -c %d "$od/.." 2>/dev/null || stat -f %d "$od/.." 2>/dev/null)"
            if only_digits "$of" && only_digits "$og"; then
                ov=
                [ "$og" = "$of" ] || os=1
                for oe in "$od"/* "$od"/.*; do
                    case "${oe##*/}" in
                        .|..) ;;
                        *)
                            if [ ! -h "$oe" ] && [ -d "$oe" ]; then
                                og="$(stat -c %d "$oe" 2>/dev/null || stat -f %d "$oe" 2>/dev/null)"
                                if ! only_digits "$og"; then
                                    ov=1
                                elif [ "$og" != "$of" ]; then
                                    os=1
                                fi
                            fi
                            ;;
                    esac
                done
            fi
        fi
        if [ -z "$os" ] && [ -z "$ov" ]; then
            if find "$od" -xdev >/dev/null 2>&1; then
                of="$(find "$od" -xdev 2>/dev/null | wc -l | tr -d ' ')"
                if only_digits "$of"; then
                    og="$(find "$od" 2>/dev/null | head -n "$((of + 1))" | wc -l | tr -d ' ')"
                    [ "$og" = "$of" ] || os=1
                else
                    ov=1
                fi
            else
                ov=1
            fi
        fi
    fi
    om=
    if [ -n "$os" ]; then
        om=1
    elif [ -z "$ov" ]; then
        om=0
    fi
}

is_ours() {
    od="$1"
    ok=1
    if [ -h "$od" ]; then
        ok=
    elif [ -d "$od" ]; then
        if [ -r "$od" ] && [ -x "$od" ] && ls -A "$od" >/dev/null 2>&1; then
            on=0
            oa=0
            for oe in "$od"/* "$od"/.*; do
                ox=1
                case "${oe##*/}" in
                    .|..) ox= ;;
                    smithagentsd)
                        on=$((on + 1))
                        if [ ! -h "$oe" ] && [ -f "$oe" ]; then
                            ox=
                        fi
                        ;;
                    plugins)
                        on=$((on + 1))
                        if [ ! -h "$oe" ] && [ -d "$oe" ]; then
                            ox=
                        fi
                        ;;
                    *)
                        if [ -e "$oe" ] || [ -h "$oe" ]; then
                            on=$((on + 1))
                            ou="${oe##*/}"
                            while :; do
                                case "$ou" in
                                    *"$nl"*) ou="${ou#*"$nl"}"; oa=$((oa + 1)) ;;
                                    *) break ;;
                                esac
                            done
                        else
                            ox=
                        fi
                        ;;
                esac
                [ -z "$ox" ] || ok=
            done
            # shellcheck disable=SC2012
            ou="$(ls -A "$od" 2>/dev/null | wc -l | tr -d ' ')"
            if [ "$ou" != "$on" ] && [ "$ou" != "$((on + oa))" ]; then
                ok=
            fi
            check_mounts "$od"
            [ "$om" = 0 ] || ok=
        else
            ok=
        fi
    elif [ -e "$od" ]; then
        ok=
    fi
}

b="$h/bin"
o="$h/bin.old"
n="$h/bin.new"

if [ ! -e "$b" ] && [ ! -h "$b" ] && { [ -e "$o" ] || [ -h "$o" ]; }; then
    is_ours "$o"
    if [ -n "$ok" ]; then
        mv "$o" "$b" 2>/dev/null
    fi
fi

if [ ! -f "$n/smithagentsd" ]; then
    printf 'BEGIN %s\nmoved=0\nfailed=nothing was copied there\nEND %s\n' "$sn" "$sn"
    exit 0
fi

for dir in "$b" "$n" "$o"; do
    is_ours "$dir"
    if [ -z "$ok" ]; then
        printf 'BEGIN %s\nmoved=0\nnot_ours=%s\nEND %s\n' "$sn" "${dir##*/}" "$sn"
        exit 0
    fi
done

d="$h/run"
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

if [ -d "$d" ] || (mkdir -p "$d" 2>/dev/null && chmod 700 "$d" 2>/dev/null); then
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
        printf 'BEGIN %s\noperation_in_progress=1\nEND %s\n' "$sn" "$sn"
        exit 0
    fi
fi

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
    printf 'END %s\n' "$sn"
    exit 0
fi
printf 'stopped=1\n'

m=1
y=
nm=
e=
is_ours "$o"
if [ -n "$ok" ]; then
    e="$(rm -rf "$o" 2>&1)"
else
    m=0
    nm=bin.old
fi
if [ -e "$o" ] || [ -h "$o" ]; then
    m=0
fi
if [ "$m" = 1 ] && { [ -e "$b" ] || [ -h "$b" ]; }; then
    is_ours "$b"
    if [ -n "$ok" ]; then
        e="$(mv "$b" "$o" 2>&1)" && y=1 || m=0
    else
        m=0
        nm=bin
    fi
fi
if [ "$m" = 1 ]; then
    if [ -e "$b" ] || [ -h "$b" ]; then
        m=0
        e=
    else
        is_ours "$n"
        if [ -n "$ok" ]; then
            e="$(mv "$n" "$b" 2>&1)" || m=0
        else
            m=0
            nm=bin.new
        fi
        if [ "$m" = 0 ] && [ ! -e "$b" ] && [ ! -h "$b" ] && [ -n "$y" ]; then
            mv "$o" "$b" 2>/dev/null
        fi
    fi
fi

if [ "$m" = 1 ]; then
    if [ -n "$y" ]; then
        is_ours "$o"
        if [ -n "$ok" ]; then
            rm -rf "$o" 2>/dev/null
        fi
    fi
    printf 'moved=1\n'
elif [ -n "$nm" ]; then
    printf 'moved=0\n'
    printf 'not_ours=%s\n' "$nm"
else
    printf 'moved=0\n'
    printf 'failed=%s\n' "$(printf '%s' "${e:-the new daemon could not be put in place}" | tail -n 1)"
fi

# Start the daemon (new or rolled-back old)
g="$d/daemon.log"
if [ -f "$g" ] && [ "$(wc -c < "$g")" -gt 10485760 ] 2>/dev/null; then
    mv -f "$g" "$g.1"
fi

tm="$(command -v timeout 2>/dev/null)"
tu=
if [ -n "$tm" ] && "$tm" -k 1 3 true </dev/null >/dev/null 2>&1; then
    tu=1
fi
p=
if [ -n "$SHELL" ]; then
    case "${SHELL##*/}" in
        csh|tcsh)
            p="$(printf 'echo ""\nprintf "smithagents_path="\nprintenv PATH\n' \
                | if [ -n "$tu" ]; then "$tm" -k 1 5 "$SHELL" -l; else "$SHELL" -l; fi 2>/dev/null \
                | sed -n 's/^smithagents_path=//p' | tail -n 1)"
            ;;
        fish)
            p="$(if [ -n "$tu" ]; then "$tm" -k 1 5 "$SHELL" -l -c 'echo ""; printf "smithagents_path="; printenv PATH'; else "$SHELL" -l -c 'echo ""; printf "smithagents_path="; printenv PATH'; fi </dev/null 2>/dev/null \
                | sed -n 's/^smithagents_path=//p' | tail -n 1)"
            ;;
        *)
            p="$(if [ -n "$tu" ]; then "$tm" -k 1 5 "$SHELL" -lc 'echo; printf smithagents_path=; printenv PATH'; else "$SHELL" -lc 'echo; printf smithagents_path=; printenv PATH'; fi </dev/null 2>/dev/null \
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
        nohup "$b/smithagentsd" --home "$h" --no-idle-exit "$@" </dev/null >>"$g" 2>&1 &
else
    PATH="$p" nohup "$b/smithagentsd" --home "$h" --no-idle-exit "$@" </dev/null >>"$g" 2>&1 &
fi
k="$!"
only_digits "$k" || k=

w=0
while [ "$w" -lt 50 ]; do
    r=0
    l=
    if [ -f "$f" ]; then
        l="$(dd if="$f" bs=4097 count=1 2>/dev/null)"
        dp="${l#*pid?:}"
        dp="${dp%%,*}"
        if [ "${#l}" -le 4096 ] && only_digits "$dp" && [ "$dp" -gt 1 ] 2>/dev/null; then
            check_pid_named "$dp"
        fi
    fi
    if [ "$r" = 1 ]; then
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

printf 'started=0\n'
printf 'exit=\n'
printf 'log_begin=1\n'
tail -c 8192 "$g" 2>/dev/null | tail -n 20
printf 'END %s\n' "$sn"
