// The URL built ins modelled on Gleam's `uri` (Url.parse, Url.merge,
// Url.percentEncode and the rest), each with its edges, through the real
// tool: a project over a fake CRM whose `Deals` have a `Name` and an `Amount`
// (deals_module), `listen-fire check`, `listen-fire run`, and the run's answer
// read back with `listen-fire runs show`. A URL is read by RFC 3986, as
// Gleam's `uri.parse` reads one: a text that is no URL answers absent. A
// spelling of another language is answered with the built in it means.

import './no_module_process';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { lf, project } from './example';

const HEADER = `crm = connect #crm

`;

const URLS = `${HEADER}function urls(run: <manual-[:Invocations]->>) {
  names = crm-[d:Deals ORDER BY d.Amount DESC]-> {
    return d.Name
  }
  name = first(names) ?? ""
  full = Url.parse("https://user:pw@example.com:8080/a/b?x=1#top")
  return {
    parse: full,
    parseNoPath: Url.parse("https://example.com"),
    parseRelative: Url.parse("/just/a/path?q"),
    parseOpaque: Url.parse("mailto:joe@acme.com"),
    parseIpLiteral: Url.parse("http://[::1]:80/x"),
    parseEmptyPort: Url.parse("http://example.com:/x"),
    parseEmpty: Url.parse(""),
    parseSpace: Url.parse("http://exa mple.com"),
    parseBadEscape: Url.parse("http://example.com/%zz"),
    parsePortPastLargest: Url.parse("http://example.com:99999999999999999999/"),
    parseColonInFirstSegment: Url.parse("1a:b"),
    parseTwoAts: Url.parse("http://a@b@example.com/"),
    toText: Url.toText({ scheme: "http", host: "example.com", path: "/foo", query: "bar=baz" }),
    toTextAll: Url.toText({ scheme: "https", userinfo: "u:p", host: "example.com", port: 8080, path: "/a", query: "b=c", fragment: "d" }),
    toTextNoHost: Url.toText({ scheme: "mailto", path: "joe@acme.com" }),
    toTextHostNeedsSlash: Url.toText({ scheme: "http", host: "example.com", path: "a" }),
    toTextNoScheme: Url.toText({ host: "example.com", path: "/a" }),
    toTextEmpty: Url.toText({}),
    toTextRoundTrip: Url.toText(Url.parse("https://u@example.com:8080/a/b?x=1#top") ?? {}),
    origin: Url.origin("https://example.com:443/x?y"),
    originKeepsOtherPort: Url.origin("http://example.com:8080/x"),
    originOmitsDefaultHttpPort: Url.origin("http://example.com:80/x"),
    originOfOtherScheme: Url.origin("ftp://example.com/x"),
    originOfRelative: Url.origin("/x"),
    originLowerCases: Url.origin("HTTPS://Example.COM/x"),
    merge: Url.merge("http://example.com/a/b", "../c"),
    mergeSibling: Url.merge("http://example.com/a/b", "c"),
    mergeRoot: Url.merge("http://example.com/a/b", "/c?q#f"),
    mergeEmpty: Url.merge("http://example.com/a/b?k=1", ""),
    mergeQueryOnly: Url.merge("http://example.com/a/b?k=1", "?z=2"),
    mergeFragmentOnly: Url.merge("http://example.com/a/b?k=1", "#f"),
    mergeOtherHost: Url.merge("http://example.com/a/b", "//other.com/x"),
    mergeAbsolute: Url.merge("http://example.com/a/b", "https://x.org/y"),
    mergeIntoBareHost: Url.merge("http://example.com", "x"),
    mergeKeepsTrailingSlash: Url.merge("http://example.com/a/", "b/"),
    mergeBaseNotAbsolute: Url.merge("/a/b", "c"),
    mergeBaseNoHost: Url.merge("mailto:joe@acme.com", "c"),
    pathSegments: Url.pathSegments("/a/b/c"),
    pathSegmentsResolveDots: Url.pathSegments("/a/./b/../c//d"),
    pathSegmentsPastTheRoot: Url.pathSegments("../x"),
    pathSegmentsOfEmpty: Url.pathSegments(""),
    pathSegmentsStayEncoded: Url.pathSegments("/a%20b/c"),
    parseQuery: Url.parseQuery("a=1&b=2"),
    parseQueryNoValue: Url.parseQuery("a=1&b"),
    parseQueryDecodes: Url.parseQuery("a=%41%20b&c=d+e"),
    parseQueryEmpty: Url.parseQuery(""),
    parseQueryEmptySections: Url.parseQuery("a=1&&b=2"),
    parseQueryFirstEquals: Url.parseQuery("k=v=w"),
    parseQueryBrokenEscape: Url.parseQuery("a=%zz"),
    parseQueryNotText: Url.parseQuery("a=%ff"),
    queryToText: Url.queryToText([["a", "1"], ["b", "x y&z"]]),
    queryToTextEmpty: Url.queryToText([]),
    percentEncode: Url.percentEncode("100% great"),
    percentEncodeLeavesOnlyTheUnreserved: Url.percentEncode("a/b?c=d&e+f~g-h_i.j"),
    percentEncodeTheCharactersJavaScriptLeaves: Url.percentEncode("!'()*"),
    percentEncodeUnicode: Url.percentEncode("é😀"),
    percentEncodeEmpty: Url.percentEncode(""),
    percentDecode: Url.percentDecode("100%25%20great+fun"),
    percentDecodeUnicode: Url.percentDecode("%C3%A9%F0%9F%98%80"),
    percentDecodeBrokenEscape: Url.percentDecode("%zz"),
    percentDecodeShortEscape: Url.percentDecode("100%2"),
    percentDecodeNotText: Url.percentDecode("%ff"),
    percentRoundTrip: Url.percentDecode(Url.percentEncode(name)) == name,
  }
}

listen to manual-[:Invocations]-> fire urls
`;

const PARTS_NONE = { scheme: null, userinfo: null, host: null, port: null, path: '', query: null, fragment: null };

const ANSWERS = {
  parse: { scheme: 'https', userinfo: 'user:pw', host: 'example.com', port: 8080, path: '/a/b', query: 'x=1', fragment: 'top' },
  parseNoPath: { ...PARTS_NONE, scheme: 'https', host: 'example.com' },
  parseRelative: { ...PARTS_NONE, path: '/just/a/path', query: 'q' },
  parseOpaque: { ...PARTS_NONE, scheme: 'mailto', path: 'joe@acme.com' },
  parseIpLiteral: { ...PARTS_NONE, scheme: 'http', host: '[::1]', port: 80, path: '/x' },
  parseEmptyPort: { ...PARTS_NONE, scheme: 'http', host: 'example.com', path: '/x' },
  parseEmpty: PARTS_NONE,
  parseSpace: null,
  parseBadEscape: null,
  parsePortPastLargest: null,
  parseColonInFirstSegment: null,
  parseTwoAts: null,
  toText: 'http://example.com/foo?bar=baz',
  toTextAll: 'https://u:p@example.com:8080/a?b=c#d',
  toTextNoHost: 'mailto:joe@acme.com',
  toTextHostNeedsSlash: 'http://example.com/a',
  toTextNoScheme: '//example.com/a',
  toTextEmpty: '',
  toTextRoundTrip: 'https://u@example.com:8080/a/b?x=1#top',
  origin: 'https://example.com',
  originKeepsOtherPort: 'http://example.com:8080',
  originOmitsDefaultHttpPort: 'http://example.com',
  originOfOtherScheme: null,
  originOfRelative: null,
  originLowerCases: 'https://example.com',
  merge: 'http://example.com/c',
  mergeSibling: 'http://example.com/a/c',
  mergeRoot: 'http://example.com/c?q#f',
  mergeEmpty: 'http://example.com/a/b?k=1',
  mergeQueryOnly: 'http://example.com/a/b?z=2',
  mergeFragmentOnly: 'http://example.com/a/b?k=1#f',
  mergeOtherHost: 'http://other.com/x',
  mergeAbsolute: 'https://x.org/y',
  mergeIntoBareHost: 'http://example.com/x',
  mergeKeepsTrailingSlash: 'http://example.com/a/b/',
  mergeBaseNotAbsolute: null,
  mergeBaseNoHost: null,
  pathSegments: ['a', 'b', 'c'],
  pathSegmentsResolveDots: ['a', 'c', 'd'],
  pathSegmentsPastTheRoot: ['x'],
  pathSegmentsOfEmpty: [],
  pathSegmentsStayEncoded: ['a%20b', 'c'],
  parseQuery: [['a', '1'], ['b', '2']],
  parseQueryNoValue: [['a', '1'], ['b', '']],
  parseQueryDecodes: [['a', 'A b'], ['c', 'd e']],
  parseQueryEmpty: [],
  parseQueryEmptySections: [['a', '1'], ['b', '2']],
  parseQueryFirstEquals: [['k', 'v=w']],
  parseQueryBrokenEscape: null,
  parseQueryNotText: null,
  queryToText: 'a=1&b=x%20y%26z',
  queryToTextEmpty: '',
  percentEncode: '100%25%20great',
  percentEncodeLeavesOnlyTheUnreserved: 'a%2Fb%3Fc%3Dd%26e%2Bf~g-h_i.j',
  percentEncodeTheCharactersJavaScriptLeaves: '%21%27%28%29%2A',
  percentEncodeUnicode: '%C3%A9%F0%9F%98%80',
  percentEncodeEmpty: '',
  percentDecode: '100% great+fun',
  percentDecodeUnicode: 'é😀',
  percentDecodeBrokenEscape: null,
  percentDecodeShortEscape: null,
  percentDecodeNotText: null,
  percentRoundTrip: true,
};

/** The example project with the fake CRM in place of its movements, and `program` its one file. */
function dealsProject(program: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/crm');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'deals_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: crm\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/urls.mvt'), program);
  return dir;
}

function runId(out: string): string {
  const id = /^run (\S+) /m.exec(out)?.[1];
  assert.ok(id !== undefined, out);
  return id;
}

test('every URL built in checks clean, runs, and answers as Gleam does at its edges', () => {
  const dir = dealsProject(URLS);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, / 0 error\(s\)/);
  const ran = lf(dir, 'run', 'urls');
  assert.equal(ran.code, 0, ran.out);
  const shown = lf(dir, 'runs', 'show', runId(ran.out), '--json');
  assert.equal(shown.code, 0, shown.out);
  const run = (JSON.parse(shown.out) as { run: { status: string; returned: { value: unknown } } }).run;
  assert.equal(run.status, 'completed', shown.out);
  assert.deepEqual(run.returned.value, ANSWERS);
});

const ABSENT = `${HEADER}function absent(run: <manual-[:Invocations]->>) {
  names = crm-[d:Deals ORDER BY d.Amount DESC]-> {
    return d.Name
  }
  maybe = first(names)
  a = Url.parse(maybe)
  b = Url.percentEncode(maybe)
  c = Url.merge(maybe, "x")
  d = Url.pathSegments(maybe)
  e = Url.toText(maybe)
  return Url.percentEncode(maybe ?? "") + (Url.percentEncode(maybe) ?? "")
}

listen to manual-[:Invocations]-> fire absent
`;

test('a text that may be absent passes through the URL built ins that read a text, and is refused where the parts of a URL are asked', () => {
  const dir = dealsProject(ABSENT);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const refused = (line: number) => assert.ok(new RegExp(`urls\\.mvt:${line}:`).test(checked.out), `${line}\n${checked.out}`);
  const accepted = (line: number) => assert.ok(!new RegExp(`urls\\.mvt:${line}:`).test(checked.out), `${line}\n${checked.out}`);
  for (const line of [8, 9, 10, 11]) accepted(line);
  refused(12);
});

const NOT_PAIRS = `${HEADER}function notPairs(run: <manual-[:Invocations]->>) {
  a = Url.queryToText("a=1")
  b = Url.queryToText(5)
  c = Url.queryToText(["a", "1"])
  d = List.unzip("ab")
  e = List.transpose(["a", "b"])
  f = List.keyFind(7, "a")
  g = Url.queryToText([["a", "1"]])
  h = List.unzip([[1, "a"], [2, "b"]])
  i = List.keyFind([["a", 1]], "a")
  return g
}

listen to manual-[:Invocations]-> fire notPairs
`;

test('a text, a number or a flat list handed where a list of pairs or of lists is asked is refused at check, naming both', () => {
  const dir = dealsProject(NOT_PAIRS);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const said = (line: number, message: string) =>
    assert.ok(new RegExp(`urls\\.mvt:${line}:[^\\n]*MOV_BUILTIN_ARG_TYPE`).test(checked.out) && checked.out.includes(message), `${line}: ${message}\n${checked.out}`);
  said(4, 'takes a list of lists or of pairs, and this is text');
  said(5, 'takes a list of lists or of pairs, and this is number');
  said(6, "Url.queryToText's 'pairs' takes a list of lists or of pairs, and this is text[]");
  said(7, 'takes a list of lists or of pairs, and this is text');
  said(8, "List.transpose's 'lists' takes a list of lists or of pairs, and this is text[]");
  said(9, 'takes a list of lists or of pairs, and this is number');
  for (const line of [10, 11, 12]) assert.ok(!new RegExp(`urls\\.mvt:${line}:`).test(checked.out), `${line}\n${checked.out}`);
});

const WRONG = `${HEADER}function wrong(run: <manual-[:Invocations]->>) {
  t = "a b"
  a = Url.percent_encode(t)
  b = encodeURIComponent(t)
  c = Url.decodeURIComponent(t)
  d = Url.toString({ path: "/" })
  e = urlparse(t)
  f = Url.encode(t)
  g = Url.parse_query(t)
  return a
}

listen to manual-[:Invocations]-> fire wrong
`;

test('another language spelling of a URL built in is refused with the built in it means', () => {
  const dir = dealsProject(WRONG);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  const said = (line: number, code: string, message: string) =>
    assert.ok(new RegExp(`urls\\.mvt:${line}:[^\\n]*${code}`).test(checked.out) && checked.out.includes(`${code} ${message}`), `${line}: ${message}\n${checked.out}`);
  said(5, 'MOV_V5_UNKNOWN_MEMBER', '`Url` has no member `percent_encode` — did you mean `Url.percentEncode`?');
  said(6, 'MOV_FUNCTION_UNKNOWN', "Unknown function 'encodeURIComponent' — percent encode a text with `Url.percentEncode(text)`");
  said(7, 'MOV_V5_UNKNOWN_MEMBER', '`Url` has no member `decodeURIComponent` — percent decode a text with `Url.percentDecode(text)`');
  said(8, 'MOV_V5_UNKNOWN_MEMBER', "`Url` has no member `toString` — did you mean `Url.toText`?");
  said(9, 'MOV_FUNCTION_UNKNOWN', "Unknown function 'urlparse' — read a URL into its parts with `Url.parse(text)`");
  said(10, 'MOV_V5_UNKNOWN_MEMBER', '`Url` has no member `encode`');
  said(11, 'MOV_V5_UNKNOWN_MEMBER', '`Url` has no member `parse_query` — did you mean `Url.parseQuery`?');
});
