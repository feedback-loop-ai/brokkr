cwd: /var/tmp/probe-grok/work/l1-env
stdin: /dev/null
timeout: 300
env -i HOME=/var/tmp/probe-grok/homes/envp PATH=/usr/bin:/bin TMPDIR=/var/tmp/probe-grok/tmp SENTINEL_PARENT_SECRET=dummy-value-not-secret XAI_API_KEY_SENTINEL_NAME=dummy
argv: grok -p Run\ exactly\ this\ shell\ command\,\ unchanged\,\ and\ paste\ its\ full\ output:\ env\ \|\ cut\ -d=\ -f1\ \|\ sort\ \|\ tr\ \'\\n\'\ \'\ \' --output-format stream-json -m grok-4.7 --always-approve
