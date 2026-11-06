#!/usr/bin/env bash
# usage: harness_resume.sh LABELS OUT [harness args...]  -- resumes OUT from its line count (incremental binary)
set -u
H=/home/user/ic-models/deployed/target2/release/deployed-harness
L=$1; O=$2; shift 2
total=$(python3 -c "import json,sys;print(sum(1 for l in open(sys.argv[1]) if json.loads(l)['kind'] in ('amount','date','serial')))" "$L")
for kv in "$@"; do :; done
case " $* " in *" --text "*) total=$(wc -l < "$L");; esac
# salvage complete lines of a killed run's .part before resuming
if [ -f "$O.part" ]; then python3 -c "
import json,sys
with open(sys.argv[2],'a') as o:
    for l in open(sys.argv[1]):
        try: json.loads(l); o.write(l if l.endswith('\\n') else l+'\\n')
        except Exception: break" "$O.part" "$O"; rm -f "$O.part"; fi
have=0; [ -f "$O" ] && have=$(wc -l < "$O")
if [ "$have" -ge "$total" ]; then echo "done $O"; exit 0; fi
$H --labels "$L" --out "$O.part" --offset "$have" "$@" && cat "$O.part" >> "$O" && rm -f "$O.part"
echo "finished $O $(wc -l < "$O")/$total"
