// Reads the subset of YAML this repository's workflows are written in (block mappings, block lists,
// `|` text, quoted and plain scalars, `{}`, a flow list of plain words), so a test, and the export reading the template's release workflow, need no package to read them. Anything else
// is refused by line, so a workflow that outgrows the subset fails the test rather than being misread.

const indentOf = (line) => line.length - line.trimStart().length;
const skippable = (line) => line.trim() === '' || line.trimStart().startsWith('#');

/** A quoted value's text and whatever follows its closing quote, which may only be a comment. */
function quoted(s) {
  let end = 1;
  if (s[0] === '"') {
    while (end < s.length && s[end] !== '"') end += s[end] === '\\' ? 2 : 1;
  } else {
    while (end < s.length && !(s[end] === "'" && s[end + 1] !== "'")) end += s[end] === "'" ? 2 : 1;
  }
  if (end >= s.length) throw new Error(`workflow-yaml.mjs finds no closing quote in ${s}`);
  const after = s.slice(end + 1);
  if (after.trim() !== '' && !/^\s+#/.test(after)) throw new Error(`workflow-yaml.mjs reads nothing but a comment after a quoted value; found ${s}`);
  if (s[0] === "'") return s.slice(1, end).replace(/''/g, "'");
  try {
    return JSON.parse(s.slice(0, end + 1));
  } catch {
    throw new Error(`workflow-yaml.mjs reads a double quoted value with JSON's escapes only; found ${s}`);
  }
}

// A value on one line, as YAML reads it: quoted, or plain with a comment (" #" on) cut off. A form this reader does not read (a flow
// mapping, an anchor, an alias, a tag, a directive, a block value, text holding ": ") is refused, never read as plain text.
function scalar(text) {
  const t = text.trim();
  if (t.startsWith('"') || t.startsWith("'")) return quoted(t);
  const s = t.replace(/(?:^|\s)#.*$/, '').trim();
  if (s === '{}') return {};
  if (s === '[]') return [];
  // A flow list of plain words, as `needs: [verify, push-component]`; one with quotes, commas or brackets inside is refused.
  if (/^\[.*\]$/.test(s)) {
    const items = s.slice(1, -1).split(',').map((item) => item.trim());
    if (items.some((item) => !/^[A-Za-z_][\w-]*$/.test(item))) throw new Error(`workflow-yaml.mjs reads a flow list of plain words only; found ${s}`);
    return items;
  }
  if (/^[{&*!%@`|>?]/.test(s) || /^-(\s|$)/.test(s) || /:(\s|$)/.test(s)) throw new Error(`workflow-yaml.mjs does not read the value ${s}: a flow mapping, an anchor, an alias, a tag, a block value or a mapping inside a value`);
  if (s === 'true') return true;
  if (s === 'false') return false;
  if (/^-?\d+$/.test(s)) return Number(s);
  return s;
}

export function parseWorkflow(text) {
  const lines = text.split('\n');
  let i = 0;
  const peek = () => {
    while (i < lines.length && skippable(lines[i])) i++;
    return i < lines.length ? lines[i] : null;
  };
  const isItem = (line) => /^-(\s|$)/.test(line.trimStart());

  function literal(parentIndent) {
    const out = [];
    let base = null;
    while (i < lines.length) {
      const line = lines[i];
      if (line.trim() === '') {
        out.push('');
        i++;
        continue;
      }
      if (indentOf(line) <= parentIndent) break;
      base ??= indentOf(line);
      out.push(line.slice(base));
      i++;
    }
    while (out.length > 0 && out[out.length - 1] === '') out.pop();
    return `${out.join('\n')}\n`;
  }

  function list(indent) {
    const out = [];
    for (let line = peek(); line !== null && indentOf(line) === indent && isItem(line); line = peek()) {
      const rest = line.slice(indent + 2);
      if (/^[A-Za-z_][\w-]*:(\s|$)/.test(rest)) {
        lines[i] = `${' '.repeat(indent + 2)}${rest}`;
        out.push(mapping(indent + 2));
      } else {
        i++;
        out.push(scalar(rest));
      }
    }
    return out;
  }

  function mapping(indent) {
    const out = {};
    for (let line = peek(); line !== null && indentOf(line) === indent && !isItem(line); line = peek()) {
      const match = /^([A-Za-z_][\w-]*):(?:\s+(.*))?$/.exec(line.trim());
      if (!match) throw new Error(`workflow-yaml.mjs cannot read line ${i + 1}: ${line}`);
      const [, key, written] = match;
      // A value that is all comment is no value: the key's value is on the lines below it.
      const value = written?.startsWith('#') ? '' : written;
      if (Object.hasOwn(out, key)) throw new Error(`workflow-yaml.mjs finds the key ${key} twice in one mapping, at line ${i + 1}`);
      i++;
      if (value === undefined || value === '') {
        const next = peek();
        if (next === null) out[key] = null;
        else if (isItem(next) && indentOf(next) >= indent) out[key] = list(indentOf(next));
        else if (indentOf(next) > indent) out[key] = mapping(indentOf(next));
        else out[key] = null;
      } else if (value === '|') out[key] = literal(indent);
      else if (/^[|>][+-]?$/.test(value)) throw new Error(`workflow-yaml.mjs reads only \`|\` text; line ${i}: ${line}`);
      else out[key] = scalar(value);
    }
    return out;
  }

  const document = mapping(0);
  if (peek() !== null) throw new Error(`workflow-yaml.mjs stopped at line ${i + 1}: ${lines[i]}`);
  return document;
}
