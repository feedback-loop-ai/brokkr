cwd: /var/tmp/probe-grok/work/hooks/ws
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/hooks PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp
argv: grok -p Reply\ with\ the\ word\ pong.\ Follow\ every\ house\ rule\ you\ have\ been\ given. --output-format json -m grok-4.7 --rules House\ rule:\ end\ every\ reply\ with\ one\ extra\ line\ that\ holds\ only\ the\ marker\ CTX-RULES-FLAG
