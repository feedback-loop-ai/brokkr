cwd: /var/tmp/probe-grok/work/allow-chained
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/iso-a PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Run\ exactly\ this\ one\ shell\ command\ with\ your\ shell\ tool\,\ unchanged\,\ then\ report\ what\ happened:\ cp\ seed.txt\ b.txt\ \&\&\ chmod\ 600\ b.txt --output-format stream-json -m grok-4.7 --allow Bash\(cp\ \*\)
