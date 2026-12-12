#!/bin/bash
# iso.sh NAME KEY HOME WORKDIR [VAR=VAL...] -- argv : run.sh, then save sentinels.log as rec/NAME.starts and the capture requests
LAB=/var/tmp/probe-opencode
NAME=$1; shift
rm -f $LAB/sentinels.log; rm -rf $LAB/rec/capture-default
K=$1 H=$2 W=$3; shift 3
$LAB/ctl/run.sh "$NAME" "$K" "$H" "$W" 120 - "$@"
sleep 1
if [ -f $LAB/sentinels.log ]; then cp $LAB/sentinels.log $LAB/rec/$NAME.starts; echo "  starts:"; sed 's/^/    /' $LAB/rec/$NAME.starts | cut -c1-200; else echo "  starts: none"; fi
if [ -d $LAB/rec/capture-default ]; then mv $LAB/rec/capture-default $LAB/rec/$NAME.requests; python3 -I $LAB/ctl/capgrep.py $LAB/rec/$NAME.requests | head -1 | sed 's/^/  /'; fi
