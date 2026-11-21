// The engine package's public entries: each one loads (no import cycle breaks
// at load), carries the answers its comment promises, and the injectable
// logger takes the engine's log lines and gives the console back. Unrouted,
// the lines go to stderr: stdout is the embedding program's.

import * as engine from '../../../public/movement-engine';
import * as host from '../../../public/host';
import * as runHost from '../../../public/run-host';
import * as adapter from '../../../public/adapter';
import * as catalog from '../../../public/catalog';
import * as inbound from '../../../public/inbound';
import * as secrets from '../../../public/secrets';
import * as plugins from '../../../public/plugins';
import * as models from '../../../public/models';
import * as files from '../../../public/files';
import * as testing from '../../../public/testing';
import * as types from '../../../public/types';
import * as errors from '../../../public/errors';
import * as queue from '../../../public/queue';
import * as text from '../../../public/text';
import * as addresses from '../../../public/addresses';
import * as bootChecks from '../../../public/boot-checks';
import * as trace from '../../../public/trace';
import * as embed from '../../../public/embed';
import * as binding from '../../../public/binding';
import * as segmentContext from '../../../public/segment-context';
import * as provenance from '../../../public/provenance';
import * as limits from '../../../public/limits';
import { logger, routeEngineLogsTo, type EngineLogSink } from '../../../public/log';
import { noteEngine } from '../rust_engine';

describe('public entries', () => {
  it('the engine entry runs, resumes and checks', () => {
    expect(typeof engine.runMovement).toBe('function');
    expect(typeof engine.resumeMovement).toBe('function');
    expect(typeof engine.checkPinnedInRust).toBe('function');
    expect(typeof engine.programCheck.checkAnswerInRust).toBe('function');
    expect(engine.ENGINE_VERSION).toMatch(/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/);
  });

  it('refuses a source that does not parse at the line and column it stopped at', () => {
    const refused = (() => {
      try {
        engine.parsePinned({ source: 'function f() {\n  x = \n}\n' });
      } catch (error) {
        return error;
      }
      return undefined;
    })();
    expect(refused).toBeInstanceOf(errors.MovementEngineError);
    expect(refused).toMatchObject({ code: 'MOVENG_PARSE', message: expect.stringContaining('(line 2, col 7)'), details: { loc: { line: 2, col: 7 } } });
  });

  it('the other entries carry their families', () => {
    expect(Object.keys(host.HOST_FAMILIES).length).toBeGreaterThan(0);
    expect(typeof host.adapterTable).toBe('function');
    expect(typeof runHost.drainRun).toBe('function');
    expect(typeof adapter.normalizeAdapterType).toBe('function');
    expect(typeof catalog.buildCatalogSnapshot).toBe('function');
    expect(typeof inbound.verifyRemoteSignature).toBe('function');
    expect(typeof inbound.receiveDelivery).toBe('function');
    expect(typeof secrets.createSecretsFamily).toBe('function');
    expect(Object.keys(plugins.bundledPluginSpecs()).length).toBeGreaterThan(0);
    expect(typeof models.resolveModel).toBe('function');
    expect(typeof files.redeemFileRef).toBe('function');
    expect(typeof testing.makeTestHost).toBe('function');
  });

  it('each concept entry carries its concept', () => {
    expect(typeof types.neverAsAny).toBe('function');
    expect(new errors.MovementEngineError('MOVENG_RUNTIME', 'x').code).toBe('MOVENG_RUNTIME');
    expect(errors.getErrorMessage(new Error('boom'))).toBe('boom');
    expect(typeof queue.Queue).toBe('function');
    expect(text.slugify('Acme Corp')).toBe('acme-corp');
    expect(addresses.encodeAddress(addresses.parseAddress('s1.b0'))).toBe('s1.b0');
    expect(typeof bootChecks.assertSegmentLimitsConfigured).toBe('function');
    expect(typeof trace.isWriteEffect).toBe('function');
    expect(typeof host.segmentScopedCalls.around).toBe('function');
    expect(typeof inbound.listenConstructionsOf).toBe('function');
    expect(typeof inbound.answerModels).toBe('function');
    expect(Object.keys(models.embeddingDestinations).length).toBeGreaterThan(0);
    expect(typeof embed.memoryRunHostStore).toBe('function');
    expect(binding.bindingOf(binding.binding({ kind: 'event' }))).toBeDefined();
    expect(typeof segmentContext.inRunContext).toBe('function');
    expect(provenance.NO_PROVENANCE.origins).toEqual([]);
    expect(limits.maxCallDepth()).toBeGreaterThan(0);
  });
});

describe('routeEngineLogsTo', () => {
  it('takes the lines, then puts the previous hook back', () => {
    const lines: Parameters<EngineLogSink>[0][] = [];
    const outer: Parameters<EngineLogSink>[0][] = [];
    const restoreOuter = routeEngineLogsTo((line) => outer.push(line));
    const restore = routeEngineLogsTo((line) => lines.push(line));
    logger.warn('careful', { run: 'r1' });
    logger.info('fine');
    restore();
    expect(lines.map((l) => [l.level, l.message])).toEqual([
      ['warn', 'careful'],
      ['info', 'fine'],
    ]);
    expect(lines[0].meta).toMatchObject({ run: 'r1' });
    logger.warn('after');
    restoreOuter();
    expect(outer.map((l) => l.message)).toEqual(['after']);
  });
});

describe('the default log hook', () => {
  it('prints to stderr and leaves stdout to the embedder, the line each run logs included', () => {
    const stdout = jest.spyOn(process.stdout, 'write').mockImplementation(() => true);
    const stderr = jest.spyOn(process.stderr, 'write').mockImplementation(() => true);
    try {
      noteEngine({ runId: 'r1', dryRun: true }, 'ran');
      logger.warn('careful');
      expect(stdout).not.toHaveBeenCalled();
      expect(stderr.mock.calls.map(([text]) => String(text))).toEqual([expect.stringContaining('careful')]);
    } finally {
      stdout.mockRestore();
      stderr.mockRestore();
    }
  });

  it('logs the line each run logs at debug', () => {
    const lines: Parameters<EngineLogSink>[0][] = [];
    const debug = jest.spyOn(logger, 'debug');
    const restore = routeEngineLogsTo((line) => lines.push(line));
    try {
      noteEngine({ runId: 'r1', dryRun: true }, 'ran');
      expect(debug).toHaveBeenCalledWith('movement engine: engine=rust run=r1 outcome=ran');
      expect(lines.filter((line) => line.level !== 'debug')).toEqual([]);
    } finally {
      restore();
      debug.mockRestore();
    }
  });
});
