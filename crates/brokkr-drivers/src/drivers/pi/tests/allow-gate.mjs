import assert from "node:assert/strict";
import load from "./allow-gate.mjs";

let handler;
let grants;
load({
    registerFlag(name, options) {
        assert.equal(name, "allow-bash");
        assert.equal(options.default, "");
    },
    getFlag(name) {
        assert.equal(name, "allow-bash");
        return grants;
    },
    on(name, callback) {
        assert.equal(name, "tool_call");
        handler = callback;
    },
});

grants = "ls,cargo,gh pr view,env,command,exec,xargs";
for (const [command, accepted] of [
    ["gh pr view 12", true],
    ["gh pr merge 12", false],
    ["gh pr view 12 && cargo test || ls; ls | ls & ls\nls", true],
    ["ls && gh pr merge 12", false],
    ["ls\ngh pr merge 12", false],
    ["", false],
    ["  \t ", false],
    ["&&", false],
    ["PATH=/tmp/example ls", false],
    ["/tmp/example/ls", false],
    ["ls `ls`", false],
    ["ls $(ls)", false],
    ["ls <(ls)", false],
    ["ls >(ls)", false],
    ["(ls)", false],
    ["{ ls; }", false],
    ["ls 'two words; harmless'", true],
    ["ls \"two words\"", true],
    ["'ls' -l", false],
    ["ls 'a\nnewline'", false],
    ["ls " + String.fromCharCode(92) + "\n-l", false],
    ["env ls", false],
    ["command ls", false],
    ["exec ls", false],
    ["xargs ls", false],
]) {
    const verdict = handler({toolName: "bash", input: {command}});
    assert.equal(verdict?.block === true, !accepted, command);
}

grants = "";
assert.equal(handler({toolName: "bash", input: {command: "ls"}}).block, true);
assert.equal(handler({toolName: "write"}), undefined);
