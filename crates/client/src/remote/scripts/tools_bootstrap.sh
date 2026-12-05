#!/bin/sh
# Discover tools on the remote matching CommandFinder's trust and ordering rules.
# Args: $1 = sentinel nonce, $2 = fixed dir 0, $3 = fixed dir 1, [$4 = daemon home]

sn="$1"
fixed0="$2"
fixed1="$3"
h_arg="$4"

if [ -n "$h_arg" ]; then
    case "$h_arg" in
        [~]/*)
            if [ -n "$HOME" ]; then
                case "$HOME" in
                    /*) h_arg="$HOME/${h_arg#??}" ;;
                    *) h_arg= ;;
                esac
            else
                h_arg=
            fi
            ;;
        /*) ;;
        *) h_arg= ;;
    esac
    if [ -n "$h_arg" ] && [ -x "$h_arg/bin/smithagentsd" ]; then
        if "$h_arg/bin/smithagentsd" --help </dev/null 2>/dev/null | grep -q 'verify-copy'; then
            exec "$h_arg/bin/smithagentsd" tools --fixed-dir "$fixed0" --fixed-dir "$fixed1" --sentinel "$sn"
        fi
    fi
fi

nl="$(printf 'x\nx')"
nl="${nl#x}"
nl="${nl%x}"

tm="$(command -v timeout 2>/dev/null)"
case "$tm" in
    /*) ;;
    *) tm= ;;
esac
tu=
if [ -n "$tm" ] && "$tm" -k 1 3 true </dev/null >/dev/null 2>&1; then
    tu=1
fi

pl=
pp=
if [ -z "$tu" ]; then
    pl="$(command -v perl 2>/dev/null)"
    case "$pl" in
        /*) ;;
        *) pl= ;;
    esac
    if [ -n "$pl" ] && "$pl" -e 'exit 0' </dev/null >/dev/null 2>&1; then
        pp='@n = splice @ARGV, 0, 1; pipe RD, WR; pipe OK, GO; @w = fork; exit 126 if grep { not defined } @w; if (@w[0]) { close WR; close OK; @x = <RD>; close RD; setpgrp; print GO 1; close GO; exec @ARGV; exit 127 } @t = getppid; close RD; close WR; close GO; @g = <OK>; close OK; exit unless @g; close STDIN; close STDOUT; close STDERR; for (1 .. 10 * @n[0]) { exit unless getppid == @t[0]; select undef, undef, undef, 0.1 } exit unless getppid == @t[0]; kill -15, @t; for (1 .. 10) { exit unless kill 0, -@t[0]; select undef, undef, undef, 0.1 } kill -9, @t'
    else
        pl=
    fi
fi

run_bounded_5s() {
    if [ -n "$tu" ]; then
        "$tm" -k 1 5 "$@"
    elif [ -n "$pl" ]; then
        "$pl" -e "$pp" 5 "$@"
    else
        "$@"
    fi
}

resolve_login_path() {
    p=
    if [ -n "$SHELL" ]; then
        sh_base="${SHELL##*/}"
        case "$sh_base" in
            csh|tcsh)
                p="$(printf 'echo ""\nprintf "smithagents_path="\nprintenv PATH\n' \
                    | run_bounded_5s "$SHELL" -l 2>/dev/null \
                    | sed -n 's/^smithagents_path=//p' | tail -n 1)"
                ;;
            fish)
                p="$(run_bounded_5s "$SHELL" -l -c 'echo ""; printf "smithagents_path="; printenv PATH' \
                    </dev/null 2>/dev/null \
                    | sed -n 's/^smithagents_path=//p' | tail -n 1)"
                ;;
            *)
                p="$(run_bounded_5s "$SHELL" -lc 'echo; printf smithagents_path=; printenv PATH' \
                    </dev/null 2>/dev/null \
                    | sed -n 's/^smithagents_path=//p' | tail -n 1)"
                ;;
        esac
    fi
    [ -n "$p" ] || p="$PATH"
}

resolve_login_path

# Build search path matching CommandFinder::default()
fp=
fr="$p:"
while [ -n "$fr" ]; do
    fd="${fr%%:*}"
    fr="${fr#*:}"
    case "$fd" in
        /*) fp="$fp:$fd" ;;
    esac
done

fm="$MISE_DATA_DIR"
if [ -n "$fm" ]; then
    :
elif [ -n "$XDG_DATA_HOME" ]; then
    fm="$XDG_DATA_HOME/mise"
elif [ -n "$HOME" ]; then
    fm="$HOME/.local/share/mise"
fi
fs=
if [ -n "$fm" ]; then
    fs="$fm/shims"
fi
fh=
if [ -n "$HOME" ]; then
    fh="$HOME/.local/bin"
fi
for fd in "$fs" "$fixed0" "$fixed1" "$fh"; do
    case "$fd" in
        *:*) ;;
        /*) fp="$fp:$fd" ;;
    esac
done
fp="${fp#:}"

mode_and_owner() {
    # shellcheck disable=SC2012
    fo="$(ls -lndL "$1" 2>/dev/null | { read -r w _ z _; printf '%s %s' "$w" "$z"; })"
    fw="${fo#* }"
    fo="${fo%% *}"
}

fu="$(id -u 2>/dev/null)"

is_trusted_entry() {
    dir="$1"
    cmd="$2"
    fk=
    mode_and_owner "$dir"
    case "$fo" in
        d*) fk=1 ;;
    esac
    case "$fo" in
        ????????w*) fk= ;;
        ?????w*) [ "$fw" = 0 ] || [ "$fw" = "$fu" ] || fk= ;;
    esac
    if [ -n "$fk" ]; then
        fk=
        mode_and_owner "$dir/$cmd"
        case "$fo" in
            -*) fk=1 ;;
        esac
        case "$fo" in
            ?????w*|????????w*) fk= ;;
        esac
        [ "$fw" = 0 ] || [ "$fw" = "$fu" ] || fk=
        case "$fo" in
            ???[xs]*|??????[xs]*|?????????[xt]*) ;;
            *) fk= ;;
        esac
    fi
}

printf 'BEGIN %s\n' "$sn"
printf 'smithagents_tools=1\n'

for c in git mise claude agy codex; do
    s="$fp"
    b=
    if [ "$c" = git ]; then
        s="$p"
        b="$(PATH="$p"; command -v "$c" 2>/dev/null)"
    else
        fr="$fp:"
        while [ -n "$fr" ]; do
            fd="${fr%%:*}"
            fr="${fr#*:}"
            if [ -n "$fd" ] && [ -e "$fd/$c" ]; then
                is_trusted_entry "$fd" "$c"
                if [ -n "$fk" ]; then
                    b="$fd/$c"
                    fr=
                fi
            fi
        done
    fi
    case "$b" in
        *"$nl"*) b= ;;
        /*) ;;
        *) b= ;;
    esac
    v=
    if [ -n "$b" ]; then
        v="$({
            PATH="$s"
            MISE_DISABLE_UPDATE_WARNING=1
            MISE_STATE_DIR=/dev/null/mise
            CODEX_HOME=/dev/null/codex
            MISE_NOT_FOUND_AUTO_INSTALL=false
            export PATH MISE_DISABLE_UPDATE_WARNING MISE_STATE_DIR CODEX_HOME MISE_NOT_FOUND_AUTO_INSTALL
            cd / || exit 1
            if [ "$c" = agy ]; then
                AGY_CLI_DISABLE_AUTO_UPDATE=true
                export AGY_CLI_DISABLE_AUTO_UPDATE
            fi
            run_bounded_5s "$b" --version </dev/null 2>/dev/null
            x="$?"
            printf '\nsmithagents_exit=%s\n' "$x"
            printf '%4096s' ''
        } 2>/dev/null | dd bs=1 count=4096 2>/dev/null | {
            first=
            seen=
            while IFS= read -r line; do
                if [ "${line#smithagents_exit=}" = "$line" ]; then
                    [ -n "$seen" ] || first="$line"
                    seen=1
                else
                    [ "$line" = "smithagents_exit=0" ] && printf '%s' "$first"
                    break
                fi
            done
        })"
    fi
    printf '%s=%s\n' "$c" "$b"
    printf '%s_version=%s\n' "$c" "$v"
done

printf 'END %s\n' "$sn"
