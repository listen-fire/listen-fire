// Reads the subset of YAML this repository's workflows are written in (block mappings, block lists,
// `|` text, quoted and plain scalars, `{}`, a flow list of plain words), so a test, and the export reading the template's release workflow, need no package to read them. Anything else
// is refused by line, so a workflow that outgrows the subset fails the test rather than being misread.

const indentOf = (line) => line.length - line.trimStart().length;
const skippable = (line) => line.trim() === '' || line.trimStart().startsWith('#');

function scalar(text) {
  const s = text.trim();
  if (s === '{}') return {};
  if (s === '[]') return [];
  // A flow list of plain words, as `needs: [verify, push-component]`; one with quotes, commas or brackets inside is refused.
  if (/^\[.*\]$/.test(s)) {
    const items = s.slice(1, -1).split(',').map((item) => item.trim());
    if (items.some((item) => !/^[A-Za-z_][\w-]*$/.test(item))) throw new Error(`workflow-yaml.mjs reads a flow list of plain words only; found ${s}`);
    return items;
  }
  if (/^".*"$/.test(s)) return JSON.parse(s);
  if (/^'.*'$/.test(s)) return s.slice(1, -1).replace(/''/g, "'");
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
      const [, key, value] = match;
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
