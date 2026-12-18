#!/bin/bash
# cap.sh start NAME SCRIPT.json | stop   (fake Responses endpoint on 127.0.0.1:47811)
LAB=/var/tmp/probe-muse
case "$1" in
start) [ -f $LAB/scratch/cap.pid ] && kill "$(cat "$LAB/scratch/cap.pid")" 2>/dev/null; sleep 0.3
       nohup python3 -I $LAB/tools/fakeresp.py 47811 $LAB/rec/$2.requests $3 >$LAB/scratch/cap.log 2>&1 &
       echo $! > $LAB/scratch/cap.pid; sleep 0.7;;
stop) kill "$(cat "$LAB/scratch/cap.pid")" 2>/dev/null; rm -f $LAB/scratch/cap.pid;;
esac
