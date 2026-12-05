#!/bin/sh
# Verify an isolated SSH connection (ControlPath=none, ControlMaster=no).
# Args: $1 = sentinel nonce

sn="$1"
printf 'BEGIN %s\n' "$sn"
printf 'smithagents_alone=1\n'
printf 'END %s\n' "$sn"
