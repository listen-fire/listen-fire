// What the published engine loads at run time must be what its installed copy has: a package it reaches
// that only its development install carries (a workspace alias of a devDependency) makes
// `@listen-fire/engine` fail to load when installed alone.

import * as fs from 'node:fs';
import { builtinModules } from 'node:module';
import * as path from 'node:path';

import * as ts from 'typescript';

const ENGINE = path.resolve(__dirname, '../..');
const SKIPPED = new Set(['node_modules', 'dist', '__test__', '__conformance__', 'bench']);

type Manifest = { dependencies?: Record<string, string>; devDependencies?: Record<string, string> };

function sources(dir: string, found: string[] = []): string[] {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (SKIPPED.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) sources(full, found);
    else if (/\.tsx?$/.test(entry.name) && !entry.name.endsWith('.d.ts') && !/\.(unit|int)\.test\.ts$/.test(entry.name)) found.push(full);
  }
  return found;
}

/** The bare specifiers a file still loads once its types are erased. */
function loadedSpecifiers(file: string): string[] {
  const source = ts.createSourceFile(file, fs.readFileSync(file, 'utf8'), ts.ScriptTarget.Latest, true);
  const found: string[] = [];
  const visit = (node: ts.Node): void => {
    if (ts.isImportDeclaration(node) && ts.isStringLiteral(node.moduleSpecifier)) {
      const clause = node.importClause;
      const bindings = clause?.namedBindings;
      const typesOnly = clause !== undefined && (clause.isTypeOnly || (clause.name === undefined && bindings !== undefined && ts.isNamedImports(bindings) && bindings.elements.length > 0 && bindings.elements.every((element) => element.isTypeOnly)));
      if (!typesOnly) found.push(node.moduleSpecifier.text);
    } else if (ts.isExportDeclaration(node) && node.moduleSpecifier !== undefined && ts.isStringLiteral(node.moduleSpecifier) && !node.isTypeOnly) {
      found.push(node.moduleSpecifier.text);
    } else if (ts.isCallExpression(node) && node.arguments.length > 0 && ts.isStringLiteral(node.arguments[0]!)) {
      const callee = node.expression;
      const isRequire = ts.isIdentifier(callee) && callee.text === 'require';
      if (isRequire || callee.kind === ts.SyntaxKind.ImportKeyword) found.push(node.arguments[0]!.text);
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return found.filter((specifier) => !specifier.startsWith('.'));
}

function packageOf(specifier: string): string {
  const parts = specifier.split('/');
  return specifier.startsWith('@') ? parts.slice(0, 2).join('/') : parts[0]!;
}

describe('the engine package, as published', () => {
  it('loads at run time only packages its dependencies list', () => {
    const manifest = JSON.parse(fs.readFileSync(path.join(ENGINE, 'package.json'), 'utf8')) as Manifest;
    const dependencies = new Set(Object.keys(manifest.dependencies ?? {}));
    // A workspace alias (`module-kit` for `@listen-fire/module-kit`) is published under the name it aliases.
    const aliases = new Map(
      Object.entries(manifest.devDependencies ?? {}).flatMap(([alias, range]) => {
        const named = /^workspace:(@[^@]+\/[^@]+)@/.exec(range);
        return named === null ? [] : [[alias, named[1]!] as const];
      }),
    );
    const builtins = new Set(builtinModules);

    const unlisted = sources(ENGINE).flatMap((file) =>
      loadedSpecifiers(file)
        .map(packageOf)
        .filter((name) => !name.startsWith('node:') && !builtins.has(name))
        .map((name) => aliases.get(name) ?? name)
        .filter((name) => !dependencies.has(name))
        .map((name) => `${path.relative(ENGINE, file)} loads ${name}`),
    );

    expect(unlisted).toEqual([]);
  });
});

// A kit older than the one that reads the step call's figure never sends it to a module's model asks: a capped
// run beside it passes its cap with no sign, and the wire carries no kit version for the engine to read at run time.
// The engine's range on the kit is the only place that refuses the pair.
test('the engine runs beside a module kit that carries the step call budget, or none', () => {
  const manifest: { peerDependencies?: Record<string, string>; peerDependenciesMeta?: Record<string, { optional?: boolean }> } = JSON.parse(fs.readFileSync(path.join(ENGINE, 'package.json'), 'utf8'));
  expect(manifest.peerDependencies?.['@listen-fire/module-kit']).toBe('>=0.18.1 <1.0.0');
  expect(manifest.peerDependenciesMeta?.['@listen-fire/module-kit']).toEqual({ optional: true });
});
