#!/bin/sh
# Inspect remote machine readiness (check + tar + bin + free space + systemd + listening port + mounts).
# Args: $1 = sentinel nonce, $2 = daemon home, $3 = HTTPS port (or empty), $4 = mount table

sn="$1"
h="$2"
port="$3"
ot="$4"

fail_machine() {
    printf 'BEGIN %s\n' "$sn"
    printf 'error=%s\n' "$1"
    printf 'END %s\n' "$sn"
    exit 0
}

case "$h" in
    [~]/*)
        [ -n "$HOME" ] || fail_machine "HOME is not set"
        case "$HOME" in
            /*) h="$HOME/${h#??}" ;;
            *) fail_machine "HOME is not an absolute path" ;;
        esac
        ;;
esac
case "$h" in
    /*) ;;
    *) fail_machine "the folder is not an absolute path there" ;;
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

nl="$(printf 'x\nx')"
nl="${nl#x}"
nl="${nl%x}"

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

check_mounts() {
    od="$1"
    os=
    ov=1
    if [ -n "$ot" ] && [ -e "$ot" ]; then
        if [ -r "$ot" ]; then
            op="$(CDPATH="" cd -P "$od" 2>/dev/null >/dev/null && pwd -P)"
            if [ -n "$op" ]; then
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
    if "$b" --help </dev/null 2>/dev/null | grep -q 'verify-copy'; then
        sj="$("$b" status --home "$h" </dev/null 2>/dev/null)"
        if [ -n "$sj" ]; then
            printf 'status_json=%s\n' "$sj"
            status_emitted=1
        fi
    fi
fi
if [ -z "$status_emitted" ]; then
    check_running_legacy
    printf 'running=%s\n' "$r"
    if [ "$r" = 1 ]; then
        printf 'lock=%s\n' "$l"
    fi
fi

printf 'smithagents_machine=1\n'
s="${SHELL%%"$nl"*}"
printf 'login_shell=%s\n' "$s"
if command -v tar >/dev/null 2>&1; then
    printf 'tar=1\n'
else
    printf 'tar=0\n'
fi
if [ -d "$h" ]; then
    printf 'home_exists=1\n'
else
    printf 'home_exists=0\n'
fi

od="$h/bin"
ok=1
ol=
ob=0
oc=0
oi=0
ow=
if [ -h "$od" ]; then
    ok=
elif [ -d "$od" ]; then
    if [ -r "$od" ] && [ -x "$od" ] && ls -A "$od" >/dev/null 2>&1; then
        ol=1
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
                        ob=1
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
            if [ -n "$ox" ]; then
                ok=
                oc=$((oc + 1))
                if [ "$oi" -lt 5 ]; then
                    case "${oe##*/}" in
                        *"$nl"*) ;;
                        *)
                            oi=$((oi + 1))
                            ow="${ow}bin_other=${oe##*/}${nl}"
                            ;;
                    esac
                fi
            fi
        done
        # shellcheck disable=SC2012
        ou="$(ls -A "$od" 2>/dev/null | wc -l | tr -d ' ')"
        if [ "$ou" != "$on" ] && [ "$ou" != "$((on + oa))" ]; then
            ok=
            ol=
        fi
        check_mounts "$od"
        if [ "$om" != 0 ]; then
            ok=
            ol=
        fi
    else
        ok=
    fi
elif [ -e "$od" ]; then
    ok=
fi

if [ -e "$od" ] || [ -h "$od" ]; then
    if [ -n "$ok" ]; then
        printf 'bin=ours\n'
    else
        printf 'bin=other\n'
    fi
else
    printf 'bin=none\n'
fi

d="$h"
while [ -n "$d" ]; do
    if [ -d "$d" ]; then
        break
    fi
    case "$d" in
        /) d= ;;
        */*) e="${d%/*}"; d="${e:-/}" ;;
        *) d= ;;
    esac
done
w=
if [ -n "$d" ]; then
    if [ -w "$d" ]; then
        w=1
    else
        w=0
    fi
fi
printf 'writable=%s\n' "$w"

k=
if [ -n "$d" ]; then
    k="$(df -Pk "$d" 2>/dev/null | { read -r _; read -r _ _ _ k y _; printf '%s %s' "$k" "$y"; })"
    y="${k#* }"
    k="${k%% *}"
    case "$y" in
        *%) ;;
        *) k= ;;
    esac
fi
printf 'free_kb=%s\n' "$k"

tm="$(command -v timeout 2>/dev/null)"
tu=
if [ -n "$tm" ] && "$tm" -k 1 3 true </dev/null >/dev/null 2>&1; then
    tu=1
    printf 'timeout=1\n'
else
    printf 'timeout=0\n'
fi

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
printf 'linger=%s\n' "$lg"

lk=
if [ -n "$lg" ]; then
    la="$("$tm" -k 1 3 busctl --timeout=2 get-property org.freedesktop.login1 \
        /org/freedesktop/login1 org.freedesktop.login1.Manager \
        KillUserProcesses </dev/null 2>/dev/null)" && \
    case "$la" in
        "b true") lk=1 ;;
        "b false") lk=0 ;;
    esac
fi
printf 'logout_kill=%s\n' "$lk"

um=
if [ "$lg" = 1 ] && [ -n "$lk" ]; then
    if "$tm" -k 1 3 busctl --user --timeout=2 get-property org.freedesktop.systemd1 \
        /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager Version </dev/null >/dev/null 2>&1; then
        um=1
    else
        um=0
    fi
fi
printf 'user_manager=%s\n' "$um"

o=
if only_digits "$port" && [ -r "/proc/net/tcp" ]; then
    x="$(printf '%04X' "$port")"
    o=0
    if command -v awk >/dev/null 2>&1; then
        set --
        [ -r "/proc/net/tcp" ] && set -- "$@" "/proc/net/tcp"
        [ -r "/proc/net/tcp6" ] && set -- "$@" "/proc/net/tcp6"
        if [ "$#" -gt 0 ] && awk -v p=":$x" '
            $4 == "0A" && substr($2, length($2) - length(p) + 1) == p { found = 1; exit 0 }
            END { exit(found ? 0 : 1) }
        ' "$@" 2>/dev/null; then
            o=1
        fi
    else
        for f in "/proc/net/tcp" "/proc/net/tcp6"; do
            if [ -r "$f" ]; then
                while read -r _ a _ st _; do
                    case "$a" in
                        *:"$x") [ "$st" = 0A ] && o=1 ;;
                    esac
                done < "$f"
            fi
        done
    fi
fi
printf 'port_listening=%s\n' "$o"

if [ -z "$ok" ] && [ -n "$ol" ]; then
    printf 'bin_daemon=%s\n' "$ob"
    printf 'bin_others=%s\n' "$oc"
    printf '%s' "$ow"
fi

ov=1
if [ -n "$d" ]; then
    od="$d"
    if [ -n "$ot" ] && [ -e "$ot" ]; then
        check_mounts "$d"
    else
        of="$({ df -P "$od" 2>/dev/null && echo smithagents_df=0; } | { read -r _; read -r x _ _ _ z y; read -r w; [ "$w" = smithagents_df=0 ] && [ "${z%?}"% = "$z" ] && printf '%s %s' "$x" "$y"; })"
        if [ -n "$of" ]; then
            ov=
        else
            of="$(stat -c %d "$od" 2>/dev/null || stat -f %d "$od" 2>/dev/null)"
            if only_digits "$of"; then
                ov=
            fi
        fi
    fi
fi
if [ -n "$ov" ]; then
    printf 'mounts=unknown\n'
else
    printf 'mounts=known\n'
fi
printf 'END %s\n' "$sn"
