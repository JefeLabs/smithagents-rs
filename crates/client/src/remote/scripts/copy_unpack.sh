#!/bin/sh
# Unpack a bundle tar stream into <home>/bin.part and invoke smithagentsd verify-copy.
# Must remain single-quote-safe (no single quote, backslash, or exclamation mark)
# because stdin carries the tar stream and ssh runs this via sh -c.
# Args: $1 = sentinel nonce, $2 = daemon home, $3 = expected version line, $4 = entries, $5 = mount table
sn="$1"; h="$2"; v="$3"; w="$4"; ot="$5";
fail_cp() { printf "BEGIN %s" "$sn"; echo; echo "copied=0"; printf "failed=%s" "$1"; echo; printf "END %s" "$sn"; echo; exit 0; };
case "$h" in [~]/*)
  if [ -z "$HOME" ]; then fail_cp "HOME is not set"; fi;
  case "$HOME" in /*) h="$HOME/${h#??}";; *) fail_cp "HOME is not an absolute path";; esac;;
esac;
case "$h" in /*) ;; *) fail_cp "the folder is not an absolute path there";; esac;
q="$w"; t=; while [ -n "$q" ]; do case "$q" in [0123456789]*) q="${q#?}"; t=1;; *) q=; t=;; esac; done;
if [ -z "$t" ]; then fail_cp "the number of entries sent is not a number"; fi;
oq="$(printf "x"; echo; printf "x")"; oq="${oq#x}"; oq="${oq%x}";
only_dig() { od_in="$1"; od_q="$od_in"; od_t=; while [ -n "$od_q" ]; do case "$od_q" in [0123456789]*) od_q="${od_q#?}"; od_t=1;; *) od_q=; od_t=;; esac; done; [ -n "$od_t" ]; };
check_mounts_cp() {
  od="$1"; os=; ov=1;
  if [ -n "$ot" ] && [ -e "$ot" ]; then
    op=; oh=;
    if [ -r "$ot" ]; then
      oh="$(printf "%s" "$oq" | od -c 2>/dev/null)"; oh="${oh%%n*}"; oh="${oh#"${oh%?}"}";
      if [ "${#oh}" = 1 ] && [ "$(printf "%b" "${oh}0101")" = A ]; then :;
      else oh="$(awk -v f=%c "BEGIN{printf f,92}" </dev/null 2>/dev/null)";
        if [ "${#oh}" = 1 ] && [ "$(printf "%b" "${oh}0101")" = A ]; then :; else oh=""; fi;
      fi;
      if [ -n "$oh" ]; then
        oj="$(printf "%b" "${oh}0011")";
        op="$(CDPATH="" cd -P "$od" 2>/dev/null >/dev/null && pwd -P)";
      fi;
    fi;
    if [ -n "$op" ]; then
      oz=; o2=; or="$op";
      while [ -n "$or" ]; do
        ou="${or%"${or#?}"}"; o3="${or#?}";
        if [ "$o3" = "$or" ]; then op=; break; fi; or="$o3";
        if [ "$ou" = " " ]; then ou="${oh}040";
        elif [ "$ou" = "$oj" ]; then ou="${oh}011";
        elif [ "$ou" = "$oq" ]; then ou="${oh}012";
        elif [ "$ou" = "$oh" ]; then ou="${oh}134"; fi;
        oz="$oz$ou";
        if [ "$ou" = "#" ]; then ou="${oh}043"; fi;
        o2="$o2$ou";
      done;
      if [ -n "$op" ]; then
        while read -r oy oy oy oy oy ou; do
          if [ -n "$oy" ]; then
            case "$oy" in "$oz"|"$oz"/*|"$o2"|"$o2"/*) os=1; ov=; break;; /) ov=;; esac;
            case "$oz" in "$oy"/*) ov=;; esac;
            case "$o2" in "$oy"/*) ov=;; esac;
          fi;
        done < "$ot";
      fi;
    fi;
  else
    of="$({ df -P "$od" 2>/dev/null && echo smithagents_df=0; } | { read -r x; read -r x y y y z y; read -r w_df; [ "$w_df" = smithagents_df=0 ] && [ "${z%?}"% = "$z" ] && printf "%s %s" "$x" "$y"; })";
    og="$({ df -P "$od/.." 2>/dev/null && echo smithagents_df=0; } | { read -r x; read -r x y y y z y; read -r w_df; [ "$w_df" = smithagents_df=0 ] && [ "${z%?}"% = "$z" ] && printf "%s %s" "$x" "$y"; })";
    if [ -n "$of" ] && [ -n "$og" ]; then
      ov=; if [ "$og" = "$of" ]; then :; else os=1; fi;
      for oe in "$od"/* "$od"/.*; do
        case "${oe##*/}" in .|..) ;; *)
          if [ -h "$oe" ]; then :; elif [ -d "$oe" ]; then
            og="$({ df -P "$oe" 2>/dev/null && echo smithagents_df=0; } | { read -r x; read -r x y y y z y; read -r w_df; [ "$w_df" = smithagents_df=0 ] && [ "${z%?}"% = "$z" ] && printf "%s %s" "$x" "$y"; })";
            if [ -z "$og" ]; then ov=1; elif [ "$og" = "$of" ]; then :; else os=1; fi;
          fi;;
        esac;
      done;
    fi;
    if [ -z "$os" ] && [ -n "$ov" ]; then
      of="$(stat -c %d "$od" 2>/dev/null || stat -f %d "$od" 2>/dev/null)"; only_dig "$of" || of=;
      og="$(stat -c %d "$od/.." 2>/dev/null || stat -f %d "$od/.." 2>/dev/null)"; only_dig "$og" || og=;
      if [ -n "$of" ] && [ -n "$og" ]; then
        ov=; if [ "$og" = "$of" ]; then :; else os=1; fi;
        for oe in "$od"/* "$od"/.*; do
          case "${oe##*/}" in .|..) ;; *)
            if [ -h "$oe" ]; then :; elif [ -d "$oe" ]; then
              og="$(stat -c %d "$oe" 2>/dev/null || stat -f %d "$oe" 2>/dev/null)"; only_dig "$og" || og=;
              if [ -z "$og" ]; then ov=1; elif [ "$og" = "$of" ]; then :; else os=1; fi;
            fi;;
          esac;
        done;
      fi;
    fi;
    if [ -z "$os" ] && [ -z "$ov" ]; then
      if find "$od" -xdev >/dev/null 2>&1; then
        of="$(find "$od" -xdev 2>/dev/null | wc -l | tr -d " ")";
        if only_dig "$of"; then
          og="$(find "$od" 2>/dev/null | head -n "$((of + 1))" | wc -l | tr -d " ")";
          if [ "$og" = "$of" ]; then :; else os=1; fi;
        else ov=1; fi;
      else ov=1; fi;
    fi;
  fi;
  om=; if [ -n "$os" ]; then om=1; elif [ -z "$ov" ]; then om=0; fi;
};
check_ours_cp() {
  od="$1"; ok=1;
  if [ -h "$od" ]; then ok=;
  elif [ -d "$od" ]; then
    if [ -r "$od" ] && [ -x "$od" ] && ls -A "$od" >/dev/null 2>&1; then
      on=0; oa=0;
      for oe in "$od"/* "$od"/.*; do
        ox=1;
        case "${oe##*/}" in
          .|..) ox= ;;
          smithagentsd) on=$((on + 1)); if [ -h "$oe" ]; then :; elif [ -f "$oe" ]; then ox=; fi;;
          plugins) on=$((on + 1)); if [ -h "$oe" ]; then :; elif [ -d "$oe" ]; then ox=; fi;;
          *)
            if [ -e "$oe" ] || [ -h "$oe" ]; then
              on=$((on + 1)); ou="${oe##*/}";
              while :; do case "$ou" in *"$oq"*) ou="${ou#*"$oq"}"; oa=$((oa + 1));; *) break;; esac; done;
            else ox=; fi;;
        esac;
        if [ -n "$ox" ]; then ok=; fi;
      done;
      # shellcheck disable=SC2012
      ou="$(ls -A "$od" 2>/dev/null | wc -l | tr -d " ")";
      if [ "$ou" = "$on" ] || [ "$ou" = "$((on + oa))" ]; then :; else ok=; fi;
      check_mounts_cp "$od";
      if [ "$om" = 0 ]; then :; else ok=; fi;
    else ok=; fi;
  elif [ -e "$od" ]; then ok=; fi;
};
n="$h/bin.new"; k="$h/bin.part"; b="$h/bin"; o="$h/bin.old";
for check_pair in "bin:$b" "bin.old:$o" "bin.part:$k" "bin.new:$n"; do
  cp_name="${check_pair%%:*}"; cp_dir="${check_pair#*:}";
  check_ours_cp "$cp_dir";
  if [ -z "$ok" ]; then
    printf "BEGIN %s" "$sn"; echo; echo "copied=0"; printf "not_ours=%s" "$cp_name"; echo; printf "END %s" "$sn"; echo; exit 0;
  fi;
done;
if [ -d "$h" ]; then :; else
  e="$(mkdir -p "$h" 2>&1 && chmod 700 "$h" 2>&1)" || {
    x="$?"; fail_cp "$(printf "%s" "${e:-mkdir exited with code $x}" | tail -n 1)"; };
fi;
d="$h/run";
if [ -d "$d" ]; then :; else
  e="$(mkdir -p "$d" 2>&1 && chmod 700 "$d" 2>&1)" || {
    x="$?"; fail_cp "$(printf "%s" "${e:-mkdir exited with code $x}" | tail -n 1)"; };
fi;
ld="$d/control.lock.d"; lh=;
rel_lock() { if [ -n "$lh" ] && [ -f "$ld/pid" ] && [ "$(cat "$ld/pid" 2>/dev/null)" = "$$" ]; then rm -f "$ld/pid" 2>/dev/null; rmdir "$ld" 2>/dev/null; fi; lh=; };
waited=0;
while [ "$waited" -lt 25 ]; do
  if mkdir "$ld" 2>/dev/null; then
    chmod 700 "$ld" 2>/dev/null; printf "%s" "$$" > "$ld/pid"; echo >> "$ld/pid"; lh=1; trap "rel_lock" EXIT INT TERM HUP; break;
  fi;
  if [ -f "$ld/pid" ]; then
    lp="$(cat "$ld/pid" 2>/dev/null)"; q="$lp"; t=; while [ -n "$q" ]; do case "$q" in [0123456789]*) q="${q#?}"; t=1;; *) q=; t=;; esac; done;
    if [ -n "$t" ] && kill -0 "$lp" 2>/dev/null; then :; else rm -f "$ld/pid" 2>/dev/null; rmdir "$ld" 2>/dev/null; continue; fi;
  fi;
  if sleep 0.2 2>/dev/null; then waited=$((waited + 1)); else sleep 1; waited=$((waited + 5)); fi;
done;
if [ -z "$lh" ]; then printf "BEGIN %s" "$sn"; echo; echo "operation_in_progress=1"; printf "END %s" "$sn"; echo; exit 0; fi;
if [ -h "$k" ] || [ -h "$n" ]; then fail_cp "an earlier copy could not be removed there"; fi;
rm -rf "$k" "$n" 2>/dev/null;
if [ -e "$k" ] || [ -h "$k" ] || [ -e "$n" ] || [ -h "$n" ]; then fail_cp "an earlier copy could not be removed there"; fi;
e="$(mkdir -m 700 "$k" 2>&1)" || {
  x="$?"; fail_cp "$(printf "%s" "${e:-mkdir exited with code $x}" | tail -n 1)"; };
e="$(tar -x -f - -C "$k" 2>&1 >/dev/null)" || {
  x="$?"; rm -rf "$k" 2>/dev/null; fail_cp "$(printf "%s" "${e:-tar exited with code $x}" | head -n 1)"; };
c="$(find "$k" 2>/dev/null | sed 1d | wc -l | tr -d " ")";
if [ "$c" = "$w" ]; then :; else
  rm -rf "$k"; fail_cp "the copy was cut short";
fi;
tm="$(command -v timeout)";
if [ -n "$tm" ] && "$tm" -k 1 3 true </dev/null >/dev/null 2>&1; then set -- "$tm" -k 1 5; else set --; fi;
g=;
if [ -f "$k/smithagentsd" ]; then
  g="$("$@" "$k/smithagentsd" --version </dev/null 2>/dev/null | dd ibs=1 count=4096 2>/dev/null | head -n 1)";
fi;
if [ -n "$v" ] && [ "$g" = "$v" ]; then
  if "$k/smithagentsd" --help </dev/null 2>/dev/null | grep -q "verify-copy"; then
    vc="$("$k/smithagentsd" verify-copy --home "$h" --version "$v" --entries "$w" --mount-table "$ot" --lock-held --sentinel "$sn" </dev/null 2>/dev/null)";
    case "$vc" in *"BEGIN $sn"*"END $sn"*) printf "%s" "$vc"; echo; exit 0;; esac;
  fi;
  if [ -e "$n" ] || [ -h "$n" ]; then rm -rf "$k"; fail_cp "an earlier copy could not be removed there"; fi;
  e="$(mv "$k" "$n" 2>&1)" || {
    x="$?"; rm -rf "$k" 2>/dev/null; fail_cp "$(printf "%s" "${e:-mv exited with code $x}" | tail -n 1)"; };
  printf "BEGIN %s" "$sn"; echo; echo "copied=1"; printf "END %s" "$sn"; echo;
else
  rm -rf "$k"; printf "BEGIN %s" "$sn"; echo; echo "copied=0"; printf "got=%s" "$g"; echo; printf "END %s" "$sn"; echo;
fi
