// The gate accepts a conservative subset of shell syntax. Split only on
// unquoted control operators. The prefix comparison uses literal words,
// and shell expansions, escapes, redirections and grouping are refused.
const tokens = /[ \t]+|&&|\|\||[;|&\n]|'[^'\n]*'|"[^"\n]*"|[A-Za-z0-9_.,:/=@%+-]+/gy;
const separators = /^(?:&&|\|\||[;|&\n])$/;
const dangerous = /[`$\\(){}<>]/;
const dispatchers = new Set(["env", "command", "exec", "xargs", "eval", "builtin",
    "source", ".", "alias", "trap", "enable", "time", "coproc", "if", "then",
    "elif", "else", "fi", "for", "in", "case", "esac", "while", "until", "do", "done"]);

function segments(command) {
    if (dangerous.test(command)) return [];
    const result = [];
    let words = [];
    let word = "";
    tokens.lastIndex = 0;
    while (tokens.lastIndex < command.length) {
        const match = tokens.exec(command);
        if (!match) return [];
        const token = match[0];
        if (separators.test(token) || /^[ \t]/.test(token)) {
            if (word) words.push(word);
            word = "";
            if (separators.test(token)) {
                if (!words.length) return [];
                result.push(words);
                words = [];
            }
        } else {
            word += token;
        }
    }
    if (word) words.push(word);
    if (!words.length) return [];
    result.push(words);
    return result;
}

function admitted(words, grants) {
    const name = words[0];
    if (name.includes("/") || name.includes("=") || dispatchers.has(name)) return false;
    return grants.some(grant => grant.every((word, index) => word === words[index]));
}

export default function (pi) {
    pi.registerFlag("allow-bash", {
        description: "Comma-separated command prefixes the bash tool may run",
        type: "string",
        default: "",
    });
    pi.on("tool_call", event => {
        if (event.toolName !== "bash") return;
        const raw = pi.getFlag("allow-bash");
        const grants = typeof raw === "string" ? raw.split(",")
            .map(entry => entry.trim())
            .filter(entry => /^[A-Za-z0-9_.-]+(?: [A-Za-z0-9_.-]+)*$/.test(entry))
            .map(entry => entry.split(" ")) : [];
        const command = event.input?.command;
        const parts = typeof command === "string" ? segments(command) : [];
        if (parts.length && parts.every(words => admitted(words, grants))) return;
        return {block: true, reason: "brokkr allow-gate: bash command outside the granted prefixes"};
    });
}
