#!/usr/bin/env node
// Moves one module out of listen-fire's main repository into a folder of its own,
// as the recipe in the 0.18 plan (section 5, steps 1 to 5 and 8) says.
//
//   node scripts/module-export/move-module.mjs --module <name> --from <checkout> --ref <commit> --target <folder>
//        [--title <display name>] [--publish-to <address>] [--release <x.y.z>]
//        [--repository <url>] --template <repository root> [--author "Name <address>"]
//
// The module is `modules/<name>` or, when it fills a host role, `role-modules/<name>`;
// either way it lands at `modules/<name>` in the new repository, where every script
// of that repository expects it.
//
// It reads the module and the packages' versions at the commit, through git, so
// nothing untracked and nothing half written comes along. It writes the folder
// and one commit. It adds no remote, pushes nothing, fetches nothing, installs
// nothing and publishes nothing.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { isDeepStrictEqual } from 'node:util';
import { closureOf, overriddenName, overridesInClosure, parseLock } from './closure-overrides.mjs';
import { parseWorkflow } from './workflow-yaml.mjs';

// ---- the rewrites, as data -------------------------------------------------

// Step 4. A specifier equal to `alias`, or under `alias/`, becomes `to`.
export const IMPORT_MAP = [
  { alias: 'module-kit', to: '@listen-fire/module-kit' },
  { alias: 'movement-engine/public', to: '@listen-fire/engine/public' },
  { alias: 'engine-contracts', to: '@listen-fire/engine-contracts' },
  { alias: 'module-runtime', to: '@listen-fire/module-runtime' },
  { alias: 'movement-lang', to: '@listen-fire/movement-lang' },
  { alias: 'handbook', to: '@listen-fire/handbook' },
  { alias: 'model-providers', to: '@listen-fire/model-providers' },
];

// Step 4. A string that leaves the module's folder is replaced by a package
// resolution. `call` matches the code just before the string, `path` the string.
export const LEAVING_REWRITES = [
  {
    call: /(?:\bpath\.)?\b(?:join|resolve)\(\s*__dirname\s*,\s*$/,
    path: /^(?:\.\.\/)+packages\/(module-kit|fake-channels)\/(.+)$/,
    replacement: (match) => `require.resolve('@listen-fire/${match[1]}/${match[2]}')`,
  },
];

// A path that leaves the module's folder may still name a file the new
// repository has in the same place (relative to its root).
export const ROOT_FILES_A_MODULE_MAY_NAME = [/^jest\.config\.base\.cjs$/, /^scripts\//];

// Steps 4 and 5. Where a specifier is: the code just before the string.
export const SPECIFIER_CONTEXTS = [
  /\b(?:from|import)\s*$/,
  /\b(?:import|require|require\.resolve)\s*\(\s*$/,
  /\b(?:jest\.(?:mock|doMock|unmock|requireActual|requireMock|setMock|createMockFromModule)|vi\.(?:mock|doMock|unmock|importActual|importMock))\s*\(\s*$/,
];
// `join(__dirname, '..', 'x')`: a path built from a base and string arguments.
// The base is the file's own folder, or the module's folder for `process.cwd()`
// (where the module's tests run).
const PATH_CALL = /(?:\bpath\.)?\b(?:join|resolve)\(\s*(__dirname|import\.meta\.dirname|process\.cwd\(\))\s*((?:,\s*(?:'[^'\n]*'|"[^"\n]*"|`[^`\n$]*`)\s*)*),\s*$/;
const TRIPLE_SLASH = /^\s*\/\/\/\s*<reference\s+(path|types)\s*=\s*(["'])([^"'\n]*)\2/d;
export const SOURCE_EXTENSIONS = ['.ts', '.tsx', '.cts', '.mts', '.js', '.jsx', '.cjs', '.mjs'];

// Step 3. Left out of the copy of the module's folder.
export const LEFT_OUT_OF_THE_MODULE = ['node_modules', 'dist', 'bench', 'kit-report.json'];

// Step 5. The `package.json` rules.
export const PACKAGE_RULES = {
  // A name drops itself and every script of its family: `bench` drops `bench:sheets`.
  dropScripts: ['bench', 'prepack', 'postpack'],
  // Set only on a module that is TypeScript (no Cargo.toml), so a Rust module keeps its own scripts or none.
  setScripts: { 'code:type-check': 'tsc --pretty --noEmit' },
  // Added only to a process module, the one kind that is an npm package.
  addScripts: { after: 'test', scripts: { 'build:npm': 'node ../../scripts/build-npm-package.mjs .' } },
  dependencySections: ['dependencies', 'devDependencies', 'optionalDependencies', 'peerDependencies'],
  // `workspace:<range>` becomes this prefix before the version of the package at the commit.
  workspaceRanges: { '^': '^', '~': '~', '*': '' },
  // pnpm's `name: workspace:@scope/package@*` alias form is deleted.
  aliasDependency: /^workspace:@[^@]+\/[^@]+@\*$/,
};

const isDroppedScript = (name) => PACKAGE_RULES.dropScripts.some((dropped) => name === dropped || name.startsWith(`${dropped}:`));

// Steps 2 and 3. Files of the template repository.
export const ROOT_FILES = [
  '.github/workflows/check.yml',
  '.github/workflows/publish.yml',
  '.nvmrc',
  '.gitignore',
  'pnpm-workspace.yaml',
  'LICENSE',
];
// Root files read from the main repository at the commit, as its audit overrides are: an override can install a release the
// tests load only through a setting of this file (domutils 4 is transpiled), so the two travel together.
export const ROOT_FILES_AT_THE_COMMIT = ['jest.config.base.cjs'];
// `scripts/` is copied whole, except what only the move itself uses.
export const SCRIPTS_NOT_COPIED = [/^scripts\/move-module\.mjs$/, /^scripts\/move-module\.test\.mjs$/, /^scripts\/templates\//];
// An adapter and a process module take these from the template. A module that fills a role keeps its own tsconfig.json.
// Every module keeps its own jest.config.cjs, which can differ (judge-model's jest reads its prompts as text, gmail's
// transpiles what an audit override installs).
export const MODULE_FILES_FROM_TEMPLATE = ['tsconfig.json'];
// A process module is an npm package, and builds it with these settings, kept beside its release workflow (templates/publish-npm.yml).
export const NPM_BUILD_SETTINGS = 'tsconfig.build.json';
export const TEMPLATE_MODULE = 'airtable';
// The engine's full list of audit overrides, as data, with the commit it was taken from.
export const AUDIT_DATA_FILE = 'audit-overrides.json';
// What a process module's check makes (scripts/make-shrinkwrap.mjs) and its tarball must hold.
export const SHRINKWRAP_FILE = 'npm-shrinkwrap.json';
// Where a module lives in the main repository: an adapter, or a module that fills a host role.
export const SOURCE_ROOTS = ['modules', 'role-modules'];
// A process module has no lf block and an install entry beside its package.json: the file an operator puts in a
// project's externals/<name>/, from which listen-fire starts it. Its repository publishes an npm package and nothing else.
export const PROCESS_ENTRY = /^lf-external(?:\.[a-z0-9_-]+)?\.yaml$/;
// What a process module's repository leaves out, as the move says it and the proof's last line names it.
// Its release workflow, which publishes the npm package alone, is scripts/module-export/templates/publish-npm.yml.
const PROCESS_PUBLISH_WORKFLOW = '.github/workflows/publish.yml';
// The jobs of the template's release workflow (a module with a component), exactly: its one file is the component, so no job stages on npm.
// A template with another job gives an older release: one that also staged an npm package (a job publish), or the one job before the split.
export const RELEASE_JOBS = ['test', 'verify', 'judge', 'push-component'];
// What each job of that workflow may hold, and nothing more: only push-component holds packages (the registry). A job the table does not
// name holds contents: read.
const RELEASE_RIGHTS = { 'push-component': { contents: 'read', packages: 'write' } };
const READ_ONLY = { contents: 'read' };

// The one line of the template's publish.yml header that says which packages' install scripts run: the move writes it from the data.
const INSTALL_SCRIPTS_LINE = /^# The packages it names: .*$/gm;

/** The template's publish.yml with its install scripts line saying the module's own list, refused when the template has not exactly one such line. */
export function releaseWorkflowWith(text, installScripts, templateRoot) {
  const found = text.match(INSTALL_SCRIPTS_LINE) ?? [];
  if (found.length !== 1) throw new Refusal(`the template's ${templateRoot}/.github/workflows/publish.yml has ${found.length} lines that begin "# The packages it names: "; the move writes the module's list of packages whose install scripts run on exactly one. The template must carry the release workflow patch (template-release-workflow.patch).`);
  const names = Object.keys(installScripts);
  return text.replace(INSTALL_SCRIPTS_LINE, `# The packages it names: ${names.length === 0 ? 'none' : Object.entries(installScripts).map(([each, reason]) => `${each} (${reason})`).join('; ')}.`);
}

/** Refuses a template whose release workflow, read as YAML, lacks a job of RELEASE_JOBS or gives any job rights other than its own. */
export function refuseOldReleaseWorkflow(text, templateRoot) {
  const file = `${templateRoot}/.github/workflows/publish.yml`;
  const remedy = 'The template must carry the release workflow that pushes the component alone (test, verify, judge, push-component) before a module with a component is moved.';
  let document;
  try {
    document = parseWorkflow(text);
  } catch (error) {
    throw new Refusal(`the template's ${file} cannot be read as a workflow (${error.message}). ${remedy}`);
  }
  const jobs = document?.jobs !== null && typeof document?.jobs === 'object' && !Array.isArray(document.jobs) ? document.jobs : {};
  const missing = RELEASE_JOBS.filter((job) => !Object.hasOwn(jobs, job));
  if (missing.length > 0) {
    throw new Refusal(`the template's ${file} has no job ${missing.join(', ')} (its jobs: ${Object.keys(jobs).join(', ') || 'none'}); a module with a component is released by the jobs ${RELEASE_JOBS.join(', ')}, which the scripts the move writes are called by. ${remedy}`);
  }
  const extra = Object.keys(jobs).filter((job) => !RELEASE_JOBS.includes(job));
  if (extra.length > 0) {
    throw new Refusal(`the template's ${file} has the job ${extra.join(', ')} besides ${RELEASE_JOBS.join(', ')}; a module with a component releases its component alone, and nothing of it goes to npm. ${remedy}`);
  }
  for (const [job, each] of Object.entries(jobs)) {
    const wanted = RELEASE_RIGHTS[job] ?? READ_ONLY;
    const held = each?.permissions;
    if (!isDeepStrictEqual(held, wanted)) throw new Refusal(`the template's ${file} gives the job ${job} ${held === undefined ? 'no permissions block' : `the permissions ${JSON.stringify(held)}`}; it must hold ${JSON.stringify(wanted)} and nothing more (only push-component holds packages: write). ${remedy}`);
  }
}
// A reference that cannot be moved: a local action, an action or reusable workflow at a commit, or a docker image by its digest.
const isPinnedUse = (value) => typeof value === 'string' && (value.startsWith('./') || /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+(?:\/[^@\s]+)?@[0-9a-f]{40}$/.test(value) || /^docker:\/\/[^@\s]+@sha256:[0-9a-f]{64}$/.test(value));
// A job's service or container image, which GitHub names without docker://: by its digest, never by a tag alone.
const isPinnedImage = (value) => typeof value === 'string' && /^[^@\s]+@sha256:[0-9a-f]{64}$/.test(value);

/**
 * Every `uses` of a workflow, read as YAML (workflow-yaml.mjs), of every job (a reusable workflow) and of every step, that names an action by
 * anything that can be moved: each as { job, step, action }, `step` counted from 1 and absent for a job's own. A workflow in a form the reader
 * does not read throws, so it is refused, never read past.
 */
export function actionsNotPinned(text) {
  const document = parseWorkflow(text);
  const isMapping = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
  const jobs = document?.jobs ?? {};
  if (!isMapping(jobs)) throw new Error('its "jobs" is not a mapping');
  const found = [];
  for (const [job, fields] of Object.entries(jobs)) {
    if (!isMapping(fields)) throw new Error(`its job ${job} is not a mapping`);
    if (Object.hasOwn(fields, 'uses') && !isPinnedUse(fields.uses)) found.push({ job, action: fields.uses });
    if (Object.hasOwn(fields, 'container')) {
      const image = isMapping(fields.container) ? fields.container.image : fields.container;
      if (!isPinnedImage(image)) found.push({ job, container: true, action: image });
    }
    const services = fields.services ?? {};
    if (!isMapping(services)) throw new Error(`the services of its job ${job} are not a mapping`);
    for (const [service, each] of Object.entries(services)) {
      if (!isMapping(each)) throw new Error(`the service ${service} of its job ${job} is not a mapping`);
      if (!isPinnedImage(each.image)) found.push({ job, service, action: each.image });
    }
    const steps = fields.steps ?? [];
    if (!Array.isArray(steps)) throw new Error(`the steps of its job ${job} are not a list`);
    steps.forEach((step, index) => {
      if (!isMapping(step)) throw new Error(`step ${index + 1} of its job ${job} is not a mapping`);
      if (Object.hasOwn(step, 'uses') && !isPinnedUse(step.uses)) found.push({ job, step: index + 1, action: step.uses });
    });
  }
  return found;
}

/** Refuses a template workflow, or one the move writes, with a `uses` that names an action by anything that can be moved, by file, job and step. */
export function refuseTaggedActions(text, file) {
  let tagged;
  try {
    tagged = actionsNotPinned(text);
  } catch (error) {
    throw new Refusal(`${file} cannot be read as a workflow by this check (${error.message}), so its actions cannot be held to commit hashes. Write it in block mappings and lists with quoted or plain values, in the template repository, before a module is moved.`);
  }
  if (tagged.length === 0) return;
  const where = ({ job, step, service, container }) => `job ${job}${step === undefined ? '' : ` step ${step}`}${service === undefined ? '' : ` service ${service}`}${container ? ' container' : ''}`;
  throw new Refusal(`${file} names ${tagged.length === 1 ? 'an action' : 'actions'} by a name that can move, not by a 40 character commit hash (a docker image by its sha256 digest): ${tagged.map((each) => `${where(each)} ${typeof each.action === 'string' ? each.action : JSON.stringify(each.action)}`).join('; ')}. A tag can be moved to other code; pin each \`uses\` by commit hash, with the version in the comment after it (\`owner/name@<hash> # v4.4.0\`), and each service or container image by its digest (\`postgres@sha256:<64 hex>\`), in the template repository before a module is moved.`);
}

// The kit run of a module that fills the limiter role needs a database the person gives (scripts/check-module.sh reads it from the variable).
// In the written repository's check job it is a throwaway Postgres service on the runner: no password (trust), on loopback, without TLS,
// as the kit asks. The image is postgres:16, named by the digest it had on 2026-12-22.
export const KIT_DATABASE = {
  role: 'limiter',
  variable: 'LF_KIT_DATABASE_URL',
  image: 'postgres@sha256:ce81150802644ddfac1db4da9e63be6f2a3818aa6ee98a7a28838aeea65dc37a',
  tag: 'postgres:16',
  address: 'postgres://postgres@127.0.0.1:5432/postgres?sslmode=disable',
};
const CHECK_WORKFLOW = '.github/workflows/check.yml';
// The jobs that run scripts/check-module.sh, each with the expression its step gives FOLDER: both run the kit, so both need the database.
const DATABASE_PLACES = {
  [CHECK_WORKFLOW]: { job: 'check', folder: '${{ matrix.folder }}' },
  [PROCESS_PUBLISH_WORKFLOW]: { job: 'verify', folder: '${{ steps.module.outputs.folder }}' },
};
const escaped = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

const JOBS_LINE = /^jobs:[ \t]*\n/gm;
const JOB_NAME_LINE = /^ {2}([A-Za-z0-9_-]+):[ \t]*(?:#.*)?\n/gm;

/** A workflow cut into its top (everything before its first job, the `jobs:` line included) and its jobs, each from its two space indented name line to the next one; the parts joined are the text. */
export function cutWorkflow(text, file, templateRoot) {
  const lines = [...text.matchAll(JOBS_LINE)];
  if (lines.length !== 1) throw new Refusal(`the template's ${templateRoot}/${file} has ${lines.length} lines "jobs:"; the move cuts a workflow at exactly one.`);
  const after = lines[0].index + lines[0][0].length;
  const names = [...text.slice(after).matchAll(JOB_NAME_LINE)].map((each) => ({ name: each[1], at: after + each.index }));
  const top = text.slice(0, names[0]?.at ?? text.length);
  const jobs = names.map(({ name, at }, index) => ({ name, text: text.slice(at, names[index + 1]?.at) }));
  return { top, jobs };
}
const joinedWorkflow = ({ top, jobs }) => top + jobs.map((job) => job.text).join('');

/** The text of a workflow with `change` applied to the text of the one job named, and nowhere else; a job not found once is refused by name. */
function changedInJob(text, { file, templateRoot, job, change }) {
  const cut = cutWorkflow(text, file, templateRoot);
  const at = cut.jobs.flatMap((each, index) => (each.name === job ? [index] : []));
  if (at.length !== 1) throw new Refusal(`the template's ${templateRoot}/${file} has ${at.length} jobs named "${job}" (its jobs: ${cut.jobs.map((each) => each.name).join(', ') || 'none'}); the move writes into the job "${job}" of it and nowhere else, so it needs exactly one.`);
  cut.jobs[at[0]] = { name: job, text: change(cut.jobs[at[0]].text) };
  return joinedWorkflow(cut);
}

/** The template's workflow with a Postgres service in the job that runs the check, and the service's address given to the check: refused when the job, or either place in it, is not found once. */
export function workflowWithDatabase(text, file, templateRoot) {
  const { job, folder } = DATABASE_PLACES[file];
  const where = `${templateRoot}/${file}`;
  const remedy = `The move writes them into the job "${job}" before its "steps:", and into the env of its step that runs scripts/check-module.sh "$FOLDER" after FOLDER.`;
  const jobSteps = /^(  [A-Za-z0-9_-]+:[ \t]*(?:#.*)?\n(?: {4}\S.*\n| {6,}.*\n|\n)*?)( {4}steps:\n)/;
  const stepEnv = new RegExp(`(\\n {10}FOLDER: ${escaped(folder)}\\n)( {8}run: scripts/check-module\\.sh "\\$FOLDER"\\n)`);
  const written = changedInJob(text, {
    file,
    templateRoot,
    job,
    change: (jobText) => {
      for (const [pattern, what] of [[new RegExp(jobSteps.source, 'g'), `a "steps:" in the job "${job}"`], [new RegExp(stepEnv.source, 'g'), `a step with "FOLDER: ${folder}" in its env, then "run: scripts/check-module.sh \"$FOLDER\"", in the job "${job}"`]]) {
        const found = jobText.match(pattern)?.length ?? 0;
        if (found !== 1) throw new Refusal(`the template's ${where} has ${found} places of ${what}; a module that fills the ${KIT_DATABASE.role} role needs a database service in its ${job} job and its address given to the check, at exactly one. ${remedy}`);
      }
      const service = [
        `    # The kit run of a ${KIT_DATABASE.role} needs a database: a throwaway Postgres on the runner (${KIT_DATABASE.tag}, by its digest), given to the check as ${KIT_DATABASE.variable}.`,
        '    services:',
        '      postgres:',
        `        image: ${KIT_DATABASE.image}`,
        '        env:',
        '          POSTGRES_HOST_AUTH_METHOD: trust',
        '        ports:',
        '          - "127.0.0.1:5432:5432"',
        '        options: "--health-cmd pg_isready --health-interval 2s --health-timeout 5s --health-retries 30"',
        '',
        '',
      ].join('\n');
      return jobText.replace(jobSteps, (_, before, steps) => `${before}${service}${steps}`).replace(stepEnv, (_, from, run) => `${from}          ${KIT_DATABASE.variable}: "${KIT_DATABASE.address}"\n${run}`);
    },
  });
  const read = parseWorkflow(written).jobs[job];
  const step = read.steps.find((each) => each.run === 'scripts/check-module.sh "$FOLDER"');
  if (read.services?.postgres?.image !== KIT_DATABASE.image || step?.env?.[KIT_DATABASE.variable] !== KIT_DATABASE.address) {
    throw new Refusal(`the template's ${where}, with the database service written in, does not read back with the service in the job "${job}" and ${KIT_DATABASE.variable} in its check step. ${remedy}`);
  }
  return written;
}

// A module with a Cargo.toml builds with the toolchain its own rust-toolchain.toml pins, and a runner has rustup but not that toolchain.
// Written before the step that builds, in every job of the template's workflows that builds: a rustup that installs on first use finds it
// present, and one that does not (1.28 on) installs what the file names (`rustup toolchain install` with no name installs the active one).
const RUST_TOOLCHAIN_STEP = 'The Rust toolchain the module pins is present';
const RUST_TOOLCHAIN_COMMAND = 'rustup show active-toolchain || rustup toolchain install';
const RUST_TOOLCHAIN_PLACES = {
  '.github/workflows/check.yml': [{ job: 'check', before: 'Check ${{ matrix.folder }}', directory: { key: 'working-directory', value: '${{ matrix.folder }}' } }],
  [PROCESS_PUBLISH_WORKFLOW]: [
    { job: 'test', before: 'Install (only the install scripts pnpm.onlyBuiltDependencies names run), type-check, unit tests', directory: { key: 'shell', value: 'cd "modules/${GITHUB_REF_NAME%-v*}"' } },
    { job: 'verify', before: 'Check and build, from this checkout', directory: { key: 'working-directory', value: '${{ steps.module.outputs.folder }}' } },
  ],
};

/** The template's workflow with the toolchain step written before each step that builds, refused when a place is not found exactly once or the result does not read back. */
export function workflowWithRustToolchain(text, file, templateRoot) {
  const places = RUST_TOOLCHAIN_PLACES[file];
  const remedy = `The move writes the step "${RUST_TOOLCHAIN_STEP}" before the step that builds in each of the jobs ${places.map(({ job }) => `"${job}"`).join(', ')}.`;
  let written = text;
  for (const { job, before, directory } of places) {
    const line = `      - name: ${before}\n`;
    written = changedInJob(written, {
      file,
      templateRoot,
      job,
      change: (jobText) => {
        const found = jobText.split(`\n${line}`).length - 1;
        if (found !== 1) throw new Refusal(`the template's ${templateRoot}/${file} has ${found} steps named "${before}" in its job "${job}"; a module with a Cargo.toml needs its pinned Rust toolchain made present before that step, at exactly one. ${remedy}`);
        const step = directory.key === 'shell'
          ? [`      - name: ${RUST_TOOLCHAIN_STEP}`, '        run: |', `          ${directory.value}`, `          ${RUST_TOOLCHAIN_COMMAND}`]
          : [`      - name: ${RUST_TOOLCHAIN_STEP}`, `        working-directory: ${directory.value}`, `        run: ${RUST_TOOLCHAIN_COMMAND}`];
        return jobText.replace(`\n${line}`, () => `\n${step.join('\n')}\n${line}`);
      },
    });
  }
  const jobs = parseWorkflow(written).jobs;
  for (const { job, before } of places) {
    const steps = jobs?.[job]?.steps ?? [];
    const at = steps.findIndex((each) => each.name === RUST_TOOLCHAIN_STEP);
    const run = steps[at]?.run;
    if (at < 0 || steps[at + 1]?.name !== before || typeof run !== 'string' || !run.trimEnd().endsWith(RUST_TOOLCHAIN_COMMAND)) {
      throw new Refusal(`the template's ${templateRoot}/${file}, with the toolchain step written in, does not read back with it directly before "${before}" in the job "${job}". ${remedy}`);
    }
  }
  return written;
}

// The release workflow's test job ends with a step that type checks and runs the TypeScript test runner with a flag. A module with a Cargo.toml has
// no type check script and a test script that is cargo's, which reads no such flag (scripts/check-module.sh runs it as `corepack pnpm test`).
const RELEASE_TEST_STEP = {
  name: 'Install (only the install scripts pnpm.onlyBuiltDependencies names run), type-check, unit tests',
  tail: ['          corepack pnpm code:type-check', '          corepack pnpm test -- --maxWorkers=2'],
};
const RUST_RELEASE_TEST_STEP_NAME = 'Install (only the install scripts pnpm.onlyBuiltDependencies names run), unit tests';

/** The template's release workflow with the test job's step for a module with a Cargo.toml: the install, then `corepack pnpm test`. Refused when the step is not found once, or does not read back. */
export function releaseWorkflowWithCargoTest(text, templateRoot) {
  const file = `${templateRoot}/${PROCESS_PUBLISH_WORKFLOW}`;
  const remedy = `The move writes the step "${RUST_RELEASE_TEST_STEP_NAME}" in the job "test" in its place.`;
  const head = `\n      - name: ${RELEASE_TEST_STEP.name}\n`;
  const oldLines = `${RELEASE_TEST_STEP.tail.join('\n')}\n`;
  const written = changedInJob(text, {
    file: PROCESS_PUBLISH_WORKFLOW,
    templateRoot,
    job: 'test',
    change: (jobText) => {
      const found = jobText.split(oldLines).length - 1;
      if (found !== 1 || jobText.split(head).length - 1 !== 1) {
        throw new Refusal(`the template's ${file} has ${found} places of the step "${RELEASE_TEST_STEP.name}" with its run lines "corepack pnpm code:type-check" and "corepack pnpm test -- --maxWorkers=2" in its job "test"; a module with a Cargo.toml runs cargo's tests, which read no such flag, at exactly one. ${remedy}`);
      }
      return jobText.replace(head, () => `\n      - name: ${RUST_RELEASE_TEST_STEP_NAME}\n`).replace(oldLines, () => '          corepack pnpm test\n');
    },
  });
  const step = parseWorkflow(written).jobs?.test?.steps?.at(-1);
  if (step?.name !== RUST_RELEASE_TEST_STEP_NAME || typeof step.run !== 'string' || !step.run.trimEnd().endsWith('\ncorepack pnpm test') || /code:type-check|--maxWorkers/.test(step.run)) {
    throw new Refusal(`the template's ${file}, with the cargo test step written in, does not read back with it as the last step of the job "test". ${remedy}`);
  }
  return written;
}

// The lines of a job that hold its rights and its conditions: its `permissions` block, and every `environment`, `uses` and `if` line, as { line, text }.
function guardedLines(jobText, firstLine) {
  const lines = jobText.split('\n');
  const guarded = [];
  let block = null;
  lines.forEach((text, at) => {
    const indent = text.length - text.trimStart().length;
    if (block !== null && (text.trim() === '' || indent > block)) {
      if (text.trim() !== '') guarded.push({ line: firstLine + at, text });
      return;
    }
    block = null;
    const bare = text.trim().replace(/^- +/, '');
    if (bare.startsWith('permissions:')) block = indent;
    if (block !== null || /^(environment|uses|if):/.test(bare)) guarded.push({ line: firstLine + at, text });
  });
  return guarded;
}

/**
 * Compares a workflow the move wrote with the template's own, before anything is written to disk: the top and every job other than the `jobs` named must be
 * byte for byte the template's, and in the named jobs no `permissions` line, `environment` line, `uses` line or `if` line may differ. A difference is a
 * refusal that names the workflow, the part and the first differing line. The header line that says which packages' install scripts run is written for
 * every module, so it is compared as a place, not as text.
 */
export function refuseUnnamedWorkflowChanges({ template, written, file, templateRoot, jobs: named }) {
  const refuse = (where, line, was, now) => {
    throw new Refusal(`the workflow the move wrote, ${file}, differs from the template's ${templateRoot}/${file} in ${where}, at line ${line}: the template has ${was === undefined ? 'no line' : `"${was}"`} and the written file has ${now === undefined ? 'no line' : `"${now}"`}. The move changes the ${named.length === 1 ? 'job' : 'jobs'} ${named.length === 0 ? '(none)' : named.map((job) => `"${job}"`).join(', ')} of this workflow and nothing else, and in ${named.length === 1 ? 'it' : 'them'} no permissions, environment, uses or if line.`);
  };
  const firstDifference = (where, firstLine, was, now) => {
    const [a, b] = [was.split('\n'), now.split('\n')];
    const at = a.findIndex((line, index) => line !== b[index]);
    if (at >= 0 || a.length !== b.length) refuse(where, firstLine + (at >= 0 ? at : a.length), a[at >= 0 ? at : a.length], b[at >= 0 ? at : a.length]);
  };
  const [before, after] = [cutWorkflow(template, file, templateRoot), cutWorkflow(written, file, templateRoot)];
  const place = (text) => text.replace(INSTALL_SCRIPTS_LINE, '# The packages it names: <the module\'s list>.');
  firstDifference('its top (everything before its first job)', 1, place(before.top), place(after.top));
  const names = (cut) => cut.jobs.map((job) => job.name);
  for (const missing of names(before).filter((name) => !names(after).includes(name))) refuse(`the job ${missing}, which the written workflow does not have`, 1, missing, undefined);
  for (const added of names(after).filter((name) => !names(before).includes(name))) refuse(`the job ${added}, which the template does not have`, 1, undefined, added);
  if (!isDeepStrictEqual(names(before), names(after))) refuse('the order of its jobs', 1, names(before).join(', '), names(after).join(', '));
  for (const job of named) if (!names(before).includes(job)) refuse(`the job ${job}, which the move names and the template does not have`, 1, undefined, job);
  let line = before.top.split('\n').length;
  before.jobs.forEach((each, index) => {
    const now = after.jobs[index].text;
    if (!named.includes(each.name)) firstDifference(`the job ${each.name}`, line, each.text, now);
    else {
      const [was, is] = [guardedLines(each.text, line), guardedLines(now, line)];
      const at = was.findIndex((entry, i) => entry.text !== is[i]?.text);
      if (at >= 0) refuse(`the job ${each.name}, a line of its rights or conditions`, was[at].line, was[at].text, is[at]?.text);
      if (is.length > was.length) refuse(`the job ${each.name}, a line of its rights or conditions`, is[was.length].line, undefined, is[was.length].text);
    }
    line += each.text.split('\n').length - 1;
  });
}

export const LEFT_OUT_OF_A_PROCESS_MODULE = 'a component, a publish to a container registry (publishTo), a modules list entry and the kit run (modules test)';

// The second check, after the rewrite: text that the scanner's rewrite missed, or
// that only looks like an import. `{ file, line }` entries here are let through;
// it is empty today, and an entry is the owner's to add.
export const ALLOWED_TEXT = [];

// ---- refusals --------------------------------------------------------------

export class Refusal extends Error {}

const USAGE = `usage: node scripts/module-export/move-module.mjs --module <name> --from <main checkout> --ref <commit> --target <new folder>
       [--title <display name>] [--publish-to <registry address>] [--release <x.y.z>]
       [--repository <url>] --template <repository root> [--author "Name <address>"]`;

// ---- git -------------------------------------------------------------------

function git(cwd, args, options = {}) {
  try {
    return execFileSync('git', ['-C', cwd, ...args], { maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'pipe'], ...options });
  } catch (error) {
    const detail = error.stderr ? String(error.stderr).trim() : error.message;
    throw new Refusal(`git ${args.slice(0, 2).join(' ')} failed in ${cwd}: ${detail}`);
  }
}
const gitText = (cwd, args) => git(cwd, args).toString('utf8');

// ---- scanning code for specifiers ------------------------------------------

// After one of these words a `/` starts a regular expression, not a division.
export const KEYWORDS_BEFORE_A_REGEX = ['return', 'typeof', 'case', 'in', 'of', 'void', 'delete', 'throw', 'new', 'else', 'do', 'yield', 'await'];

// After one of these characters a `/` starts a regular expression.
const OPERATORS_BEFORE_A_REGEX = '(,=:[!&|?{};+-*%<>~^';

// Finds the string literals that are in code: not in a comment, not in a
// template's text, not in a regular expression.
export function codeStrings(source) {
  const strings = [];
  const scan = (start, untilBrace) => {
    let i = start;
    let depth = 0;
    let previous = '';
    let beforePrevious = '';
    let previousWord = '';
    while (i < source.length) {
      const c = source[i];
      const next = source[i + 1];
      if (c === '/' && next === '/') {
        while (i < source.length && source[i] !== '\n') i++;
        continue;
      }
      if (c === '/' && next === '*') {
        const end = source.indexOf('*/', i + 2);
        i = end === -1 ? source.length : end + 2;
        continue;
      }
      if (c === '"' || c === "'") {
        let j = i + 1;
        while (j < source.length && source[j] !== c && source[j] !== '\n') j += source[j] === '\\' ? 2 : 1;
        strings.push({ start: i, end: j + 1, text: source.slice(i + 1, j) });
        i = j + 1;
        previous = '"';
        previousWord = '';
        continue;
      }
      if (c === '`') {
        const opened = i;
        const { end, plain } = scanTemplate(i + 1);
        if (plain && source[end - 1] === '`') strings.push({ start: opened, end, text: source.slice(opened + 1, end - 1) });
        i = end;
        previous = '"';
        previousWord = '';
        continue;
      }
      if (/[A-Za-z_$]/.test(c)) {
        let j = i + 1;
        while (j < source.length && /[\w$]/.test(source[j])) j++;
        // After `.` or `?.` a keyword is a property name: `o.of / 2` divides.
        previousWord = previous === '.' ? '' : source.slice(i, j);
        beforePrevious = previous;
        previous = source[j - 1];
        i = j;
        continue;
      }
      // `=>` ends in `>`. `a++ / 2` and `a-- / 2` divide: the operator ended a value.
      const afterPostfix = (previous === '+' || previous === '-') && beforePrevious === previous;
      if (c === '/' && (previous === '' || (OPERATORS_BEFORE_A_REGEX.includes(previous) && !afterPostfix) || KEYWORDS_BEFORE_A_REGEX.includes(previousWord))) {
        let j = i + 1;
        let inClass = false;
        while (j < source.length && source[j] !== '\n') {
          if (source[j] === '\\') j++;
          else if (source[j] === '[') inClass = true;
          else if (source[j] === ']') inClass = false;
          else if (source[j] === '/' && !inClass) break;
          j++;
        }
        i = j + 1;
        previous = '"';
        previousWord = '';
        continue;
      }
      if (untilBrace) {
        if (c === '{') depth++;
        if (c === '}') {
          if (depth === 0) return i + 1;
          depth--;
        }
      }
      if (!/\s/.test(c)) {
        beforePrevious = previous;
        previous = c;
        previousWord = '';
      }
      i++;
    }
    return i;
  };
  // `plain` is true when the template has no `${…}` in it: then it is a string.
  const scanTemplate = (start) => {
    let i = start;
    let plain = true;
    while (i < source.length) {
      if (source[i] === '\\') i += 2;
      else if (source[i] === '`') return { end: i + 1, plain };
      else if (source[i] === '$' && source[i + 1] === '{') {
        plain = false;
        i = scan(i + 2, true);
      } else i++;
    }
    return { end: i, plain };
  };
  scan(0, false);
  return strings;
}

const lineOf = (source, index) => source.slice(0, index).split('\n').length;

// The first segment of every alias name: a specifier that starts with one and
// matches no rule is an import this script cannot rewrite.
const aliasHeads = () => new Set(IMPORT_MAP.map((entry) => entry.alias.split('/')[0]));

const publishedNameOf = (head) => IMPORT_MAP.find((entry) => entry.alias.split('/')[0] === head).to.split('/').slice(0, 2).join('/');

function mapSpecifier(specifier) {
  for (const { alias, to } of IMPORT_MAP) {
    if (specifier === alias || specifier.startsWith(`${alias}/`)) return to + specifier.slice(alias.length);
  }
  return undefined;
}

const insideModule = (resolved, moduleDir) => resolved === moduleDir || resolved.startsWith(`${moduleDir}/`);

function leavingRefusal(where, found, resolved) {
  return new Refusal(
    `${where} names ${found}, which leaves the module's folder (it is ${resolved} from the repository root), and the recipe has no rewrite for it. Give the file a path inside the module, or add a rule to LEAVING_REWRITES in scripts/module-export/move-module.mjs.`,
  );
}

// The `/// <reference path|types="…" />` lines at the top of a file.
function tripleSlashEdits(source, { file, moduleDir, heads }) {
  const edits = [];
  let offset = 0;
  const lines = source.split('\n');
  for (const [index, line] of lines.entries()) {
    if (!/^\s*(?:\/\/|\/\*|\*|$)/.test(line)) break;
    const match = TRIPLE_SLASH.exec(line);
    if (match) {
      const text = match[3];
      const where = `${file} line ${index + 1}`;
      const [from, to] = match.indices[3];
      if (text.startsWith('.')) {
        const resolved = path.posix.normalize(path.posix.join(path.posix.dirname(file), text));
        if (!insideModule(resolved, moduleDir) && !ROOT_FILES_A_MODULE_MAY_NAME.some((allowed) => allowed.test(resolved))) throw leavingRefusal(where, `'${text}'`, resolved);
      } else if (!text.startsWith('/')) {
        const mapped = mapSpecifier(text);
        if (mapped !== undefined) edits.push({ start: offset + from, end: offset + to, replacement: mapped });
        else if (heads.has(text.split('/')[0])) {
          throw new Refusal(
            `${where} refers to '${text}', a name that exists only inside the main repository, and the recipe has no rewrite for it. Add a rule to IMPORT_MAP in scripts/module-export/move-module.mjs, or change the reference in main.`,
          );
        }
      }
    }
    offset += line.length + 1;
  }
  return edits;
}

// Returns the rewritten source. `file` is the path inside the repository
// (modules/<name>/...), used to tell whether a path leaves the folder.
export function rewriteSource(source, { file, moduleDir, extraAliasHeads = new Set() }) {
  const heads = new Set([...aliasHeads(), ...extraAliasHeads]);
  const edits = tripleSlashEdits(source, { file, moduleDir, heads });
  for (const token of codeStrings(source)) {
    const before = source.slice(Math.max(0, token.start - 400), token.start);
    const after = source.slice(token.end);
    const isSpecifier = SPECIFIER_CONTEXTS.some((context) => context.test(before));
    const where = `${file} line ${lineOf(source, token.start)}`;
    if (isSpecifier && !token.text.startsWith('.') && !token.text.startsWith('/')) {
      const mapped = mapSpecifier(token.text);
      if (mapped !== undefined) {
        const quote = source[token.start];
        edits.push({ start: token.start, end: token.end, replacement: `${quote}${mapped}${quote}` });
      } else if (heads.has(token.text.split('/')[0])) {
        throw new Refusal(
          `${where} imports '${token.text}', a name that exists only inside the main repository, and the recipe has no rewrite for it. Add a rule to IMPORT_MAP in scripts/module-export/move-module.mjs, or change the import in main.`,
        );
      }
      continue;
    }

    // Where does this string, as a path, end up from the repository root?
    let resolved;
    let found = `'${token.text}'`;
    const pathCall = PATH_CALL.exec(before);
    if (pathCall) {
      if (/^\s*,\s*['"`]/.test(after)) continue; // more string arguments follow: judged at the last one
      const prior = [...pathCall[2].matchAll(/'([^']*)'|"([^"]*)"|`([^`]*)`/g)].map((m) => m[1] ?? m[2] ?? m[3]);
      const parts = [...prior, token.text];
      if (parts.some((part) => part.startsWith('/'))) continue;
      const start = pathCall[1] === 'process.cwd()' ? moduleDir : path.posix.dirname(file);
      resolved = path.posix.normalize(path.posix.join(start, ...parts));
      found = `${parts.map((part) => `'${part}'`).join(', ')} after ${pathCall[1]}`;
    } else if (/^(?:\.\/)?\.\.\//.test(token.text) || (isSpecifier && /^(?:\.\/)?\.\.$/.test(token.text))) {
      resolved = path.posix.normalize(path.posix.join(path.posix.dirname(file), token.text));
    } else continue;
    if (insideModule(resolved, moduleDir)) continue;

    const rule = LEAVING_REWRITES.find((candidate) => candidate.path.test(token.text) && candidate.call.test(before));
    if (rule) {
      const callMatch = before.match(rule.call);
      const close = after.match(/^\s*\)/);
      if (!close) {
        throw new Refusal(`${where} names '${token.text}', outside the module's folder, in a call this script cannot rewrite. Rewrite it by hand in main.`);
      }
      edits.push({
        start: token.start - callMatch[0].length,
        end: token.end + close[0].length,
        replacement: rule.replacement(token.text.match(rule.path)),
      });
      continue;
    }
    if (ROOT_FILES_A_MODULE_MAY_NAME.some((allowed) => allowed.test(resolved))) continue;
    throw leavingRefusal(where, found, resolved);
  }
  let result = source;
  for (const edit of edits.sort((a, b) => b.start - a.start)) {
    result = result.slice(0, edit.start) + edit.replacement + result.slice(edit.end);
  }
  return result;
}

// ---- the second check: a plain pattern over the result, no scanner -----------

// Every internal package name's first segment, as a whole quoted string or the
// start of one before a slash. `'@listen-fire/module-kit'` has an `@` first, so
// it is no match. Single and double quotes count anywhere on a line; a backtick
// string counts only as the whole right side of `from` or the whole argument of
// a call (no `${`), so a backtick in the middle of a line of prose is not read.
// What that leaves unseen: a template literal with `${` or one used any other way.
const INTERNAL_HEADS = [...aliasHeads()].map((head) => head.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|');
const INTERNAL_NAME_QUOTED = new RegExp(`(['"])\\^?(${INTERNAL_HEADS})(?=\\1|/|\\$|\\()|(?:\\bfrom\\s*|\\(\\s*)\`(${INTERNAL_HEADS})(?=\`|/)[^\`$\\n]*\`(?=\\s*(?:[,);]|$))`, 'g');
// What of a line the names check reads, decided by the line and the previous
// non-empty line alone (no scanner): '' for a line that is wholly a comment, the
// text after a block comment's closing when code follows it, else the line.
const OPENS_BLOCK = /^\s*(?:\/\*|\*)/;
function codeOfLine(line, previous) {
  const trimmed = line.trimStart();
  if (trimmed.startsWith('//')) return '';
  const inBlock = trimmed.startsWith('*') && OPENS_BLOCK.test(previous);
  if (!trimmed.startsWith('/*') && !inBlock) return line;
  const end = line.lastIndexOf('*/');
  if (end < 0) return '';
  const rest = line.slice(end + 2);
  return rest.trim() === '' ? '' : rest;
}

// A quoted string that is `..` or begins `../` or `./../`; and, for a shell file or
// a package.json field, the same word without quotes.
const QUOTED_UP = /(['"`])((?:\.\/)?\.\.(?:\/[^'"`\n]*)?)\1/g;
const UNQUOTED_UP = /(?<![\w./-])((?:\.\/)?\.\.(?:\/[^\s'"`;|&()<>]*)?)(?![\w.-])/g;
// Rust source and Cargo.toml name files by quoted paths too (`include_str!`, `path = `).
const PATH_FILE_EXTENSIONS = ['.json', '.mvt', '.sh', '.rs', '.toml'];

const stringsIn = (value) => (typeof value === 'string' ? [value] : value && typeof value === 'object' ? Object.values(value).flatMap(stringsIn) : []);
// The fields of a module's package.json that hold a path or a command.
const packagePathStrings = (pkg) => [pkg.lf?.component, pkg.lf?.kit, pkg.main, pkg.types, pkg.exports, pkg.bin, pkg.scripts].flatMap(stringsIn);

const isText = (buffer) => !buffer.includes(0);
const isAllowed = (allow, file, line) => allow.some((entry) => entry.file === file && entry.line === line);

// Reads every text file of the result's module folder again. A hit is a refusal
// naming the file, the line and the text; all hits come in one refusal.
export function checkResult(written, { moduleDir, allow = ALLOWED_TEXT }) {
  const hits = [];
  const seen = new Set();
  const note = (file, line, message) => {
    if (isAllowed(allow, file, line)) return;
    const key = `${file}:${line}:${message}`;
    if (seen.has(key)) return;
    seen.add(key);
    hits.push(`${file} line ${line}: ${message}`);
  };
  const leaves = (file, line, found, base) => {
    const resolved = path.posix.normalize(path.posix.join(base, found));
    if (insideModule(resolved, moduleDir) || ROOT_FILES_A_MODULE_MAY_NAME.some((allowed) => allowed.test(resolved))) return;
    note(file, line, `'${found}' leaves the module's folder (it is ${resolved} from the repository root). Either the script missed a path here (a fault in the script: report it) or this is test data and not a path (if this is test data and not a path, add the file and line to the allow list at the top of the script).`);
  };
  for (const [file, content] of [...written].sort(([a], [b]) => (a < b ? -1 : 1))) {
    if (!file.startsWith(`${moduleDir}/`) || !isText(content)) continue;
    const text = content.toString('utf8');
    const extension = path.extname(file);
    const folder = path.posix.dirname(file);
    if (SOURCE_EXTENSIONS.includes(extension) || PATH_FILE_EXTENSIONS.includes(extension)) {
      for (const match of text.matchAll(QUOTED_UP)) {
        // A bare `..` is a path where it is an argument, an element, a value or an assignment's right side. In `segment === '..'`
        // it is compared, and in a sentence (`holds a ".." part`) it is text.
        if (match[2] === '..' && !/[(,[:]\s*$|(?<![=!<>])=\s*$/.test(text.slice(0, match.index))) continue;
        leaves(file, lineOf(text, match.index), match[2], folder);
      }
    }
    if (extension === '.sh') {
      for (const match of text.matchAll(UNQUOTED_UP)) leaves(file, lineOf(text, match.index), match[1], folder);
    }
    if (file === `${moduleDir}/package.json`) {
      let pkg;
      try {
        pkg = JSON.parse(text);
      } catch {
        pkg = {};
      }
      for (const value of packagePathStrings(pkg)) {
        const index = text.indexOf(JSON.stringify(value));
        for (const match of value.matchAll(UNQUOTED_UP)) leaves(file, index < 0 ? 1 : lineOf(text, index), match[1], moduleDir);
      }
    }
    if (SOURCE_EXTENSIONS.includes(extension)) {
      let previous = '';
      for (const [index, whole] of text.split('\n').entries()) {
        const line = codeOfLine(whole, previous);
        if (whole.trim() !== '') previous = whole;
        for (const match of line.matchAll(INTERNAL_NAME_QUOTED)) {
          const name = match[2] ?? match[3];
          const rest = line.slice(match.index + (match[1] ? 1 : 0));
          const quoted = match[1] ? `${match[1]}${rest.slice(0, rest.search(/['"\n]|$/) + 1)}` : match[0].slice(match[0].indexOf('`'));
          note(file, index + 1, `${quoted} this still names the main repository's package ${name}. Either the script missed an import here (a fault in the script: report it) or this is text that only looks like one (then add the file and line to the allow list at the top of the script). A name in a comment at the end of a line of code counts too: this check cannot tell it from code.`);
        }
      }
    }
  }
  if (hits.length > 0) throw new Refusal(hits.join('\n'));
}

// The `scripts` of the module's package.json are carried over as written, so a
// command that names a path above the module's folder is refused too. A script
// the move drops or replaces is not carried over, and is not looked at.
// `repositoryFiles`, when given, is the set of files the new repository has.
export function refuseScriptsThatLeave(pkg, { moduleDir, file, text, repositoryFiles, replacesScripts = true }) {
  for (const [name, command] of Object.entries(pkg.scripts ?? {})) {
    if (isDroppedScript(name) || (replacesScripts && name in PACKAGE_RULES.setScripts)) continue;
    for (const match of command.matchAll(/(?<![\w./-])(\.\.(?:\/[^\s'"`;|&()<>]*)?)(?![\w.-])/g)) {
      const resolved = path.posix.normalize(path.posix.join(moduleDir, match[1]));
      if (insideModule(resolved, moduleDir)) continue;
      if (repositoryFiles ? repositoryFiles.has(resolved) : ROOT_FILES_A_MODULE_MAY_NAME.some((allowed) => allowed.test(resolved))) continue;
      const index = text.indexOf(`${JSON.stringify(name)}:`);
      throw new Refusal(
        `${file}${index < 0 ? '' : ` line ${lineOf(text, index)}`}: scripts.${name} names '${match[1]}', which leaves the module's folder (it is ${resolved} from the repository root), and the recipe has no rewrite for it. Give the command a path inside the module, or add a rule to PACKAGE_RULES in scripts/module-export/move-module.mjs.`,
      );
    }
  }
}

// The scripts pnpm runs when it installs a workspace package: they run whatever `pnpm.onlyBuiltDependencies` says (that list is about the
// packages a repository installs from a registry), so a module that carries one is refused, by name, rather than run unlooked at.
export const OWN_INSTALL_SCRIPTS = ['preinstall', 'install', 'postinstall', 'prepare', 'preprepare', 'postprepare'];

export function refuseOwnInstallScripts(pkg, { file, text }) {
  for (const name of OWN_INSTALL_SCRIPTS) {
    if (pkg.scripts?.[name] === undefined) continue;
    const index = text.indexOf(`${JSON.stringify(name)}:`);
    throw new Refusal(`${file}${index < 0 ? '' : ` line ${lineOf(text, index)}`}: scripts.${name} is a script pnpm runs when it installs the repository, and the list of packages whose install scripts run (${INSTALL_SCRIPTS_FILE}) is about packages from a registry, not the module's own. Move the command to another script, or build it where the check builds.`);
  }
}

// ---- package.json -----------------------------------------------------------

export function readPackageVersions(checkout, commit) {
  const versions = new Map();
  for (const root of ['packages', 'modules']) {
    const listing = gitText(checkout, ['ls-tree', '--name-only', commit, `${root}/`]).split('\n').filter(Boolean);
    for (const dir of listing) {
      let text;
      try {
        text = git(checkout, ['show', `${commit}:${dir}/package.json`]).toString('utf8');
      } catch {
        continue;
      }
      const pkg = JSON.parse(text);
      if (pkg.name && pkg.version) versions.set(pkg.name, pkg.version);
    }
  }
  return versions;
}

/**
 * The main repository's audit overrides (the root package.json's `pnpm.overrides`) at the commit: `all` is every one, and `applied` is
 * each that applies to a package in the module's own dependency closure, as the lock file at the commit gives it: { key, value, name, versions },
 * sorted by key. A main repository with no overrides gives none of either.
 */
export function auditOverridesFor({ checkout, commit, sourceDir, mainPackage }) {
  const show = (file) => {
    try {
      return git(checkout, ['show', `${commit}:${file}`]).toString('utf8');
    } catch {
      return undefined;
    }
  };
  const rootText = show('package.json');
  const overrides = rootText === undefined ? undefined : JSON.parse(rootText).pnpm?.overrides;
  if (overrides === undefined || Object.keys(overrides).length === 0) return { all: {}, applied: [] };
  const lockText = show('pnpm-lock.yaml');
  if (lockText === undefined) {
    throw new Refusal(`package.json at commit ${commit.slice(0, 12)} holds pnpm overrides, and the move reads each module's dependency closure from pnpm-lock.yaml to choose the ones that apply to it; there is no pnpm-lock.yaml at that commit.`);
  }
  const lock = parseLock(lockText);
  const declares = ['dependencies', 'devDependencies', 'optionalDependencies'].some((field) => Object.keys(mainPackage[field] ?? {}).length > 0);
  if (!lock.importers.has(sourceDir) && declares) {
    throw new Refusal(`pnpm-lock.yaml at commit ${commit.slice(0, 12)} has no importer ${sourceDir}, which declares dependencies, so the move cannot say which of the root's pnpm overrides apply to it. Run pnpm install in main and commit the lock file.`);
  }
  return { all: Object.fromEntries(Object.entries(overrides).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))), applied: overridesInClosure({ overrides, closure: closureOf(lock, sourceDir).names }) };
}

// Returns { pkg, aliasNames }.
// npm overrides for one module each, with the reason: data, read by the move, never a general switch.
export const NPM_OVERRIDES_FILE = 'scripts/module-export/data/npm-overrides.json';
const readNpmOverrides = () => JSON.parse(fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), 'data/npm-overrides.json'), 'utf8'));

/** The npm overrides entry of the module `name` ({ overrides, reason }), or undefined; `table` stands in for the data file in a test. */
export function npmOverrideFor(name, { processModule, pkg, table = readNpmOverrides() }) {
  const entry = table[name];
  if (entry === undefined) return undefined;
  const isObject = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
  if (!isObject(entry) || !isObject(entry.overrides) || Object.keys(entry.overrides).length === 0 || typeof entry.reason !== 'string' || entry.reason.trim() === '') {
    throw new Refusal(`${NPM_OVERRIDES_FILE} gives ${name} an entry that is not { "overrides": { ... }, "reason": "..." } with at least one override and a reason.`);
  }
  if (!processModule) throw new Refusal(`${NPM_OVERRIDES_FILE} gives ${name} npm overrides, and ${name} is not a process module: only a process module carries a list, so they would change nothing.`);
  if (pkg.overrides !== undefined) throw new Refusal(`modules/${name}/package.json already has "overrides", and ${NPM_OVERRIDES_FILE} gives it some too; keep one of them.`);
  return entry;
}

// Hosts a Node module reaches, declared in its own package.json as `lfNode`, for one module each, with the reason: data, read by the move.
export const NODE_REACHES_FILE = 'scripts/module-export/data/node-reaches.json';
const readNodeReaches = () => JSON.parse(fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), 'data/node-reaches.json'), 'utf8'));

/** The `lfNode` block that the entry of `name` gives ({ block, reason }); a process module with no entry is refused. `table` stands in for the data file in a test. */
export function nodeReachesFor(name, { processModule, pkg, table = readNodeReaches() }) {
  if (!processModule) return undefined;
  const entry = table[name];
  if (entry === undefined) throw new Refusal(`${NODE_REACHES_FILE} has no entry for ${name}, a process module: it must say which hosts the module reaches ({ "reaches": [...], "reason": "..." }) or that it reaches any host ({ "reachesAnyHost": true, "reason": "..." }). Read its source for every address it can reach.`);
  const isObject = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
  const hosts = entry?.reaches;
  const named = Array.isArray(hosts) && hosts.length > 0 && hosts.every((host) => typeof host === 'string' && host.trim() !== '');
  const anyHost = entry?.reachesAnyHost === true;
  if (!isObject(entry) || named === anyHost || (hosts !== undefined && !named) || (entry.reachesAnyHost !== undefined && !anyHost) || typeof entry.reason !== 'string' || entry.reason.trim() === '') {
    throw new Refusal(`${NODE_REACHES_FILE} gives ${name} an entry that is not exactly one of "reaches" (a list of host names) or "reachesAnyHost": true, with a "reason".`);
  }
  if (pkg.lfNode !== undefined) throw new Refusal(`modules/${name}/package.json already has "lfNode", and ${NODE_REACHES_FILE} gives it one too; keep one of them.`);
  return { block: anyHost ? { reachesAnyHost: true } : { reaches: hosts }, reason: entry.reason };
}

/** The one sentence a process module's README says about the hosts it declares. */
export function nodeReachesSentence(block) {
  const what = block.reachesAnyHost === true ? 'it reaches any host' : `it reaches these hosts: ${block.reaches.map((host) => `\`${host}\``).join(', ')}`;
  return `The module declares in its \`package.json\` (\`lfNode\`) that ${what}, which is what a reviewer checks against its source, and listen-fire does not limit the hosts a Node module reaches.`;
}

// The names a process module has on the modules list, by the role each of its install entries fills, as data read by the move: the owner decided them.
// They are names on the list only; the npm package keeps its own name. An empty `listed` means the module is not on the list.
export const LIST_NAMES_FILE = 'scripts/module-export/data/list-names.json';
const readListNames = () => JSON.parse(fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), 'data/list-names.json'), 'utf8'));

// The packages whose install scripts run in a module's repository, one table for every module, with the reason each is named: data, read by the move.
// pnpm builds a package only when the root package.json's `pnpm.onlyBuiltDependencies` names it, so a module with no entry has an empty list and no
// package's install script runs. The reason is what a reviewer reads before agreeing that code a registry serves runs on their machine.
export const INSTALL_SCRIPTS_FILE = 'scripts/module-export/data/install-scripts.json';
const readInstallScripts = () => JSON.parse(fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), 'data/install-scripts.json'), 'utf8'));

/** The packages of `name` whose install scripts run, `{ package: reason }`, in name order; `{}` for a module with no entry. `table` stands in for the data file in a test. */
export function installScriptsFor(name, { table = readInstallScripts() } = {}) {
  const entry = table[name];
  if (entry === undefined) return {};
  const isObject = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
  const validName = (each) => /^(?:@[a-z0-9][a-z0-9._-]*\/)?[a-z0-9][a-z0-9._-]*$/.test(each);
  if (!isObject(entry) || Object.keys(entry).length === 0 || Object.entries(entry).some(([each, reason]) => !validName(each) || typeof reason !== 'string' || reason.trim() === '')) {
    throw new Refusal(`${INSTALL_SCRIPTS_FILE} gives ${name} an entry that is not { "<npm package name>": "<why its install script must run>", ... } with at least one package, each with a reason.`);
  }
  return Object.fromEntries(Object.entries(entry).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));
}

/** The sentence the written pages say about install scripts: the named packages, each with its reason, and that no other runs. */
export function installScriptsSentence(scripts) {
  const entries = Object.entries(scripts);
  if (entries.length === 0) return "No package's install script runs.";
  return `Only the install scripts of ${entries.length === 1 ? 'this package run' : 'these packages run'}, named in \`pnpm.onlyBuiltDependencies\` of the root \`package.json\`, and no other package's does: ${entries.map(([each, reason]) => `\`${each}\` (${reason})`).join('; ')}.`;
}

/** What the entry of `name` says about the list ({ listed: { role: '@scope/name' }, holdsKey }); a process module with no entry is refused. `table` stands in for the data file in a test. */
export function listNamesFor(name, { processModule, slots, table = readListNames() }) {
  if (!processModule) return undefined;
  const entry = table[name];
  if (entry === undefined) throw new Refusal(`${LIST_NAMES_FILE} has no entry for ${name}, a process module: it must say its name on the modules list for each role it fills ({ "listed": { "<role>": "@scope/name" }, "holdsKey": false }), or { "listed": {} } when it is not listed.`);
  const isObject = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
  if (!isObject(entry) || !isObject(entry.listed) || typeof entry.holdsKey !== 'boolean') throw new Refusal(`${LIST_NAMES_FILE} gives ${name} an entry that is not { "listed": { "<role>": "@scope/name" }, "holdsKey": true or false }.`);
  const roles = Object.keys(entry.listed);
  for (const role of roles) {
    if (!slots.includes(role)) throw new Refusal(`${LIST_NAMES_FILE} lists ${name} as ${role}=${entry.listed[role]}, and none of its install entries fills the ${role} role (${slots.join(', ')}).`);
    if (typeof entry.listed[role] !== 'string' || !/^@[a-z0-9][a-z0-9._-]*\/[a-z0-9][a-z0-9._-]*$/.test(entry.listed[role])) throw new Refusal(`${LIST_NAMES_FILE} gives ${name} the name ${JSON.stringify(entry.listed[role])} for ${role}, which is not @scope/name.`);
  }
  if (roles.length > 0) {
    const unlisted = slots.filter((slot) => !roles.includes(slot));
    if (unlisted.length > 0) throw new Refusal(`${LIST_NAMES_FILE} lists ${name} for ${roles.join(', ')} and leaves out its ${unlisted.join(', ')} install entry; list every entry, or none.`);
  }
  return { listed: entry.listed, holdsKey: entry.holdsKey };
}

/** The `listen-fire add` command line for one listed role. */
export const addCommand = ({ role, listName }) => `listen-fire add ${role}=${listName}`;

/** The README's install section: how to install from the list, what listen-fire does around a Node module, and, for a module not on the list, how to install it by hand. */
export function installSection({ entries, names, reaches }) {
  const roles = Object.keys(names.listed);
  const around = [
    '- Before anything from the package runs, `add` checks that npm placed exactly the packages `npm-shrinkwrap.json` pins, each with the checksum it pins, and that the hosts the package declares are the ones its modules list entry gives.',
    "- Before each start of the module, listen-fire checks that it recorded installing the module on this machine, in this project folder, and that npm's record of the folder still names this version and checksum. It does not check the installed files again.",
    '- It starts the module as a Node process, as your user.',
    '- It does not limit what that process reads, writes, starts or reaches.',
    '- One copy of the module serves every tenant that connects it, so the module is trusted with all of them.',
    ...(names.holdsKey ? ['- The module holds the Google service account key itself when one is given: `listen-fire connect` hands the key to the module as a setting, and the module signs its own requests to Google with it. Without one it uses the Google credentials of the environment it runs in. listen-fire makes no token for it.'] : []),
  ];
  const lines = [];
  if (roles.length > 0) {
    lines.push(
      'Run this in your listen-fire project:',
      '',
      '```',
      ...roles.map((role) => addCommand({ role, listName: names.listed[role] })),
      '```',
      '',
      'listen-fire prints a warning that it is about to install a Node module, and asks before it does. Answer `y`. In a script, `--yes` answers the question, and the warning is still printed. Without `--yes` and without a terminal, `add` refuses.',
      '',
      "`add` runs your own `npm` to install the package and every package under it, at the versions `npm-shrinkwrap.json` pins, with npm's install scripts off. Then name the module in `lf.yaml` and run `connect`, which asks for its settings:",
      '',
      ...roles.map((role) => `- \`core: { ${role}: "${names.listed[role]}" }\`, then \`listen-fire connect ${role}=${names.listed[role]}\`.`),
    );
  } else {
    lines.push(
      'This module is not on the modules list, so `listen-fire add` does not install it. You install it by hand. The package ships an install entry for each place it can fill:',
      '',
      ...entries.map(({ file, entry, slot }) => `- \`${file}\`: put it in \`<project>/externals/${entry}/\` as \`lf-external.yaml\`, with the npm package installed in that folder, and name it in \`lf.yaml\` as \`core: { ${slot}: ${entry} }\`. Then \`listen-fire connect ${entry}\` asks for its settings.`),
    );
  }
  lines.push('', '## What listen-fire does with it', '', ...around, '', reaches);
  return lines.join('\n');
}

export function rewritePackage(pkg, { versions, publishTo, repository, moduleName, isTypeScript = true, processModule = false }) {
  // Only a process module is an npm package, and it keeps its own publishConfig, which names its bin. A module with a component releases
  // the component alone: it says "private": true, keeps no publishConfig, and nothing npm-shaped is added to it.
  const npmPackage = processModule;
  const aliasNames = new Set();
  const out = {};
  for (const [key, value] of Object.entries(pkg)) {
    if (key === 'scripts') {
      const scripts = {};
      for (const [name, command] of Object.entries(value)) {
        if (isDroppedScript(name)) continue;
        scripts[name] = (isTypeScript && PACKAGE_RULES.setScripts[name]) || command;
        if (npmPackage && name === PACKAGE_RULES.addScripts.after) Object.assign(scripts, PACKAGE_RULES.addScripts.scripts);
      }
      if (isTypeScript) for (const [name, command] of Object.entries(PACKAGE_RULES.setScripts)) scripts[name] ??= command;
      out[key] = scripts;
    } else if (PACKAGE_RULES.dependencySections.includes(key)) {
      const section = {};
      for (const [name, range] of Object.entries(value)) {
        if (PACKAGE_RULES.aliasDependency.test(range)) {
          aliasNames.add(name);
          continue;
        }
        if (range.startsWith('workspace:')) {
          const prefix = PACKAGE_RULES.workspaceRanges[range.slice('workspace:'.length)];
          const version = versions.get(name);
          if (prefix === undefined || version === undefined) {
            throw new Refusal(
              `${key}.${name} is '${range}' and the recipe has no rule for it${version === undefined ? `: no package named ${name} at that commit` : ''}. Change it in main, or add a rule to PACKAGE_RULES.`,
            );
          }
          section[name] = prefix + version;
        } else if (aliasHeads().has(name)) {
          throw new Refusal(
            `${key}.${name} is '${range}', a name that exists only inside the main repository. Write the published package instead: '${publishedNameOf(name)}': 'workspace:^' (the move turns it into the caret of its version at the commit).`,
          );
        } else {
          section[name] = range;
        }
      }
      out[key] = section;
    } else if (key === 'files' && processModule && Array.isArray(value)) {
      // npm does not publish the shrinkwrap on its own: it must be named. The check job makes it from the lock file just before it packs.
      out[key] = value.includes(SHRINKWRAP_FILE) ? value : [...value, SHRINKWRAP_FILE];
    } else if (key === 'repository') {
      out[key] = { type: 'git', url: repository, directory: `modules/${moduleName}` };
    } else if (key === 'publishConfig' || key === 'private') {
      if (npmPackage) out[key] = value;
    } else {
      out[key] = value;
    }
    if (key === 'name' && !npmPackage) out.private = true;
    if (key === 'version' && publishTo) out.publishTo = publishTo;
  }
  if (!npmPackage && !('private' in out)) out.private = true;
  if (!('repository' in out)) out.repository = { type: 'git', url: repository, directory: `modules/${moduleName}` };
  return { pkg: out, aliasNames };
}

// ---- templates --------------------------------------------------------------

// The `name:` and `slot:` of a process module's install entry, read as the plain top-level lines every entry writes them as.
export function installEntryOf(text, where) {
  const field = (key) => new RegExp(`^${key}:[ \\t]*([a-z0-9_]+)[ \\t]*$`, 'm').exec(text)?.[1];
  const entry = field('name');
  const slot = field('slot');
  if (entry === undefined || slot === undefined) {
    throw new Refusal(`${where} gives no top-level \`name:\` and \`slot:\`, each one word, so the pages cannot say where an operator puts it. Write them as the other install entries do.`);
  }
  return { entry, slot };
}

// `{{key}}`, and whole lines `{{#if key}}` ... `{{/if}}` and `{{#unless key}}` ... `{{/unless}}`.
export function render(template, values) {
  const blocks = /^\{\{#(if|unless) (\w+)\}\}\n([\s\S]*?)^\{\{\/\1\}\}\n/gm;
  const inline = /\{\{#(if|unless) (\w+)\}\}([^\n]*?)\{\{\/\1\}\}/g;
  const keep = (kind, key) => (kind === 'if' ? Boolean(values[key]) : !values[key]);
  // Again until nothing changes, so a block may hold another.
  let text = template;
  for (let before = ''; before !== text; ) {
    before = text;
    text = text.replace(blocks, (_, kind, key, body) => (keep(kind, key) ? body : '')).replace(inline, (_, kind, key, body) => (keep(kind, key) ? body : ''));
  }
  return text.replace(/\{\{(\w+)\}\}/g, (_, key) => {
    if (!(key in values)) throw new Refusal(`a template names {{${key}}} and the script has no value for it.`);
    return String(values[key]);
  });
}

function nextPatch(version) {
  const match = /^(\d+)\.(\d+)\.(\d+)$/.exec(version);
  return match ? `${match[1]}.${match[2]}.${Number(match[3]) + 1}` : version;
}

// ---- the move ---------------------------------------------------------------

function parseArgs(argv) {
  const flags = new Set();
  const known = new Set(['module', 'from', 'ref', 'target', 'title', 'publish-to', 'release', 'repository', 'template', 'author', ...flags]);
  const options = {};
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (!arg.startsWith('--') || !known.has(arg.slice(2))) throw new Refusal(`unknown option ${arg}.\n${USAGE}`);
    const key = arg.slice(2);
    if (flags.has(key)) options[key] = true;
    else {
      if (i + 1 >= argv.length) throw new Refusal(`${arg} needs a value.\n${USAGE}`);
      options[key] = argv[++i];
    }
  }
  for (const required of ['module', 'from', 'ref', 'target']) {
    if (!options[required]) throw new Refusal(`--${required} is required.\n${USAGE}`);
  }
  return options;
}

const folderOfThisScript = path.dirname(fileURLToPath(import.meta.url));

// The scripts a moved repository carries live beside this one, not in the template.
const scriptsBesideThisOne = () =>
  fs.readdirSync(folderOfThisScript, { withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => `scripts/${entry.name}`)
    .filter((file) => !SCRIPTS_NOT_COPIED.some((skip) => skip.test(file)));

export function moveModule(options, log = console.log) {
  const name = options.module;
  const checkout = path.resolve(options.from);
  const target = path.resolve(options.target);
  if (!options.template) throw new Refusal(`--template is required: the repository that holds the workflows and root files.\n${USAGE}`);
  const templateRoot = path.resolve(options.template);
  // Where the module lands, which is where every script of the new repository looks for it.
  const moduleDir = `modules/${name}`;

  let identity;
  if (options.author !== undefined) {
    const match = /^([^<>]+?)\s*<([^<>\s@]+@[^<>\s@]+)>$/.exec(options.author);
    if (!match) throw new Refusal(`--author ${JSON.stringify(options.author)} is not in the form "Name <address>".`);
    identity = { name: match[1], email: match[2] };
  }
  if (!/^[a-z0-9][a-z0-9-]*$/.test(name)) throw new Refusal(`--module '${name}' is not a module folder name (lower case letters, digits and hyphens).`);
  if (fs.existsSync(target) && (!fs.statSync(target).isDirectory() || fs.readdirSync(target).length > 0)) {
    throw new Refusal(`the target folder ${target} exists and is not empty. Name a new folder, or empty it yourself first; this script never deletes anything.`);
  }
  try {
    gitText(checkout, ['rev-parse', '--git-dir']);
  } catch {
    throw new Refusal(`--from ${checkout} is not a git checkout. Name the main repository's checkout.`);
  }
  if (options.ref.startsWith('-')) {
    throw new Refusal(`--ref ${options.ref} begins with "-", which git could read as an option. Name a commit by its hash, a branch or a tag.`);
  }
  // Every other value that reaches git is a resolved hash, a validated module name, or an absolute path.
  let commit;
  try {
    commit = gitText(checkout, ['rev-parse', '--verify', '--quiet', '--end-of-options', `${options.ref}^{commit}`]).trim();
  } catch {
    commit = '';
  }
  if (!commit) throw new Refusal(`--ref ${options.ref} is not a commit in ${checkout}. Name a commit, or a tag that points at one.`);
  const folderAtCommit = (dir) => {
    try {
      return gitText(checkout, ['ls-tree', '--name-only', commit, `${dir}/`]).trim() !== '';
    } catch {
      return false;
    }
  };
  const found = SOURCE_ROOTS.map((root) => `${root}/${name}`).filter(folderAtCommit);
  if (found.length > 1) throw new Refusal(`both ${found.join(' and ')} exist at commit ${commit.slice(0, 12)} in ${checkout}, so --module ${name} does not say which module to move. Rename one in main.`);
  if (found.length === 0) throw new Refusal(`there is no folder ${SOURCE_ROOTS.map((root) => `${root}/${name}`).join(' or ')} at commit ${commit.slice(0, 12)} in ${checkout}. Check the module's name against \`git ls-tree ${commit.slice(0, 12)} ${SOURCE_ROOTS.join(' ')}\`.`);
  const sourceDir = found[0];

  let mainPackage;
  let mainPackageText;
  try {
    mainPackageText = git(checkout, ['show', `${commit}:${sourceDir}/package.json`]).toString('utf8');
    mainPackage = JSON.parse(mainPackageText);
  } catch (error) {
    throw new Refusal(`${sourceDir}/package.json at commit ${commit.slice(0, 12)} cannot be read as JSON (${error.message}).`);
  }
  const processEntries = gitText(checkout, ['ls-tree', '--name-only', commit, `${sourceDir}/`])
    .split('\n')
    .map((file) => path.posix.basename(file))
    .filter((file) => PROCESS_ENTRY.test(file))
    .sort((a, b) => a.length - b.length || (a < b ? -1 : 1));
  const processModule = !(mainPackage.lf && typeof mainPackage.lf === 'object');
  if (processModule && processEntries.length === 0) {
    throw new Refusal(`${sourceDir}/package.json has no "lf" block and no lf-external.yaml beside it, so it is neither a module nor a process module. Check the name, or add the block in main first.`);
  }
  if (processModule && mainPackage.private === true) {
    throw new Refusal(`${name} is a process module (no "lf" block, ${processEntries.join(' and ')} beside its package.json), and its repository publishes its npm package and nothing else, so it cannot say "private": true. Remove "private" in main first.`);
  }
  if (processModule && options['publish-to'] !== undefined) {
    throw new Refusal(`${name} is a process module (no "lf" block, ${processEntries.join(' and ')} beside its package.json), and its repository publishes its npm package and nothing else: ${LEFT_OUT_OF_A_PROCESS_MODULE} are left out, so --publish-to has no place. Leave it out.`);
  }

  // The template repository: tracked files only.
  const templateFiles = gitText(templateRoot, ['ls-files']).split('\n').filter(Boolean);
  const fromTemplate = (file) => {
    if (!templateFiles.includes(file)) throw new Refusal(`the template ${templateRoot} has no tracked file ${file}.`);
    return fs.readFileSync(path.join(templateRoot, file));
  };
  if (!processModule) refuseOldReleaseWorkflow(fromTemplate(PROCESS_PUBLISH_WORKFLOW).toString('utf8'), templateRoot);
  for (const file of processModule ? ['.github/workflows/check.yml'] : ['.github/workflows/check.yml', PROCESS_PUBLISH_WORKFLOW]) refuseTaggedActions(fromTemplate(file).toString('utf8'), `the template's ${templateRoot}/${file}`);
  const copiedScripts = scriptsBesideThisOne();
  const readScript = (file) => fs.readFileSync(path.join(folderOfThisScript, path.basename(file)));
  const fillsRole = typeof mainPackage.lf?.role === 'string';
  // A module with a Cargo.toml is Rust, and the TypeScript rules do not apply to its scripts.
  const isTypeScript = gitText(checkout, ['ls-tree', '--name-only', commit, `${sourceDir}/Cargo.toml`]).trim() === '';
  refuseScriptsThatLeave(mainPackage, { moduleDir, file: `${sourceDir}/package.json`, text: mainPackageText, repositoryFiles: new Set([...ROOT_FILES, ...ROOT_FILES_AT_THE_COMMIT, ...copiedScripts]), replacesScripts: isTypeScript });
  refuseOwnInstallScripts(mainPackage, { file: `${sourceDir}/package.json`, text: mainPackageText });
  const rootFilesAtTheCommit = new Map(ROOT_FILES_AT_THE_COMMIT.map((file) => {
    if (gitText(checkout, ['ls-tree', '--name-only', commit, file]).trim() !== file) throw new Refusal(`${checkout} has no ${file} at its root at commit ${commit.slice(0, 12)}; the move takes the moved repository's copy from there.`);
    return [file, git(checkout, ['show', `${commit}:${file}`])];
  }));

  // Read the module at the commit into a scratch folder through git archive.
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'move-module-'));
  const written = new Map(); // path in the new repository -> Buffer
  try {
    const archive = path.join(scratch, 'module.tar');
    fs.writeFileSync(archive, git(checkout, ['archive', '--format=tar', commit, sourceDir]));
    execFileSync('tar', ['-xf', archive, '-C', scratch], { stdio: 'pipe' });
    const sourceRoot = path.join(scratch, sourceDir);
    const modes = new Map();
    const walk = (dir, relative) => {
      for (const entry of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
        if (LEFT_OUT_OF_THE_MODULE.includes(entry.name)) continue;
        // Only a process module builds an npm package; a module with a component builds its WebAssembly file and no application emit.
        if (entry.name === NPM_BUILD_SETTINGS && !relative && !processModule) continue;
        const full = path.join(dir, entry.name);
        const rel = relative ? `${relative}/${entry.name}` : entry.name;
        if (entry.isDirectory()) walk(full, rel);
        else if (entry.isFile()) {
          written.set(`${moduleDir}/${rel}`, fs.readFileSync(full));
          modes.set(`${moduleDir}/${rel}`, fs.statSync(full).mode & 0o777);
        } else throw new Refusal(`${moduleDir}/${rel} is a link or special file; the move copies plain files only.`);
      }
    };
    walk(sourceRoot, '');

    // Step 5, package.json.
    const versions = readPackageVersions(checkout, commit);
    const repository = options.repository ?? `https://github.com/listen-fire/${name}.git`;
    const { pkg, aliasNames } = rewritePackage(mainPackage, {
      versions,
      publishTo: options['publish-to'],
      repository,
      moduleName: name,
      isTypeScript,
      processModule,
    });
    const npmOverride = npmOverrideFor(name, { processModule, pkg, table: options.npmOverrides });
    if (npmOverride !== undefined) pkg.overrides = npmOverride.overrides;
    const nodeReaches = nodeReachesFor(name, { processModule, pkg, table: options.nodeReaches });
    if (nodeReaches !== undefined) {
      pkg.lfNode = nodeReaches.block;
      log(`lfNode written into package.json from ${NODE_REACHES_FILE}: ${JSON.stringify(nodeReaches.block)}, because ${nodeReaches.reason}`);
    }
    written.set(`${moduleDir}/package.json`, Buffer.from(`${JSON.stringify(pkg, null, 2)}\n`));

    // Step 4, imports.
    for (const [file, content] of [...written]) {
      if (!SOURCE_EXTENSIONS.includes(path.extname(file))) continue;
      if (options.skipImportRewrite) continue; // a hook for tests only: it shows the second check alone
      const rewritten = rewriteSource(content.toString('utf8'), { file, moduleDir, extraAliasHeads: aliasNames });
      if (rewritten !== content.toString('utf8')) written.set(file, Buffer.from(rewritten));
    }

    // The second check, before anything is written: a miss above is a refusal here.
    checkResult(written, { moduleDir });

    // Step 5, files the template carries.
    if (!fillsRole) for (const file of MODULE_FILES_FROM_TEMPLATE) written.set(`${moduleDir}/${file}`, fromTemplate(`modules/${TEMPLATE_MODULE}/${file}`));
    if (processModule) written.set(`${moduleDir}/${NPM_BUILD_SETTINGS}`, fs.readFileSync(path.join(folderOfThisScript, 'templates', `process.${NPM_BUILD_SETTINGS}`)));

    // Step 2, root files.
    const rootFiles = [...ROOT_FILES, ...copiedScripts];
    for (const file of rootFiles) {
      // A process module's release publishes the npm package alone: the template's publish.yml publishes a component too.
      if (processModule && file === PROCESS_PUBLISH_WORKFLOW) written.set(file, fs.readFileSync(path.join(folderOfThisScript, 'templates', 'publish-npm.yml')));
      else written.set(file, file.startsWith('scripts/') ? readScript(file) : fromTemplate(file));
      if (file.startsWith('scripts/')) modes.set(file, fs.statSync(path.join(folderOfThisScript, path.basename(file))).mode & 0o777);
    }
    for (const [file, content] of rootFilesAtTheCommit) written.set(file, content);
    const rootPkg = JSON.parse(fromTemplate('package.json').toString('utf8'));
    rootPkg.name = `listen-fire-module-${name}`;
    // Always written, empty or not: an empty list runs no install script, and the template's own root names none.
    const installScripts = installScriptsFor(name, { table: options.installScriptsTable });
    rootPkg.pnpm = { ...rootPkg.pnpm, onlyBuiltDependencies: Object.keys(installScripts) };
    if (!processModule) written.set(PROCESS_PUBLISH_WORKFLOW, Buffer.from(releaseWorkflowWith(written.get(PROCESS_PUBLISH_WORKFLOW).toString('utf8'), installScripts, templateRoot)));
    const needsDatabase = !processModule && mainPackage.lf.role === KIT_DATABASE.role;
    if (needsDatabase) {
      for (const file of [CHECK_WORKFLOW, PROCESS_PUBLISH_WORKFLOW]) written.set(file, Buffer.from(workflowWithDatabase(written.get(file).toString('utf8'), file, templateRoot)));
    }
    if (!isTypeScript) {
      written.set(CHECK_WORKFLOW, Buffer.from(workflowWithRustToolchain(written.get(CHECK_WORKFLOW).toString('utf8'), CHECK_WORKFLOW, templateRoot)));
      if (!processModule) {
        written.set(PROCESS_PUBLISH_WORKFLOW, Buffer.from(workflowWithRustToolchain(written.get(PROCESS_PUBLISH_WORKFLOW).toString('utf8'), PROCESS_PUBLISH_WORKFLOW, templateRoot)));
        written.set(PROCESS_PUBLISH_WORKFLOW, Buffer.from(releaseWorkflowWithCargoTest(written.get(PROCESS_PUBLISH_WORKFLOW).toString('utf8'), templateRoot)));
      }
    }
    // Whatever the template says, the move changes only the jobs it names (see the changes above), and in them no right or condition.
    const databaseJobs = needsDatabase ? { [CHECK_WORKFLOW]: ['check'], [PROCESS_PUBLISH_WORKFLOW]: ['verify'] } : {};
    const rustJobs = isTypeScript ? {} : { [CHECK_WORKFLOW]: ['check'], [PROCESS_PUBLISH_WORKFLOW]: ['test', 'verify'] };
    for (const file of processModule ? [CHECK_WORKFLOW] : [CHECK_WORKFLOW, PROCESS_PUBLISH_WORKFLOW]) {
      const jobs = [...new Set([...(databaseJobs[file] ?? []), ...(rustJobs[file] ?? [])])];
      refuseUnnamedWorkflowChanges({ template: fromTemplate(file).toString('utf8'), written: written.get(file).toString('utf8'), file, templateRoot, jobs });
    }
    // Each workflow the move writes is held to the rule as it is written, the one it brings for a process module included.
    for (const file of [...written.keys()].filter((each) => each.startsWith('.github/workflows/'))) refuseTaggedActions(written.get(file).toString('utf8'), `the workflow the export writes, ${file},`);
    // The main repository holds some dependencies to patched versions; a repository of its own would resolve the versions it avoids.
    const { all: allAudit, applied: audit } = auditOverridesFor({ checkout, commit, sourceDir, mainPackage });
    if (audit.length > 0) rootPkg.pnpm = { ...rootPkg.pnpm, overrides: { ...rootPkg.pnpm?.overrides, ...Object.fromEntries(audit.map(({ key, value }) => [key, value])) } };
    written.set('package.json', Buffer.from(`${JSON.stringify(rootPkg, null, 2)}\n`));
    // The whole list, not only the copied ones: scripts/audit-overrides.mjs checks the install against every override, with no other repository at hand.
    written.set(AUDIT_DATA_FILE, Buffer.from(`${JSON.stringify({ takenFrom: `the root package.json of listen-fire at ${commit}`, overrides: allAudit }, null, 2)}\n`));
    const programs = JSON.parse(fromTemplate('programs.json').toString('utf8'));
    if (options.release) {
      programs.newest = options.release;
      programs.tooling = options.release;
    }
    written.set('programs.json', Buffer.from(`${JSON.stringify(programs, null, 2)}\n`));

    // Step 8, README and CONTRIBUTING from the templates: a process module's pages say how an operator installs it.
    const title = options.title ?? name.charAt(0).toUpperCase() + name.slice(1);
    const version = mainPackage.version;
    let values;
    if (processModule) {
      const entries = processEntries.map((file) => ({ file, ...installEntryOf(written.get(`${moduleDir}/${file}`).toString('utf8'), `${sourceDir}/${file}`) }));
      const listNames = listNamesFor(name, { processModule, slots: entries.map(({ slot }) => slot), table: options.listNames });
      values = {
        name,
        npmName: mainPackage.name,
        title,
        version,
        nextVersion: nextPatch(version),
        installScripts: installScriptsSentence(installScripts),
        install: installSection({ entries, names: listNames, reaches: nodeReachesSentence(nodeReaches.block) }),
        leftOut: LEFT_OUT_OF_A_PROCESS_MODULE,
        hasUnitTests: [...written.keys()].some((file) => file.startsWith(`${moduleDir}/`) && file.endsWith('.unit.test.ts')),
      };
    } else {
      const reaches = Array.isArray(mainPackage.lf.reaches) ? mainPackage.lf.reaches : [];
      const fakeCommand = mainPackage.lf.kit?.fake;
      const fakeFile = Array.isArray(fakeCommand) ? fakeCommand.find((part) => /\.(cjs|mjs|js)$/.test(part)) : undefined;
      const has = (rel) => written.has(`${moduleDir}/${rel}`);
      const hasDir = (rel) => [...written.keys()].some((file) => file.startsWith(`${moduleDir}/${rel}/`));
      values = {
        name,
        installScripts: installScriptsSentence(installScripts),
        lfName: mainPackage.lf.name,
        title,
        version,
        nextVersion: nextPatch(version),
        hosts: reaches.map((host) => `\`${host}\``).join(', '),
        hasHosts: reaches.length > 0,
        publishTo: options['publish-to'] ?? '',
        componentFile: mainPackage.lf.component ?? 'dist/<module>.wasm',
        hasRole: typeof mainPackage.lf.role === 'string',
        role: mainPackage.lf.role ?? '',
        needsDatabase,
        databaseVariable: KIT_DATABASE.variable,
        hasFake: Boolean(fakeFile) && has(fakeFile),
        fakeFile: fakeFile ?? '',
        hasKitWrites: hasDir('kit-writes'),
        hasKitCalls: hasDir('kit-calls'),
        hasUnitTests: [...written.keys()].some((file) => file.startsWith(`${moduleDir}/__test__/`) && file.endsWith('.unit.test.ts')),
      };
    }
    for (const page of ['README.md', 'CONTRIBUTING.md']) {
      const template = fs.readFileSync(path.join(folderOfThisScript, 'templates', processModule ? `process.${page}` : page), 'utf8');
      written.set(page, Buffer.from(render(template, values)));
    }

    // Step 1, the folder and its one commit.
    fs.mkdirSync(target, { recursive: true });
    for (const [file, content] of [...written].sort(([a], [b]) => (a < b ? -1 : 1))) {
      const destination = path.join(target, file);
      fs.mkdirSync(path.dirname(destination), { recursive: true });
      fs.writeFileSync(destination, content);
      const mode = modes.get(file);
      if (mode !== undefined) fs.chmodSync(destination, mode);
    }
    git(target, ['init', '--quiet', '--initial-branch=main']);
    const addList = [...written.keys()].sort();
    git(target, ['add', '--', ...addList]);
    const message = `${values.title} as a repository of its own\n\nThe module is ${sourceDir} at commit ${commit} of the main repository, version ${version}. Nothing of that repository's history comes with it.\n`;
    // The identity goes through git's own environment for this one call; no config is written.
    const identityEnv = identity
      ? { GIT_AUTHOR_NAME: identity.name, GIT_AUTHOR_EMAIL: identity.email, GIT_COMMITTER_NAME: identity.name, GIT_COMMITTER_EMAIL: identity.email }
      : {};
    git(target, ['commit', '--quiet', '-m', message], { env: { ...process.env, ...identityEnv } });
    const [author, committer] = gitText(target, ['log', '-1', '--format=%an <%ae>%n%cn <%ce>']).trim().split('\n');

    log(`Wrote ${target}: ${written.size} files, one commit, no remote.`);
    if (processModule) {
      log(`${name} is a process module (no "lf" block; ${processEntries.join(' and ')} beside its package.json, which listen-fire starts it from). Its repository publishes its npm package and nothing else. Left out: ${LEFT_OUT_OF_A_PROCESS_MODULE}.`);
    }
    log(`The module is ${sourceDir} at ${commit} (version ${version})${sourceDir === moduleDir ? '' : `, written as ${moduleDir}`}.`);
    if (needsDatabase) log(`${CHECK_WORKFLOW}: its check job, and the release workflow's verify job, have a Postgres service (${KIT_DATABASE.tag}, ${KIT_DATABASE.image}), given to the check as ${KIT_DATABASE.variable}, because the kit run of a module that fills the ${KIT_DATABASE.role} role needs a database.`);
    if (processModule) log('publishTo is not set: a process module publishes to no registry.');
    else if (options['publish-to']) log(`publishTo is ${options['publish-to']}, as --publish-to gave it.`);
    else log('publishTo is not set: --publish-to was not given, and the registry address is the owner\'s to decide. Pass --publish-to, or add it to modules/' + name + '/package.json.');
    if (processModule) log('NOTICE is left out: a process module has no component, so it bundles no package, and npm installs its dependencies.');
    else log('NOTICE is made by scripts/write-notice.mjs once the packages are installed; the template\'s list names another repository\'s packages, so it is not copied.');
    if (audit.length === 0) log('pnpm overrides: none of the main repository\'s audit overrides applies to this module\'s dependencies, so none is copied into package.json.');
    else {
      log(`pnpm overrides copied into package.json, from the main repository's root, because each names a package in this module's dependency closure (sorted by override):`);
      for (const { key, value, name: overridden, versions } of audit) log(`  "${key}": "${value}" (applies to ${overridden}; the lock holds ${versions.join(', ')})`);
    }
    const copied = new Set(audit.map((each) => each.key));
    const left = Object.entries(allAudit).filter(([key]) => !copied.has(key));
    for (const [key, value] of left) log(`  not copied: "${key}": "${value}" (no package named ${overriddenName(key)} is in the lock's closure of this module)`);
    if (Object.keys(allAudit).length > 0) log(`${AUDIT_DATA_FILE} holds all ${Object.keys(allAudit).length} audit overrides of the main repository's root at ${commit.slice(0, 12)}: after every install the written repository's check, and the offline proof, check the install against all of them, so a package only a fresh install reaches is still held to its patched version, or the check fails by name.`);
    if (Object.keys(installScripts).length === 0) log(`install scripts: ${INSTALL_SCRIPTS_FILE} names no package for ${name}, so pnpm.onlyBuiltDependencies is empty and no package's install script runs.`);
    else for (const [each, reason] of Object.entries(installScripts)) log(`install scripts: pnpm.onlyBuiltDependencies names ${each} (from ${INSTALL_SCRIPTS_FILE}), because ${reason}; no other package's install script runs.`);
    if (npmOverride === undefined) log(`npm overrides: ${NPM_OVERRIDES_FILE} holds none for ${name}.`);
    else log(`npm overrides written into package.json from ${NPM_OVERRIDES_FILE}: ${JSON.stringify(npmOverride.overrides)}, because ${npmOverride.reason}`);
    if (options.release) log(`programs.json has newest and tooling set to ${options.release}.`);
    else log('programs.json still holds the template\'s newest and tooling: --release was not given.');
    log('');
    log('Not done by this script:');
    log('- pnpm-lock.yaml (made by `corepack pnpm install` against npm, once the packages are released).');
    log('- the offline proof, the type check and the module\'s tests.');
    log('- a remote, a push, a fetch, an install or a publish.');
    log('Next, in the new folder:');
    log('  LF_PROGRAMS=<built listen-fire> scripts/against-local-engine.sh <engine checkout> <empty tarball folder>');
    const who = author === committer ? `by ${author}` : `with author ${author} and committer ${committer}`;
    log(`The commit is ${who}, ${identity ? 'as --author gave it' : "taken from this machine's git settings: pass --author to name someone else"}. Check it before anything is pushed.`);
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) {
  try {
    moveModule(parseArgs(process.argv.slice(2)));
  } catch (error) {
    if (error instanceof Refusal) {
      console.error(`move-module: ${error.message}`);
      process.exit(1);
    }
    throw error;
  }
}
